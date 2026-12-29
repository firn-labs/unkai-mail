//! The `#[tauri::command]` shims: each takes the state it needs from
//! Tauri and hands over to `unkai-commands`.
//!
//! The modules are the ones of `ui/src/lib/api/`, so a command is found
//! under the same name on both sides.

pub mod accounts;
pub mod archives;
pub mod calendar;
pub mod compose;
pub mod contacts;
pub mod crypto;
pub mod mail;
pub mod nextcloud;
pub mod notes;
pub mod profiles;
pub mod settings;
pub mod system;
pub mod talk;
pub mod tasks;
pub mod updates;

use tauri::ipc::Response;

/// File contents for the webview as they are, not as JSON.  Nothing at
/// all stands for "there is none".
pub fn raw(bytes: Vec<u8>) -> Response {
    Response::new(bytes)
}
