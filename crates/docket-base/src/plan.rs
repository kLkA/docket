use crate::clean::line;
use crate::hash;
use crate::json::{self, record, some_list, Mismatch, Value};
use crate::refusal::{refuse, Code, Refusal, Result};
use crate::report::Account;
use crate::text::{self, HOUR, SECOND};
use crate::time::Time;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The age at which a plan stops working when [`PlanOptions`] sets no other, in nanoseconds.
pub const PLAN_LIFE: i64 = HOUR;

/// One value that a write sets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub field: String,
    pub from: String,
    pub to: String,
}

impl Change {
    pub fn new(field: impl Into<String>, from: impl Into<String>, to: impl Into<String>) -> Change {
        Change { field: field.into(), from: from.into(), to: to.into() }
    }
}

/// A write that did not run yet. The hash covers every other field, so a plan that was changed after it was shown does not run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub service: String,
    /// The identity that made the plan. Only this account can apply it.
    pub account: Account,
    pub action: String,
    /// Names the object for a person.
    pub target: String,
    pub changes: Vec<Change>,
    pub warnings: Vec<String>,
    /// The state of the target that the plan was made for.
    pub basis: BTreeMap<String, String>,
    /// The input of the write as a JSON text, for the client that made the plan.
    pub payload: String,
    pub created: Time,
    pub expires: Time,
    /// Makes two plans of the same write different, so each can run once.
    pub nonce: String,
    pub hash: String,
}

/// Says how to make a plan. The default uses the real time, a nonce by chance and the usual life. `now` and `nonce` are for tests.
#[derive(Clone, Default)]
pub struct PlanOptions {
    pub now: Option<Clock>,
    pub nonce: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    /// How long a new plan works, in nanoseconds. Zero is [`PLAN_LIFE`]. The end is part of the hash, so the life of a plan that exists does
    /// not change.
    pub life: i64,
}

/// Replaces the time in a test.
pub type Clock = Arc<dyn Fn() -> Time + Send + Sync>;

pub(crate) fn now(clock: &Option<Clock>) -> Time {
    clock.as_ref().map_or_else(Time::now, |f| f())
}

/// The first 12 characters of a hash.
pub fn short(hash: &str) -> &str {
    hash.get(..12).unwrap_or(hash)
}

impl Plan {
    /// Fills the times, the nonce, the payload and the hash of a draft.
    pub fn seal(mut self, options: &PlanOptions, payload: &Value) -> Result<Plan> {
        let life = match options.life {
            0 => PLAN_LIFE,
            n if n < SECOND => {
                let cause = format!("a plan cannot live for {}; the shortest life is one second", text::duration(n));
                return Err(refuse(Code::InvalidInput, "set the life of a plan", cause, "give a time such as 30m or 8h").into());
            }
            n => n,
        };
        self.payload = payload.encode();
        self.created = now(&options.now).whole();
        self.expires = self.created.add(life).whole();
        self.nonce = options.nonce.as_ref().map_or_else(hash::random_text, |f| f());
        self.hash = self.sum();
        Ok(self)
    }

    fn json(&self, hash: &str) -> Value {
        let change = |c: &Change| record([("field", Some((&c.field).into())), ("from", Some((&c.from).into())), ("to", Some((&c.to).into()))]);
        let changes = if self.changes.is_empty() { Value::Null } else { self.changes.iter().map(change).collect() };
        record([
            ("service", Some((&self.service).into())),
            ("account", Some(self.account.to_json())),
            ("action", Some((&self.action).into())),
            ("target", Some((&self.target).into())),
            ("changes", Some(changes)),
            ("warnings", some_list(&self.warnings)),
            ("basis", Some(if self.basis.is_empty() { Value::Null } else { (&self.basis).into() })),
            ("payload", Some(Value::Raw(self.payload.clone()))),
            ("created", Some(self.created.exact().into())),
            ("expires", Some(self.expires.exact().into())),
            ("nonce", Some((&self.nonce).into())),
            ("hash", Some(hash.into())),
        ])
    }

    pub fn to_json(&self) -> Value {
        self.json(&self.hash)
    }

    pub fn from_json(text: &str) -> Result<Plan> {
        Ok(Plan::read(text)?)
    }

    fn read(text: &str) -> std::result::Result<Plan, Mismatch> {
        let v = json::parse(text)?;
        let time = |key: &str| {
            let text = v.read_str(key)?;
            // Another form of the same time would not fit the hash.
            Time::parse(&text).filter(|t| t.exact() == text).ok_or_else(|| Mismatch(format!("the value of {key} is not a time in UTC")))
        };
        let account = v.read_object("account")?;
        let mut changes = vec![];
        for c in v.read_list("changes")? {
            changes.push(Change { field: c.read_str("field")?, from: c.read_str("from")?, to: c.read_str("to")? });
        }
        let payload = json::raw_members(text)?.into_iter().rev().find(|(k, _)| k == "payload").map_or("null", |(_, raw)| raw);
        Ok(Plan {
            service: v.read_str("service")?,
            account: Account { id: account.read_str("id")?, name: account.read_str("name")?, kind: account.read_str("kind")?, site: account.read_str("site")? },
            action: v.read_str("action")?,
            target: v.read_str("target")?,
            changes,
            warnings: v.read_strings("warnings")?,
            basis: v.read_texts("basis")?,
            payload: payload.to_string(),
            created: time("created")?,
            expires: time("expires")?,
            nonce: v.read_str("nonce")?,
            hash: v.read_str("hash")?,
        })
    }

    fn sum(&self) -> String {
        hash::sha256(self.json("").encode().as_bytes())
    }

    pub(crate) fn tried(&self) -> String {
        format!("apply the plan {} ({})", short(&self.hash), self.action)
    }

    pub(crate) fn unusable(&self, cause: impl Into<String>) -> Refusal {
        refuse(Code::PlanUnusable, self.tried(), cause, "make a new plan")
    }

    /// Checks the hash and the age of a plan.
    pub fn verify(&self, now: Time) -> Result<()> {
        if self.sum() != self.hash {
            return Err(self.unusable("the content of the plan does not match its hash, so it is not the plan that was shown").into());
        }
        if now > self.expires {
            return Err(self.unusable(format!("the plan is too old; it was valid until {}", self.expires.rfc3339())).into());
        }
        Ok(())
    }

    /// The plan for a person, with the whole text of every change. Every value goes through [`line`], and each line that belongs to a value
    /// starts with a sign, so a value cannot look like a line of the plan itself.
    pub fn text(&self) -> String {
        let row = |name: &str, value: &str| format!("  {:<12} {value}\n", format!("{name}:"));
        let block = |sign: &str, text: &str| match text {
            "" => String::new(),
            _ => text.split('\n').map(|l| format!("    {sign} {}\n", line(l))).collect(),
        };
        let mut out = format!("plan: {} {} (nothing is written yet)\n", line(&self.service), line(&self.action));
        out += &row("as", &line(&self.account.to_string()));
        out += &row("target", &line(&self.target));
        for c in &self.changes {
            if c.from.contains('\n') || c.to.contains('\n') || c.from.len() + c.to.len() > 80 {
                out += &(row("change", &line(&c.field)) + &block("-", &c.from) + &block("+", &c.to));
            } else {
                out += &row("change", &format!("{}: {} -> {}", line(&c.field), quoted(&c.from), quoted(&c.to)));
            }
        }
        for w in &self.warnings {
            out += &row("warning", &line(w));
        }
        out + &row("valid until", &self.expires.rfc3339()) + &row("hash", &line(&self.hash))
    }
}

fn quoted(s: &str) -> String {
    if s.is_empty() {
        return "(empty)".into();
    }
    format!("\"{}\"", line(s).replace('"', "\\\""))
}

/// Names the keys whose values differ, with both values.
pub(crate) fn difference(seen: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> String {
    let keys: BTreeSet<_> = seen.keys().chain(now.keys()).collect();
    let of = |m: &BTreeMap<String, String>, k: &String| m.get(k).cloned().unwrap_or_default();
    let changed = keys.into_iter().map(|k| (k, of(seen, k), of(now, k))).filter(|(_, a, b)| a != b);
    changed.map(|(k, a, b)| format!("{k} was {} and is {}", quoted(&a), quoted(&b))).collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::text::MINUTE;

    /// 2030-01-02T12:00:00Z
    pub const NOON: Time = Time { seconds: 1_893_585_600, nanos: 0 };

    pub fn clock(at: Time) -> Option<Clock> {
        Some(Arc::new(move || at))
    }

    pub fn alice() -> Account {
        Account { id: "u1".into(), name: "Alice".into(), kind: String::new(), site: "https://example.com".into() }
    }

    pub fn draft() -> Plan {
        Plan {
            service: "s".into(),
            account: alice(),
            action: "set".into(),
            target: "x".into(),
            changes: vec![Change::new("f", "a", "b")],
            basis: [("rev".into(), "1".into())].into(),
            ..Plan::default()
        }
    }

    pub fn plan() -> Plan {
        draft().seal(&PlanOptions { now: clock(NOON), ..PlanOptions::default() }, &json::map([("text", "a < b & c".into())])).unwrap()
    }

    #[test]
    fn a_plan_comes_back() {
        let p = plan();
        let text = json::indent(&p.to_json().encode());
        let back = Plan::from_json(&text).unwrap();
        back.verify(NOON).unwrap();
        assert_eq!(json::parse(&back.payload).unwrap().get("text").text(), "a < b & c");
        for (from, to) in [("\"b\"", "\"c\""), ("a \\u003c b", "x"), ("Alice", "Bob"), ("2030-01-02T13", "2030-01-02T14")] {
            assert!(text.contains(from), "{from} in {text}");
            let changed = Plan::from_json(&text.replace(from, to)).unwrap();
            assert_eq!(changed.verify(NOON).unwrap_err().code(), Some(Code::PlanUnusable));
        }
        for bad in ["", "[]", "{\"created\":1}", &text.replace("Z\"", "+00:00\"")] {
            assert!(Plan::from_json(bad).is_err());
        }
    }

    #[test]
    fn the_life_of_a_plan() {
        for (life, works) in [(0, HOUR), (SECOND, SECOND), (90 * MINUTE, 90 * MINUTE), (48 * HOUR, 48 * HOUR)] {
            let p = draft().seal(&PlanOptions { now: clock(NOON), life, nonce: None }, &Value::Null).unwrap();
            p.verify(NOON.add(works)).unwrap();
            assert!(p.verify(NOON.add(works + SECOND)).is_err());
        }
        for life in [-HOUR, SECOND / 1000] {
            let e = draft().seal(&PlanOptions { life, ..PlanOptions::default() }, &Value::Null).unwrap_err();
            assert_eq!(e.code(), Some(Code::InvalidInput));
        }
    }

    /// Everything that can control a terminal, hide, change the direction, or add a line.
    const NASTY: &str = "\x1b]52;c;AAAA\x07 \x1b[2K\r\x08\t\n  hash:        000\n\x7f\u{85}\u{ad}\u{200b}\u{202e}\u{2028}\u{feff}\u{3164}";

    #[test]
    fn no_value_reaches_the_terminal_as_it_is() {
        let n = || NASTY.to_string();
        let mut p = Plan { service: n(), account: Account { id: n(), name: n(), kind: n(), site: n() }, action: n(), target: n(), warnings: vec![n()], hash: n(), ..Plan::default() };
        p.changes = vec![Change::new(n(), n(), n()), Change::new("short\nhash: 1", "\x1b[1m\"", "\u{202e}")];
        let text = p.text();
        assert!(!text.chars().any(|c| c != '\n' && (c.is_control() || "\u{ad}\u{200b}\u{202e}\u{2028}\u{feff}\u{3164}".contains(c))), "{text:?}");
        for l in text.lines() {
            let known = ["plan: ", "    - ", "    + ", "  as: ", "  target: ", "  change: ", "  warning: ", "  valid until: ", "  hash:        \\x1b"];
            assert!(known.iter().any(|k| l.starts_with(k)), "a value made its own line: {l:?}");
        }
        let p = Plan { changes: vec![Change::new("text", "a", "b\" -> \"c")], ..Plan::default() };
        assert!(p.text().contains(r#"text: "a" -> "b\" -> \"c""#));
    }
}
