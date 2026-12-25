//! Names for files that come from a mail or a server.
//!
//! The sender chooses the name of an attachment. It can point to another
//! folder, look like a different kind of file, or be one the system
//! treats specially.

/// Longest name we write, in characters. File systems allow 255 bytes.
const MAX_CHARS: usize = 60;

/// `name` as a plain file name that every system accepts.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if is_unsafe(c) { '_' } else { c })
        .collect();
    // Windows drops trailing dots and spaces: `a.exe.` would be `a.exe`.
    let name = cleaned.trim_start().trim_end_matches(['.', ' ']).trim_end();
    if name.is_empty() {
        return "attachment".into();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.chars().count() <= 20 => {
            (stem, format!(".{extension}"))
        }
        _ => (name, String::new()),
    };
    let stem: String = stem.chars().take(MAX_CHARS).collect();
    let reserved = if is_device_name(name) { "_" } else { "" };
    format!("{reserved}{stem}{extension}")
}

fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        // Change the direction of the text: `exe.pdf` can be shown for
        // a name that ends in `fdp.exe`.
        || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// On Windows these are devices, whatever extension they have.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|device| {
            stem.strip_prefix(device)
                .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
        })
}

/// Endings of files that run something when they are opened, on any
/// system, or that hold such files without the mark of the download.
const PROGRAMS: &[&str] = &[
    // Windows
    "ade",
    "adp",
    "appinstaller",
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "bat",
    "chm",
    "cmd",
    "com",
    "cpl",
    "diagcab",
    "exe",
    "gadget",
    "hlp",
    "hta",
    "inf",
    "iqy",
    "jar",
    "jnlp",
    "js",
    "jse",
    "library-ms",
    "lnk",
    "mde",
    "mdb",
    "msc",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "oqy",
    "pif",
    "ps1",
    "ps1xml",
    "ps2",
    "psc1",
    "psd1",
    "psm1",
    "rdp",
    "reg",
    "rqy",
    "scf",
    "scr",
    "sct",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "shb",
    "shs",
    "slk",
    "url",
    "vb",
    "vbe",
    "vbs",
    "website",
    "wll",
    "ws",
    "wsc",
    "wsf",
    "wsh",
    "xll",
    // Disk images
    "dmg",
    "img",
    "iso",
    "vhd",
    "vhdx",
    // macOS
    "action",
    "app",
    "command",
    "fileloc",
    "inetloc",
    "mobileconfig",
    "mpkg",
    "pkg",
    "scpt",
    "scptd",
    "terminal",
    "tool",
    "webloc",
    "workflow",
    // Linux
    "appimage",
    "deb",
    "desktop",
    "flatpak",
    "flatpakref",
    "flatpakrepo",
    "rpm",
    "run",
    "service",
    "snap",
    // Scripts
    "bash",
    "cjs",
    "csh",
    "fish",
    "ksh",
    "mjs",
    "php",
    "pl",
    "py",
    "pyc",
    "pyw",
    "pyz",
    "pyzw",
    "rb",
    "sh",
    "zsh",
];

/// Whether opening a file with this name could start a program.
pub fn can_start_program(name: &str) -> bool {
    let name = safe_file_name(name).to_lowercase();
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| PROGRAMS.contains(&extension.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_flat_and_plain() {
        for (name, safe) in [
            ("report.pdf", "report.pdf"),
            ("Übersicht 2.pdf", "Übersicht 2.pdf"),
            ("../../a.txt", ".._.._a.txt"),
            (r"C:\a.txt", "C__a.txt"),
            ("a.txt:stream", "a.txt_stream"),
            ("a.exe. . ", "a.exe"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("COM10", "COM10"),
            ("a\u{202E}fdp.exe", "a_fdp.exe"),
            ("a\nb.txt", "a_b.txt"),
            (" .. ", "attachment"),
            ("", "attachment"),
        ] {
            assert_eq!(safe_file_name(name), safe, "{name:?}");
        }
    }

    #[test]
    fn long_names_keep_their_ending() {
        let name = safe_file_name(&format!("{}.pdf", "ä".repeat(500)));
        assert!(name.ends_with("ä.pdf"));
        assert!(name.len() < 255);
        assert!(safe_file_name(&"a.".repeat(5000)).len() < 255);
    }

    #[test]
    fn programs_are_recognised() {
        for name in [
            "a.exe",
            "a.EXE",
            "a.pdf.lnk",
            "a.exe. ",
            "a.exe .",
            "x.Desktop",
            "a.js",
        ] {
            assert!(can_start_program(name), "{name}");
        }
        for name in ["a.pdf", "exe", "a.exe.pdf", "photo.jpg", "a.zip", ""] {
            assert!(!can_start_program(name), "{name}");
        }
    }
}
