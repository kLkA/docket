//! The type of a file, by the end of its name.

use docket_base::text::lower;
use std::fs;

/// The database of the system, with the first entry for an ending before the others.
const GLOBS: [&str; 2] = ["/usr/local/share/mime/globs2", "/usr/share/mime/globs2"];

/// The older lists of the system. A later line replaces the one before it, and also the table below.
const LISTS: [&str; 4] = ["/etc/mime.types", "/etc/apache2/mime.types", "/etc/apache/mime.types", "/etc/httpd/conf/mime.types"];

/// Gives the type for the name of a file. A text also has its character set.
pub(crate) fn of(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or("");
    let end = name.rsplit_once('.').map(|(_, end)| lower(end)).filter(|end| !end.is_empty());
    let kind = end.and_then(|end| find(&end)).unwrap_or_else(|| "application/octet-stream".into());
    if kind.starts_with("text/") && !kind.contains("charset=") {
        kind + "; charset=utf-8"
    } else {
        kind
    }
}

fn find(end: &str) -> Option<String> {
    let own = || TYPES.iter().find(|(_, ends)| ends.split(' ').any(|e| e == end)).map(|(kind, _)| kind.to_string());
    if let Some(text) = GLOBS.iter().find_map(|f| fs::read_to_string(f).ok()) {
        return own().or_else(|| in_globs(&text, end));
    }
    LISTS.iter().rev().filter_map(|f| fs::read(f).ok()).find_map(|raw| in_list(&String::from_utf8_lossy(&raw), end)).or_else(own)
}

/// A line is `50:image/png:*.png`.
fn in_globs(text: &str, end: &str) -> Option<String> {
    text.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut parts = l.split(':').skip(1);
        let (kind, glob) = (parts.next()?, parts.next()?);
        (lower(glob.strip_prefix("*.")?) == end).then(|| kind.to_string())
    })
}

/// A line is `image/jpeg jpeg jpg`.
fn in_list(text: &str, end: &str) -> Option<String> {
    text.lines().rev().find_map(|l| {
        let mut words = l.split_whitespace().take_while(|w| !w.starts_with('#'));
        let kind = words.next()?;
        words.any(|w| lower(w) == end).then(|| kind.to_string())
    })
}

#[rustfmt::skip]
const TYPES: &[(&str, &str)] = &[
    ("application/postscript", "ai eps ps"),
    ("application/vnd.android.package-archive", "apk"),
    ("image/apng", "apng"),
    ("image/avif", "avif"),
    ("application/octet-stream", "bin com exe"),
    ("image/bmp", "bmp"),
    ("text/css", "css"),
    ("text/csv", "csv"),
    ("application/msword", "doc"),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"),
    ("text/html", "ehtml htm html shtml"),
    ("message/rfc822", "eml"),
    ("audio/flac", "flac"),
    ("image/gif", "gif"),
    ("application/gzip", "gz"),
    ("image/vnd.microsoft.icon", "ico"),
    ("text/calendar", "ics"),
    ("image/jpeg", "jfif jpeg jpg pjp pjpeg"),
    ("text/javascript", "js mjs"),
    ("application/json", "json"),
    ("audio/mp4", "m4a"),
    ("audio/mpeg", "mp3"),
    ("video/mp4", "mp4"),
    ("audio/ogg", "oga ogg opus"),
    ("video/ogg", "ogv"),
    ("application/pdf", "pdf"),
    ("image/png", "png"),
    ("application/vnd.ms-powerpoint", "ppt"),
    ("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"),
    ("application/rdf+xml", "rdf"),
    ("application/rtf", "rtf"),
    ("image/svg+xml", "svg"),
    ("text/plain", "text txt"),
    ("image/tiff", "tif tiff"),
    ("text/vtt", "vtt"),
    ("application/wasm", "wasm"),
    ("audio/wav", "wav"),
    ("audio/webm", "weba"),
    ("video/webm", "webm"),
    ("image/webp", "webp"),
    ("text/xml", "xbl xml xsl"),
    ("image/x-xbitmap", "xbm"),
    ("application/xhtml+xml", "xht xhtml"),
    ("application/vnd.ms-excel", "xls"),
    ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"),
    ("application/zip", "zip"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        for (name, kind) in [
            ("a.png", "image/png"),
            ("b.TXT", "text/plain; charset=utf-8"),
            ("a", "application/octet-stream"),
            ("a.", "application/octet-stream"),
            ("a.unknown", "application/octet-stream"),
            ("x.y/a", "application/octet-stream"),
        ] {
            assert_eq!(of(name), kind, "{name}");
        }
    }

    #[test]
    fn the_lists_of_the_system() {
        let list = "# image/x y\nimage/one one two # three\nimage/new two\nimage/none\n";
        assert_eq!([in_list(list, "one"), in_list(list, "two"), in_list(list, "three"), in_list(list, "y")], [Some("image/one".into()), Some("image/new".into()), None, None]);
        let globs = "# comment\n60:image/one:*.one\n50:image/two:*.one\n50:image/x:x*\n";
        assert_eq!([in_globs(globs, "one"), in_globs(globs, "x")], [Some("image/one".into()), None]);
    }
}
