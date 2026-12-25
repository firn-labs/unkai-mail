//! Files that can't be read are renamed and not replaced, so nothing is
//! lost for good.  Everything about their names is here.

use std::path::{Path, PathBuf};

const MARK: &str = ".unreadable-";

/// The name `path` gets when it is set aside now.
pub(crate) fn name_for(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(
        "{MARK}{}",
        chrono::Utc::now().format("%Y%m%d-%H%M%S%3f")
    ));
    PathBuf::from(name)
}

/// Everything that was ever set aside for `path`.
pub fn copies(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let prefix = format!("{name}{MARK}");
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix))
        })
        .collect();
    found.sort();
    found
}
