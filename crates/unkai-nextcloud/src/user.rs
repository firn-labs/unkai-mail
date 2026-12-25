//! OCS user-info — the authenticated user's profile email.
//!
//! Used by the calendar create/update path to put the right
//! address on `ORGANIZER:mailto:`.  Nextcloud 30+ Mail Provider
//! matches `ORGANIZER` against the user's Mail-app accounts
//! character-for-character — get this wrong and iMIP silently
//! falls back to the system mailer with `From: invitations-noreply@…`.

use reqwest::{Method, StatusCode};
use serde::Deserialize;

use unkai_core::UnkaiError;
use unkai_core::models::NextcloudAccount;
use unkai_core::url::{path_segment, percent_encode};

use crate::session::{Session, ocs};

#[derive(Debug, Deserialize)]
struct UserData {
    /// Internal user ID, the one DAV URLs contain (#679).
    #[serde(default)]
    id: Option<String>,
    /// Primary email from Personal settings → Personal info → Email.
    /// Often null on freshly-created accounts; callers must handle
    /// the empty case explicitly.
    #[serde(default)]
    email: Option<String>,
    /// Display name — used for `ORGANIZER;CN=` so the iMIP shows a
    /// human label alongside the address.
    #[serde(default)]
    displayname: Option<String>,
}

/// Profile fields we surface to the rest of the app.
#[derive(Debug, Clone)]
pub struct NextcloudUserProfile {
    /// Internal user ID. Can differ from the login name (#679).
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub display_name: Option<String>,
}

/// Fetch the authenticated user's profile from
/// `/ocs/v2.php/cloud/user` (the "current user" endpoint, no
/// username path component required).
pub async fn fetch_current_user(session: &Session) -> Result<NextcloudUserProfile, UnkaiError> {
    let req = session.request(Method::GET, "/ocs/v2.php/cloud/user");
    let user: UserData = ocs(req, "user info").await?.data()?;
    Ok(NextcloudUserProfile {
        user_id: user.id.filter(|s| !s.trim().is_empty()),
        email: user.email.filter(|s| !s.trim().is_empty()),
        display_name: user.displayname.filter(|s| !s.trim().is_empty()),
    })
}

/// `(email, name)` to write into an event's `ORGANIZER`.
///
/// Nextcloud sends invitations through the user's own mail account only
/// if the organizer is exactly the address from their profile, so ask
/// for that. Without attendees nothing is sent and the lookup is
/// skipped. If there is no address to get, the event still saves with
/// [`NextcloudAccount::fallback_organizer`], and the server's system
/// mailer sends the invitations.
pub async fn resolve_organizer(
    account: &NextcloudAccount,
    app_password: &str,
    has_attendees: bool,
) -> (String, Option<String>) {
    if !has_attendees || !account.is_nextcloud() {
        return account.fallback_organizer();
    }
    let profile = async { fetch_current_user(&Session::new(account, app_password)?).await };
    match profile.await {
        Ok(NextcloudUserProfile {
            email: Some(email),
            display_name,
            ..
        }) => return (email, display_name.or_else(|| account.display_name.clone())),
        Ok(_) => tracing::warn!(
            "Nextcloud user has no email set in Personal info — \
             iMIP will fall back to system mailer"
        ),
        Err(e) => tracing::warn!("OCS user lookup failed, using fallback ORGANIZER: {e}"),
    }
    account.fallback_organizer()
}

// ─── Sharees lookup: "is this email a Nextcloud user?" ──────

#[derive(Debug, Deserialize)]
struct ShareesResponse {
    /// The `users` bucket carries matches that are local NC
    /// principals.  Other buckets (`groups`, `remotes`,
    /// `emails`) we don't care about — we want the
    /// authoritative-user list.
    #[serde(default)]
    exact: ShareesBuckets,
    #[serde(default)]
    users: Vec<ShareeMatch>,
}

#[derive(Debug, Default, Deserialize)]
struct ShareesBuckets {
    /// Inside `exact.users` we look for an entry whose
    /// `value.shareWith` matches the email's local principal.
    #[serde(default)]
    users: Vec<ShareeMatch>,
}

#[derive(Debug, Deserialize)]
struct ShareeMatch {
    /// Display name on the row — what NC's admin set as the
    /// user's full name.
    label: String,
    value: ShareeMatchValue,
    /// Usually the email address of the user. Older servers omit it.
    #[serde(default, rename = "shareWithDisplayNameUnique")]
    unique_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ShareeMatchValue {
    /// `shareWith` is the userId for `shareType=0` (local user).
    #[serde(rename = "shareWith")]
    share_with: String,
}

impl ShareesResponse {
    /// The user this address belongs to.
    ///
    /// `users` also holds partial matches: a search for `anna@…` finds
    /// `joanna@…`. Those count only if the server names the very same
    /// address, or a stranger gets the invitation.
    fn owner_of(self, email: &str) -> Option<ShareeMatch> {
        let same = |m: &ShareeMatch| {
            m.unique_name
                .as_deref()
                .is_some_and(|name| name.trim().eq_ignore_ascii_case(email.trim()))
        };
        self.exact
            .users
            .into_iter()
            .next()
            .or_else(|| self.users.into_iter().find(same))
    }
}

/// Match returned by [`find_user_by_email`] — the user-side
/// fields we care about for "is this attendee internal?".
#[derive(Debug, Clone)]
pub struct NextcloudUserMatch {
    pub user_id: String,
    pub display_name: String,
}

/// Look up a Nextcloud user by email via the sharees endpoint.
/// Returns `Ok(None)` when no NC principal owns that address —
/// the caller treats that as "external attendee, route through
/// guest URL / email participant".  Returns `Ok(Some(...))`
/// when an exact match is found (the user *and* the email are
/// authoritatively registered against the same principal).
///
/// We restrict to `shareType[]=0` (local users) so the response
/// can't be ambiguous against an email-share row carrying the
/// same address.  `itemType=calendar` is what NC Calendar's
/// own attendee picker passes; using the same hint keeps the
/// server's filtering logic aligned.
pub async fn find_user_by_email(
    session: &Session,
    email: &str,
) -> Result<Option<NextcloudUserMatch>, UnkaiError> {
    let path = format!(
        "/ocs/v2.php/apps/files_sharing/api/v1/sharees\
         ?itemType=calendar&search={}&shareType[]=0",
        percent_encode(email),
    );
    let found: ShareesResponse = ocs(session.request(Method::GET, &path), "sharees")
        .await?
        .data()?;
    Ok(found.owner_of(email).map(|m| NextcloudUserMatch {
        user_id: m.value.share_with,
        display_name: m.label,
    }))
}

// ─── User groups + Teams (#133) ──────────────────────────────
//
// Nextcloud surfaces three kinds of "group of people" the
// contacts UI cares about:
//   - vCard `KIND:group` records (handled in unkai-carddav)
//   - OCS user groups — the access-control groups under
//     Settings → Users → Groups; members are NC user IDs.
//   - Circles / Teams — the spreed-style team feature backed by
//     the Circles app; members can be NC users, emails, or
//     other circles.
// Both OCS and Circles are read-only from Unkai's perspective —
// management lives in the Nextcloud admin UI / Files sidebar.

#[derive(Debug, Deserialize)]
struct GroupsListData {
    groups: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GroupMembersData {
    users: Vec<String>,
}

/// Identity / access groups the authenticated user belongs to,
/// fetched from `/ocs/v2.php/cloud/users/<user>/groups`.  This
/// endpoint is permitted for the user themselves on every NC
/// instance — no admin needed. The path needs the user ID, signing
/// in needs the login name (#679).
pub async fn fetch_my_groups(session: &Session) -> Result<Vec<String>, UnkaiError> {
    let path = format!(
        "/ocs/v2.php/cloud/users/{}/groups",
        path_segment(session.user_id())?
    );
    let answer = ocs(session.request(Method::GET, &path), "user groups").await?;
    Ok(answer.data::<GroupsListData>()?.groups)
}

/// Members of one NC user group. `None` if the server doesn't tell:
/// some restrict this to admins. Callers should remember that instead
/// of asking on every load (#683).
pub async fn fetch_group_member_ids(
    session: &Session,
    group_id: &str,
) -> Result<Option<Vec<String>>, UnkaiError> {
    // Group names may contain slashes, so this isn't `path_segment`.
    let path = format!("/ocs/v2.php/cloud/groups/{}", percent_encode(group_id));
    let answer = ocs(session.request(Method::GET, &path), "group members").await?;
    if is_closed(answer.status) {
        return Ok(None);
    }
    Ok(Some(answer.data::<GroupMembersData>()?.users))
}

/// The server hides this from the user, or doesn't have it.
fn is_closed(status: StatusCode) -> bool {
    status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND
}

#[derive(Debug, Default, Deserialize)]
struct UserProfileData {
    #[serde(default)]
    displayname: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NextcloudUserSummary {
    pub user_id: String,
    pub display_name: String,
    pub email: Option<String>,
}

/// Profile lookup for a single NC user id.  Used to map the
/// `users` list returned by `fetch_group_member_ids` to
/// (display name, email) tuples for the contacts UI.
pub async fn fetch_user_profile(
    session: &Session,
    target_user_id: &str,
) -> Result<NextcloudUserSummary, UnkaiError> {
    let path = format!("/ocs/v2.php/cloud/users/{}", path_segment(target_user_id)?);
    let answer = ocs(session.request(Method::GET, &path), "user profile").await?;
    let profile = if answer.status.is_success() {
        answer.data()?
    } else {
        UserProfileData::default()
    };
    Ok(NextcloudUserSummary {
        user_id: target_user_id.to_string(),
        display_name: profile
            .displayname
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| target_user_id.to_string()),
        email: profile.email.filter(|s| !s.trim().is_empty()),
    })
}

#[derive(Debug, Deserialize)]
struct CircleData {
    #[serde(rename = "singleId", default)]
    single_id: String,
    #[serde(rename = "displayName", default)]
    display_name: String,
}

#[derive(Debug, Clone)]
pub struct NextcloudCircle {
    pub id: String,
    pub display_name: String,
}

const CIRCLES: &str = "/ocs/v2.php/apps/circles/circles";

/// Circles / Teams the authenticated user belongs to, via the
/// Circles app's OCS API.  Returns an empty list (Ok) when the
/// app isn't installed — the endpoint 404s, and the contacts
/// UI just doesn't render a Teams section.
pub async fn fetch_my_circles(session: &Session) -> Result<Vec<NextcloudCircle>, UnkaiError> {
    let answer = ocs(session.request(Method::GET, CIRCLES), "circles").await?;
    if is_closed(answer.status) {
        return Ok(Vec::new());
    }
    Ok(answer
        .data::<Vec<CircleData>>()?
        .into_iter()
        .filter(|c| !c.single_id.is_empty())
        .map(|c| NextcloudCircle {
            id: c.single_id.clone(),
            display_name: if c.display_name.is_empty() {
                c.single_id
            } else {
                c.display_name
            },
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct CircleMemberData {
    /// Internal user id when `userType == 1` (NC user).
    #[serde(rename = "userId", default)]
    user_id: String,
    /// 1 = local NC user, others = email guest / contact / etc.
    #[serde(rename = "userType", default)]
    user_type: i32,
}

/// Member NC user IDs of a Circle / Team.  Returns only members
/// whose `userType == 1` (local NC users) since email-only and
/// contact-typed members don't round-trip through the same
/// profile lookup.
pub async fn fetch_circle_member_ids(
    session: &Session,
    circle_id: &str,
) -> Result<Vec<String>, UnkaiError> {
    let path = format!("{CIRCLES}/{}/members", path_segment(circle_id)?);
    let answer = ocs(session.request(Method::GET, &path), "circle members").await?;
    if is_closed(answer.status) {
        return Ok(Vec::new());
    }
    Ok(answer
        .data::<Vec<CircleMemberData>>()?
        .into_iter()
        .filter(|m| m.user_type == 1 && !m.user_id.is_empty())
        .map(|m| m.user_id)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::OcsAnswer;

    fn owner(data: &str, email: &str) -> Option<String> {
        let found: ShareesResponse = serde_json::from_str(data).unwrap();
        found.owner_of(email).map(|m| m.value.share_with)
    }

    #[test]
    fn a_similar_address_is_someone_else() {
        let partial = r#"{"exact":{"users":[]},"users":[
            {"label":"Joanna","value":{"shareWith":"joanna"},"shareWithDisplayNameUnique":"joanna@example.com"}]}"#;
        assert_eq!(owner(partial, "anna@example.com"), None);
        assert_eq!(
            owner(partial, "Joanna@example.com").as_deref(),
            Some("joanna")
        );

        let unnamed = r#"{"users":[{"label":"Joanna","value":{"shareWith":"joanna"}}]}"#;
        assert_eq!(owner(unnamed, "joanna@example.com"), None);
    }

    #[test]
    fn an_exact_match_wins() {
        let data = r#"{"exact":{"users":[{"label":"Anna","value":{"shareWith":"anna"}}]},
            "users":[{"label":"Joanna","value":{"shareWith":"joanna"}}]}"#;
        assert_eq!(owner(data, "anna@example.com").as_deref(), Some("anna"));
    }

    #[test]
    fn current_user_carries_the_internal_id() {
        let body = r#"{"ocs":{"meta":{"status":"ok"},"data":{"id":"F9F3D124-0000-4000-8000-000000000000","email":"jane@example.com","displayname":"Jane Smith"}}}"#;
        let user: UserData = OcsAnswer::fake(200, body).data().unwrap();
        assert_eq!(
            user.id.as_deref(),
            Some("F9F3D124-0000-4000-8000-000000000000")
        );
    }
}
