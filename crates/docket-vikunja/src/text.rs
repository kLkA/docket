//! Vikunja stores a text as HTML and changes it from and to Markdown. On the way in it drops what looks like an HTML tag, and it joins two
//! lines that follow each other. So [`to_server`] writes a tag as text and marks each end of a line, and [`from_server`] takes both back.

const HARD_BREAK: &str = "  ";
const ENTITIES: [(&str, &str); 6] = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#34;", "\""), ("&#39;", "'"), ("&amp;", "&")];

/// The text starts with an HTML entity, such as `&lt;` or `&#39;`.
fn is_entity(s: &str) -> bool {
    let Some((name, _)) = s.strip_prefix('&').and_then(|s| s.split_once(';')) else { return false };
    let all = |s: &str, fits: fn(&u8) -> bool| !s.is_empty() && s.as_bytes().iter().all(fits);
    if let Some(n) = name.strip_prefix('#') {
        return all(n, u8::is_ascii_digit) || n.strip_prefix('x').is_some_and(|n| all(n, u8::is_ascii_hexdigit));
    }
    all(name, u8::is_ascii_alphanumeric) && name.as_bytes()[0].is_ascii_alphabetic()
}

/// The text starts with an address in angle brackets, such as `<https://a.example>`.
fn is_address(s: &str) -> bool {
    let start = ["<https://", "<http://", "<mailto:"].into_iter().find_map(|p| s.strip_prefix(p));
    start.is_some_and(|rest| rest.find(['<', '>', ' ', '\t', '\n', '\r', '\x0c']).is_some_and(|end| rest[end..].starts_with('>')))
}

/// The signs that open or close a block of code at the start of a line.
fn fence(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let sign = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let mark = &rest[..rest.len() - rest.trim_start_matches(sign).len()];
    (mark.len() >= 3).then_some(mark)
}

/// Calls `f` for the parts of a line that are not code.
fn outside(mut line: &str, f: fn(&str) -> String) -> String {
    let mut out = String::new();
    while let Some(start) = line.find('`') {
        let n = line[start..].len() - line[start..].trim_start_matches('`').len();
        let (mark, after) = line[start..].split_at(n);
        let Some(end) = after.find(mark) else { break };
        let stop = start + n + end + n;
        out += &f(&line[..start]);
        out += &line[start..stop];
        line = &line[stop..];
    }
    out + &f(line)
}

/// Calls `f` for each line that is not in a block of code. Its second value says that the paragraph ends there.
fn lines(text: &str, f: fn(&str, bool) -> String) -> String {
    let text = text.replace("\r\n", "\n");
    let all: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::with_capacity(all.len());
    let mut open = "";
    for (i, line) in all.iter().enumerate() {
        if let Some(mark) = fence(line) {
            if open.is_empty() {
                open = mark;
            } else if mark.starts_with(open) {
                open = "";
            }
            out.push(line.to_string());
        } else if open.is_empty() {
            let last = all.get(i + 1).is_none_or(|next| next.trim().is_empty() || fence(next).is_some());
            out.push(f(line, last));
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        match c {
            '<' if !is_address(&s[i..]) => out += "&lt;",
            '&' if is_entity(&s[i..]) => out += "&amp;",
            _ => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some((name, sign)) = ENTITIES.into_iter().find(|(name, _)| rest.starts_with(name)) {
            out += sign;
            rest = &rest[name.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

pub(crate) fn to_server(text: &str) -> String {
    lines(text, |line, last| {
        let mut line = outside(line.trim_end_matches([' ', '\t']), escape);
        if !last && !line.is_empty() {
            line += HARD_BREAK;
        }
        line
    })
}

pub(crate) fn from_server(text: &str) -> String {
    lines(text, |line, _| outside(line.trim_end_matches(' '), unescape)).trim_end_matches('\n').to_string()
}

/// Says if two texts have the same meaning in Markdown. The server writes a sign that has a meaning with a backslash, and it chooses the sign
/// of a list and the empty lines itself.
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    plain(a) == plain(b)
}

fn plain(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.replace("\r\n", "\n").split('\n') {
        let rest = line.trim_start_matches([' ', '\t', '\r', '\x0c']);
        let mut line = match rest.strip_prefix("* ").or_else(|| rest.strip_prefix("+ ")) {
            Some(item) => format!("- {item}"),
            None => rest.to_string(),
        };
        line = without_backslashes(&line).replace('_', "*");
        line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            out.push(line);
        }
    }
    out.join("\n")
}

fn without_backslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match chars.clone().next() {
            Some(next) if c == '\\' && next.is_ascii_punctuation() => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_the_server() {
        for (text, want) in [
            ("one\ntwo\n\nthree", "one  \ntwo\n\nthree"),
            ("a <b> & c <https://x.y>", "a &lt;b> & c <https://x.y>"),
            ("`<b>` <b> ``a ` <c>`` <d", "`<b>` &lt;b> ``a ` <c>`` &lt;d"),
            ("&lt; & &amp;", "&amp;lt; & &amp;amp;"),
            ("&#39; &#x2F; &#x; &1a; &a b;", "&amp;#39; &amp;#x2F; &#x; &1a; &a b;"),
            ("a\n```go\nx <- y\nz\n```\nb", "a\n```go\nx <- y\nz\n```\nb"),
            ("~~~~\n<a>\n~~~\n<b>\n~~~~\n<c>", "~~~~\n<a>\n~~~\n<b>\n~~~~\n&lt;c>"),
            ("a ` b <c>", "a ` b &lt;c>"),
            ("<https://x y> <mailto:a@b>", "&lt;https://x y> <mailto:a@b>"),
            ("trailing   \nx", "trailing  \nx"),
            ("ü <ß>\r\né", "ü &lt;ß>  \né"),
        ] {
            assert_eq!(to_server(text), want, "{text:?}");
        }
    }

    /// What the server gives for some texts, seen on version 2.9.1.
    #[test]
    fn from_the_server() {
        for (server, want) in [("A &lt;tags&gt; \\*stars* & a\\_b  \nsecond line", "A <tags> \\*stars* & a\\_b\nsecond line"), ("`a<b>` x &amp;lt;", "`a<b>` x &lt;"), ("a\n\n", "a")] {
            assert_eq!(from_server(server), want, "{server:?}");
        }
    }

    #[test]
    fn the_same_meaning() {
        for (a, b) in [("* a_b\n* c", "- a\\_b\n- c"), ("a\n\n\nb", "a\n\nb"), ("_x_ **y**", "*x* **y**"), ("a\r\nb ", "a\nb"), ("  + a", "- a")] {
            assert!(same_text(a, b), "{:?} {:?}", plain(a), plain(b));
        }
        assert!(!same_text("a b", "a c"));
    }
}
