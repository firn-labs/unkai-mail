//! Nextcloud Tasks (CalDAV `VTODO`).
//!
//! Mirrors `ui/src/lib/api/tasks.ts`.

use std::collections::HashSet;

use unkai_caldav::build_vtodo_ics as caldav_build_vtodo_ics;
use unkai_caldav::create_task as caldav_create_task;
use unkai_caldav::delete_task as caldav_delete_task;
use unkai_caldav::edit_task as caldav_edit_task;
use unkai_caldav::list_task_lists as caldav_list_task_lists;
use unkai_caldav::sync_tasks as caldav_sync_tasks;
use unkai_caldav::update_task as caldav_update_task;
use unkai_core::UnkaiError;
use unkai_core::merge;
use unkai_core::models::NextcloudAccount;
use unkai_core::models::Task;
use unkai_core::models::TaskList;
use unkai_store::Cache;
use unkai_store::credentials;

use crate::contacts::Written;
use crate::support::{SyncStatus, load_dav_account, load_nextcloud_account};
use unkai_backend::server_answers;

// ── Nextcloud Tasks (#92) ────────────────────────────────────────
//
// VTODO via CalDAV.  Nextcloud Tasks stores tasks inside the same
// CalDAV collections the Calendar app uses for VEVENTs, distinguished
// only by `supported-calendar-component-set` advertising VTODO.  We
// mirror the notes / calendar command shape:
//
//   - `list_nextcloud_task_lists`  → cache read, paints instantly.
//   - `sync_nextcloud_task_lists`  → PROPFIND, replaces the cached set.
//   - `sync_nextcloud_tasks`       → per-list sync-collection delta.
//   - `create / update / delete_nextcloud_task` → write-through
//     server-first / cache-on-success.
//   - `create_nextcloud_task_from_mail` → builds a `Task` from a
//     mail row's `(account, folder, uid, subject, from)` and writes
//     it.  Uses the `mail://account/folder/uid` URL scheme already
//     understood by `NotesView` so the TasksView "Source mail" chip
//     and a Notes mail-ref are interchangeable.

/// Cache-first list of task lists for one NC account.  Returns
/// whatever's on disk; the UI kicks off a background
/// `sync_nextcloud_task_lists` to refresh discovery and per-list
/// `sync_nextcloud_tasks` to refresh contents.
pub fn list_nextcloud_task_lists(
    nc_id: String,
    cache: &Cache,
) -> Result<Vec<TaskList>, UnkaiError> {
    Ok(cache
        .list_task_lists(&nc_id)?
        .into_iter()
        .map(|c| c.list)
        .collect())
}

/// Re-run PROPFIND for the account's task-supporting calendar
/// collections and replace the cached `task_lists` rows for that
/// account.  Mirrors `sync_nextcloud_calendars` for the VEVENT path,
/// including `ask_again`, which also covers the per-list syncs after it.
pub async fn sync_nextcloud_task_lists(
    nc_id: String,
    ask_again: bool,
    cache: &Cache,
) -> Result<Vec<TaskList>, UnkaiError> {
    let account = load_dav_account(cache, &nc_id).await?;
    // Task lists are a Nextcloud-app feature (#413) — DAV/local
    // sources never advertise the capability, so return empty
    // rather than probing a layout that doesn't exist.
    if !account.is_nextcloud() {
        return Ok(Vec::new());
    }
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    server_answers::forget_if(ask_again, cache, &nc_id);
    let lists = caldav_list_task_lists(
        &nc_id,
        &account.caldav_home_url(),
        &account.username,
        &app_password,
        &account.trusted_certs,
    )
    .await?;
    cache.apply_task_lists_delta(&nc_id, &lists)?;
    // Return the cache-read view, not the raw discovery — the user's
    // local-only `hidden` / `muted` flags are stored in the cache
    // row and would be wiped from the frontend state if we returned
    // `lists` (which carries the defaults `false` / `false` from the
    // PROPFIND).  `apply_task_lists_delta` deliberately doesn't touch
    // those columns on upsert, so the cache row still has the user's
    // persisted values after this call.
    Ok(cache
        .list_task_lists(&nc_id)?
        .into_iter()
        .map(|c| c.list)
        .collect())
}

/// Cache-first list of every task across the account's lists.
pub fn list_nextcloud_tasks(nc_id: String, cache: &Cache) -> Result<Vec<Task>, UnkaiError> {
    cache.list_tasks_for_account(&nc_id).map_err(Into::into)
}

/// Incrementally sync one task list via RFC 6578 sync-collection.
/// The frontend calls this per-list on view focus and on a 120 s
/// background timer, mirroring `sync_nextcloud_calendars`.
pub async fn sync_nextcloud_tasks(
    nc_id: String,
    list_id: String,
    cache: &Cache,
) -> Result<Vec<Task>, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;
    // See sync_nextcloud_task_lists — no Tasks app outside Nextcloud.
    if !account.is_nextcloud() {
        return cache.list_tasks_for_account(&nc_id).map_err(Into::into);
    }
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    sync_task_list_of(&account, &app_password, &list_id, cache).await?;
    cache.list_tasks_for_account(&nc_id).map_err(Into::into)
}

/// The part of [`sync_nextcloud_tasks`] that talks to the server.
pub async fn sync_task_list_of(
    account: &NextcloudAccount,
    app_password: &str,
    list_id: &str,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let cached = cache
        .get_task_list(list_id)?
        .ok_or_else(|| UnkaiError::Other(format!("no cached task list with id '{list_id}'")))?;
    let url = &cached.list.path;
    if server_answers::sync_unsupported(cache, &account.id, url) {
        return Ok(());
    }
    let prev = cached.sync_token.as_deref();
    let mut delta = caldav_sync_tasks(
        list_id,
        url,
        &account.username,
        app_password,
        prev,
        &account.trusted_certs,
    )
    .await?;
    server_answers::note_sync(cache, &account.id, url, delta.unsupported);
    delta.add_missing(|| cache.task_hrefs(list_id))?;
    let upserts: Vec<Task> = delta.upserts.iter().flat_map(|r| r.tasks.clone()).collect();
    cache.apply_tasks_delta(
        list_id,
        &upserts,
        &delta.deleted_hrefs,
        delta.new_sync_token.as_deref(),
    )?;
    Ok(())
}

/// Create a new task in `list_id`.  Generates a fresh UUID for the
/// VTODO UID so two clients can't collide on the wire, builds the
/// VTODO body, PUTs with `If-None-Match: *`, and on success persists
/// the row to the local cache.
#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
pub async fn create_nextcloud_task(
    nc_id: String,
    list_id: String,
    summary: String,
    description: Option<String>,
    due_unix: Option<i64>,
    due_tz: Option<String>,
    due_is_day: Option<bool>,
    priority: Option<u8>,
    url: Option<String>,
    cache: &Cache,
) -> Result<Task, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    let cached_list = cache
        .get_task_list(&list_id)?
        .ok_or_else(|| UnkaiError::Other(format!("no cached task list with id '{list_id}'")))?;
    let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let now = chrono::Utc::now();
    let due = due_unix.and_then(|ts| chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0));
    let task = Task {
        uid,
        task_list_id: list_id,
        href: String::new(),
        etag: String::new(),
        summary,
        description,
        status: "NEEDS-ACTION".to_string(),
        priority: priority.unwrap_or(0),
        due,
        due_is_day: due.is_some() && due_is_day.unwrap_or(false),
        completed: None,
        created: Some(now),
        last_modified: Some(now),
        url,
        categories: Vec::new(),
        ics_raw: String::new(),
    };
    let ics = caldav_build_vtodo_ics(&task, due_tz.as_deref());
    store_new_task(cache, &account, &app_password, &cached_list.list, task, ics).await
}

/// Put a task on the server, then into the cache.  Every new task goes
/// through here.  `AlreadyExists` if the list has one with this UID.
async fn store_new_task(
    cache: &Cache,
    account: &NextcloudAccount,
    app_password: &str,
    list: &TaskList,
    task: Task,
    ics: String,
) -> Result<Task, UnkaiError> {
    let outcome = caldav_create_task(
        &list.path,
        &account.username,
        app_password,
        &task.uid,
        &ics,
        &account.trusted_certs,
    )
    .await?;
    let stored = Task {
        task_list_id: list.id.clone(),
        href: outcome.href,
        etag: outcome.etag,
        ics_raw: ics,
        ..task
    };
    cache.upsert_task(&list.id, &stored)?;
    Ok(stored)
}

/// Apply a partial update to a task.  Each field is optional; the
/// caller sends only what changed.  Toggling completion flips both
/// `status` and `completed` in lockstep so a CalDAV client reading
/// only one column still sees the right answer.
#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
pub async fn update_nextcloud_task(
    nc_id: String,
    list_id: String,
    uid: String,
    etag: String,
    summary: Option<String>,
    description: Option<String>,
    status: Option<String>,
    priority: Option<u8>,
    due_unix: Option<i64>,
    due_tz: Option<String>,
    due_is_day: Option<bool>,
    clear_due: Option<bool>,
    completed_unix: Option<i64>,
    clear_completed: Option<bool>,
    url: Option<String>,
    categories: Option<Vec<String>>,
    cache: &Cache,
) -> Result<Task, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    let base = load_task(cache, &list_id, &uid)?;
    let mut task = base.clone();

    if let Some(v) = summary {
        task.summary = v;
    }
    if let Some(v) = description {
        task.description = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = status {
        task.status = v;
        // Keep COMPLETED timestamp in lockstep with STATUS so a
        // CalDAV client that only reads one column still gets the
        // right answer (RFC 5545 §3.8.1.11).
        if task.status.eq_ignore_ascii_case("COMPLETED") && task.completed.is_none() {
            task.completed = Some(chrono::Utc::now());
        } else if !task.status.eq_ignore_ascii_case("COMPLETED") {
            task.completed = None;
        }
    }
    if let Some(v) = priority {
        task.priority = v;
    }
    if clear_due.unwrap_or(false) {
        task.due = None;
        task.due_is_day = false;
    } else if let Some(ts) = due_unix {
        task.due = chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0);
        task.due_is_day = task.due.is_some() && due_is_day.unwrap_or(false);
    }
    if clear_completed.unwrap_or(false) {
        task.completed = None;
    } else if let Some(ts) = completed_unix {
        task.completed = chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0);
    }
    if let Some(v) = url {
        task.url = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = categories {
        task.categories = v;
    }
    task.last_modified = Some(chrono::Utc::now());

    let edit = TaskEdit {
        base,
        task,
        etag,
        due_tz,
    };
    save_task_edit(&account, &app_password, edit, cache).await
}

/// What the user changed about a task.
pub struct TaskEdit {
    /// The task in the cache before the edit.
    pub base: Task,
    pub task: Task,
    /// Etag of the version the user saw.
    pub etag: String,
    pub due_tz: Option<String>,
}

/// The part of [`update_nextcloud_task`] that talks to the server.
///
/// If the task changed there since the last sync, we fetch it, merge both
/// changes and try once more. That needs the version the user saw. If a
/// sync has replaced it in the cache, the error stays an `EtagMismatch`.
pub async fn save_task_edit(
    account: &NextcloudAccount,
    app_password: &str,
    edit: TaskEdit,
    cache: &Cache,
) -> Result<Task, UnkaiError> {
    let zone = edit.due_tz.as_deref();
    let put = async |before: &Task, mut task: Task, etag: &str| {
        let ics = match before.ics_raw.trim() {
            "" => caldav_build_vtodo_ics(&task, zone),
            _ => caldav_edit_task(&before.ics_raw, before, &task, zone)?,
        };
        let (user, certs) = (&account.username, &account.trusted_certs);
        let outcome = caldav_update_task(&task.href, user, app_password, etag, &ics, certs).await?;
        task.etag = outcome.etag;
        task.ics_raw = ics;
        cache.upsert_task(&task.task_list_id, &task)?;
        Ok(task)
    };
    match put(&edit.base, edit.task.clone(), &edit.etag).await {
        Err(UnkaiError::EtagMismatch(_)) if edit.etag == edit.base.etag => {
            let (list_id, uid) = (&edit.base.task_list_id, &edit.base.uid);
            tracing::info!("task {uid} changed on the server; merging");
            sync_task_list_of(account, app_password, list_id, cache).await?;
            let theirs = load_task(cache, list_id, uid)?;
            let merged = merge_task(&edit.base, &edit.task, theirs.clone());
            put(&theirs, merged, &theirs.etag).await
        }
        done => done,
    }
}

/// See `unkai_core::merge`.
fn merge_task(base: &Task, mine: &Task, theirs: Task) -> Task {
    // The date of completion belongs to the status.
    let done = |task: &Task| (task.status.clone(), task.completed);
    let (status, completed) = merge::value(done(base), done(mine), done(&theirs));
    let due = |task: &Task| (task.due, task.due_is_day);
    let (due, due_is_day) = merge::value(due(base), due(mine), due(&theirs));
    macro_rules! merged {
        ($how:ident: $field:ident) => {
            merge::$how(base.$field.clone(), mine.$field.clone(), theirs.$field)
        };
    }
    Task {
        summary: merged!(value: summary),
        description: merged!(value: description),
        status,
        completed,
        priority: merged!(value: priority),
        due,
        due_is_day,
        url: merged!(value: url),
        categories: merged!(list: categories),
        last_modified: mine.last_modified,
        ..theirs
    }
}

fn load_task(cache: &Cache, list_id: &str, uid: &str) -> Result<Task, UnkaiError> {
    cache
        .get_task(list_id, uid)?
        .ok_or_else(|| UnkaiError::Other(format!("no cached task '{uid}' in list '{list_id}'")))
}

/// Delete a task.  Server first (4xx surfaces before we touch local
/// state); cache delete only runs on success.
pub async fn delete_nextcloud_task(
    nc_id: String,
    list_id: String,
    uid: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    delete_task_of(&account, &app_password, &list_id, &uid, cache).await
}

/// The part of [`delete_nextcloud_task`] that talks to the server. It
/// tries again if the task changed there.
pub async fn delete_task_of(
    account: &NextcloudAccount,
    app_password: &str,
    list_id: &str,
    uid: &str,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let delete = async |task: &Task| {
        let (user, certs) = (&account.username, &account.trusted_certs);
        caldav_delete_task(&task.href, user, app_password, &task.etag, certs).await
    };
    match delete(&load_task(cache, list_id, uid)?).await {
        Err(UnkaiError::EtagMismatch(_)) => {
            sync_task_list_of(account, app_password, list_id, cache).await?;
            // Someone else may have deleted it.
            if let Some(task) = cache.get_task(list_id, uid)? {
                delete(&task).await?;
            }
        }
        done => done?,
    }
    cache.delete_task(list_id, uid)?;
    Ok(())
}

/// Build a fresh task from an open mail message and write it to
/// `list_id`.  The task's `summary` defaults to the mail subject,
/// `description` includes the sender, and `url` is the in-app
/// `mail://account/folder/uid` reference — `NotesView` already
/// understands that scheme, so the TasksView "Source mail" chip
/// and a Notes mail-ref click route through the same handler.
#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
pub async fn create_nextcloud_task_from_mail(
    nc_id: String,
    list_id: String,
    mail_account_id: String,
    folder: String,
    uid: u32,
    subject: String,
    from: String,
    cache: &Cache,
) -> Result<Task, UnkaiError> {
    // URL-encode the folder path so a folder like `INBOX/Work`
    // survives the round-trip through a `mail://` URL.  We keep
    // the encoding minimal — replace `%` and `/` literally and
    // leave everything else for the URL crate's reverse path on
    // the frontend (which is the same one NotesView uses).
    let encoded_folder = folder
        .chars()
        .map(|c| match c {
            '/' => "/".to_string(),
            ' ' => "%20".to_string(),
            '%' => "%25".to_string(),
            _ => c.to_string(),
        })
        .collect::<String>();
    let source_url = format!("mail://{mail_account_id}/{encoded_folder}/{uid}");
    let summary = if subject.trim().is_empty() {
        "(no subject)".to_string()
    } else {
        subject
    };
    let description = if from.trim().is_empty() {
        None
    } else {
        Some(format!("From: {from}"))
    };

    // No due date: the user can add a reminder later.
    create_nextcloud_task(
        nc_id,
        list_id,
        summary,
        description,
        None,
        None,
        None,
        None,
        Some(source_url),
        cache,
    )
    .await
}

/// Flip a Nextcloud Tasks task list's sidebar visibility (#92).
/// Mirrors `set_nextcloud_calendar_hidden` — purely client-side,
/// no CalDAV traffic.  `hidden = true` removes the list from the
/// TasksView sidebar AND drops its tasks from the All / Today /
/// Overdue / Completed virtual buckets so the user can declutter
/// without unsubscribing from the underlying collection.
pub fn set_nextcloud_task_list_hidden(
    task_list_id: String,
    hidden: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    cache.set_task_list_hidden(&task_list_id, hidden)?;
    Ok(())
}

/// Layer-2 mute toggle for a task list (#92).  Mirrors
/// `set_nextcloud_calendar_muted` — keeps the list in the
/// sidebar but suppresses its tasks from the virtual buckets so
/// the user can dim a list without dropping it from the sidebar
/// entirely.  Controlled by clicking the row's colour swatch.
pub fn set_nextcloud_task_list_muted(
    task_list_id: String,
    muted: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    cache.set_task_list_muted(&task_list_id, muted)?;
    Ok(())
}

/// Aggregate sync status for one NC account's task lists —
/// powers the "Task lists" SyncStatusRow in NextcloudSettings.
/// Mirrors `get_calendars_sync_status` / `get_contacts_sync_status`.
pub fn get_tasks_sync_status(nc_id: String, cache: &Cache) -> Result<SyncStatus, UnkaiError> {
    let (count, last_synced_at) = cache.tasks_sync_summary(&nc_id)?;
    let last_synced_iso = last_synced_at
        .and_then(|secs| chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0))
        .map(|dt| dt.to_rfc3339());
    Ok(SyncStatus {
        count: count.max(0) as u32,
        last_synced_at: last_synced_iso,
    })
}

/// Puts imported tasks into one task list.
pub(crate) struct TaskWriter<'a> {
    cache: &'a Cache,
    account: NextcloudAccount,
    app_password: String,
    list: TaskList,
    uids: HashSet<String>,
}

impl<'a> TaskWriter<'a> {
    pub(crate) fn new(list_id: &str, cache: &'a Cache) -> Result<Self, UnkaiError> {
        let list = cache
            .get_task_list(list_id)?
            .ok_or_else(|| UnkaiError::Other(format!("no cached task list with id '{list_id}'")))?
            .list;
        let nc_id = &list.nextcloud_account_id;
        let uids = cache.list_tasks_for_account(nc_id)?;
        Ok(Self {
            cache,
            account: load_nextcloud_account(cache, nc_id)?,
            app_password: credentials::get_nextcloud_password(nc_id)?,
            uids: uids.into_iter().map(|task| task.uid).collect(),
            list,
        })
    }

    /// Add a task, unless a list of the account has one with this UID.
    pub(crate) async fn write(&mut self, task: Task, ics: String) -> Result<Written, UnkaiError> {
        if self.uids.contains(&task.uid) {
            return Ok(Written::AlreadyThere);
        }
        let uid = task.uid.clone();
        let (account, list) = (&self.account, &self.list);
        let result = store_new_task(self.cache, account, &self.app_password, list, task, ics).await;
        let written = match result {
            Ok(_) => Written::New,
            // Not synced yet.
            Err(UnkaiError::AlreadyExists(_)) => Written::AlreadyThere,
            Err(e) => return Err(e),
        };
        self.uids.insert(uid);
        Ok(written)
    }
}
