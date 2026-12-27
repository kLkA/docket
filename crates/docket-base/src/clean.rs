use crate::tables;
use std::fmt::Write;

const JOINER: char = '\u{200d}';
const PICTURE: char = '\u{fe0f}';

/// Makes text from a service safe for a terminal. A control character can move the cursor or write to the clipboard, and a character that
/// nobody can see can hide a part of a text from the person who confirms it. So each one is written as `\x1b` or `\u202e`. New lines and
/// tabs stay; see [`line`].
///
/// The joiner and the picture sign of an emoji stay only inside an emoji.
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = '\0';
    let mut rest = s.chars();
    while let Some(c) = rest.next() {
        let before = std::mem::replace(&mut last, '\0');
        let next = rest.clone().next();
        if c == '\n' || c == '\t' {
            out.push(c);
        } else if c < ' ' || c == '\x7f' {
            let _ = write!(out, "\\x{:02x}", c as u32);
        } else if in_table(tables::HIDDEN, c) && !in_emoji(before, c, next) {
            let _ = if c > '\u{ffff}' { write!(out, "\\U{:08x}", c as u32) } else { write!(out, "\\u{:04x}", c as u32) };
        } else {
            out.push(c);
            last = c;
        }
    }
    out
}

/// [`clean`] for a value that has one line: a new line and a tab become `\n` and `\t`, so the value cannot add a line to the text around it.
pub fn line(s: &str) -> String {
    clean(s).replace('\n', "\\n").replace('\t', "\\t")
}

pub(crate) fn in_table(table: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    let n = table.partition_point(|&(_, end)| end < c);
    n < table.len() && table[n].0 <= c
}

fn symbol(c: char) -> bool {
    matches!(c, '^' | '`') || c != '\u{fffd}' && in_table(tables::SYMBOL, c)
}

/// Says if a joiner or a picture sign after `last` is a part of an emoji.
fn in_emoji(last: char, c: char, next: Option<char>) -> bool {
    match c {
        PICTURE => symbol(last) || last.is_ascii_digit() || "+<=>|~!\"#%&'*,./:;?@\\".contains(last) || in_table(tables::BEFORE_PICTURE, last),
        JOINER => (symbol(last) || last == PICTURE) && next.is_some_and(symbol),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_people_write() {
        for (given, want) in [
            ("Grüße, 日本語, привет", "Grüße, 日本語, привет"),
            ("👩‍💻 ❤️ 👍🏽 1️⃣ 🏳️‍🌈", "👩‍💻 ❤️ 👍🏽 1️⃣ 🏳️‍🌈"),
            ("a\tb\nc", "a\tb\nc"),
            ("a\u{200d}b", "a\\u200db"),
            ("👍\u{200d}a", "👍\\u200da"),
            ("a\u{fe0f}", "a\\ufe0f"),
            ("👍\u{fe0f}\u{fe0f}", "👍\u{fe0f}\\ufe0f"),
            ("a\u{fe0f}\u{200d}👍", "a\\ufe0f\\u200d👍"),
            ("👍\u{200d}\u{fffd}", "👍\\u200d\u{fffd}"),
            ("\u{e0041}", "\\U000e0041"),
        ] {
            assert_eq!(clean(given), want, "{given:?}");
        }
        assert_eq!(line("a\tb\nc"), "a\\tb\\nc");
    }

    #[test]
    fn hides_nothing() {
        let nasty = "\x1b]52;c;AAAA\x07 \x1b[2K\r\x08\x7f\u{85}\u{9b}31m\u{ad}\u{61c}\u{200b}\u{200c}\u{200d}\u{200e}\u{202e}\u{2028}\u{2029}\u{2066}\u{2060}\u{feff}\u{fe0f}\u{3164}\u{e0041}";
        let out = clean(nasty);
        assert!(out.chars().all(|c| !c.is_control() && !in_table(tables::HIDDEN, c)), "{out:?}");
        assert_eq!(clean(&out), out);
    }
}
