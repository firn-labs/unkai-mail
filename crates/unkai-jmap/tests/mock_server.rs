//! `JmapClient` against a small JMAP server in memory.

#[allow(dead_code)]
mod mock;

use mock::Mock;
use serde_json::json;
use unkai_core::UnkaiError;
use unkai_jmap::{JmapClient, LoginScheme, Submission};

const MAIL: &str = "From: alex@example.com\nSubject: Hi\nMessage-ID: <c@x>\n\
    In-Reply-To: <b@x>\nReferences: <a@x> <b@x>\n\nhello\n";

async fn sign_in(url: &str, secret: &str, scheme: LoginScheme) -> Result<JmapClient, UnkaiError> {
    JmapClient::connect(url, "me@example.com", secret, scheme, &[]).await
}

async fn connect(mock: &Mock) -> JmapClient {
    sign_in(&mock.url, "secret", LoginScheme::Basic)
        .await
        .unwrap()
}

fn submission<'a>(message: &'a [u8], recipients: &'a [String]) -> Submission<'a> {
    Submission {
        message,
        sender: "Me@example.com",
        recipients,
        request_delivery_receipt: false,
    }
}

#[tokio::test]
async fn a_wrong_password_is_an_auth_error() {
    let mock = Mock::start().await;
    let result = sign_in(&mock.url, "wrong", LoginScheme::Basic).await;
    assert!(matches!(result, Err(UnkaiError::Auth(_))));
    let text = JmapClient::test(&mock.url, "me@example.com", "secret", &[])
        .await
        .unwrap();
    assert!(text.contains("Test User"));
}

#[tokio::test]
async fn an_api_token_works_like_a_password() {
    let mock = Mock::start().await;
    mock.server().token = Some("secret");
    mock.server().deliver("m", "in", 1, MAIL);
    let client = connect(&mock).await;
    // Every kind of request signs in the same way.
    assert!(client.raw_message("m").await.is_ok());
    client
        .store(MAIL.as_bytes(), "in", &[], None)
        .await
        .unwrap();
    assert_eq!(mock.server().refused_logins, 1);

    // With what it said, the next login works at once.
    let known = client.login_scheme();
    assert_eq!(known, LoginScheme::Bearer);
    sign_in(&mock.url, "secret", known).await.unwrap();
    assert_eq!(mock.server().refused_logins, 1);

    // Back to a password.
    mock.server().token = None;
    let client = sign_in(&mock.url, "secret", known).await.unwrap();
    assert_eq!(client.login_scheme(), LoginScheme::Basic);
    assert_eq!(mock.server().refused_logins, 2);
}

#[tokio::test]
async fn what_cant_be_a_token_isnt_sent_as_one() {
    let mock = Mock::start().await;
    mock.server().token = Some("secret");
    let result = sign_in(&mock.url, "pässwort", LoginScheme::Bearer).await;
    assert!(matches!(result, Err(UnkaiError::Auth(_))));
    assert_eq!(mock.server().refused_logins, 1);
}

#[tokio::test]
async fn the_password_never_goes_to_an_unencrypted_server() {
    let result = sign_in("http://example.com", "secret", LoginScheme::Basic).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn folders_have_full_names_and_roles() {
    let mock = Mock::start().await;
    let client = connect(&mock).await;
    let folders = client.list_folders().await.unwrap();
    assert_eq!(folders[0].name, "INBOX");
    assert_eq!(folders[0].unread_count, Some(3));
    assert_eq!(folders[0].attributes, ["Inbox"]);
    let names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
    // The last two name each other as parent.
    for name in ["INBOX/Work", "Drafts", "Sent", "B/A", "A/B"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    for (name, id) in [("INBOX", "in"), ("INBOX/Work", "work"), ("Sent", "sent")] {
        assert_eq!(client.find_mailbox(name).await.unwrap().0, id);
    }
    assert!(client.find_mailbox("Work").await.is_err());
}

#[tokio::test]
async fn long_lists_come_in_pages() {
    let mock = Mock::start().await;
    for n in 0..7 {
        mock.server().deliver(&format!("m{n}"), "in", n, MAIL);
    }
    mock.server().page_size = Some(3);
    let client = connect(&mock).await;
    let (ids, _state) = client.all_ids("in").await.unwrap();
    assert_eq!(ids, ["m6", "m5", "m4", "m3", "m2", "m1", "m0"]);
    assert_eq!(client.newest_ids("in", 2).await.unwrap(), ["m6", "m5"]);
    assert!(client.all_ids("work").await.unwrap().0.is_empty());
}

#[tokio::test]
async fn envelopes_know_their_thread() {
    let mock = Mock::start().await;
    mock.server().deliver("m", "in", 1, MAIL);
    let client = connect(&mock).await;
    let ids = ["m".to_string(), "gone".to_string()];
    let found = client.envelopes("in", &ids).await.unwrap();
    assert_eq!(found.len(), 1);
    let envelope = &found["m"];
    assert_eq!(envelope.subject, "Hi");
    assert_eq!(envelope.to_addrs, ["Me <me@example.com>"]);
    assert_eq!(envelope.message_id.as_deref(), Some("c@x"));
    assert_eq!(envelope.in_reply_to.as_deref(), Some("b@x"));
    assert_eq!(envelope.references_ids, ["a@x", "b@x"]);
}

#[tokio::test]
async fn keywords_are_set_and_removed() {
    let mock = Mock::start().await;
    mock.server().deliver("m", "in", 1, MAIL);
    let client = connect(&mock).await;
    client.set_keyword("m", "$seen", true).await.unwrap();
    assert!(client.raw_message("m").await.unwrap().is_read);
    client.set_keyword("m", "$seen", false).await.unwrap();
    assert!(!client.keywords(&["m".into()]).await.unwrap()["m"].is_read);

    let gone = client.set_keyword("x", "$seen", true).await;
    assert!(matches!(gone, Err(UnkaiError::MessageGone)));
    let gone = client.raw_message("x").await;
    assert!(matches!(gone, Err(UnkaiError::MessageGone)));
}

#[tokio::test]
async fn a_failed_method_is_an_error() {
    let mock = Mock::start().await;
    mock.server().broken = vec!["Email/query", "EmailSubmission/set"];
    let client = connect(&mock).await;
    let err = client.all_ids("in").await.unwrap_err();
    assert!(err.to_string().contains("serverFail oops"), "{err}");

    let to = ["a@example.com".to_string()];
    let sent = client.submit(&submission(MAIL.as_bytes(), &to)).await;
    assert!(sent.is_err());
    assert!(mock.server().mails.is_empty(), "no draft stays behind");
}

#[tokio::test]
async fn a_message_is_sent_as_it_is() {
    let mock = Mock::start().await;
    let client = connect(&mock).await;
    let to = [
        "a@example.com".to_string(),
        "hidden@example.com".to_string(),
    ];
    let mut mail = submission(MAIL.as_bytes(), &to);
    client.submit(&mail).await.unwrap();
    mail.request_delivery_receipt = true;
    client.submit(&mail).await.unwrap();

    let server = mock.server();
    assert!(server.mails.is_empty(), "the draft is gone");
    let (raw, plain) = &server.sent[0];
    assert_eq!(raw, MAIL.as_bytes());
    assert_eq!(plain["identityId"], "me");
    assert_eq!(
        plain["envelope"]["rcptTo"],
        json!([{ "email": "a@example.com" }, { "email": "hidden@example.com" }])
    );
    for recipient in server.sent[1].1["envelope"]["rcptTo"].as_array().unwrap() {
        assert_eq!(recipient["parameters"]["NOTIFY"], "SUCCESS,FAILURE");
    }
}

#[tokio::test]
async fn a_refused_message_says_why() {
    let mock = Mock::start().await;
    mock.server().refuse_submission = true;
    let client = connect(&mock).await;
    let to = ["a@example.com".to_string()];
    let err = client
        .submit(&submission(MAIL.as_bytes(), &to))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("forbiddenFrom not you"), "{err}");
    assert!(mock.server().mails.is_empty());
}

#[tokio::test]
async fn identities_match_by_address_then_by_domain() {
    let mock = Mock::start().await;
    let client = connect(&mock).await;
    let to = ["a@example.com".to_string()];
    for sender in ["me@example.com", "x@example.org", "x@nowhere.example"] {
        let mail = Submission {
            sender,
            ..submission(MAIL.as_bytes(), &to)
        };
        client.submit(&mail).await.unwrap();
    }
    let used: Vec<_> = mock
        .server()
        .sent
        .iter()
        .map(|(_, submission)| submission["identityId"].clone())
        .collect();
    assert_eq!(used, ["me", "any", "other"]);
}

#[tokio::test]
async fn the_sent_copy_is_stored_once_and_read() {
    let mock = Mock::start().await;
    let client = connect(&mock).await;
    client.store_in_sent(MAIL.as_bytes()).await.unwrap();
    client.store_in_sent(MAIL.as_bytes()).await.unwrap();
    let server = mock.server();
    assert_eq!(server.mails.len(), 1);
    let mail = server.mails.values().next().unwrap();
    assert!(mail.is_only_in("sent"));
    assert_eq!(mail.keywords.keys().collect::<Vec<_>>(), ["$seen"]);
}

#[tokio::test]
async fn the_push_address_is_complete() {
    let mock = Mock::start().await;
    let url = connect(&mock).await.event_source_url().unwrap();
    assert!(url.starts_with(&mock.url));
    assert!(url.contains("types=*"));
    assert!(url.contains("closeafter=no"));
    assert!(url.contains("ping=30"));
}

#[tokio::test]
async fn folders_are_created_renamed_and_deleted() {
    let mock = Mock::start().await;
    let client = connect(&mock).await;
    let names = async || -> Vec<String> {
        let folders = client.list_folders().await.unwrap();
        folders.into_iter().map(|f| f.name).collect()
    };
    client.create_mailbox("INBOX/Work/2026/May").await.unwrap();
    assert!(client.create_mailbox("INBOX/Work").await.is_err());
    assert!(names().await.contains(&"INBOX/Work/2026/May".to_string()));
    assert_eq!(mock.server().count("Mailbox/set"), 2);

    let full = client.delete_mailbox("INBOX/Work/2026").await.unwrap_err();
    assert!(full.to_string().contains("mailboxHasChild"), "{full}");

    client
        .rename_mailbox("INBOX/Work/2026/May", "June")
        .await
        .unwrap();
    assert!(names().await.contains(&"June".to_string()));
    client.rename_mailbox("June", "INBOX/July").await.unwrap();
    assert!(names().await.contains(&"INBOX/July".to_string()));

    // Only the exact name counts here.
    assert!(client.delete_mailbox("inbox/work").await.is_err());
    client.delete_mailbox("INBOX/July").await.unwrap();
    assert!(!names().await.contains(&"INBOX/July".to_string()));
}

#[tokio::test]
async fn a_message_in_two_mailboxes_is_only_deleted_from_one() {
    let mock = Mock::start().await;
    for id in ["both", "single", "elsewhere"] {
        mock.server().deliver(id, "in", 1, MAIL);
    }
    {
        let mut server = mock.server();
        let mails = &mut server.mails;
        mails
            .get_mut("both")
            .unwrap()
            .mailboxes
            .insert("work".into());
        mails.get_mut("elsewhere").unwrap().mailboxes = ["sent".to_string()].into();
    }
    let client = connect(&mock).await;
    let ids = ["both", "single", "elsewhere", "gone"].map(String::from);
    let mut deleted = client.delete_emails(&ids, "in").await.unwrap();
    deleted.sort();
    assert_eq!(deleted, ["both", "single"]);
    let server = mock.server();
    assert!(server.mails["both"].is_only_in("work"));
    assert!(server.mails["elsewhere"].is_only_in("sent"));
    assert!(!server.mails.contains_key("single"));
}
