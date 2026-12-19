//! Mail bodies stored as compressed RTF.
//!
//! Outlook keeps some bodies only in this form.  If the mail was HTML
//! originally, the HTML is embedded in the RTF and comes back out
//! nearly unchanged ([MS-OXRTFEX]); otherwise we extract the text.

use std::collections::HashMap;

use crate::codepage;

/// Stop unpacking here.  Guards against files that claim huge sizes.
const MAX_UNPACKED: usize = 64 * 1024 * 1024;
/// Deeper nesting than any real document has.
const MAX_DEPTH: usize = 1000;

const DICTIONARY: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

#[derive(Debug, PartialEq, Eq)]
pub enum RtfBody {
    Html(String),
    Text(String),
}

/// Unpack [MS-OXRTFCP] data.  Damaged input yields what could be read.
pub fn decompress(data: &[u8]) -> Option<Vec<u8>> {
    let header = data.get(..16)?;
    let field = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|i| header[at + i]));
    let raw_size = (field(4) as usize).min(MAX_UNPACKED);
    let body = &data[16..];
    match field(8) {
        // "MELA": stored as is.
        0x414C_454D => Some(body[..raw_size.min(body.len())].to_vec()),
        // "LZFu"
        0x7546_5A4C => Some(unpack(body, raw_size)),
        _ => None,
    }
}

fn unpack(data: &[u8], raw_size: usize) -> Vec<u8> {
    let mut window = [b' '; 4096];
    window[..DICTIONARY.len()].copy_from_slice(DICTIONARY);
    let mut at = DICTIONARY.len();
    let mut out = Vec::new();
    let mut input = data.iter().copied();

    while let Some(control) = input.next() {
        for bit in 0..8 {
            if control & (1 << bit) == 0 {
                let Some(byte) = input.next() else { return out };
                window[at] = byte;
                at = (at + 1) % window.len();
                out.push(byte);
            } else {
                let (Some(high), Some(low)) = (input.next(), input.next()) else {
                    return out;
                };
                let token = u16::from_be_bytes([high, low]);
                let offset = usize::from(token >> 4);
                // A reference to the write position marks the end.
                if offset == at {
                    return out;
                }
                for i in 0..usize::from(token & 0xF) + 2 {
                    let byte = window[(offset + i) % window.len()];
                    window[at] = byte;
                    at = (at + 1) % window.len();
                    out.push(byte);
                }
            }
            if out.len() >= raw_size {
                out.truncate(raw_size);
                return out;
            }
        }
    }
    out
}

/// Formatting state that `{` saves and `}` restores.
#[derive(Clone, Copy)]
struct Group {
    /// Inside a part that isn't body text, e.g. the colour table.
    skip: bool,
    /// Inside `{\*\htmltag …}`: literal HTML.
    html_tag: bool,
    /// Between `\htmlrtf` and `\htmlrtf0`: RTF-only duplicate.
    rtf_only: bool,
    font_table: bool,
    /// Characters to skip after `\u`, set by `\uc`.
    fallback_len: usize,
    code_page: u32,
}

struct Extractor {
    out: String,
    /// Bytes waiting to be decoded together: one character may span
    /// several `\'xx` escapes.
    pending: Vec<u8>,
    pending_code_page: u32,
    /// UTF-16 high surrogate from the previous `\u`.
    high_surrogate: Option<u16>,
    group: Group,
    stack: Vec<Group>,
    fonts: HashMap<i32, u32>,
    current_font: i32,
    default_code_page: u32,
    is_html: bool,
    skip_chars: usize,
}

/// Extract the body from unpacked RTF.
pub fn extract(rtf: &[u8]) -> RtfBody {
    let mut x = Extractor {
        out: String::new(),
        pending: Vec::new(),
        pending_code_page: codepage::DEFAULT,
        high_surrogate: None,
        group: Group {
            skip: false,
            html_tag: false,
            rtf_only: false,
            font_table: false,
            fallback_len: 1,
            code_page: codepage::DEFAULT,
        },
        stack: Vec::new(),
        fonts: HashMap::new(),
        current_font: 0,
        default_code_page: codepage::DEFAULT,
        is_html: false,
        skip_chars: 0,
    };
    x.run(rtf);
    x.flush();
    if x.is_html {
        RtfBody::Html(x.out)
    } else {
        RtfBody::Text(x.out.trim_end().to_string())
    }
}

impl Extractor {
    fn run(&mut self, rtf: &[u8]) {
        let mut i = 0;
        let mut starred = false;
        while let Some(&byte) = rtf.get(i) {
            i += 1;
            match byte {
                b'{' => {
                    self.skip_chars = 0;
                    if self.stack.len() >= MAX_DEPTH {
                        return;
                    }
                    self.stack.push(self.group);
                }
                b'}' => {
                    self.skip_chars = 0;
                    if let Some(group) = self.stack.pop() {
                        self.group = group;
                    }
                }
                b'\r' | b'\n' => {}
                b'\\' => {
                    let Some(&next) = rtf.get(i) else { return };
                    if next.is_ascii_alphabetic() {
                        let (word, number, end) = control_word(rtf, i);
                        i = end;
                        if word == b"bin" {
                            // Raw bytes follow that may contain anything.
                            let len = usize::try_from(number.unwrap_or(0)).unwrap_or(0);
                            i = i.saturating_add(len);
                        } else {
                            self.word(word, number, starred);
                        }
                        starred = false;
                        continue;
                    }
                    i += 1;
                    match next {
                        b'*' => {
                            starred = true;
                            continue;
                        }
                        b'\'' => {
                            let hex = rtf
                                .get(i..i + 2)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u8::from_str_radix(h, 16).ok());
                            i += 2;
                            if let Some(byte) = hex {
                                self.byte(byte);
                            }
                        }
                        b'~' => self.text("\u{a0}"),
                        b'_' => self.text("\u{2011}"),
                        b'\\' | b'{' | b'}' => self.byte(next),
                        b'\r' | b'\n' => self.text("\r\n"),
                        _ => {}
                    }
                }
                _ => self.byte(byte),
            }
            starred = false;
        }
    }

    fn visible(&self) -> bool {
        !self.group.skip && !self.group.rtf_only
    }

    fn byte(&mut self, byte: u8) {
        if self.skip_chars > 0 {
            self.skip_chars -= 1;
            return;
        }
        if !self.visible() {
            return;
        }
        // Embedded HTML tags are written in the document's code page.
        let code_page = if self.group.html_tag {
            self.default_code_page
        } else {
            self.group.code_page
        };
        if code_page != self.pending_code_page {
            self.flush();
            self.pending_code_page = code_page;
        }
        self.pending.push(byte);
    }

    fn text(&mut self, text: &str) {
        if self.visible() {
            self.flush();
            self.out.push_str(text);
        }
    }

    fn flush(&mut self) {
        if !self.pending.is_empty() {
            let text = codepage::decode(&self.pending, self.pending_code_page);
            self.out.push_str(&text);
            self.pending.clear();
        }
        self.high_surrogate = None;
    }

    fn unicode(&mut self, number: i32) {
        if self.visible() {
            // Values above 32767 are written as negative numbers.
            let unit = (number & 0xFFFF) as u16;
            let high = self.high_surrogate.take();
            self.flush();
            if (0xD800..0xDC00).contains(&unit) {
                self.high_surrogate = Some(unit);
            } else {
                let units: Vec<u16> = high.into_iter().chain([unit]).collect();
                self.out.push_str(&String::from_utf16_lossy(&units));
            }
        }
        self.skip_chars = self.group.fallback_len;
    }

    fn word(&mut self, word: &[u8], number: Option<i32>, starred: bool) {
        self.skip_chars = 0;
        match word {
            b"fromhtml" => self.is_html = true,
            b"htmltag" if starred => {
                self.group.html_tag = true;
                self.group.rtf_only = false;
            }
            b"htmlrtf" => self.group.rtf_only = number != Some(0),
            b"ansicpg" => {
                if let Some(code_page) = number.and_then(|n| u32::try_from(n).ok()) {
                    self.default_code_page = code_page;
                    self.group.code_page = code_page;
                }
            }
            b"fonttbl" => {
                self.group.font_table = true;
                self.group.skip = true;
            }
            b"f" => {
                self.current_font = number.unwrap_or(0);
                if !self.group.font_table {
                    self.group.code_page = self
                        .fonts
                        .get(&self.current_font)
                        .copied()
                        .unwrap_or(self.default_code_page);
                }
            }
            b"fcharset" if self.group.font_table => {
                if let Some(code_page) = charset_code_page(number.unwrap_or(0)) {
                    self.fonts.insert(self.current_font, code_page);
                }
            }
            b"plain" => self.group.code_page = self.default_code_page,
            b"uc" => self.group.fallback_len = usize::try_from(number.unwrap_or(1)).unwrap_or(1),
            b"u" => self.unicode(number.unwrap_or(0)),
            b"colortbl" | b"stylesheet" | b"info" | b"pict" | b"object" | b"header" | b"footer"
            | b"pntext" | b"fldinst" | b"listtable" | b"listoverridetable" => {
                self.group.skip = true;
            }
            _ if starred => self.group.skip = true,
            b"par" | b"line" | b"sect" | b"page" | b"row" => self.text("\r\n"),
            b"tab" | b"cell" => self.text("\t"),
            b"lquote" => self.text("\u{2018}"),
            b"rquote" => self.text("\u{2019}"),
            b"ldblquote" => self.text("\u{201c}"),
            b"rdblquote" => self.text("\u{201d}"),
            b"bullet" => self.text("\u{2022}"),
            b"endash" => self.text("\u{2013}"),
            b"emdash" => self.text("\u{2014}"),
            b"emspace" | b"enspace" | b"qmspace" => self.text(" "),
            _ => {}
        }
    }
}

/// Split `word`, an optional number and one optional space.  Returns
/// the index after them.
fn control_word(rtf: &[u8], start: usize) -> (&[u8], Option<i32>, usize) {
    let mut i = start;
    while rtf.get(i).is_some_and(u8::is_ascii_alphabetic) {
        i += 1;
    }
    let word = &rtf[start..i];
    let digits = i;
    if rtf.get(i) == Some(&b'-') {
        i += 1;
    }
    while rtf.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let number = std::str::from_utf8(&rtf[digits..i])
        .ok()
        .and_then(|n| n.parse().ok());
    if rtf.get(i) == Some(&b' ') {
        i += 1;
    }
    (word, number, i)
}

/// Code page of a font's `\fcharset`.  `None` means the document's.
fn charset_code_page(charset: i32) -> Option<u32> {
    Some(match charset {
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Examples 1 and 2 from [MS-OXRTFCP].
    #[test]
    fn decompresses_the_examples_of_the_specification() {
        let simple = [
            0x2d, 0x00, 0x00, 0x00, 0x2b, 0x00, 0x00, 0x00, 0x4c, 0x5a, 0x46, 0x75, 0xf1, 0xc5,
            0xc7, 0xa7, 0x03, 0x00, 0x0a, 0x00, 0x72, 0x63, 0x70, 0x67, 0x31, 0x32, 0x35, 0x42,
            0x32, 0x0a, 0xf3, 0x20, 0x68, 0x65, 0x6c, 0x09, 0x00, 0x20, 0x62, 0x77, 0x05, 0xb0,
            0x6c, 0x64, 0x7d, 0x0a, 0x80, 0x0f, 0xa0,
        ];
        assert_eq!(
            decompress(&simple).unwrap(),
            b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n"
        );
        let crossing = [
            0x1a, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0x4c, 0x5a, 0x46, 0x75, 0xe2, 0xd4,
            0x4b, 0x51, 0x41, 0x00, 0x04, 0x20, 0x57, 0x58, 0x59, 0x5a, 0x0d, 0x6e, 0x7d, 0x01,
            0x0e, 0xb0,
        ];
        assert_eq!(
            decompress(&crossing).unwrap(),
            b"{\\rtf1 WXYZWXYZWXYZWXYZWXYZ}"
        );
    }

    #[test]
    fn rejects_or_survives_damaged_data() {
        assert_eq!(decompress(b"short"), None);
        assert_eq!(decompress(&[0; 16]), None);
        let mut stored = vec![0; 4];
        stored.extend(u32::MAX.to_le_bytes());
        stored.extend(b"MELA\0\0\0\0{\\rtf1}");
        assert_eq!(decompress(&stored).unwrap(), b"{\\rtf1}");
        for broken in [&b"{\\rtf1 \\'"[..], b"\\", b"}}}", b"{\\bin999999999 x"] {
            extract(broken);
        }
    }

    #[test]
    fn restores_embedded_html() {
        let rtf = br"{\rtf1\ansi\ansicpg1252\fromhtml1 {\fonttbl{\f0\fswiss Arial;}}{\colortbl;}
{\*\htmltag19 <html>}{\*\htmltag64 <p class=\'22a\'22>}\htmlrtf {\htmlrtf0 Gr\'fc\'dfe {\*\htmltag84 &lt;}\htmlrtf <\htmlrtf0 x\htmlrtf }\htmlrtf0 {\*\htmltag72 </p>}\par
{\*\mhtmltag19 ignored}{\*\htmltag27 </html>}}";
        assert_eq!(
            extract(rtf),
            RtfBody::Html("<html><p class=\"a\">Gr\u{fc}\u{df}e &lt;x</p>\r\n</html>".to_string())
        );
    }

    #[test]
    fn extracts_text_with_code_pages_and_unicode() {
        let rtf = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}{\f1\fcharset204 Arial Cyr;}}{\stylesheet Normal;}\f0 caf\'e9 {\f1 \'cf\'f0} \u8364?\par \u-10179?\u-8704? \{ok\}\tab end\par}";
        assert_eq!(
            extract(rtf),
            RtfBody::Text("café Пр €\r\n😀 {ok}\tend".to_string())
        );
    }
}
