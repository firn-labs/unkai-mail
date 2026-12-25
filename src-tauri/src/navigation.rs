//! Keeps websites out of the app's own windows.
//!
//! The web UI already sends every link to the browser (`links.ts`).  If
//! one slips through, the website would replace the app and could imitate
//! it.  So the shell refuses to go anywhere but the app itself.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, Url};

/// Popouts that show a page of the user's Nextcloud on purpose, by the
/// start of their label (`openExternalPopout`).
const EXTERNAL_POPOUTS: [&str; 3] = ["att-", "form-", "share-"];

/// Embedded maps.  Some platforms ask for frames as well.
const EMBEDDED_HOST: &str = "www.openstreetmap.org";

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("navigation")
        .on_navigation(|webview, url| {
            let dev_url = if cfg!(dev) {
                webview.config().build.dev_url.as_ref()
            } else {
                None
            };
            let allowed = is_allowed(webview.label(), url, dev_url);
            if !allowed {
                tracing::warn!(
                    "blocked a {} link that would have replaced the app",
                    url.scheme()
                );
            }
            allowed
        })
        .build()
}

fn is_allowed(label: &str, url: &Url, dev_url: Option<&Url>) -> bool {
    if EXTERNAL_POPOUTS
        .iter()
        .any(|prefix| label.starts_with(prefix))
    {
        return true;
    }
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => {
            matches!(url.host_str(), Some("tauri.localhost" | EMBEDDED_HOST))
                || dev_url.is_some_and(|dev| dev.origin() == url.origin())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(label: &str, url: &str) -> bool {
        let dev = Url::parse("http://localhost:5173").unwrap();
        is_allowed(label, &Url::parse(url).unwrap(), Some(&dev))
    }

    #[test]
    fn app_windows_only_show_the_app() {
        for url in [
            "tauri://localhost/index.html?view=mail",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
            "http://localhost:5173/index.html?view=compose",
            "about:blank",
            "about:srcdoc",
            "https://www.openstreetmap.org/export/embed.html?bbox=1",
        ] {
            assert!(allowed("main", url), "{url}");
        }
        for url in [
            "https://example.org/",
            "https://tauri.localhost.example.org/",
            "http://localhost:8080/",
            "https://openstreetmap.org.example.org/",
            "file:///etc/passwd",
            "data:text/html,hi",
        ] {
            assert!(!allowed("main", url), "{url}");
            assert!(!allowed("mail-0123", url), "{url}");
        }
    }

    #[test]
    fn external_popouts_may_go_anywhere() {
        assert!(allowed("att-0123", "https://cloud.example.org/login"));
        assert!(!allowed("mail-att-0123", "https://cloud.example.org/"));
    }

    #[test]
    fn the_dev_server_is_not_allowed_in_a_release() {
        let url = Url::parse("http://localhost:5173/").unwrap();
        assert!(!is_allowed("main", &url, None));
    }
}
