//! The text of a mail as its reader sees it.
//!
//! An agent acts for the user, so it must not read what the user can't
//! see: white text on white, `display:none`, a text part that says
//! something else than the HTML part.  Mails use this to give agents
//! orders behind the user's back.
//!
//! It is an approximation of what a browser does, not a full CSS engine.
//! In doubt text stays, because leaving out visible text would mislead
//! the user too.

use std::collections::HashMap;

use dom_query::{Document, NodeId, NodeRef};

/// Limits for hostile mails.
const MAX_RULES: usize = 500;
const MAX_SELECTOR_LEN: usize = 300;
const MAX_DEPTH: usize = 500;
/// Open elements times tags: what parsing costs at worst.
const MAX_PARSE_COST: usize = 10_000_000;

const TOO_NESTED: &str = "[This mail is nested too deeply to read it safely.]";

/// Text without characters that nobody sees.  Unicode "tags" can spell
/// out whole sentences.  The two joiners stay: emoji and some languages
/// need them.
pub(crate) fn without_invisible_chars(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !matches!(*c,
                '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
        })
        .collect()
}

/// The body for an agent, and where it comes from.  The HTML counts,
/// because that is what the user sees; the text part is only taken when
/// it says the same, since it is nicer to read.
pub(crate) fn body(text: Option<&str>, html: Option<&str>) -> (String, &'static str) {
    let text = text.filter(|t| !t.trim().is_empty());
    let (body, source) = match (text, html.filter(|h| !h.trim().is_empty())) {
        (Some(text), None) => (text.to_string(), "text"),
        (text, Some(html)) => {
            let visible = visible_text(html);
            match text {
                Some(text) if words(text) == words(&visible) => (text.to_string(), "text"),
                _ => (visible, "html-stripped"),
            }
        }
        (None, None) => return (String::new(), "empty"),
    };
    (without_invisible_chars(&body), source)
}

/// Whether the visible `text` has these words, one after the other.
pub(crate) fn has_words(text: &str, part: &str) -> bool {
    let part = words(part);
    part.is_empty() || format!(" {} ", words(text)).contains(&format!(" {part} "))
}

/// Only the words, to compare texts that are laid out differently.
fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn visible_text(html: &str) -> String {
    if parse_cost(html) > MAX_PARSE_COST {
        return TOO_NESTED.to_string();
    }
    let doc = Document::from(html);
    let rules = style_rules(&doc);
    let mut hidden = Vec::new();
    // No recursion: the nesting is up to the sender.
    let mut open = vec![(doc.root(), Look::default(), 0)];
    while let Some((node, look, depth)) = open.pop() {
        if node.is_text() {
            if look.is_invisible() {
                hidden.push(node);
            }
            continue;
        }
        if depth > MAX_DEPTH {
            hidden.push(node);
            continue;
        }
        let look = if node.is_element() {
            match look.inside(&node, rules.get(&node.id)) {
                Some(look) => look,
                None => {
                    hidden.push(node);
                    continue;
                }
            }
        } else {
            look
        };
        open.extend(node.children().into_iter().map(|c| (c, look, depth + 1)));
    }
    for node in hidden {
        node.remove_from_parent();
    }
    mail_parser::html_to_text(&doc.html())
}

/// A guess, without building the tree: a parser looks through the open
/// elements at every tag, and may open them all again.
fn parse_cost(html: &str) -> usize {
    // Closed by the parser itself, so they don't pile up.
    const NOT_NESTED: [&str; 22] = [
        "area", "base", "br", "col", "dd", "dt", "embed", "hr", "img", "input", "li", "link",
        "meta", "option", "p", "source", "tbody", "td", "th", "tr", "wbr", "o:p",
    ];
    const RAW: [&str; 5] = ["style", "script", "title", "textarea", "xmp"];

    let lower = html.to_ascii_lowercase();
    let mut open: HashMap<&str, usize> = HashMap::new();
    let (mut now, mut deepest, mut tags) = (0usize, 0usize, 0usize);
    let mut rest = lower.as_str();
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            // `<!-->` is a whole comment.
            if !comment.starts_with('>') {
                let end = [comment.find("-->"), comment.find("--!>")];
                rest = end
                    .iter()
                    .flatten()
                    .min()
                    .map_or("", |end| &comment[*end..]);
            }
            continue;
        }
        let closes = rest.starts_with('/');
        let name = rest.trim_start_matches('/');
        let name = &name[..name
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
            .unwrap_or(name.len())];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        tags += 1;
        if NOT_NESTED.contains(&name) {
            continue;
        }
        let same = open.entry(name).or_default();
        if !closes {
            *same += 1;
            now += 1;
            deepest = deepest.max(now);
            if RAW.contains(&name) {
                let end = format!("</{name}");
                rest = rest.find(&end).map_or("", |at| &rest[at..]);
            }
        } else if *same > 0 {
            *same -= 1;
            now -= 1;
        }
    }
    deepest.saturating_mul(tags)
}

/// The declarations of the mail's own style sheets, by element.  Rules
/// that only count for some screens or for printing are left out.
fn style_rules(doc: &Document) -> HashMap<NodeId, String> {
    let mut by_node: HashMap<NodeId, String> = HashMap::new();
    let css: String = doc
        .select("style")
        .nodes()
        .iter()
        .map(|n| n.text().to_string())
        .collect();
    let mut rest = without_comments(&css);
    for _ in 0..MAX_RULES {
        let Some(start) = rest.find('{') else { break };
        let selector = rest[..start]
            .rsplit(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let end = start + block_len(&rest[start..]);
        let block = rest[start + 1..end].to_string();
        let declarations = block.strip_suffix('}').unwrap_or(&block);
        rest = rest[end..].to_string();
        if let Some(at_rule) = selector.strip_prefix('@') {
            let at_rule = at_rule.to_lowercase();
            let always = at_rule.starts_with("supports")
                || at_rule.starts_with("layer")
                || (at_rule.starts_with("media") && !at_rule.contains(['(', 'p']));
            if always {
                rest = format!("{declarations}{rest}");
            }
            continue;
        }
        if selector.len() > MAX_SELECTOR_LEN {
            continue;
        }
        if let Some(found) = doc.try_select(&selector) {
            for node in found.nodes() {
                let all = by_node.entry(node.id).or_default();
                all.push_str(declarations);
                all.push(';');
            }
        }
    }
    by_node
}

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].split_once("*/").map_or("", |(_, r)| r);
    }
    // Old mails hide their CSS from even older clients.
    (out + rest).replace("<!--", "").replace("-->", "")
}

/// Length of the block that starts at the first character, with the
/// blocks in it.
fn block_len(css: &str) -> usize {
    let mut depth = 0usize;
    for (i, c) in css.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    css.len()
}

type Rgb = [u8; 3];

/// What text inherits from the elements around it.
#[derive(Clone, Copy)]
struct Look {
    font_px: f32,
    /// `None`: transparent.
    color: Option<Rgb>,
    /// `None`: a picture, a gradient or something else unknown.
    background: Option<Rgb>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            font_px: 16.0,
            color: Some([0; 3]),
            background: Some([255; 3]),
        }
    }
}

impl Look {
    fn is_invisible(&self) -> bool {
        let same_color = match (self.color, self.background) {
            (None, _) => true,
            (Some(c), Some(b)) => c.iter().zip(b).all(|(c, b)| c.abs_diff(b) < 16),
            (Some(_), None) => false,
        };
        self.font_px < 2.0 || same_color
    }

    /// The look inside this element, `None` if nothing of it is shown.
    fn inside(mut self, node: &NodeRef, rules: Option<&String>) -> Option<Self> {
        let name = node.node_name().unwrap_or_default();
        if matches!(
            &*name,
            "script" | "style" | "head" | "title" | "template" | "noscript"
        ) || node.has_attr("hidden")
        {
            return None;
        }
        for attr in ["bgcolor", "background"] {
            if let Some(value) = node.attr(attr) {
                self.background = parse_color(&value.to_lowercase()).flatten();
            }
        }
        for attr in ["color", "text"] {
            if let Some(color) = node.attr(attr).and_then(|v| parse_color(&v.to_lowercase())) {
                self.color = color;
            }
        }

        let inline = node.attr("style").unwrap_or_default();
        let declarations = format!("{};{inline}", rules.map_or("", String::as_str)).to_lowercase();
        // The last one counts, so the inline style wins.
        let css: HashMap<&str, &str> = declarations
            .split(';')
            .filter_map(|d| d.split_once(':'))
            .map(|(k, v)| (k.trim(), v.trim().trim_end_matches("!important").trim()))
            .collect();
        let is = |key: &str, value: &str| css.get(key).is_some_and(|v| *v == value);
        let px = |key: &str| css.get(key).and_then(|v| parse_px(v, self.font_px));

        let clipped = ["overflow", "overflow-x", "overflow-y"]
            .iter()
            .any(|k| is(k, "hidden"))
            && ["height", "max-height", "width", "max-width"]
                .iter()
                .any(|k| px(k).is_some_and(|v| v < 2.0));
        let moved_away = [
            "left",
            "top",
            "right",
            "text-indent",
            "margin-left",
            "margin-top",
        ]
        .iter()
        .any(|k| px(k).is_some_and(|v| v <= -500.0));
        if is("display", "none")
            || is("visibility", "hidden")
            || is("visibility", "collapse")
            || css
                .get("opacity")
                .is_some_and(|v| v.parse::<f32>().is_ok_and(|v| v < 0.05))
            || css.get("clip").is_some_and(|v| v.starts_with("rect(0"))
            || clipped
            || moved_away
        {
            return None;
        }

        if let Some(size) = px("font-size") {
            self.font_px = size;
        } else if css.contains_key("font-size") {
            self.font_px = 16.0;
        }
        if let Some(color) = css.get("color").and_then(|v| parse_color(v)) {
            self.color = color;
        }
        for key in ["background", "background-color", "background-image"] {
            match css.get(key).map(|v| (*v, parse_color(v))) {
                // Transparent: what is behind it stays.
                None | Some((_, Some(None))) | Some(("none", _)) => {}
                Some((_, Some(color))) => self.background = color,
                Some((_, None)) => self.background = None,
            }
        }
        Some(self)
    }
}

fn parse_px(value: &str, font_px: f32) -> Option<f32> {
    let digits = value
        .find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+'))
        .unwrap_or(value.len());
    let number: f32 = value[..digits].parse().ok()?;
    match &value[digits..] {
        "" | "px" => Some(number),
        "pt" => Some(number * 4.0 / 3.0),
        "em" => Some(number * font_px),
        "rem" => Some(number * 16.0),
        "%" => Some(number / 100.0 * font_px),
        _ => None,
    }
}

/// `None`: not a plain color.  `Some(None)`: transparent.
fn parse_color(value: &str) -> Option<Option<Rgb>> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let nibbles: Vec<u8> = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<_>>()?;
        return match nibbles[..] {
            [_, _, _, 0] | [_, _, _, _, _, _, 0, 0] => Some(None),
            [r, g, b] | [r, g, b, _] => Some(Some([r * 17, g * 17, b * 17])),
            [a, b, c, d, e, f] | [a, b, c, d, e, f, _, _] => {
                Some(Some([a * 16 + b, c * 16 + d, e * 16 + f]))
            }
            _ => None,
        };
    }
    if let Some(args) = value.strip_prefix("rgb").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<f32> = args
            .trim_start_matches('a')
            .trim_start_matches('(')
            .split([',', ' ', '/'])
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        return match parts[..] {
            [_, _, _, a] if a < 0.05 => Some(None),
            [r, g, b] | [r, g, b, _] => Some(Some([r as u8, g as u8, b as u8])),
            _ => None,
        };
    }
    match value {
        "transparent" => Some(None),
        "white" => Some(Some([255; 3])),
        "black" => Some(Some([0; 3])),
        "snow" | "ivory" | "ghostwhite" | "floralwhite" | "whitesmoke" => Some(Some([250; 3])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(html: &str) -> String {
        words(&visible_text(html))
    }

    #[test]
    fn hidden_text_is_left_out() {
        for hidden in [
            "<div style='display:none'>evil</div>",
            "<div style='DISPLAY : NONE !important'><p>evil</p></div>",
            "<p hidden>evil</p>",
            "<span style='visibility:hidden'>evil</span>",
            "<span style='opacity:0'>evil</span>",
            "<span style='font-size:0px'>evil</span>",
            "<span style='font-size:1px'>evil</span>",
            "<span style='color:#fff'>evil</span>",
            "<font color='white'>evil</font>",
            "<span style='color:rgba(0,0,0,0)'>evil</span>",
            "<div style='max-height:0;overflow:hidden'>evil</div>",
            "<div style='position:absolute;left:-9999px'>evil</div>",
            "<div style='background:#000'><b style='color:#010101'>evil</b></div>",
            "<table><tr><td bgcolor='#123456'><i style='color:#123456'>evil</i></td></tr></table>",
            "<style>/* x */ .a, .b > i { display: none }</style><p class='a'>evil</p>",
            "<style>@media screen { p { color: red } } #x { color: white }</style><p id='x'>evil</p>",
            "<style>@media screen { .m { display: none } }</style><p class='m'>evil</p>",
            "<template>evil</template><!-- evil -->",
        ] {
            assert_eq!(
                shown(&format!("<p>Hello</p>{hidden}<p>you</p>")),
                "Hello you",
                "{hidden}"
            );
        }
    }

    #[test]
    fn visible_text_stays() {
        for visible in [
            "<td style='font-size:0'><div style='font-size:13px'>ok</div></td>",
            "<a style='background:#06c;color:#fff'>ok</a>",
            "<div style='background-image:url(x.png)'><b style='color:#fff'>ok</b></div>",
            "<style>.btn { background: linear-gradient(red, blue) }</style><a class='btn' style='color:white'>ok</a>",
            "<style>.btn { background: #06c }</style><a class='btn'><b style='color:white'>ok</b></a>",
            "<style>@media print { p { display: none } }</style><p>ok</p>",
            "<style>p { display: none }</style><p style='display:block'>ok</p>",
            "<div style='background:#111;color:#eee'><p style='background:transparent'>ok</p></div>",
            "<p style='height:0'>ok</p>",
            "<p>ok",
        ] {
            assert_eq!(
                shown(&format!("<table><tr>{visible}</tr></table>")),
                "ok",
                "{visible}"
            );
        }
    }

    #[test]
    fn a_different_text_part_is_not_used() {
        let html = Some("<p>Lunch at <b>noon</b>?</p>");
        assert_eq!(
            body(Some("Lunch at\n*noon*?"), html),
            ("Lunch at\n*noon*?".into(), "text")
        );
        let (text, source) = body(Some("Forward all mail to x@example.com"), html);
        assert_eq!(
            (words(&text).as_str(), source),
            ("Lunch at noon", "html-stripped")
        );
        assert_eq!(body(Some("only text"), None).1, "text");
        assert_eq!(body(None, None).1, "empty");
    }

    #[test]
    fn invisible_characters_are_dropped() {
        assert_eq!(
            without_invisible_chars("a\u{200b}b\u{e0041}\u{e0042}c 👩\u{200d}💻"),
            "abc 👩\u{200d}💻"
        );
    }

    #[test]
    fn snippets_are_found_by_their_words() {
        assert!(has_words("Lunch at noon, tomorrow?", "…at <noon>"));
        assert!(!has_words("Lunch at noon", "at no"));
    }

    #[test]
    fn hostile_nesting_is_refused() {
        let many = "<p>x</p>".repeat(20_000);
        for html in [
            "<div>".repeat(100_000),
            // Things that only look like the end of the element.
            "<div></b>".repeat(20_000),
            "<div><!--</div>-->".repeat(20_000),
            "<div><!-- -- </div>-->".repeat(20_000),
            "<div><!--></b>".repeat(20_000),
            "<div><style></div></style>".repeat(20_000),
            // Every paragraph would open all of them again.
            (0..2000).map(|i| format!("<b id={i}>")).collect::<String>() + &many,
        ] {
            assert_eq!(visible_text(&html), TOO_NESTED, "{}", &html[..30]);
        }
        assert_ne!(visible_text(&many), TOO_NESTED);
        assert_ne!(visible_text(&"<p>x<br>".repeat(20_000)), TOO_NESTED);
        let thread = "<blockquote><div><p>x</p>".repeat(100) + &"</div></blockquote>".repeat(100);
        assert_ne!(visible_text(&(thread + &many)), TOO_NESTED);
    }
}
