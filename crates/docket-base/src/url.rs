//! Addresses: the parts of one, and the signs that must be written as a code.

use std::collections::BTreeMap;

/// The parameters of a query or a form. The names are sorted when they are sent.
pub type Values = BTreeMap<String, Vec<String>>;

/// Makes [`Values`] with one value for each name.
pub fn values<const N: usize>(pairs: [(&str, &str); N]) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_string(), vec![v.to_string()])).collect()
}

fn escape(s: &str, keep: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || keep.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Writes a text as one part of a path.
pub fn escape_path(s: &str) -> String {
    escape(s, "-_.~$&+=:@")
}

/// Writes a text as a name or a value of a query.
pub fn escape_query(s: &str) -> String {
    escape(s, "-_.~ ").replace(' ', "+")
}

/// Takes the codes such as `%20` back. None means that one of them is broken.
pub fn unescape(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let digit = |b: Option<u8>| (b? as char).to_digit(16);
            out.push((digit(bytes.next())? * 16 + digit(bytes.next())?) as u8);
        } else {
            out.push(b);
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Writes the parameters as the text of a query.
pub fn encode(values: &Values) -> String {
    let pairs = values.iter().flat_map(|(k, all)| all.iter().map(move |v| format!("{}={}", escape_query(k), escape_query(v))));
    pairs.collect::<Vec<_>>().join("&")
}

/// Reads the text of a query.
pub fn decode(query: &str) -> Values {
    let mut out = Values::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if let (Some(k), Some(v)) = (unescape(&k.replace('+', " ")), unescape(&v.replace('+', " "))) {
            out.entry(k).or_default().push(v);
        }
    }
    out
}

/// The parts of an address, as they stand in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    /// A user name in the address, also an empty one.
    pub user: Option<String>,
    /// The name of the server, with the port.
    pub host: String,
    pub path: String,
    pub query: Option<String>,
}

impl Url {
    /// Reads an address, or a part of one. None means that the text is no address.
    pub fn parse(text: &str) -> Option<Url> {
        if text.chars().any(|c| c < ' ' || c == '\x7f') {
            return None;
        }
        let mut out = Url::default();
        let text = text.split('#').next()?;
        let mut rest = text;
        if let Some((scheme, after)) = text.split_once(':') {
            let mut letters = scheme.chars();
            if letters.next().is_some_and(|c| c.is_ascii_alphabetic()) && letters.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
                (out.scheme, rest) = (scheme.to_ascii_lowercase(), after);
            } else if !scheme.contains('/') {
                return None;
            }
        }
        if let Some((path, query)) = rest.split_once('?') {
            (rest, out.query) = (path, Some(query.to_string()));
        }
        if let Some(after) = rest.strip_prefix("//") {
            let end = after.find('/').unwrap_or(after.len());
            let mut host = &after[..end];
            rest = &after[end..];
            if let Some((user, h)) = host.rsplit_once('@') {
                (out.user, host) = (Some(user.to_string()), h);
            }
            let port = match host.strip_prefix('[') {
                Some(h) => h.split_once(']')?.1,
                None => &host[host.find(':').unwrap_or(host.len())..],
            };
            let port_ok = port.is_empty() || port.strip_prefix(':').is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()));
            if !port_ok || host.chars().any(|c| c == ' ' || "\"<>\\^`{|}%".contains(c)) {
                return None;
            }
            out.host = host.to_string();
        }
        unescape(rest)?;
        out.path = rest.to_string();
        Some(out)
    }

    /// The name of the server without the port.
    pub fn name(&self) -> &str {
        match self.host.strip_prefix('[') {
            Some(h) => h.split(']').next().unwrap_or(h),
            None => self.host.split(':').next().unwrap_or(""),
        }
    }

    /// The address of the server alone.
    pub fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.host)
    }

    /// The server is this computer.
    pub fn is_local(&self) -> bool {
        let name = self.name();
        name == "localhost"
            || name.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
                std::net::IpAddr::V4(ip) => ip.is_loopback(),
                std::net::IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback()),
            })
    }

    /// The path in a form that can be sent. A sign that has no place in a path becomes a code.
    pub fn sent_path(&self) -> String {
        escape(&self.path, "-_.~$&+=:@/;,!'()*%[]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let u = Url::parse("HTTPS://me:pw@a.example:8443/x%20y?q=1#z").unwrap();
        assert_eq!(
            (u.scheme.as_str(), u.user.as_deref(), u.host.as_str(), u.name(), u.path.as_str(), u.query.as_deref()),
            ("https", Some("me:pw"), "a.example:8443", "a.example", "/x%20y", Some("q=1"))
        );
        assert_eq!(Url::parse("http://[::1]:80/").unwrap().name(), "::1");
        for local in ["http://localhost:1", "http://127.0.0.1", "http://[::1]:8"] {
            assert!(Url::parse(local).unwrap().is_local(), "{local}");
        }
        for other in ["http://localhost.example", "http://10.0.0.1", "http://127.0.0.1.example", "http://a.example"] {
            assert!(!Url::parse(other).unwrap().is_local(), "{other}");
        }
        for bad in ["http://a b", "http://a:x", "http://a/%zz", "a\nb", ":x", "http://[::1", "1a:b"] {
            assert_eq!(Url::parse(bad), None, "{bad}");
        }
        assert_eq!(Url::parse("no address").unwrap().host, "");
    }

    #[test]
    fn signs() {
        assert_eq!(escape_path("a b/ü;:@"), "a%20b%2F%C3%BC%3B:@");
        let v = values([("b", "x y&z"), ("a", "ü")]);
        assert_eq!(encode(&v), "a=%C3%BC&b=x+y%26z");
        assert_eq!(decode(&encode(&v)), v);
    }
}
