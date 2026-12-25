//! The settings files: one JSON object each.

use std::io::Write;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use unkai_core::UnkaiError;

/// `None` if the file doesn't exist.
pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, UnkaiError> {
    let data = match std::fs::read_to_string(path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed("read", path, e)),
    };
    serde_json::from_str(&data)
        .map(Some)
        .map_err(|e| failed("parse", path, e))
}

/// Replace the file in one step.  After a crash there is either the old
/// or the new version, never half of one: the app can't start with a
/// broken `profiles.json`.
pub(crate) fn save(path: &Path, value: &impl Serialize) -> Result<(), UnkaiError> {
    let json = serde_json::to_string_pretty(value).map_err(|e| failed("serialise", path, e))?;
    write_atomically(path, json.as_bytes()).map_err(|e| failed("write", path, e))
}

fn write_atomically(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Keep a link that the user made, for example to a synced folder.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut temp = target.clone().into_os_string();
    temp.push(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = std::fs::File::create(&temp)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temp, &target));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

fn failed(action: &str, path: &Path, e: impl std::fmt::Display) -> UnkaiError {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    UnkaiError::Storage(format!("{action} {name}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_replace_the_file_and_leave_nothing_behind() {
        // Test-only scratch space, unpredictable and without secrets.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("unkai-json-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");
        assert_eq!(load::<Vec<u32>>(&path).unwrap(), None);
        save(&path, &vec![1, 2, 3]).unwrap();
        save(&path, &vec![4]).unwrap();
        assert_eq!(load(&path).unwrap(), Some(vec![4]));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        std::fs::write(&path, "[1,").unwrap();
        let error = load::<Vec<u32>>(&path).unwrap_err().to_string();
        assert!(error.contains("settings.json"), "{error}");

        // A directory in the way: the write fails and cleans up.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        save(&path, &vec![5]).unwrap_err();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
