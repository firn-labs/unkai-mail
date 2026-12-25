//! A Nextcloud with LDAP, as in #679: people sign in with a name, but
//! URLs contain an internal ID. It also lives in a subfolder, because
//! there the server's answers contain paths that repeat that folder.
//!
//! The mock answers 401 to any other login than the name, and 404 to
//! any other path than those with the ID, like the real server does.

mod mock_server;

use mock_server::{Answer, Request, multistatus, response};
use unkai_core::models::NextcloudAccount;
use unkai_nextcloud::Session;

const LOGIN: &str = "jane";
const USER_ID: &str = "F9F3D124-0000-4000-8000-000000000000";
const PASSWORD: &str = "app-password";
/// Base64 of `jane:app-password`.
const BASIC: &str = "Basic amFuZTphcHAtcGFzc3dvcmQ=";

const EVENT: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nSUMMARY:Standup\r\nDTSTART:20260501T090000Z\r\nDTEND:20260501T091500Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
const TASK: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Call back\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
const CARD: &str =
    "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\nFN:Alex Morgan\r\nN:Morgan;Alex;;;\r\nEND:VCARD\r\n";

fn answer(request: &Request) -> Answer {
    let (method, path) = (request.method.as_str(), request.path.as_str());
    let body = &request.body;
    if request.login != BASIC {
        return (401, String::new());
    }
    let dav = "/nextcloud/remote.php/dav";
    let calendars = format!("{dav}/calendars/{USER_ID}/");
    let books = format!("{dav}/addressbooks/users/{USER_ID}/");
    let files = format!("{dav}/files/{USER_ID}/");
    let (calendar, book) = (format!("{calendars}personal/"), format!("{books}contacts/"));
    let etag = "<d:getetag>&quot;v1&quot;</d:getetag>";
    let changed = |names: &[&str], collection: &str| {
        let all: String = names
            .iter()
            .map(|name| response(&format!("{collection}{name}"), etag))
            .collect();
        multistatus(&format!("{all}<d:sync-token>token-1</d:sync-token>"))
    };
    // A multiget must ask with the paths the server gave out.
    let asks_for = |name: &str| body.contains(&format!("<d:href>{name}</d:href>"));

    match (method, path) {
        ("GET", "/nextcloud/ocs/v2.php/cloud/user?format=json") => (
            200,
            format!(r#"{{"ocs":{{"data":{{"id":"{USER_ID}","email":"jane@example.com"}}}}}}"#),
        ),
        ("PROPFIND", p) if p == calendars => (
            207,
            multistatus(&response(
                &calendar,
                "<d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>\
                 <d:displayname>Personal</d:displayname>\
                 <cal:supported-calendar-component-set><cal:comp name=\"VEVENT\"/>\
                 <cal:comp name=\"VTODO\"/></cal:supported-calendar-component-set>",
            )),
        ),
        ("PROPFIND", p) if p == books => (
            207,
            multistatus(&response(
                &book,
                "<d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>",
            )),
        ),
        ("PROPFIND", p) if p == files => (
            207,
            multistatus(&format!(
                "{}{}",
                response(&files, "<d:resourcetype><d:collection/></d:resourcetype>"),
                response(
                    &format!("{files}Report.pdf"),
                    "<d:resourcetype/><d:getcontentlength>7</d:getcontentlength>"
                )
            )),
        ),
        ("REPORT", p) if p == calendar && body.contains("sync-collection") => {
            (207, changed(&["e1.ics", "t1.ics"], &calendar))
        }
        ("REPORT", p) if p == calendar => {
            let all: String = [("e1.ics", EVENT), ("t1.ics", TASK)]
                .iter()
                .map(|(name, ics)| (format!("{calendar}{name}"), ics))
                .filter(|(href, _)| asks_for(href))
                .map(|(href, ics)| {
                    let ics = ics.replace('\r', "&#13;");
                    response(
                        &href,
                        &format!("{etag}<cal:calendar-data>{ics}</cal:calendar-data>"),
                    )
                })
                .collect();
            (207, multistatus(&all))
        }
        ("REPORT", p) if p == book && body.contains("sync-collection") => {
            (207, changed(&["c1.vcf"], &book))
        }
        ("REPORT", p) if p == book && asks_for(&format!("{book}c1.vcf")) => (
            207,
            multistatus(&response(
                &format!("{book}c1.vcf"),
                &format!(
                    "{etag}<card:address-data>{}</card:address-data>",
                    CARD.replace('\r', "&#13;")
                ),
            )),
        ),
        ("PUT", p) if p == format!("{calendar}new.ics") => (201, String::new()),
        ("PUT", p) if p == format!("{book}new.vcf") => (201, String::new()),
        _ => (404, String::new()),
    }
}

/// The account right after the login, before the ID is known.
async fn connect() -> NextcloudAccount {
    let origin = mock_server::start(answer).await;
    mock_server::account(format!("{origin}/nextcloud"), LOGIN)
}

async fn connect_with_user_id() -> NextcloudAccount {
    let mut account = connect().await;
    let profile = unkai_nextcloud::fetch_current_user(&Session::new(&account, PASSWORD).unwrap())
        .await
        .unwrap();
    account.user_id = profile.user_id;
    account
}

#[tokio::test]
async fn the_login_name_alone_is_not_found() {
    let account = connect().await;
    let error = unkai_caldav::list_calendars(&account.caldav_home_url(), LOGIN, PASSWORD, &[])
        .await
        .unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
}

#[tokio::test]
async fn events_and_tasks_sync() {
    let account = connect_with_user_id().await;
    let home = account.caldav_home_url();

    let calendars = unkai_caldav::list_calendars(&home, LOGIN, PASSWORD, &[])
        .await
        .unwrap();
    assert_eq!(calendars.len(), 1);
    let url = &calendars[0].path;
    let events = unkai_caldav::sync_calendar(url, LOGIN, PASSWORD, None, &[])
        .await
        .unwrap();
    assert_eq!(events.new_sync_token.as_deref(), Some("token-1"));
    let event = events.upserts.iter().find(|e| !e.events.is_empty());
    let event = event.unwrap();
    assert_eq!(event.events[0].summary, "Standup");
    assert_eq!(event.href, format!("{url}e1.ics"));

    let lists = unkai_caldav::list_task_lists("nc1", &home, LOGIN, PASSWORD, &[])
        .await
        .unwrap();
    assert_eq!(lists.len(), 1);
    let tasks = unkai_caldav::sync_tasks(&lists[0].id, &lists[0].path, LOGIN, PASSWORD, None, &[])
        .await
        .unwrap();
    assert_eq!(tasks.upserts.len(), 1);
    assert_eq!(tasks.upserts[0].tasks[0].summary, "Call back");

    let created = unkai_caldav::create_task(url, LOGIN, PASSWORD, "new", TASK, &[])
        .await
        .unwrap();
    assert_eq!(created.href, format!("{url}new.ics"));
    assert_eq!(created.etag, "new");
}

#[tokio::test]
async fn contacts_sync() {
    let account = connect_with_user_id().await;
    let books = unkai_carddav::list_addressbooks(&account.carddav_home_url(), LOGIN, PASSWORD, &[])
        .await
        .unwrap();
    let url = &books[0].path;
    let contacts = unkai_carddav::sync_addressbook(url, LOGIN, PASSWORD, None, &[])
        .await
        .unwrap();
    assert_eq!(contacts.upserts.len(), 1);
    assert_eq!(contacts.upserts[0].display_name, "Alex Morgan");

    let created = unkai_carddav::create_contact(url, LOGIN, PASSWORD, "new", CARD, &[])
        .await
        .unwrap();
    assert_eq!(created.href, format!("{url}new.vcf"));
}

#[tokio::test]
async fn files_are_listed_relative_to_the_user() {
    let account = connect_with_user_id().await;
    let files = unkai_nextcloud::list_directory(&Session::new(&account, PASSWORD).unwrap(), "/")
        .await
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "/Report.pdf");
}
