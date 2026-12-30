//! The cache must follow the server when it forgets our sync token, sends
//! its list in parts, or has a newer version of what the user changes.

mod mock_server;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mock_server::{Answer, Request, multistatus, response};
use unkai_caldav::SeriesScope;
use unkai_carddav::Addressbook;
use unkai_commands::calendar::{CalendarEventInput, EventEdit};
use unkai_commands::tasks::TaskEdit;
use unkai_commands::{calendar, contacts, tasks};
use unkai_core::UnkaiError;
use unkai_core::models::{CalendarEvent, NextcloudAccount, Task};
use unkai_store::{Cache, nextcloud_store};

const PASSWORD: &str = "app-password";
const CALENDARS: &str = "/remote.php/dav/calendars/jane/";
const BOOK: &str = "/remote.php/dav/addressbooks/users/jane/contacts/";
const EXPIRED: &str = r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#;

#[derive(Default)]
struct State {
    /// Path to etag and body.
    files: BTreeMap<String, (String, String)>,
    /// Counts the changes, and is the current sync token.
    version: usize,
    /// Which path changed in which version.
    changes: Vec<(usize, String)>,
    /// Tokens before this one are refused.
    oldest_token: usize,
    /// Send this many files per answer.
    per_answer: Option<usize>,
    /// Answer every sync with a page that isn't WebDAV.
    login_page: bool,
    /// Fail when this file is written.
    refused: Option<String>,
}

impl State {
    fn put(&mut self, path: &str, body: &str) {
        self.version += 1;
        let etag = format!("v{}", self.version);
        self.files.insert(path.into(), (etag, body.into()));
        self.changes.push((self.version, path.into()));
    }

    fn delete(&mut self, path: &str) {
        self.version += 1;
        self.files.remove(path);
        self.changes.push((self.version, path.into()));
    }

    fn forget_tokens(&mut self) {
        self.version += 1;
        self.oldest_token = self.version;
    }

    fn sync(&self, collection: &str, token: &str) -> Answer {
        let since: usize = token.parse().unwrap_or(0);
        if !token.is_empty() && since < self.oldest_token {
            return (403, EXPIRED.into());
        }
        let mut changes: Vec<_> = self
            .changes
            .iter()
            .filter(|(version, path)| *version > since && path.starts_with(collection))
            // A new client doesn't hear about what is gone.
            .filter(|(_, path)| !token.is_empty() || self.files.contains_key(path))
            .collect();
        let all = changes.len();
        changes.truncate(self.per_answer.unwrap_or(all));
        let mut out = String::new();
        for (_, path) in &changes {
            out += &match self.files.get(path) {
                Some((etag, _)) => response(path, &format!("<d:getetag>\"{etag}\"</d:getetag>")),
                None => status(path, "404 Not Found"),
            };
        }
        let next = if changes.len() < all {
            out += &status(collection, "507 Insufficient Storage");
            changes.last().unwrap().0
        } else {
            self.version
        };
        out += &format!("<d:sync-token>{next}</d:sync-token>");
        (207, multistatus(&out))
    }

    fn multiget(&self, body: &str) -> Answer {
        let mut out = String::new();
        for (path, (etag, data)) in &self.files {
            if body.contains(&format!("<d:href>{path}</d:href>")) {
                let element = if path.starts_with(BOOK) {
                    "card:address-data"
                } else {
                    "cal:calendar-data"
                };
                let props =
                    format!("<d:getetag>\"{etag}\"</d:getetag><{element}>{data}</{element}>");
                out += &response(path, &props);
            }
        }
        (207, multistatus(&out))
    }

    fn answer(&mut self, request: &Request) -> Answer {
        let path = request.path.as_str();
        match request.method.as_str() {
            "PROPFIND" => {
                let collection = |name: &str, component: &str| {
                    response(
                        &format!("{CALENDARS}{name}/"),
                        &format!(
                            "<d:resourcetype><cal:calendar/></d:resourcetype>\
                             <cal:supported-calendar-component-set><cal:comp name=\"{component}\"/>\
                             </cal:supported-calendar-component-set>"
                        ),
                    )
                };
                let all = collection("events", "VEVENT") + &collection("todo", "VTODO");
                (207, multistatus(&all))
            }
            "REPORT" if self.login_page => (200, "<html><body>Sign in</body></html>".into()),
            "REPORT" => match request.body.split_once("<d:sync-token>") {
                Some((_, rest)) => self.sync(path, rest.split('<').next().unwrap()),
                None => self.multiget(&request.body),
            },
            // The check whether a calendar accepts events.
            _ if path.contains("probe") => (204, String::new()),
            method => {
                let known = self.files.get(path).map(|(etag, _)| format!("\"{etag}\""));
                if !request.if_match.is_empty() && known.as_ref() != Some(&request.if_match) {
                    return (412, String::new());
                }
                if self.refused.as_deref() == Some(path) {
                    return (500, String::new());
                }
                match method {
                    "PUT" => self.put(path, &request.body),
                    _ => self.delete(path),
                }
                (204, String::new())
            }
        }
    }
}

fn status(path: &str, status: &str) -> String {
    format!(
        "<d:response><d:href>{path}</d:href><d:status>HTTP/1.1 {status}</d:status></d:response>"
    )
}

struct Server {
    state: Arc<Mutex<State>>,
    account: NextcloudAccount,
    cache: Cache,
}

impl Server {
    async fn start() -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let seen = state.clone();
        let origin = mock_server::start(move |r| seen.lock().unwrap().answer(r)).await;
        let account = mock_server::account(origin, "jane");
        let cache = Cache::open_in_memory().unwrap();
        nextcloud_store::upsert_account(&cache, account.clone()).unwrap();
        let home = account.caldav_home_url();
        let server = Self {
            state,
            account,
            cache,
        };
        let lists = unkai_caldav::list_task_lists("nc1", &home, "jane", PASSWORD, &[])
            .await
            .unwrap();
        server.cache.apply_task_lists_delta("nc1", &lists).unwrap();
        server
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }

    fn body(&self, path: &str) -> String {
        self.state.lock().unwrap().files[path].1.clone()
    }

    fn list_id(&self) -> String {
        format!("nc1::{}{CALENDARS}todo/", self.account.server_url)
    }

    async fn sync_book(&self) -> Result<(u32, u32), UnkaiError> {
        let book = Addressbook {
            path: format!("{}{BOOK}", self.account.server_url),
            name: "contacts".into(),
            display_name: None,
            ctag: None,
            sync_token: None,
        };
        contacts::sync_addressbook_of(&self.account, PASSWORD, &book, &self.cache).await
    }

    async fn sync_tasks(&self) -> Result<(), UnkaiError> {
        tasks::sync_task_list_of(&self.account, PASSWORD, &self.list_id(), &self.cache).await
    }

    async fn sync_calendars(&self) -> calendar::SyncCalendarsReport {
        calendar::sync_calendars_of(&self.account, PASSWORD, &self.cache)
            .await
            .unwrap()
    }

    /// Everything in the cache, by the name of its file.
    fn cached(&self) -> Vec<String> {
        let calendar = format!("nc1::{}{CALENDARS}events/", self.account.server_url);
        let mut hrefs = self.cache.event_hrefs(&calendar).unwrap();
        hrefs.extend(self.cache.contact_hrefs("nc1", "contacts").unwrap());
        hrefs.extend(self.cache.task_hrefs(&self.list_id()).unwrap());
        let mut names: Vec<String> = hrefs
            .iter()
            .map(|href| href.rsplit('/').next().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    async fn sync_all(&self) {
        self.sync_calendars().await;
        self.sync_book().await.unwrap();
        self.sync_tasks().await.unwrap();
    }

    fn event_id(&self, rest: &str) -> String {
        format!("nc1::{}{CALENDARS}events/::{rest}", self.account.server_url)
    }

    async fn edit_event(&self, id: &str, old: &str, new: &str) -> Result<String, UnkaiError> {
        self.edit_part(id, old, new, SeriesScope::This).await
    }

    async fn edit_part(
        &self,
        id: &str,
        old: &str,
        new: &str,
        scope: SeriesScope,
    ) -> Result<String, UnkaiError> {
        let form = |summary: &str| -> CalendarEventInput {
            serde_json::from_value(serde_json::json!({
                "summary": summary,
                "start": "2026-01-01T10:00:00Z",
                "end": "2026-01-01T11:00:00Z",
            }))
            .unwrap()
        };
        let edit = EventEdit {
            event_id: &self.event_id(id),
            input: &form(new),
            original: Some(&form(old)),
            scope,
            organizer: ("jane@example.com".into(), None),
        };
        calendar::edit_event_of(&self.account, PASSWORD, &edit, &self.cache).await
    }

    async fn delete_part(&self, id: &str, scope: SeriesScope) -> Result<(), UnkaiError> {
        let id = self.event_id(id);
        calendar::delete_event_of(&self.account, PASSWORD, &id, scope, &self.cache).await
    }

    /// Day and title of the events in January.
    fn january(&self) -> Vec<String> {
        let calendar = format!("nc1::{}{CALENDARS}events/", self.account.server_url);
        let (from, to) = ("2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z");
        let events = unkai_backend::calendar::expand_calendar_events_in_range(
            &self.cache,
            &[calendar],
            from.parse().unwrap(),
            to.parse().unwrap(),
        );
        let line = |e: &CalendarEvent| format!("{} {}", e.start.format("%d"), e.summary);
        events.unwrap().iter().map(line).collect()
    }

    fn task(&self) -> Task {
        self.cache.get_task(&self.list_id(), "t1").unwrap().unwrap()
    }

    async fn save(
        &self,
        base: Task,
        etag: &str,
        change: fn(&mut Task),
    ) -> Result<Task, UnkaiError> {
        let mut task = base.clone();
        change(&mut task);
        let edit = TaskEdit {
            base,
            task,
            etag: etag.into(),
            due_tz: None,
        };
        tasks::save_task_edit(&self.account, PASSWORD, edit, &self.cache).await
    }
}

fn event(uid: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         DTSTAMP:20260101T000000Z\r\nDTSTART:20260101T100000Z\r\nDTEND:20260101T110000Z\r\n\
         SUMMARY:{uid}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

fn todo(uid: &str, more: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VTODO\r\nUID:{uid}\r\n\
         DTSTAMP:20260101T000000Z\r\n{more}END:VTODO\r\nEND:VCALENDAR\r\n"
    )
}

fn card(uid: &str, more: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:Ann\r\n{more}END:VCARD\r\n")
}

/// Two files in every collection.
fn fill(state: &mut State) {
    for n in [1, 2] {
        state.put(
            &format!("{CALENDARS}events/e{n}.ics"),
            &event(&format!("e{n}")),
        );
        let task = todo(&format!("t{n}"), "SUMMARY:Milk\r\n");
        state.put(&format!("{CALENDARS}todo/t{n}.ics"), &task);
        state.put(&format!("{BOOK}c{n}.vcf"), &card(&format!("c{n}"), ""));
    }
}

fn empty_half(state: &mut State) {
    state.delete(&format!("{CALENDARS}events/e1.ics"));
    state.delete(&format!("{CALENDARS}todo/t1.ics"));
    state.delete(&format!("{BOOK}c1.vcf"));
}

const ALL: [&str; 6] = ["c1.vcf", "c2.vcf", "e1.ics", "e2.ics", "t1.ics", "t2.ics"];
const HALF: [&str; 3] = ["c2.vcf", "e2.ics", "t2.ics"];

#[tokio::test]
async fn a_forgotten_token_starts_the_sync_again() {
    let server = Server::start().await;
    server.set(fill);
    server.sync_all().await;
    assert_eq!(server.cached(), ALL);

    // The new list doesn't say what is gone.
    server.set(|s| {
        empty_half(s);
        s.forget_tokens();
    });
    server.sync_all().await;
    assert_eq!(server.cached(), HALF);

    // The new token works.
    server.set(|s| s.put(&format!("{BOOK}c3.vcf"), &card("c3", "")));
    assert_eq!(server.sync_book().await.unwrap(), (1, 0));
}

#[tokio::test]
async fn a_list_in_parts_is_read_to_its_end() {
    let server = Server::start().await;
    server.set(|s| {
        fill(s);
        s.per_answer = Some(1);
    });
    server.sync_all().await;
    assert_eq!(server.cached(), ALL);
    server.set(|s| {
        empty_half(s);
        s.forget_tokens();
    });
    server.sync_all().await;
    assert_eq!(server.cached(), HALF);
}

/// It must not look like an empty calendar.
#[tokio::test]
async fn a_login_page_leaves_the_cache_alone() {
    let server = Server::start().await;
    server.set(fill);
    server.sync_all().await;
    server.set(|s| s.login_page = true);
    let errors = server.sync_calendars().await.errors;
    assert!(!errors.is_empty());
    // They are shown and copied into bug reports, the path has the user name.
    assert!(!errors.concat().contains("jane"), "{errors:?}");
    assert!(server.sync_book().await.is_err());
    assert!(server.sync_tasks().await.is_err());
    assert_eq!(server.cached(), ALL);
}

#[tokio::test]
async fn two_changes_to_a_contact_are_merged() {
    let server = Server::start().await;
    let path = format!("{BOOK}c1.vcf");
    let first = card("c1", "NOTE:old\r\nCATEGORIES:Friends\r\nX-PET:Rex\r\n");
    server.set(|s| s.put(&path, &first));
    server.sync_book().await.unwrap();

    let other = card(
        "c1",
        "NOTE:theirs\r\nCATEGORIES:Friends,Work\r\nX-PET:Bella\r\n",
    );
    server.set(|s| s.put(&path, &other));
    let saved = contacts::edit_contact_of(
        &server.account,
        PASSWORD,
        "nc1::c1",
        &server.cache,
        |card| {
            card.display_name = "Anna".into();
            card.categories.push("Family".into());
            true
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(saved.display_name, "Anna");
    let card = unkai_carddav::parse_vcard(&server.body(&path)).unwrap();
    assert_eq!(card.display_name, "Anna");
    assert_eq!(card.note.as_deref(), Some("theirs"));
    assert_eq!(card.categories, ["Friends", "Work", "Family"]);
    // Unkai doesn't know this property.
    assert!(server.body(&path).contains("X-PET:Bella\r\n"));
}

#[tokio::test]
async fn a_changed_or_missing_contact_can_be_deleted() {
    let server = Server::start().await;
    server.set(fill);
    server.sync_book().await.unwrap();
    let delete = async |id| {
        contacts::delete_contact_of(&server.account, PASSWORD, id, &server.cache)
            .await
            .unwrap()
    };
    server.set(|s| s.put(&format!("{BOOK}c1.vcf"), &card("c1", "NOTE:new\r\n")));
    delete("nc1::c1").await;
    server.set(|s| s.delete(&format!("{BOOK}c2.vcf")));
    delete("nc1::c2").await;
    assert!(server.cached().is_empty());
    assert!(
        server
            .state
            .lock()
            .unwrap()
            .files
            .keys()
            .all(|p| !p.starts_with(BOOK))
    );
}

#[tokio::test]
async fn two_changes_to_a_task_are_merged() {
    let server = Server::start().await;
    server.set(fill);
    server.sync_tasks().await.unwrap();
    let base = server.task();
    let path = format!("{CALENDARS}todo/t1.ics");
    let other = todo(
        "t1",
        "SUMMARY:Milk and eggs\r\nPRIORITY:1\r\nRELATED-TO:t2\r\nX-SORT:7\r\n",
    );
    server.set(|s| s.put(&path, &other));

    let etag = base.etag.clone();
    let saved = server
        .save(base, &etag, |task| task.status = "COMPLETED".into())
        .await
        .unwrap();
    assert_eq!(saved.status, "COMPLETED");
    assert_eq!(
        (saved.summary.as_str(), saved.priority),
        ("Milk and eggs", 1)
    );
    let body = server.body(&path);
    assert!(body.contains("Milk and eggs") && body.contains("COMPLETED"));
    // Unkai doesn't know these.
    assert!(body.contains("RELATED-TO:t2\r\nX-SORT:7\r\n"));

    // The same without a conflict.
    let base = server.task();
    let etag = base.etag.clone();
    server
        .save(base, &etag, |task| task.summary = "Eggs".into())
        .await
        .unwrap();
    let body = server.body(&path);
    assert!(body.contains("SUMMARY:Eggs\r\n") && body.contains("X-SORT:7\r\n"));

    // The deletion of a changed task.
    server.set(|s| s.put(&path, &other));
    tasks::delete_task_of(
        &server.account,
        PASSWORD,
        &server.list_id(),
        "t1",
        &server.cache,
    )
    .await
    .unwrap();
    assert_eq!(server.cached(), ["t2.ics"]);
}

/// The user still sees the old version, but the cache has the new one. A
/// merge would take the old text for their change.
#[tokio::test]
async fn an_edit_of_an_outdated_task_is_refused() {
    let server = Server::start().await;
    server.set(fill);
    server.sync_tasks().await.unwrap();
    let old = server.task();
    let path = format!("{CALENDARS}todo/t1.ics");
    server.set(|s| s.put(&path, &todo("t1", "SUMMARY:Eggs\r\n")));
    server.sync_tasks().await.unwrap();

    let result = server
        .save(server.task(), &old.etag, |task| {
            task.summary = "Milk".into()
        })
        .await;
    assert!(matches!(result, Err(UnkaiError::EtagMismatch(_))));
    assert!(server.body(&path).contains("Eggs"));
}

#[tokio::test]
async fn two_changes_to_an_event_are_merged() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/e1.ics");
    server.set(fill);
    server.sync_calendars().await;
    server.set(|s| {
        let theirs = event("e1").replace("SUMMARY", "LOCATION:Room 2\r\nX-COLOR:red\r\nSUMMARY");
        s.put(&path, &theirs);
    });
    server.edit_event("e1", "e1", "Mine").await.unwrap();
    let body = server.body(&path);
    for part in ["SUMMARY:Mine", "LOCATION:Room 2", "X-COLOR:red"] {
        assert!(body.contains(part), "{part} in {body}");
    }
    // The cache has the new version, so the next edit needs no merge.
    server.edit_event("e1", "Mine", "Again").await.unwrap();
    assert!(server.body(&path).contains("SUMMARY:Again"));

    // A deleted event stays deleted.
    server.set(|s| s.delete(&path));
    assert!(server.edit_event("e1", "Again", "No").await.is_err());
    assert_eq!(server.cached(), ["e2.ics"]);
}

#[tokio::test]
async fn changing_one_occurrence_keeps_the_series() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/e1.ics");
    let series = event("e1").replace("SUMMARY", "RRULE:FREQ=DAILY\r\nSUMMARY");
    let moved = "BEGIN:VEVENT\r\nUID:e1\r\nRECURRENCE-ID:20260102T100000Z\r\n\
        DTSTART:20260102T120000Z\r\nDTEND:20260102T130000Z\r\nSUMMARY:Moved\r\n\
        END:VEVENT\r\nEND:VCALENDAR";
    let series = series.replace("END:VCALENDAR", moved);
    server.set(|s| s.put(&path, &series));
    server.sync_calendars().await;

    let id = "e1::1767348000";
    server.edit_event(id, "Moved", "Later").await.unwrap();
    let body = server.body(&path);
    assert!(body.contains("RRULE:FREQ=DAILY") && body.contains("SUMMARY:Later"));

    server.delete_part(id, SeriesScope::This).await.unwrap();
    let body = server.body(&path);
    assert!(body.contains("EXDATE:20260102T100000Z") && body.contains("RRULE"));
    assert!(!body.contains("SUMMARY:Later"));

    server.delete_part("e1", SeriesScope::This).await.unwrap();
    assert!(server.cached().is_empty());
}

/// Daily from January 1 to 5.
fn daily() -> String {
    event("e1").replace("SUMMARY", "RRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY")
}

/// The ID the calendar gives an occurrence that has no row of its own.
const JANUARY_3: &str = "e1::occ::1767434400";

#[tokio::test]
async fn an_unchanged_occurrence_can_be_changed_and_deleted() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/e1.ics");
    server.set(|s| s.put(&path, &daily()));
    server.sync_calendars().await;
    // Someone else changes the event in the meantime.
    server.set(|s| {
        let theirs = daily().replace("SUMMARY", "LOCATION:Room 2\r\nSUMMARY");
        s.put(&path, &theirs);
    });

    let id = server.edit_event(JANUARY_3, "e1", "Mine").await.unwrap();
    assert_eq!(id, server.event_id(JANUARY_3));
    assert_eq!(
        server.january(),
        ["01 e1", "02 e1", "03 Mine", "04 e1", "05 e1"]
    );
    assert_eq!(server.body(&path).matches("LOCATION:Room 2").count(), 2);

    // The old ID still works.
    server
        .delete_part(JANUARY_3, SeriesScope::This)
        .await
        .unwrap();
    assert_eq!(server.january(), ["01 e1", "02 e1", "04 e1", "05 e1"]);
    // What isn't in the series can't be deleted.
    let other = "e1::occ::1767434401";
    assert!(server.delete_part(other, SeriesScope::This).await.is_err());

    let last = "e1::occ::1767520800";
    server
        .delete_part(last, SeriesScope::Following)
        .await
        .unwrap();
    assert_eq!(server.january(), ["01 e1", "02 e1"]);
    server.delete_part(last, SeriesScope::All).await.unwrap();
    assert!(server.cached().is_empty());
}

#[tokio::test]
async fn this_and_following_become_a_new_series() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/e1.ics");
    server.set(|s| s.put(&path, &daily()));
    server.sync_calendars().await;

    let scope = SeriesScope::Following;
    let id = server.edit_part(JANUARY_3, "e1", "New", scope).await;
    let expected = ["01 e1", "02 e1", "03 New", "04 New", "05 New"];
    assert_eq!(server.january(), expected);
    let new = unkai_backend::calendar::load_event_handle(&server.cache, &id.unwrap()).unwrap();
    assert_ne!(new.uid, "e1");
    // The server has the same.
    server.set(|s| assert_eq!(s.files.len(), 2));
    server.sync_calendars().await;
    assert_eq!(server.january(), expected);
}

#[tokio::test]
async fn a_failed_division_leaves_one_series() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/e1.ics");
    server.set(|s| {
        s.put(&path, &daily());
        s.refused = Some(path.clone());
    });
    server.sync_calendars().await;
    let scope = SeriesScope::Following;
    assert!(
        server
            .edit_part(JANUARY_3, "e1", "New", scope)
            .await
            .is_err()
    );
    server.set(|s| assert_eq!(s.files.keys().collect::<Vec<_>>(), [&path]));
    server.sync_calendars().await;
    assert_eq!(server.january().len(), 5);

    // Nor does an invited person divide the series.
    server.set(|s| {
        s.refused = None;
        let theirs = daily().replace("SUMMARY", "ORGANIZER:mailto:boss@example.com\r\nSUMMARY");
        s.put(&path, &theirs);
    });
    server.sync_calendars().await;
    let error = server.edit_part(JANUARY_3, "e1", "New", scope).await;
    assert!(error.unwrap_err().to_string().contains("organizer"));
}

fn invite(place: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:inv\r\nSUMMARY:Lunch\r\n\
         LOCATION:{place}\r\nDTSTART:20260101T100000Z\r\nDTEND:20260101T110000Z\r\n\
         ORGANIZER:mailto:boss@example.com\r\n\
         ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:jane@example.com\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// The app and the MCP server both answer invites this way.
#[tokio::test]
async fn an_answer_survives_a_change_by_the_organizer() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/inv.ics");
    server.set(|s| s.put(&path, &invite("Room 1")));
    server.sync_calendars().await;
    server.set(|s| s.put(&path, &invite("Room 2")));

    unkai_backend::calendar::answer_event(
        &server.account,
        PASSWORD,
        &server.event_id("inv"),
        "jane@example.com",
        "ACCEPTED",
        &server.cache,
    )
    .await
    .unwrap();
    let body = server.body(&path);
    assert!(body.contains("PARTSTAT=ACCEPTED"), "{body}");
    assert!(body.contains("Room 2"), "{body}");
}

/// The server writes into an event with attendees while saving it, so the
/// etag we know is wrong or missing.
#[tokio::test]
async fn a_new_event_can_be_taken_back() {
    let server = Server::start().await;
    let path = format!("{CALENDARS}events/inv.ics");
    server.set(|s| s.put(&path, &invite("Room 1")));
    let href = format!("{}{path}", server.account.server_url);

    let gated = unkai_caldav::delete_event(&href, "jane", PASSWORD, "", &[]).await;
    assert!(matches!(gated, Err(UnkaiError::EtagMismatch(_))));
    unkai_caldav::delete_new_event(&href, "jane", PASSWORD, &[])
        .await
        .unwrap();
    server.set(|s| assert!(s.files.is_empty()));
}
