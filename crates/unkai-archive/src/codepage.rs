//! Windows code page numbers to text.

use encoding_rs::*;

/// Western European, the fallback when a file names no code page.
pub const DEFAULT: u32 = 1252;

fn encoding(code_page: u32) -> Option<&'static Encoding> {
    Some(match code_page {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 | 54936 => GB18030,
        949 | 51949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        // Browsers and mail clients treat ASCII and Latin-1 as 1252 too.
        1252 | 20127 | 28591 => WINDOWS_1252,
        1253 => WINDOWS_1253,
        1254 | 28599 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        10000 => MACINTOSH,
        20866 => KOI8_R,
        20932 | 51932 => EUC_JP,
        21866 => KOI8_U,
        28592 => ISO_8859_2,
        28593 => ISO_8859_3,
        28594 => ISO_8859_4,
        28595 => ISO_8859_5,
        28596 => ISO_8859_6,
        28597 => ISO_8859_7,
        28598 => ISO_8859_8,
        28603 => ISO_8859_13,
        28605 => ISO_8859_15,
        50220..=50222 => ISO_2022_JP,
        65001 => UTF_8,
        _ => return None,
    })
}

/// Decode text.  Bytes that don't fit become U+FFFD, never an error.
/// A byte order mark wins over the code page.
pub fn decode(bytes: &[u8], code_page: u32) -> String {
    let encoding = encoding(code_page).unwrap_or(WINDOWS_1252);
    encoding.decode(bytes).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_by_code_page() {
        assert_eq!(decode(b"Gr\xfc\xdfe", 1252), "Grüße");
        assert_eq!(decode(b"\xcf\xf0\xe8\xe2\xe5\xf2", 1251), "Привет");
        assert_eq!(decode("Grüße".as_bytes(), 65001), "Grüße");
        assert_eq!(decode(b"caf\xe9", 99999), "café");
    }
}
