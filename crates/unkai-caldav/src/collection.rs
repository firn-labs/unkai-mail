//! What the calendar and the task list discovery read the same way from
//! a collection's properties.

use quick_xml::Reader;
use quick_xml::events::Event;

use unkai_dav::xml::{local_name, local_name_end};

/// Collections Nextcloud lists next to the calendars, but which aren't
/// any:
///   - `inbox` / `outbox`: CalDAV scheduling endpoints
///   - `trashbin`: the server-side trash (415 on sync-collection)
///   - `z-app-generated--…`: birthday feeds etc.
pub(crate) fn is_pseudo_collection(name: &str) -> bool {
    matches!(name, "inbox" | "outbox" | "trashbin") || name.starts_with("z-app-generated")
}

/// Read a `current-user-privilege-set` (RFC 3744 §5.4) up to its end.
/// True if the user can add and change objects. `write-properties` is
/// not enough: it only allows a new name or colour, and servers grant it
/// on calendars they fill themselves.
pub(crate) fn read_can_write(reader: &mut Reader<&[u8]>) -> Result<bool, quick_xml::Error> {
    let mut can_write = false;
    loop {
        match reader.read_event()? {
            Event::Empty(e) | Event::Start(e) => {
                can_write |= matches!(local_name(&e).as_str(), "write" | "write-content" | "all");
            }
            Event::End(e) if local_name_end(&e) == "current-user-privilege-set" => break,
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(can_write)
}

/// Read a `supported-calendar-component-set` (RFC 4791 §5.2.3) up to its
/// end. True if it names `component`, such as `VEVENT`; some servers
/// write it in lower case. A collection that names nothing, or doesn't
/// have this property, accepts everything.
pub(crate) fn read_accepts(
    reader: &mut Reader<&[u8]>,
    component: &str,
) -> Result<bool, quick_xml::Error> {
    let mut accepts = false;
    let mut named = false;
    loop {
        match reader.read_event()? {
            Event::Empty(e) | Event::Start(e) if local_name(&e) == "comp" => {
                for attr in e.attributes().flatten() {
                    let key = attr.key.as_ref();
                    if key == "name" || key.ends_with(":name") {
                        named = true;
                        accepts |= attr.value.eq_ignore_ascii_case(component);
                    }
                }
            }
            Event::End(e) if local_name_end(&e) == "supported-calendar-component-set" => break,
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(accepts || !named)
}
