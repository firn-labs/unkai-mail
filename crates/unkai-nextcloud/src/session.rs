//! A signed-in connection to one Nextcloud, used by every endpoint.

use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};

use unkai_core::UnkaiError;
use unkai_core::http::network_error;
use unkai_core::models::NextcloudAccount;

use crate::client;

/// One account, ready for requests.
///
/// The app password can only go to the server of the account: requests
/// name a path, never a URL. Make one session per task and pass it on,
/// so that all its requests share the connection.
pub struct Session {
    server: String,
    /// Path of the user's files, without a trailing slash.
    files_path: String,
    user_id: String,
    username: String,
    app_password: String,
    http: Client,
}

impl Session {
    /// Fails if the account isn't a Nextcloud or its server isn't HTTPS.
    ///
    /// Load the account with `unkai_backend::nextcloud::load_dav_account`
    /// so that it has the user ID, which file and group paths contain.
    pub fn new(account: &NextcloudAccount, app_password: &str) -> Result<Self, UnkaiError> {
        if !account.is_nextcloud() {
            return Err(UnkaiError::Other("this account is not a Nextcloud".into()));
        }
        let server = client::normalize_server_url(&account.server_url);
        let files_path = account
            .nextcloud_dav_url("files")
            .strip_prefix(&server)
            .unwrap_or_default()
            .to_string();
        Ok(Self {
            http: client::build(&server, &account.trusted_certs)?,
            server,
            files_path,
            user_id: account.dav_user_id().to_string(),
            username: account.username.clone(),
            app_password: app_password.to_string(),
        })
    }

    /// Base URL of the server, without a trailing slash.
    pub fn server(&self) -> &str {
        &self.server
    }

    pub(crate) fn user_id(&self) -> &str {
        &self.user_id
    }

    pub(crate) fn files_path(&self) -> &str {
        &self.files_path
    }

    /// A signed-in request to a path on the server.
    ///
    /// Nextcloud rejects OCS calls without the `OCS-APIRequest` header
    /// and doesn't mind it elsewhere.
    pub(crate) fn request(&self, method: Method, path: &str) -> RequestBuilder {
        // The query can hold mail addresses and file names.
        let logged = path.split('?').next().unwrap_or_default();
        tracing::debug!("{method} {}{logged}", self.server);
        self.http
            .request(method, format!("{}{path}", self.server))
            .header("OCS-APIRequest", "true")
            .basic_auth(&self.username, Some(&self.app_password))
    }

    /// Request a DAV method such as `PROPFIND`, which has no constant.
    pub(crate) fn dav_request(&self, method: &str, path: &str) -> RequestBuilder {
        let method = Method::from_bytes(method.as_bytes()).expect("a valid HTTP method");
        self.request(method, path)
    }
}

/// Send a request. `what` names it in error messages. The caller handles
/// every status except 401.
pub(crate) async fn send(req: RequestBuilder, what: &str) -> Result<Response, UnkaiError> {
    let resp = req
        .send()
        .await
        .map_err(|e| network_error(&format!("{what} request failed"), e))?;
    if resp.status() == StatusCode::UNAUTHORIZED {
        return Err(UnkaiError::Auth(
            "Nextcloud rejected app password (revoked or expired)".into(),
        ));
    }
    Ok(resp)
}

/// Send a request to an OCS endpoint and read the answer.
pub(crate) async fn ocs(req: RequestBuilder, what: &str) -> Result<OcsAnswer, UnkaiError> {
    // OCS speaks XML by default. Some of its error answers only look at
    // the `format` parameter and ignore the header.
    let req = req
        .query(&[("format", "json")])
        .header("Accept", "application/json");
    let resp = send(req, what).await?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| network_error(&format!("{what} body read failed"), e))?;
    Ok(OcsAnswer {
        what: what.to_string(),
        status,
        body,
    })
}

/// Answer of an OCS endpoint: `{"ocs": {"meta": …, "data": …}}`.
#[derive(Debug)]
pub(crate) struct OcsAnswer {
    what: String,
    pub(crate) status: StatusCode,
    body: String,
}

#[derive(Deserialize)]
struct Envelope {
    ocs: EnvelopeBody,
}

#[derive(Deserialize)]
struct EnvelopeBody {
    #[serde(default)]
    meta: Meta,
    /// After a failure this is an empty array whatever the endpoint
    /// normally sends, so it stays untyped until `meta` is checked.
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Default, Deserialize)]
struct Meta {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    statuscode: u16,
    #[serde(default)]
    message: Option<String>,
}

impl OcsAnswer {
    /// The payload, if the call succeeded. A failure can come as HTTP
    /// 200 with an error in `meta`.
    pub(crate) fn data<T: DeserializeOwned>(&self) -> Result<T, UnkaiError> {
        let what = &self.what;
        if !self.status.is_success() {
            return Err(UnkaiError::Nextcloud(format!(
                "{what} failed (HTTP {}): {}",
                self.status.as_u16(),
                self.reason()
            )));
        }
        let Envelope { ocs } = serde_json::from_str(&self.body)
            .map_err(|e| UnkaiError::Protocol(format!("{what} bad JSON: {e}")))?;
        let failed = ocs.meta.status.is_some_and(|s| s != "ok") || ocs.meta.statuscode >= 400;
        if failed {
            return Err(UnkaiError::Nextcloud(format!(
                "{what} failed (OCS {}): {}",
                ocs.meta.statuscode,
                ocs.meta.message.as_deref().unwrap_or("rejected by server")
            )));
        }
        serde_json::from_value(ocs.data)
            .map_err(|e| UnkaiError::Protocol(format!("{what} data bad shape: {e}")))
    }

    /// Like [`Self::data`] for calls whose payload nobody needs.
    pub(crate) fn done(&self) -> Result<(), UnkaiError> {
        self.data::<IgnoredAny>().map(|_| ())
    }

    /// What the server says about the call, if anything.
    pub(crate) fn message(&self) -> Option<String> {
        let envelope: Envelope = serde_json::from_str(&self.body).ok()?;
        envelope.ocs.meta.message.filter(|m| !m.is_empty())
    }

    /// The server's message, or the start of its error page.
    pub(crate) fn reason(&self) -> String {
        self.message()
            .unwrap_or_else(|| client::error_excerpt(&self.body))
    }

    #[cfg(test)]
    pub(crate) fn fake(status: u16, body: &str) -> Self {
        Self {
            what: "test".into(),
            status: StatusCode::from_u16(status).unwrap(),
            body: body.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_core::models::DavSourceKind;

    fn account(server_url: &str, kind: DavSourceKind) -> NextcloudAccount {
        NextcloudAccount {
            id: "nc".into(),
            server_url: server_url.into(),
            username: "jane@example.com".into(),
            user_id: Some("jane".into()),
            display_name: None,
            capabilities: None,
            trusted_certs: Vec::new(),
            kind,
            carddav_home: None,
            caldav_home: None,
        }
    }

    #[test]
    fn only_a_nextcloud_over_https_gets_the_password() {
        let open = |url, kind| Session::new(&account(url, kind), "secret");
        assert!(open("https://cloud.example.com", DavSourceKind::Nextcloud).is_ok());
        assert!(open("http://cloud.example.com", DavSourceKind::Nextcloud).is_err());
        assert!(open("https://dav.example.com", DavSourceKind::Dav).is_err());
    }

    #[test]
    fn paths_follow_the_server_url() {
        let account = account("https://example.com/cloud/", DavSourceKind::Nextcloud);
        let session = Session::new(&account, "secret").unwrap();
        assert_eq!(session.server(), "https://example.com/cloud");
        assert_eq!(session.files_path(), "/remote.php/dav/files/jane");
        let request = session.request(Method::GET, "/x?a=1").build().unwrap();
        assert_eq!(request.url().as_str(), "https://example.com/cloud/x?a=1");
        assert!(request.headers().contains_key("authorization"));
    }

    #[test]
    fn a_failure_can_come_as_http_200() {
        let body = r#"{"ocs":{"meta":{"status":"failure","statuscode":403,"message":"Permission denied"},"data":[]}}"#;
        match OcsAnswer::fake(200, body).done().unwrap_err() {
            UnkaiError::Nextcloud(msg) => {
                assert!(msg.contains("403"), "{msg}");
                assert!(msg.contains("Permission denied"), "{msg}");
            }
            other => panic!("expected Nextcloud error, got {other:?}"),
        }
    }

    #[test]
    fn an_http_error_carries_the_reason() {
        let ocs = r#"{"ocs":{"meta":{"status":"failure","statuscode":400,"message":"Too short"},"data":[]}}"#;
        for (body, reason) in [(ocs, "Too short"), ("<html>Down", "<html>Down")] {
            let error = OcsAnswer::fake(400, body).done().unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn a_page_that_is_not_json_is_a_protocol_error() {
        let error = OcsAnswer::fake(200, "not json").done().unwrap_err();
        assert!(matches!(error, UnkaiError::Protocol(_)));
    }

    #[test]
    fn success_needs_no_payload() {
        for body in [
            r#"{"ocs":{"meta":{"status":"ok","statuscode":200},"data":[]}}"#,
            r#"{"ocs":{"meta":{"status":"ok","statuscode":200},"data":null}}"#,
        ] {
            assert!(OcsAnswer::fake(200, body).done().is_ok());
        }
    }
}
