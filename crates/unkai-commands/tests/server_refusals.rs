//! What a server refuses must not be asked again on every sync (#683).
//!
//! The mock has one collection for every case and records all requests.

mod mock_server;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mock_server::{Answer, Request, multistatus, response};
use unkai_commands::{calendar, nextcloud, tasks};
use unkai_core::models::NextcloudAccount;
use unkai_nextcloud::Session;
use unkai_store::{Cache, nextcloud_store};

const DAV: &str = "/remote.php/dav/calendars/jane/";
const PASSWORD: &str = "app-password";

#[derive(Default)]
struct State {
    /// `METHOD collection`, or the whole path outside of the calendars.
    log: Vec<String>,
    /// Whether `shared` accepts events.
    shared_writable: bool,
    /// Whether the server claims that it does. It lies on purpose.
    shared_claims_write: bool,
    /// Every request fails, as in an outage.
    down: bool,
}

struct Server {
    state: Arc<Mutex<State>>,
    account: NextcloudAccount,
    cache: Cache,
}

fn collection(name: &str, components: &[&str], can_write: bool) -> String {
    let components: String = components
        .iter()
        .map(|c| format!("<cal:comp name=\"{c}\"/>"))
        .collect();
    let write = if can_write {
        "<d:privilege><d:write/></d:privilege>"
    } else {
        ""
    };
    response(
        &format!("{DAV}{name}/"),
        &format!(
            "<d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>\
             <d:displayname>{name}</d:displayname>\
             <d:current-user-privilege-set><d:privilege><d:read/></d:privilege>{write}\
             </d:current-user-privilege-set>\
             <cal:supported-calendar-component-set>{components}\
             </cal:supported-calendar-component-set>"
        ),
    )
}

fn answer(state: &Mutex<State>, request: &Request) -> Answer {
    let mut state = state.lock().unwrap();
    let (method, path) = (request.method.as_str(), request.path.as_str());
    let name = match path.strip_prefix(DAV) {
        Some(rest) => rest.split('/').next().unwrap().to_string(),
        None => path.to_string(),
    };
    state.log.push(format!("{method} {name}"));
    if state.down && method != "PROPFIND" {
        return (503, String::new());
    }
    match (method, name.as_str()) {
        ("PROPFIND", "") => {
            let all = [
                collection("personal", &["VEVENT"], true),
                collection("shared", &["VEVENT"], state.shared_claims_write),
                collection("todo", &["VTODO"], true),
                collection("board", &["VEVENT", "VTODO"], false),
            ];
            (207, multistatus(&all.concat()))
        }
        ("PUT", "personal") => (201, String::new()),
        ("PUT", "shared") if state.shared_writable => (201, String::new()),
        ("PUT", _) => (403, String::new()),
        ("DELETE", _) => (204, String::new()),
        ("REPORT", "board") => (415, String::new()),
        ("REPORT", _) => (207, multistatus("<d:sync-token>token-1</d:sync-token>")),
        ("GET", "/ocs/v2.php/cloud/groups/open?format=json") => {
            (200, r#"{"ocs":{"data":{"users":[]}}}"#.into())
        }
        ("GET", _) => (403, String::new()),
        _ => (404, String::new()),
    }
}

impl Server {
    async fn start() -> Self {
        let state = Arc::new(Mutex::new(State {
            shared_claims_write: true,
            ..Default::default()
        }));
        let seen = state.clone();
        let origin = mock_server::start(move |request| answer(&seen, request)).await;
        let account = mock_server::account(origin, "jane");
        let cache = Cache::open_in_memory().unwrap();
        nextcloud_store::upsert_account(&cache, account.clone()).unwrap();
        Self {
            state,
            account,
            cache,
        }
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }

    /// Sync the calendars. Returns how often each request was made.
    async fn sync(&self) -> HashMap<String, usize> {
        self.set(|s| s.log.clear());
        calendar::sync_calendars_of(&self.account, PASSWORD, &self.cache)
            .await
            .unwrap();
        self.requests()
    }

    fn requests(&self) -> HashMap<String, usize> {
        let mut count = HashMap::new();
        for request in &self.state.lock().unwrap().log {
            *count.entry(request.clone()).or_default() += 1;
        }
        count
    }

    fn read_only(&self, name: &str) -> bool {
        let calendars = self.cache.list_calendars("nc1").unwrap();
        let found = calendars.iter().find(|c| c.display_name == name);
        found.unwrap().read_only
    }

    fn calendar_id(&self, name: &str) -> String {
        format!("nc1::{}{DAV}{name}/", self.account.server_url)
    }
}

fn count(requests: &[&str]) -> HashMap<String, usize> {
    requests.iter().map(|r| (r.to_string(), 1)).collect()
}

/// A sync that has nothing to find out.
const QUIET: [&str; 4] = [
    "PROPFIND ",
    "REPORT personal",
    "REPORT shared",
    "REPORT todo",
];

#[tokio::test]
async fn only_the_first_sync_asks_what_is_allowed() {
    let server = Server::start().await;
    let first = count(&[
        "PROPFIND ",
        "PUT personal",
        "DELETE personal",
        "PUT shared",
        "PUT board",
        "REPORT personal",
        "REPORT shared",
        "REPORT todo",
        "REPORT board",
    ]);
    assert_eq!(server.sync().await, first);
    for _ in 0..3 {
        assert_eq!(server.sync().await, count(&QUIET));
    }
    let names = ["personal", "shared", "todo", "board"];
    let read_only = names.map(|name| server.read_only(name));
    assert_eq!(read_only, [false, true, true, true]);
}

#[tokio::test]
async fn a_refresh_by_hand_finds_new_permissions() {
    let server = Server::start().await;
    server.sync().await;
    server.set(|s| s.shared_writable = true);
    server.sync().await;
    assert!(server.read_only("shared"), "the server's claim is the same");
    server.cache.forget_server_answers("nc1").unwrap();
    server.sync().await;
    assert!(!server.read_only("shared"));
}

#[tokio::test]
async fn a_new_claim_is_checked_at_once() {
    let server = Server::start().await;
    server.set(|s| s.shared_claims_write = false);
    server.sync().await;
    assert!(server.read_only("shared"));

    server.set(|s| (s.shared_claims_write, s.shared_writable) = (true, true));
    assert_eq!(server.sync().await.get("PUT shared"), Some(&1));
    assert!(!server.read_only("shared"));

    server.set(|s| (s.shared_claims_write, s.shared_writable) = (false, false));
    server.sync().await;
    assert!(server.read_only("shared"));
}

/// Saving an event fails, although the last check said that it works.
#[tokio::test]
async fn a_refused_event_repeats_the_check() {
    let server = Server::start().await;
    server.set(|s| s.shared_writable = true);
    server.sync().await;
    server.set(|s| s.shared_writable = false);
    let id = server.calendar_id("shared");
    server.cache.set_calendar_read_only(&id, true).unwrap();
    let requests = server.sync().await;
    assert_eq!(requests.get("PUT shared"), Some(&1));
    assert_eq!(requests.get("PUT personal"), None);
    assert!(server.read_only("shared"));
}

#[tokio::test]
async fn an_outage_is_not_a_refusal() {
    let server = Server::start().await;
    server.set(|s| s.down = true);
    server.sync().await;
    assert!(!server.read_only("shared"), "the server's claim counts");
    server.set(|s| s.down = false);
    server.sync().await;
    assert!(server.read_only("shared"));
}

/// A board is in the calendars and in the task lists. Both syncs share
/// what they know.
#[tokio::test]
async fn a_task_list_that_does_not_sync_is_left_alone() {
    let server = Server::start().await;
    let home = server.account.caldav_home_url();
    let lists = unkai_caldav::list_task_lists("nc1", &home, "jane", PASSWORD, &[])
        .await
        .unwrap();
    server.cache.apply_task_lists_delta("nc1", &lists).unwrap();
    server.set(|s| s.log.clear());
    for _ in 0..3 {
        for list in &lists {
            tasks::sync_task_list_of(&server.account, PASSWORD, &list.id, &server.cache)
                .await
                .unwrap();
        }
    }
    let requests = server.requests();
    assert_eq!(requests.get("REPORT board"), Some(&1));
    assert_eq!(requests.get("REPORT todo"), Some(&3));
    assert_eq!(server.sync().await.get("REPORT board"), None);
}

#[tokio::test]
async fn a_group_that_hides_its_members_is_asked_once() {
    let server = Server::start().await;
    let session = Session::new(&server.account, PASSWORD).unwrap();
    let load = async |group| {
        let (cache, id) = (&server.cache, &server.account.id);
        nextcloud::collect_group_members(cache, id, &session, group, &HashMap::new()).await
    };
    for _ in 0..3 {
        assert!(load("admin").await.is_empty());
        assert!(load("open").await.is_empty());
    }
    let requests = server.requests();
    let asked =
        |group: &str| requests[&format!("GET /ocs/v2.php/cloud/groups/{group}?format=json")];
    assert_eq!((asked("admin"), asked("open")), (1, 3));
}
