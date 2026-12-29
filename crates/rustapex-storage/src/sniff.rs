//! What a file is, from its content (E06-015). The uploaded name and the type the browser
//! claims are never trusted: only the bytes decide.

/// What [`sniff`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detected {
    /// A known, passive type.
    Type(&'static str),
    /// Content a browser or an operating system would run, or render as part of a site:
    /// refused whatever the item accepts. The text says what it is.
    Active(&'static str),
    /// Nothing recognisable: refused.
    Unknown,
}

/// How much of the start of a file the text checks read.
const TEXT_WINDOW: usize = 8 * 1024;

/// Detects the type of `bytes`; `name` only tells CSV from plain text.
#[must_use]
pub fn sniff(bytes: &[u8], name: &str) -> Detected {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"MZ") {
        return Detected::Active("a Windows program");
    }
    if starts(b"\x7fELF") {
        return Detected::Active("a Linux program");
    }
    if [
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ]
    .iter()
    .any(|m| starts(*m))
    {
        return Detected::Active("a macOS program or Java class");
    }
    if starts(b"#!") {
        return Detected::Active("a script");
    }
    if starts(b"\0asm") {
        return Detected::Active("a WebAssembly module");
    }
    if starts(b"%PDF-") {
        return Detected::Type("application/pdf");
    }
    if starts(b"\x89PNG\r\n\x1a\n") {
        return Detected::Type("image/png");
    }
    if starts(b"\xff\xd8\xff") {
        return Detected::Type("image/jpeg");
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return Detected::Type("image/gif");
    }
    if bytes.len() >= 12 && starts(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Detected::Type("image/webp");
    }
    if starts(b"PK\x03\x04") {
        return zip(bytes);
    }
    text(bytes, name)
}

/// Office documents are ZIP archives with a `[Content_Types].xml` and a main part.
fn zip(bytes: &[u8]) -> Detected {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    if has(b"META-INF/MANIFEST.MF") || has(b".class") {
        return Detected::Active("a Java archive");
    }
    if !has(b"[Content_Types].xml") {
        return Detected::Type("application/zip");
    }
    if has(b"word/") {
        Detected::Type("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    } else if has(b"xl/") {
        Detected::Type("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    } else if has(b"ppt/") {
        Detected::Type("application/vnd.openxmlformats-officedocument.presentationml.presentation")
    } else {
        Detected::Type("application/zip")
    }
}

/// Text without markup. HTML, SVG and XML are refused: a browser renders them.
fn text(bytes: &[u8], name: &str) -> Detected {
    let window = &bytes[..bytes.len().min(TEXT_WINDOW)];
    if window.contains(&0) {
        return Detected::Unknown;
    }
    let text = match std::str::from_utf8(window) {
        Ok(t) => t,
        // A window may cut a multi-byte character at its end.
        Err(e) if e.error_len().is_none() => {
            std::str::from_utf8(&window[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Detected::Unknown,
    };
    let lower = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    let markup = [
        "<!doctype",
        "<html",
        "<head",
        "<body",
        "<script",
        "<svg",
        "<?xml",
        "<iframe",
        "<object",
        "<embed",
        "<meta",
        "<link",
        "<style",
        "<img",
        "<a ",
        "<div",
        "<form",
        "<xsl",
    ];
    if lower.starts_with('<') || markup.iter().any(|m| lower.contains(m)) {
        return Detected::Active("an HTML, SVG or XML document");
    }
    if bytes.is_empty() {
        return Detected::Unknown;
    }
    if name.to_ascii_lowercase().ends_with(".csv") {
        Detected::Type("text/csv")
    } else {
        Detected::Type("text/plain")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_types_by_content() {
        assert_eq!(
            sniff(b"%PDF-1.7\n...", "x.exe"),
            Detected::Type("application/pdf")
        );
        assert_eq!(
            sniff(b"\x89PNG\r\n\x1a\n....", "a.pdf"),
            Detected::Type("image/png")
        );
        assert_eq!(
            sniff(b"\xff\xd8\xff\xe0", "a"),
            Detected::Type("image/jpeg")
        );
        assert_eq!(sniff(b"GIF89a....", "a"), Detected::Type("image/gif"));
        assert_eq!(
            sniff(b"RIFF\0\0\0\0WEBPVP8 ", "a"),
            Detected::Type("image/webp")
        );
        assert_eq!(
            sniff(b"item;qty\nlaptop;2\n", "lines.csv"),
            Detected::Type("text/csv")
        );
        assert_eq!(
            sniff("Catatan: harga naik".as_bytes(), "a.txt"),
            Detected::Type("text/plain")
        );
        let docx = b"PK\x03\x04....[Content_Types].xml....word/document.xml";
        assert_eq!(
            sniff(docx, "a.docx"),
            Detected::Type(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            )
        );
        assert_eq!(
            sniff(b"PK\x03\x04plain", "a.zip"),
            Detected::Type("application/zip")
        );
    }

    #[test]
    fn programs_and_markup_are_active_whatever_their_name() {
        for (bytes, name) in [
            (&b"MZ\x90\0"[..], "invoice.pdf"),
            (b"\x7fELF\x02", "photo.png"),
            (b"#!/bin/sh\nrm -rf /", "notes.txt"),
            (b"\xca\xfe\xba\xbe", "a.jpg"),
            (b"<!DOCTYPE html><script>alert(1)</script>", "a.txt"),
            (b"\xef\xbb\xbf  <svg onload=alert(1)>", "logo.png"),
            (b"<?xml version=\"1.0\"?><x/>", "a.csv"),
            (b"name,link\nx,<a href=javascript:alert(1)>", "a.csv"),
            (b"PK\x03\x04..META-INF/MANIFEST.MF..", "a.docx"),
        ] {
            assert!(
                matches!(sniff(bytes, name), Detected::Active(_)),
                "{name}: {:?}",
                sniff(bytes, name)
            );
        }
    }

    #[test]
    fn binary_and_empty_files_are_unknown() {
        assert_eq!(sniff(b"\x00\x01\x02garbage", "a.txt"), Detected::Unknown);
        assert_eq!(sniff(b"", "a.txt"), Detected::Unknown);
        assert_eq!(
            sniff(&[0xc3, 0x28, 0x41], "a.txt"),
            Detected::Unknown,
            "invalid UTF-8"
        );
    }
}
