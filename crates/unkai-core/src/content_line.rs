//! The text format that iCalendar (RFC 5545 §3.1) and vCard (RFC 6350
//! §3) share: folded `NAME;PARAM=value:value` lines, and components
//! between `BEGIN` and `END`.
//!
//! The text comes from servers, attachments and other people's exports,
//! so reading never fails as a whole: a line that makes no sense is left
//! out, and everything around it stays.  Reading takes linear time.

use std::borrow::Cow;
use std::fmt;

/// Real files use three levels.  Deeper ones are ignored, because giving
/// back a component takes as much stack as it has levels.
const MAX_DEPTH: usize = 16;

/// Longest physical line, in bytes.
const MAX_LINE: usize = 75;

/// One property, unfolded but with the escaping still in its value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Property {
    /// In upper case and without the group.
    pub name: String,
    /// `item1` in `item1.EMAIL`: links properties of a vCard.
    pub group: Option<String>,
    /// Names in upper case, and values without quotes.
    pub params: Vec<(String, Vec<String>)>,
    pub value: String,
}

impl Property {
    /// `None` if this isn't a property.
    pub fn parse(line: &str) -> Option<Self> {
        let (head, value) = split_head(line)?;
        let mut parts = split_outside_quotes(head, ';').into_iter();
        let name = parts.next()?.trim();
        let (group, name) = match name.rsplit_once('.') {
            Some((group, name)) => (Some(group.to_string()), name),
            None => (None, name),
        };
        let is_name_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if name.is_empty() || !name.chars().all(is_name_char) {
            return None;
        }
        let params = parts
            .map(|param| match param.split_once('=') {
                Some((name, values)) => (
                    name.trim().to_ascii_uppercase(),
                    split_outside_quotes(values, ',')
                        .into_iter()
                        .map(|v| v.trim().trim_matches('"').to_string())
                        .collect(),
                ),
                // vCard 2.1 writes `TEL;HOME:` for `TEL;TYPE=HOME:`.
                None => ("TYPE".into(), vec![param.trim().to_string()]),
            })
            .collect();
        Some(Self {
            name: name.to_ascii_uppercase(),
            group,
            params,
            value: value.to_string(),
        })
    }

    /// The first value of a parameter.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.param_values(name).next()
    }

    /// All values of a parameter, which can be there several times.
    pub fn param_values(&self, name: &str) -> impl Iterator<Item = &str> {
        self.params
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .flat_map(|(_, values)| values.iter().map(String::as_str))
    }
}

/// The line again, not folded.
impl fmt::Display for Property {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(group) = &self.group {
            write!(f, "{group}.")?;
        }
        f.write_str(&self.name)?;
        for (name, values) in &self.params {
            let values: Vec<_> = values.iter().map(|v| param_value(v)).collect();
            write!(f, ";{name}={}", values.join(","))?;
        }
        write!(f, ":{}", self.value)
    }
}

/// What is between a `BEGIN` and its `END`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Component {
    /// In upper case.
    pub name: String,
    pub properties: Vec<Property>,
    pub components: Vec<Component>,
}

impl Component {
    /// The components in this one with this name.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Component> {
        self.components.iter().filter(move |c| c.name == name)
    }

    pub fn property(&self, name: &str) -> Option<&Property> {
        self.properties.iter().find(|p| p.name == name)
    }
}

/// Read all components of a text.
///
/// If the text ends too early, the last component is incomplete and left
/// out.  What it contains completely is kept, such as the events of a
/// calendar without its last line.
pub fn parse(text: &str) -> Vec<Component> {
    let mut done = Vec::new();
    let mut open: Vec<Component> = Vec::new();
    // How many levels below the deepest one we keep.
    let mut skipped = 0_usize;
    for line in lines(text) {
        let Some(property) = Property::parse(&line) else {
            if !line.trim().is_empty() {
                tracing::debug!("left out a line that is no property");
            }
            continue;
        };
        match property.name.as_str() {
            "BEGIN" if open.len() >= MAX_DEPTH => skipped += 1,
            "BEGIN" => open.push(Component {
                name: property.value.trim().to_ascii_uppercase(),
                ..Default::default()
            }),
            "END" if skipped > 0 => skipped -= 1,
            "END" => {
                let name = property.value.trim();
                // An END without a BEGIN means nothing.
                let Some(at) = open.iter().rposition(|c| c.name.eq_ignore_ascii_case(name)) else {
                    continue;
                };
                // Whatever is still open in it has no END.
                open.truncate(at + 1);
                let component = open.pop().expect("`at` is in the list");
                match open.last_mut() {
                    Some(parent) => parent.components.push(component),
                    None => done.push(component),
                }
            }
            _ if skipped > 0 => {}
            _ => {
                if let Some(component) = open.last_mut() {
                    component.properties.push(property);
                }
            }
        }
    }
    done.extend(
        open.into_iter()
            .next()
            .filter(|component| !component.components.is_empty()),
    );
    done
}

/// The lines of a text as they were before folding.
pub fn lines(text: &str) -> impl Iterator<Item = Cow<'_, str>> {
    let mut physical = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .peekable();
    std::iter::from_fn(move || {
        let mut line = Cow::Borrowed(physical.next()?);
        while let Some(more) = physical.next_if(|next| next.starts_with([' ', '\t'])) {
            line.to_mut().push_str(&more[1..]);
        }
        Some(line)
    })
}

/// Fold a line at 75 bytes and make it one line: values come from other
/// people, and must not start a new one.
pub fn fold(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + line.len() / 24);
    let mut len = 0;
    for c in line.chars() {
        let c = if matches!(c, '\r' | '\n') { ' ' } else { c };
        // Never inside a character: half of one isn't valid text.
        if len + c.len_utf8() > MAX_LINE {
            out.push_str("\r\n ");
            len = 1;
        }
        out.push(c);
        len += c.len_utf8();
    }
    out
}

/// Fold lines and put them together to a text.
pub fn join<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(&fold(line.as_ref()));
        out.push_str("\r\n");
    }
    out
}

/// Escape text for a property value.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            // Part of a line ending.
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Undo [`escape`].  Anything else after a backslash stays as it is, so
/// that no text is lost on malformed input.
pub fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(c @ ('\\' | ',' | ';')) => out.push(c),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

/// Split a list or a structured value, still escaped.  Escaped
/// separators belong to the text.  Returns at least one part.
pub fn split_value<'a>(value: &'a str, separators: &[char]) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let (mut start, mut escaped) = (0, false);
    for (at, c) in value.char_indices() {
        if !escaped && separators.contains(&c) {
            parts.push(&value[start..at]);
            start = at + c.len_utf8();
        }
        escaped = c == '\\' && !escaped;
    }
    parts.push(&value[start..]);
    parts
}

/// A parameter value.  Names come from contacts and other people's
/// events, so they may contain what separates parameters.
pub fn param_value(value: &str) -> String {
    let clean: String = value
        .chars()
        .filter(|c| *c != '"')
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.contains([',', ';', ':']) {
        format!("\"{clean}\"")
    } else {
        clean
    }
}

/// The name of a property line, with its group.
pub fn name_of(line: &str) -> &str {
    line.split([';', ':']).next().unwrap_or_default().trim()
}

/// Split a line into its name with parameters, and its value.
pub fn split_head(line: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    let at = line.bytes().position(|b| {
        in_quotes ^= b == b'"';
        b == b':' && !in_quotes
    });
    // Without a closing quote it can't be told where the value begins.
    let at = at.or_else(|| line.find(':'))?;
    Some((&line[..at], &line[at + 1..]))
}

/// The name and the parameters of the first part of [`split_head`].
pub fn split_params(head: &str) -> Vec<&str> {
    split_outside_quotes(head, ';')
}

/// Set a parameter of a property line, or remove it with `None`.
/// `value` is written as it is, see [`param_value`].
pub fn with_param(line: &str, name: &str, value: Option<&str>) -> String {
    let Some((head, tail)) = split_head(line) else {
        return line.to_string();
    };
    let mut params = split_params(head);
    params.retain(|param| {
        !param
            .split_once('=')
            .is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case(name))
    });
    let new = value
        .filter(|v| !v.is_empty())
        .map(|v| format!("{name}={v}"));
    params.extend(new.as_deref());
    format!("{}:{tail}", params.join(";"))
}

fn split_outside_quotes(text: &str, separator: char) -> Vec<&str> {
    let mut in_quotes = false;
    text.split(|c| {
        in_quotes ^= c == '"';
        c == separator && !in_quotes
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_becomes_its_line_again() {
        for line in [
            "item1.TEL;TYPE=HOME,pref:+49 1",
            "ATTENDEE;CN=\"Doe, Jane\";ROLE=CHAIR:mailto:jane@example.com",
            "NOTE:a\\, b",
        ] {
            assert_eq!(Property::parse(line).unwrap().to_string(), line);
        }
        let old = Property::parse("tel;home;cell:1").unwrap();
        assert_eq!(old.to_string(), "TEL;TYPE=home;TYPE=cell:1");
    }

    #[test]
    fn reads_properties() {
        let p = Property::parse(
            r#"item1.attendee;CN="Doe, Jane; Dr.";type=home,pref;WORK:mailto:a@example.com"#,
        )
        .unwrap();
        assert_eq!(p.name, "ATTENDEE");
        assert_eq!(p.group.as_deref(), Some("item1"));
        assert_eq!(p.param("cn"), Some("Doe, Jane; Dr."));
        let types: Vec<_> = p.param_values("TYPE").collect();
        assert_eq!(types, ["home", "pref", "WORK"]);
        assert_eq!(p.value, "mailto:a@example.com");
        for bad in ["", "no colon", ":value", "two words:x", ";A=b:c"] {
            assert_eq!(Property::parse(bad), None, "{bad:?}");
        }
        let unclosed = Property::parse(r#"ORGANIZER;CN="Jane:mailto:a@example.com"#).unwrap();
        assert_eq!(unclosed.value, "mailto:a@example.com");
    }

    #[test]
    fn keeps_spaces_where_a_line_was_folded() {
        let text = "A:one \r\n two\r\nB:three\n\t four\r\n";
        let lines: Vec<_> = lines(text).collect();
        assert_eq!(lines, ["A:one two", "B:three four", ""]);
    }

    #[test]
    fn folds_and_unfolds_any_text() {
        for text in ["ä".repeat(200), "a b ".repeat(60), "x".repeat(75)] {
            let folded = fold(&text);
            assert!(folded.split("\r\n").all(|line| line.len() <= 75));
            assert_eq!(lines(&folded).collect::<Vec<_>>(), [text]);
        }
        assert_eq!(fold("a\r\nB:c"), "a  B:c");
    }

    #[test]
    fn a_bad_line_costs_nothing_else() {
        let text = "junk\r\nBEGIN:VCALENDAR\r\nX-THING\r\n\r\nBEGIN:X-OTHER\r\nA:b\r\nEND:X-OTHER\r\n\
                    END:VTODO\r\nBEGIN:vevent\r\nUID:1\r\n=?:\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let found = parse(text);
        assert_eq!(found.len(), 1);
        let names: Vec<_> = found[0].components.iter().map(|c| &c.name).collect();
        assert_eq!(names, ["X-OTHER", "VEVENT"]);
        let event = found[0].all("VEVENT").next().unwrap();
        assert_eq!(event.property("UID").unwrap().value, "1");
        assert_eq!(event.properties.len(), 1);
    }

    #[test]
    fn keeps_what_is_complete_in_a_cut_off_text() {
        let text = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nEND:VEVENT\nBEGIN:VEVENT\nUID:2\n";
        let found = parse(text);
        assert_eq!(found[0].components.len(), 1);
        assert_eq!(parse("BEGIN:VCARD\nFN:Jane\n"), []);
    }

    #[test]
    fn escapes_and_splits() {
        let text = "a\\b;c,d\ne";
        assert_eq!(unescape(&escape(text)), text);
        assert_eq!(unescape(r"C:\temp\"), r"C:\temp\");
        assert_eq!(split_value(r"a\,b,c\\,", &[',']), [r"a\,b", r"c\\", ""]);
    }

    #[test]
    fn sets_parameters() {
        let line = r#"TEL;CN="a;TYPE=b";type=home:+49"#;
        assert_eq!(
            with_param(line, "TYPE", Some("work")),
            r#"TEL;CN="a;TYPE=b";TYPE=work:+49"#
        );
        assert_eq!(with_param(line, "TYPE", None), r#"TEL;CN="a;TYPE=b":+49"#);
    }

    #[test]
    fn huge_input_is_no_problem() {
        let n = 200_000;
        for text in [
            "BEGIN:A\n".repeat(n),
            "END:A\n".repeat(n),
            format!("BEGIN:A\nX:{}END:A\n", "\n y".repeat(n)),
            format!("A;{}:b", "B=\"c\";".repeat(n)),
            format!("A;B={}", "\"".repeat(n + 1)),
            "\\,".repeat(n),
        ] {
            let started = std::time::Instant::now();
            parse(&text);
            unescape(&text);
            split_value(&text, &[',']);
            assert!(started.elapsed().as_secs() < 5);
        }
    }
}
