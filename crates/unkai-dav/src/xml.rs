//! Tiny shared helpers for reading WebDAV multistatus XML.
//!
//! # Why ignore namespaces
//!
//! Different servers emit different prefixes for the same elements:
//! one server gives us `<d:multistatus>`, the next `<multistatus>`,
//! a third `<D:multistatus>`. The element's *local name* is what
//! actually identifies it. We strip the prefix and match on that —
//! lossy on paper, robust in practice.
//!
//! # Why event-driven, not serde
//!
//! `quick-xml`'s serde adapter doesn't handle XML namespaces or the
//! mixed-content propstat shape cleanly. The event reader does, and
//! these documents are small enough that walking them by hand is
//! fewer lines than coaxing serde into the right struct layout.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use unkai_core::UnkaiError;

/// Local name of an element start tag, with any namespace prefix
/// stripped. `<d:href>` → `"href"`. Lower-cased for case-insensitive
/// matching, since some servers shout `<DAV:>` prefixes.
pub fn local_name(start: &BytesStart<'_>) -> String {
    let name = start.name();
    let bytes = name.as_ref();
    let local = match bytes.split_once(':') {
        Some((_, local)) => local,
        None => bytes,
    };
    local.to_ascii_lowercase()
}

/// Local name of an end tag, same stripping rules as `local_name`.
pub fn local_name_end(end: &quick_xml::events::BytesEnd<'_>) -> String {
    let name_owned = end.name();
    let bytes = name_owned.as_ref();
    let local = match bytes.split_once(':') {
        Some((_, local)) => local,
        None => bytes,
    };
    local.to_ascii_lowercase()
}

/// Read accumulated text content until the matching end tag for
/// `start_local`. Returns the raw concatenated text — caller decides
/// whether to trim. Handles CDATA, entity/character references, and
/// entity-decoded text.
///
/// Used for leaf elements like `<displayname>foo</displayname>`.
///
/// # Why the `GeneralRef` arm is load-bearing (#479)
///
/// Since quick-xml 0.37, entity and character references inside text
/// (`&#13;`, `&quot;`, `&amp;`, …) are no longer folded into the
/// surrounding `Event::Text` — they arrive as their own
/// `Event::GeneralRef` events. Sabre/Nextcloud encodes the CR of every
/// CRLF line ending inside `<address-data>` / `<calendar-data>` as
/// `&#13;`, so dropping these events silently deletes every line break
/// of every fetched vCard/iCalendar body and the downstream parsers
/// reject the whole record. The readers must also run with text
/// trimming *disabled* (see the sync parsers) — with trimming on, the
/// text fragments *between* two references lose their leading/trailing
/// whitespace, which destroys the `\n` half of the CRLF and the
/// leading space of folded continuation lines.
pub fn read_text_until(
    reader: &mut Reader<&[u8]>,
    start_local: &str,
) -> Result<String, quick_xml::Error> {
    let mut buf = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Text(t)) => buf.push_str(&t.xml10_content()),
            Ok(Event::CData(c)) => buf.push_str(&c),
            Ok(Event::GeneralRef(r)) => push_general_ref(&mut buf, &r)?,
            Ok(Event::End(end)) => {
                let bytes = end.name();
                let name_bytes = bytes.as_ref();
                let local = match name_bytes.split_once(':') {
                    Some((_, local)) => local,
                    None => name_bytes,
                };
                if local.eq_ignore_ascii_case(start_local) {
                    return Ok(buf);
                }
            }
            Ok(Event::Eof) => return Ok(buf),
            Err(e) => return Err(e),
            _ => {}
        }
    }
}

/// Resolve one entity / character reference event into its literal
/// character(s) and append it to `buf`.
///
/// Numeric character references (`&#13;`, `&#x0D;`) resolve to their
/// code point; the five XML predefined entities resolve to their
/// literal. Anything else (an undeclared custom entity — servers we
/// talk to never emit these) is preserved verbatim in `&name;` form so
/// no data is silently lost.
fn push_general_ref(
    buf: &mut String,
    r: &quick_xml::events::BytesRef<'_>,
) -> Result<(), quick_xml::Error> {
    if let Some(ch) = r.resolve_char_ref()? {
        buf.push(ch);
        return Ok(());
    }
    match &**r {
        "lt" => buf.push('<'),
        "gt" => buf.push('>'),
        "amp" => buf.push('&'),
        "apos" => buf.push('\''),
        "quot" => buf.push('"'),
        other => {
            buf.push('&');
            buf.push_str(other);
            buf.push(';');
        }
    }
    Ok(())
}

/// Read the text of a *scalar* leaf element (an href, etag, status
/// line, sync token, display name, …) and trim surrounding
/// whitespace. Sibling of [`read_text_until`] for the values where
/// incidental XML pretty-printing padding is never meaningful —
/// content elements (`address-data`) keep the raw form, where interior
/// whitespace IS data.
pub fn read_scalar_until(
    reader: &mut Reader<&[u8]>,
    start_local: &str,
) -> Result<String, quick_xml::Error> {
    Ok(read_text_until(reader, start_local)?.trim().to_string())
}

/// Skip past a subtree, consuming events until the matching close tag.
/// Used to drop branches we don't care about (e.g. unknown propstats).
pub fn skip_subtree(reader: &mut Reader<&[u8]>, start_local: &str) -> Result<(), quick_xml::Error> {
    let mut depth = 1;
    loop {
        match reader.read_event() {
            Ok(Event::Start(s)) if local_name(&s) == start_local => {
                depth += 1;
            }
            Ok(Event::End(e)) => {
                let bytes = e.name();
                let name_bytes = bytes.as_ref();
                let local = match name_bytes.split_once(':') {
                    Some((_, local)) => local,
                    None => name_bytes,
                };
                if local.eq_ignore_ascii_case(start_local) {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
            }
            Ok(Event::Eof) => return Ok(()),
            Err(e) => return Err(e),
            _ => {}
        }
    }
}

/// True if the element `parent` contains one of `names`, at any depth.
/// Reads up to the end of `parent`.
pub fn contains_any(
    reader: &mut Reader<&[u8]>,
    parent: &str,
    names: &[&str],
) -> Result<bool, quick_xml::Error> {
    let mut found = false;
    loop {
        match reader.read_event()? {
            Event::Empty(e) | Event::Start(e) => found |= names.contains(&local_name(&e).as_str()),
            Event::End(e) if local_name_end(&e) == parent => return Ok(found),
            Event::Eof => return Ok(found),
            _ => {}
        }
    }
}

/// The `name` attributes of everything in `parent`, such as
/// `<comp name="VEVENT"/>`. Reads up to the end of `parent`.
pub fn read_names(
    reader: &mut Reader<&[u8]>,
    parent: &str,
) -> Result<Vec<String>, quick_xml::Error> {
    let mut names = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Empty(e) | Event::Start(e) => {
                for attr in e.attributes().flatten() {
                    let key = attr.key.as_ref();
                    if key == "name" || key.ends_with(":name") {
                        names.push(attr.value.to_string());
                    }
                }
            }
            Event::End(e) if local_name_end(&e) == parent => return Ok(names),
            Event::Eof => return Ok(names),
            _ => {}
        }
    }
}

/// A whole multistatus answer (RFC 4918 §13).
#[derive(Debug)]
pub struct Multistatus<T> {
    pub responses: Vec<DavResponse<T>>,
    /// Only the answer to a `sync-collection` has one.
    pub sync_token: Option<String>,
}

/// What the server says about one resource.
#[derive(Debug, Default)]
pub struct DavResponse<T> {
    /// As the server wrote it, mostly a path without the origin.
    pub href: String,
    /// The HTTP status of the resource. Servers may give it only for the
    /// properties; then it is the one of the last group.
    pub status: Option<u16>,
    pub props: T,
}

/// Read a multistatus answer. `read_prop` gets every property with its
/// lower-case name, and reads the ones it knows into `T`, up to their end.
/// For the others it returns `false`.
///
/// Anything but a complete multistatus is an error. Otherwise the page of
/// a proxy, or an answer that was cut off, would look like an empty folder.
pub fn read_multistatus<T: Default>(
    xml: &str,
    mut read_prop: impl FnMut(&mut T, &str, &mut Reader<&[u8]>) -> Result<bool, quick_xml::Error>,
) -> Result<Multistatus<T>, UnkaiError> {
    let broken = |e: quick_xml::Error| UnkaiError::Protocol(format!("DAV XML: {e}"));
    // No trimming: line breaks inside a body are data (#479).
    let mut reader = Reader::from_str(xml);
    let mut out = Multistatus {
        responses: Vec::new(),
        sync_token: None,
    };
    let mut started = false;
    loop {
        match reader.read_event().map_err(broken)? {
            Event::Empty(e) if local_name(&e) == "multistatus" => return Ok(out),
            Event::Start(e) => match local_name(&e).as_str() {
                "multistatus" => started = true,
                "response" if started => {
                    let response = read_response(&mut reader, &mut read_prop).map_err(broken)?;
                    out.responses.extend(response);
                }
                "sync-token" if started => {
                    let token = read_scalar_until(&mut reader, "sync-token").map_err(broken)?;
                    out.sync_token = Some(token).filter(|t| !t.is_empty());
                }
                other if started => skip_subtree(&mut reader, other).map_err(broken)?,
                _ => {}
            },
            Event::End(e) if local_name_end(&e) == "multistatus" => return Ok(out),
            Event::Eof => {
                return Err(UnkaiError::Protocol(
                    "the server's answer is not a complete WebDAV listing".into(),
                ));
            }
            _ => {}
        }
    }
}

/// `None` for a response that names no resource.
fn read_response<T: Default>(
    reader: &mut Reader<&[u8]>,
    read_prop: &mut impl FnMut(&mut T, &str, &mut Reader<&[u8]>) -> Result<bool, quick_xml::Error>,
) -> Result<Option<DavResponse<T>>, quick_xml::Error> {
    let mut out = DavResponse::<T>::default();
    let mut own_status = None;
    let mut in_propstat = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) => match local_name(&e).as_str() {
                "propstat" => in_propstat = true,
                "prop" => {}
                "href" => out.href = read_scalar_until(reader, "href")?,
                "status" => {
                    // `HTTP/1.1 200 OK`
                    let line = read_scalar_until(reader, "status")?;
                    let code = line.split_whitespace().nth(1).and_then(|c| c.parse().ok());
                    if in_propstat {
                        out.status = code;
                    } else {
                        own_status = code;
                    }
                }
                name => {
                    if !read_prop(&mut out.props, name, reader)? {
                        skip_subtree(reader, name)?;
                    }
                }
            },
            Event::End(e) => match local_name_end(&e).as_str() {
                "propstat" => in_propstat = false,
                "response" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    out.status = own_status.or(out.status);
    Ok((!out.href.is_empty()).then_some(out))
}

/// Escape text for an element we send.
pub fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
