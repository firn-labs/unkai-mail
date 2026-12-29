//! Native file dialogs (#477), used by the commands.

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;
use unkai_core::UnkaiError;

// ── Native file dialogs (#477) ──────────────────────────────────
//
// The dialog and the file IO it gates both live on the Rust side.
// The webview can only trigger purpose-specific flows (save this
// attachment, export/import the settings bundle) — a compromised
// webview gets "ask the user for a location", never arbitrary
// file read/write.  If it has to name the file again later, see
// `granted_paths`.  The callback-based plugin API is bridged to
// async via a oneshot channel; the `blocking_*` variants would
// pin a runtime worker thread for as long as the dialog is open.

/// Open the native "Save As" dialog. Resolves to `None` when the
/// user cancels.
pub async fn pick_save_path(
    app: &AppHandle,
    title: &str,
    default_file_name: &str,
    filter: Option<(&str, &[&str])>,
) -> Result<Option<std::path::PathBuf>, UnkaiError> {
    let mut builder = app
        .dialog()
        .file()
        .set_title(title)
        .set_file_name(default_file_name);
    if let Some((name, extensions)) = filter {
        builder = builder.add_filter(name, extensions);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    builder.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    resolve_picked_path(rx).await
}

/// Open the native single-file picker. Resolves to `None` when the
/// user cancels.
pub async fn pick_open_path(
    app: &AppHandle,
    title: &str,
    filter: (&str, &[&str]),
) -> Result<Option<std::path::PathBuf>, UnkaiError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .add_filter(filter.0, filter.1)
        .pick_file(move |picked| {
            let _ = tx.send(picked);
        });
    resolve_picked_path(rx).await
}

/// Await a dialog callback and turn its `FilePath` into a plain
/// `PathBuf`.  The `Url` variant only occurs on mobile platforms,
/// so `into_path` can't fail on our desktop targets — but map the
/// error anyway rather than unwrap.
async fn resolve_picked_path(
    rx: tokio::sync::oneshot::Receiver<Option<tauri_plugin_dialog::FilePath>>,
) -> Result<Option<std::path::PathBuf>, UnkaiError> {
    let picked = rx
        .await
        .map_err(|e| UnkaiError::Other(format!("file dialog closed unexpectedly: {e}")))?;
    match picked {
        Some(file_path) => file_path
            .into_path()
            .map(Some)
            .map_err(|e| UnkaiError::Other(format!("unsupported file location: {e}"))),
        None => Ok(None),
    }
}
