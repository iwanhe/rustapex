//! MIME types of file items (schema 1.5, E06-015, ADR-0037).
//!
//! The metadata names the types a file item accepts; the server checks an upload's content
//! (not its name or the type the browser claims) against them. Types a browser would run or
//! render as a document of the site (HTML, SVG, XML, scripts) are never accepted, whatever
//! the metadata says.

/// Accepted when a file item names no `accept` list.
pub const DEFAULT_ACCEPT: &[&str] = &[
    "application/pdf",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "text/plain",
    "text/csv",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
];

/// Whether `text` is a MIME type or a `type/*` pattern in lower case.
#[must_use]
pub fn is_pattern(text: &str) -> bool {
    let Some((kind, sub)) = text.split_once('/') else {
        return false;
    };
    let kind_ok = !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase());
    let sub_ok = sub == "*"
        || (sub.len() <= 90
            && sub
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && sub.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-')
            }));
    kind_ok && sub_ok && text.len() <= 100
}

/// Types (or patterns covering them) that a browser runs or renders as part of the site.
#[must_use]
pub fn is_active(pattern: &str) -> bool {
    let (kind, sub) = pattern.split_once('/').unwrap_or((pattern, ""));
    matches!(kind, "*" | "application" | "text") && sub == "*"
        || matches!(
            pattern,
            "text/html"
                | "text/javascript"
                | "text/xml"
                | "text/xsl"
                | "image/svg+xml"
                | "application/javascript"
                | "application/ecmascript"
                | "application/xhtml+xml"
                | "application/xml"
                | "application/x-sh"
                | "application/x-msdownload"
                | "application/x-executable"
                | "application/x-mach-binary"
                | "application/java-archive"
                | "application/wasm"
        )
        || sub.ends_with("+xml")
}

/// Whether `mime` (a concrete type) matches `pattern` (a type or `type/*`).
#[must_use]
pub fn matches(pattern: &str, mime: &str) -> bool {
    match pattern.strip_suffix("/*") {
        Some(kind) => mime.split_once('/').is_some_and(|(k, _)| k == kind),
        None => pattern == mime,
    }
}

/// Whether a file of type `mime` is accepted by `accept` (empty: [`DEFAULT_ACCEPT`]).
#[must_use]
pub fn accepted(accept: &[String], mime: &str) -> bool {
    if is_active(mime) {
        return false;
    }
    if accept.is_empty() {
        DEFAULT_ACCEPT.contains(&mime)
    } else {
        accept.iter().any(|p| !is_active(p) && matches(p, mime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(is_pattern("application/pdf"));
        assert!(is_pattern("image/*"));
        assert!(is_pattern("application/vnd.ms-excel"));
        assert!(!is_pattern("pdf"));
        assert!(!is_pattern("Image/PNG"));
        assert!(!is_pattern("image/"));
        assert!(!is_pattern("*/*") || is_active("*/*"));
    }

    #[test]
    fn active_types_are_never_accepted() {
        for t in [
            "text/html",
            "image/svg+xml",
            "application/xhtml+xml",
            "text/*",
            "application/*",
            "*/*",
            "application/javascript",
        ] {
            assert!(is_active(t), "{t}");
        }
        let all = vec!["text/*".to_owned(), "image/*".to_owned()];
        assert!(!accepted(&all, "text/html"));
        assert!(!accepted(&all, "image/svg+xml"));
        assert!(
            !accepted(&all, "text/plain"),
            "text/* is active, so it is ignored"
        );
        assert!(accepted(&all, "image/png"));
    }

    #[test]
    fn default_list() {
        assert!(accepted(&[], "application/pdf"));
        assert!(!accepted(&[], "application/zip"));
        assert!(!accepted(&[], "text/html"));
    }
}
