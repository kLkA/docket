use crate::json::{map, Value};
use crate::text::quote;

/// A picture. A host draws it in the colour of its text, so it has one colour.
#[derive(Clone, Debug)]
pub struct Icon {
    pub mime_type: String,
    pub text: String,
}

const SVG_TYPE: &str = "image/svg+xml";
const SVG_SPACE: &str = "http://www.w3.org/2000/svg";
/// The largest icon in bytes.
const MAX_ICON: usize = 4 << 10;
const BOXES: [&str; 2] = ["0 0 16 16", "0 0 24 24"];
const ELEMENTS: [&str; 10] = ["svg", "title", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon"];
/// The geometry and the settings of a line. The colours are checked on their own.
const ATTRIBUTES: [&str; 24] = [
    "d",
    "x",
    "y",
    "width",
    "height",
    "rx",
    "ry",
    "r",
    "cx",
    "cy",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
    "transform",
    "fill-rule",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "role",
];

impl Icon {
    /// An icon from the text of an SVG file.
    pub fn svg(text: &str) -> Icon {
        Icon { mime_type: SVG_TYPE.into(), text: text.trim().into() }
    }

    pub fn to_json(&self) -> Value {
        map([("mimeType", (&self.mime_type).into()), ("text", (&self.text).into())])
    }

    /// Says what is wrong with an icon. The rules leave no way to run a script or to load something. A host uses the icon only when they
    /// hold, because it comes from another program.
    pub fn check(&self) -> Result<(), String> {
        if self.mime_type != SVG_TYPE {
            return Err(format!("the type is {} and not {SVG_TYPE}", quote(&self.mime_type)));
        }
        if self.text.len() > MAX_ICON {
            return Err(format!("it has {} bytes, and {MAX_ICON} is the limit", self.text.len()));
        }
        let broken = |why: &str| Err(format!("it is no SVG: {why}"));
        let mut rest = self.text.as_str();
        let mut open: Vec<&str> = vec![];
        let mut roots = 0;
        while !rest.is_empty() {
            let Some(at) = rest.find('<') else {
                return Err("it has a text outside a title".into());
            };
            let text = &rest[..at];
            if !text.trim().is_empty() {
                if open.last() != Some(&"title") {
                    return Err("it has a text outside a title".into());
                }
                if text.contains('&') || text.chars().any(|c| c < ' ' && !matches!(c, '\n' | '\t' | '\r')) {
                    return broken("a title has a sign that is not allowed");
                }
            }
            rest = &rest[at + 1..];
            if rest.starts_with(['!', '?']) {
                return Err("it has something else than elements, such as a comment or an instruction".into());
            }
            if let Some(end) = rest.strip_prefix('/') {
                let Some((name, after)) = end.split_once('>') else {
                    return broken("an element is not closed");
                };
                if open.pop() != Some(name.trim_end()) {
                    return broken("an element ends that is not open");
                }
                rest = after;
                continue;
            }
            let (name, attributes, closed, after) = start(rest)?;
            if open.is_empty() {
                roots += 1;
            }
            element(name, &attributes, open.is_empty())?;
            if !closed {
                open.push(name);
            }
            rest = after;
        }
        if !open.is_empty() {
            return broken("an element is not closed");
        }
        if roots != 1 {
            return Err("it must have one element svg".into());
        }
        Ok(())
    }
}

type Start<'a> = (&'a str, Vec<(&'a str, &'a str)>, bool, &'a str);

/// Reads the start of an element after its `<`: the name, the attributes, if it is also the end, and the rest.
fn start(text: &str) -> Result<Start<'_>, String> {
    let word = |s: &str| s.find(|c: char| !(c.is_ascii_alphanumeric() || "-_:.".contains(c))).unwrap_or(s.len());
    let broken = || "it is no SVG: the start of an element is wrong".to_string();
    let (name, mut rest) = text.split_at(word(text));
    if name.is_empty() {
        return Err(broken());
    }
    let mut attributes: Vec<(&str, &str)> = vec![];
    loop {
        let next = rest.trim_start_matches([' ', '\n', '\t', '\r']);
        if let Some(after) = next.strip_prefix("/>") {
            return Ok((name, attributes, true, after));
        }
        if let Some(after) = next.strip_prefix('>') {
            return Ok((name, attributes, false, after));
        }
        let (key, after) = next.split_at(word(next));
        // Without a space the attribute would belong to the one before it.
        if key.is_empty() || next.len() == rest.len() || attributes.iter().any(|(k, _)| *k == key) {
            return Err(broken());
        }
        let after = after.trim_start().strip_prefix('=').ok_or_else(broken)?.trim_start();
        let mark = after.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or_else(broken)?;
        let (value, after) = after[1..].split_once(mark).ok_or_else(broken)?;
        if value.contains(['&', '<']) {
            return Err(format!("the value of {} is not allowed", quote(key)));
        }
        attributes.push((key, value));
        rest = after;
    }
}

fn element(name: &str, attributes: &[(&str, &str)], root: bool) -> Result<(), String> {
    let space = !root || attributes.contains(&("xmlns", SVG_SPACE));
    if !space || !ELEMENTS.contains(&name) || root != (name == "svg") {
        return Err(format!("the element {} is not allowed here; the root is svg with xmlns={}", quote(name), quote(SVG_SPACE)));
    }
    let mut boxed = false;
    for &(key, value) in attributes {
        match key {
            _ if key.contains(':') => return Err(format!("the attribute {key} is not allowed")),
            "xmlns" if root => {}
            "viewBox" if root => {
                if !BOXES.contains(&value) {
                    return Err(format!("the view box is {} and not {}", quote(value), BOXES.join(" or ")));
                }
                boxed = true;
            }
            "fill" | "stroke" => {
                if value != "none" && value != "currentColor" {
                    return Err(format!("the colour {} is not allowed; use none or currentColor", quote(value)));
                }
            }
            _ if !ATTRIBUTES.contains(&key) => return Err(format!("the attribute {} is not allowed", quote(key))),
            _ if value.to_ascii_lowercase().contains("url") || value.contains([':', '&', '<', '>', '\\']) => return Err(format!("the value of {} is not allowed", quote(key))),
            _ => {}
        }
    }
    if root && !boxed {
        return Err(format!("the view box is missing; it is {}", BOXES.join(" or ")));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const GOOD: &str =
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" role="img"><title>notes</title><g><path d="M3 2h10"/></g></svg>"#;

    #[test]
    fn only_a_drawing_is_allowed() {
        for good in [GOOD.to_string(), GOOD.replacen("16 16", "24 24", 1), GOOD.replace("><", ">\n  <")] {
            Icon::svg(&good).check().unwrap();
        }
        let twice = format!("</svg>{GOOD}");
        let long = "M3 2h10".repeat(700);
        for (from, to) in [
            ("<g>", "<script>alert(1)</script><g>"),
            ("<g>", r#"<image x="1"/><g>"#),
            ("<g>", r#"<use x="1"/><g>"#),
            ("<g>", "<foreignObject/><g>"),
            ("<g>", "<animate/><g>"),
            ("<g>", "<style>a{}</style><g>"),
            ("<g>", r#"<g onclick="x">"#),
            ("<g>", r#"<g style="fill:red">"#),
            ("<g>", r#"<g href="x">"#),
            ("<g>", r#"<g xmlns:x="http://a.example" x:href="y">"#),
            ("<g>", r#"<g xmlns="http://www.w3.org/1999/xhtml">"#),
            ("<g>", r#"<g fill="none"stroke="none">"#),
            ("<g>", r#"<g fill="none" fill="none">"#),
            ("<g>", "<g fill=none>"),
            (r#"d="M3 2h10""#, r##"d="url(#a)""##),
            (r#"d="M3 2h10""#, r##"d="&#117;rl(#a)""##),
            ("currentColor", "#ff0000"),
            (r#"fill="none""#, r##"fill="url(#a)""##),
            ("0 0 16 16", "0 0 32 32"),
            (r#"viewBox="0 0 16 16""#, ""),
            (r#"xmlns="http://www.w3.org/2000/svg""#, ""),
            ("http://www.w3.org/2000/svg", "http://www.w3.org/1999/xhtml"),
            ("<g>", "<!-- x --><g>"),
            ("<svg", "<?xml-stylesheet href='x'?><svg"),
            ("<svg", "<!DOCTYPE svg><svg"),
            ("<g>", "<![CDATA[x]]><g>"),
            ("<g>", "hello<g>"),
            ("</svg>", &twice),
            ("</svg>", ""),
            ("</g>", ""),
            ("</svg>", "</svg>x"),
            ("M3 2h10", &long),
        ] {
            let bad = GOOD.replacen(from, to, 1);
            assert_ne!(bad, GOOD, "{to} changes nothing");
            assert!(Icon::svg(&bad).check().is_err(), "{bad}");
        }
        assert!(Icon { mime_type: "image/png".into(), text: GOOD.into() }.check().is_err());
        assert!(Icon::svg("").check().is_err());
    }
}
