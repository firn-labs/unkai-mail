//! The URI schemes that serve images to the webview: `contact-photo` and
//! `unkai-logo`.

use tauri::{AppHandle, Manager, UriSchemeContext};

use crate::registry::ProfileRegistry;
use crate::tray::logo_bytes_for;

// ── Custom URI scheme: contact photos ──────────────────────────
//
// Contact avatars are served via a custom `contact-photo://<id>`
// scheme so the webview can request them with a plain `<img src>`
// instead of round-tripping the bytes through the JSON IPC layer.
// JSON serialises a byte as one number (3–4 chars per byte), so
// shipping 200 photos that way turned the contacts list into tens
// of MB of IPC traffic. Going through a URI scheme:
//
// - the body is raw bytes — no encoding bloat
// - the browser caches per-URL, so scrolling a row off and back on
//   doesn't re-fetch
// - `loading="lazy"` on the `<img>` defers fetches for off-screen
//   rows, so opening a 1000-contact addressbook only pays for the
//   ~20 photos actually visible
//
// The path component of the URL is the contact's app-side id,
// percent-encoded by `convertFileSrc` on the JS side.
//
// Contacts come from servers and other people, so the bytes decide what a
// photo is, never the type stored with it. SVG and HTML could run script.
pub fn contact_photo_response(
    app: &AppHandle,
    webview_label: &str,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<std::borrow::Cow<'static, [u8]>> {
    use tauri::http::{HeaderValue, Response, StatusCode, header};

    let empty = |status: StatusCode| {
        let mut response = Response::new(std::borrow::Cow::Owned(Vec::new()));
        *response.status_mut() = status;
        response
    };
    let id = percent_decode(request.uri().path().trim_start_matches('/'));
    // Resolve the requesting webview's profile (#533): avatars come
    // out of that profile's cache, same as every command.
    let reg = app.state::<ProfileRegistry>();
    let handle = match reg.handle_for_label(webview_label) {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!("contact-photo request from unresolvable webview: {e}");
            return empty(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let bytes = match handle.ctx.cache.get_contact_photo(&id) {
        Ok(Some((_, bytes))) => bytes,
        Ok(None) => return empty(StatusCode::NOT_FOUND),
        Err(e) => {
            tracing::warn!("contact-photo lookup for '{id}' failed: {e}");
            return empty(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let Some(media_type) = unkai_core::image::media_type(&bytes) else {
        return empty(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    };
    let mut response = Response::new(std::borrow::Cow::Owned(bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(media_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // The bytes are immutable per (id, etag) — but we don't know the etag
    // here. A short cache window is enough to dedupe the burst of requests
    // that comes from scrolling.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    response
}

/// Minimal RFC 3986 percent-decoder. Avoids pulling in a dep just
/// to undo what `encodeURIComponent` did on the JS side. Unrecognised
/// `%xx` sequences are passed through verbatim.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Custom URI scheme handler for `unkai-logo://localhost/<style>`.
/// Used by the Settings picker to render preview tiles via plain
/// `<img src="unkai-logo://localhost/storm">` — same trick the
/// `contact-photo` scheme uses for avatars.  Unknown style →
/// storm fallback (matches the runtime behaviour, so the preview
/// can't deceive the user).
pub fn logo_protocol(
    _ctx: UriSchemeContext<'_, tauri::Wry>,
    request: tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<std::borrow::Cow<'static, [u8]>> {
    let style = request.uri().path().trim_start_matches('/').to_string();
    let bytes = logo_bytes_for(&style);
    tauri::http::Response::builder()
        .status(200)
        .header("Content-Type", "image/png")
        .header("Cache-Control", "private, max-age=300")
        // The scheme is its own origin as far as the webview is
        // concerned, and the window-icon compositor (#536) draws
        // this image onto a canvas it must read back — without
        // CORS approval (paired with `crossOrigin="anonymous"` on
        // the loading <img>), the canvas is tainted and
        // `toBlob()` throws.  Logo art is not sensitive.
        .header("Access-Control-Allow-Origin", "*")
        .body(std::borrow::Cow::Borrowed(bytes))
        .expect("build logo response")
}
