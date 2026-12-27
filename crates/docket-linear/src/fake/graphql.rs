//! Reads a request of GraphQL, compares it with the schema and picks the fields for the answer. So a name that the schema does not have is an
//! error here too, and not only at the real service.

use docket_base::json::{self, Value as Json};
use docket_base::text::quote;
use docket_base::Time;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::OnceLock;

/// The text of an error in the request.
type Checked<T> = Result<T, String>;

/// A type such as `[String!]!`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Kind {
    name: String,
    list: Option<Box<Kind>>,
    must: bool,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.list {
            Some(k) => write!(f, "[{k}]")?,
            None => f.write_str(&self.name)?,
        }
        f.write_str(if self.must { "!" } else { "" })
    }
}

impl Kind {
    fn base(&self) -> &str {
        self.list.as_ref().map_or(&self.name, |k| k.base())
    }

    fn quoted(&self) -> String {
        quote(&self.to_string())
    }
}

struct Member {
    kind: Kind,
    args: BTreeMap<String, Kind>,
}

struct Definition {
    input: bool,
    fields: BTreeMap<String, Member>,
}

type Schema = BTreeMap<String, Definition>;

/// A value in a request.
enum Arg {
    Variable(String),
    Value(Json),
    List(Vec<Arg>),
    Object(Vec<(String, Arg)>),
}

struct Selection {
    name: String,
    args: Vec<(String, Arg)>,
    sub: Vec<Selection>,
}

/// A selection that fits the schema, with the values of its arguments.
pub(super) struct Field {
    pub(super) name: String,
    pub(super) args: Json,
    pub(super) sub: Vec<Field>,
}

/// One operation.
pub(super) struct Document {
    pub(super) name: String,
    pub(super) mutation: bool,
    vars: BTreeMap<String, Kind>,
    roots: Vec<Selection>,
}

struct Reader<'a> {
    tokens: Vec<&'a str>,
    at: usize,
}

/// The length of the token at the start of a text.
fn token(text: &str) -> usize {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let run = |s: &str, fits: &dyn Fn(char) -> bool| s.find(|c| !fits(c)).unwrap_or(s.len());
    let first = text.chars().next().unwrap_or(' ');
    let digits = text.strip_prefix('-').unwrap_or(text);
    if first == '"' {
        let mut escaped = true;
        for (at, c) in text.char_indices() {
            if c == '"' && !escaped {
                return at + 1;
            }
            escaped = at > 0 && c == '\\' && !escaped;
        }
    } else if digits.starts_with(|c: char| c.is_ascii_digit()) {
        let number = |c: char| c.is_ascii_digit();
        let mut n = text.len() - digits.len() + run(digits, &number);
        if let Some(rest) = text[n..].strip_prefix('.').filter(|r| r.starts_with(number)) {
            n += 1 + run(rest, &number);
        }
        return n;
    } else if word(first) {
        return run(text, &word);
    }
    first.len_utf8()
}

impl<'a> Reader<'a> {
    fn new(mut text: &'a str) -> Reader<'a> {
        let mut tokens = Vec::new();
        loop {
            text = text.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
            if text.is_empty() {
                return Reader { tokens, at: 0 };
            }
            if text.starts_with('#') {
                text = &text[text.find('\n').unwrap_or(text.len())..];
                continue;
            }
            let (t, rest) = text.split_at(token(text));
            tokens.push(t);
            text = rest;
        }
    }

    /// The next token, or "" at the end.
    fn peek(&self) -> &'a str {
        self.tokens.get(self.at).copied().unwrap_or("")
    }

    fn next(&mut self) -> &'a str {
        let t = self.peek();
        self.at += 1;
        t
    }

    fn take(&mut self, t: &str) -> bool {
        let found = self.peek() == t;
        self.at += usize::from(found);
        found
    }

    fn want(&mut self, t: &str) -> Checked<()> {
        match self.next() {
            got if got == t => Ok(()),
            got => Err(format!("Syntax Error: Expected {}, found {}.", quote(t), quote(got))),
        }
    }

    fn kind(&mut self) -> Checked<Kind> {
        let mut k = Kind::default();
        if self.take("[") {
            k.list = Some(Box::new(self.kind()?));
            self.want("]")?;
        } else {
            k.name = self.next().into();
        }
        k.must = self.take("!");
        Ok(k)
    }

    fn schema(&mut self) -> Checked<Schema> {
        let mut out = Schema::new();
        while !self.peek().is_empty() {
            let mut d = Definition { input: self.next() == "input", fields: BTreeMap::new() };
            let name = self.next();
            self.want("{")?;
            while !self.take("}") {
                let field = self.next();
                let mut args = BTreeMap::new();
                if self.take("(") {
                    while !self.take(")") {
                        let n = self.next();
                        self.want(":")?;
                        args.insert(n.to_string(), self.kind()?);
                    }
                }
                self.want(":")?;
                d.fields.insert(field.into(), Member { kind: self.kind()?, args });
            }
            out.insert(name.into(), d);
        }
        Ok(out)
    }

    fn value(&mut self) -> Checked<Arg> {
        Ok(match self.next() {
            "$" => Arg::Variable(self.next().into()),
            "{" => {
                let mut out = Vec::new();
                while !self.take("}") {
                    let n = self.next();
                    self.want(":")?;
                    out.push((n.to_string(), self.value()?));
                }
                Arg::Object(out)
            }
            "[" => {
                let mut out = Vec::new();
                while !self.take("]") {
                    out.push(self.value()?);
                }
                Arg::List(out)
            }
            // The other values look as in JSON.
            t => Arg::Value(json::parse(t).map_err(|_| format!("Syntax Error: Unexpected {}.", quote(t)))?),
        })
    }

    fn selections(&mut self) -> Checked<Vec<Selection>> {
        let mut out = Vec::new();
        self.want("{")?;
        while !self.take("}") {
            let mut s = Selection { name: self.next().into(), args: vec![], sub: vec![] };
            if s.name.is_empty() {
                return Err("Syntax Error: Expected a name.".into());
            }
            if self.take("(") {
                while !self.take(")") {
                    let n = self.next();
                    self.want(":")?;
                    s.args.push((n.into(), self.value()?));
                }
            }
            if self.peek() == "{" {
                s.sub = self.selections()?;
            }
            out.push(s);
        }
        Ok(out)
    }
}

fn schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| Reader::new(include_str!("schema.graphql")).schema().expect("the schema of the fake"))
}

pub(super) fn parse(text: &str) -> Checked<Document> {
    let mut r = Reader::new(text);
    let mut d = Document { mutation: r.next() == "mutation", name: r.next().into(), vars: BTreeMap::new(), roots: vec![] };
    if r.take("(") {
        while !r.take(")") {
            r.want("$")?;
            let n = r.next();
            r.want(":")?;
            d.vars.insert(n.into(), r.kind()?);
        }
    }
    d.roots = r.selections()?;
    match r.peek() {
        "" => Ok(d),
        t => Err(format!("Syntax Error: Unexpected {}.", quote(t))),
    }
}

/// The largest cost of one query in points.
const MAX_COST: f64 = 10000.0;

impl Document {
    /// Compares the operation with the schema, and gives its first fields and its cost.
    pub(super) fn check(&self, vars: &Json) -> Checked<(Vec<Field>, f64)> {
        let mut used = BTreeSet::new();
        let (cost, fields) = self.compare(if self.mutation { "Mutation" } else { "Query" }, &self.roots, vars, &mut used)?;
        if let Some(v) = self.vars.keys().find(|v| !used.contains(*v)) {
            return Err(format!("Variable \"${v}\" is never used in operation {}.", quote(&self.name)));
        }
        let cost = cost.ceil();
        if cost > MAX_COST {
            return Err(format!("Query too complex: {cost} points."));
        }
        Ok((fields, cost))
    }

    /// Compares selections with a type, replaces variables with their values, and gives the cost as the page about rate limits computes it: 0.1
    /// for a property, 1 for an object, and a connection multiplies what is in it with its page size.
    fn compare(&self, on: &str, all: &[Selection], vars: &Json, used: &mut BTreeSet<String>) -> Checked<(f64, Vec<Field>)> {
        let (mut cost, mut out) = (0.0, Vec::new());
        for s in all {
            let m = schema().get(on).and_then(|d| d.fields.get(&s.name)).ok_or_else(|| format!("Cannot query field {} on type {}.", quote(&s.name), quote(on)))?;
            for (n, k) in m.args.iter().filter(|(_, k)| k.must) {
                if !s.args.iter().any(|(a, v)| a == n && !matches!(v, Arg::Value(Json::Null))) {
                    return Err(format!("Field {} argument {} of type {} is required, but it was not provided.", quote(&s.name), quote(n), k.quoted()));
                }
            }
            let mut args = Json::Object(vec![]);
            for (n, v) in &s.args {
                let k = m.args.get(n).ok_or_else(|| format!("Unknown argument {} on field {} of type {}.", quote(n), quote(&s.name), quote(on)))?;
                if let Some(v) = self.fill(k, v, vars, used)? {
                    args.set(n, coerce(n, k, &v)?);
                }
            }
            let compound = schema().contains_key(m.kind.base());
            if compound == s.sub.is_empty() {
                return Err(format!("Field {} of type {} has a wrong selection.", quote(&s.name), m.kind.quoted()));
            }
            let mut sub = Vec::new();
            if compound {
                let (inner, fields) = self.compare(m.kind.base(), &s.sub, vars, used)?;
                sub = fields;
                let mut part = 1.0 + inner;
                if m.args.contains_key("first") {
                    let size = args.get("first").number().unwrap_or(50.0);
                    if !(1.0..=250.0).contains(&size) {
                        return Err("Argument \"first\" must be between 1 and 250.".into());
                    }
                    part = (part - 1.0) * size; // the connection itself is free, as the examples on the page show
                }
                cost += part;
            } else {
                cost += 0.1;
            }
            out.push(Field { name: s.name.clone(), args, sub });
        }
        Ok((cost, out))
    }

    /// Replaces variables. None is a variable without a value.
    fn fill(&self, k: &Kind, v: &Arg, vars: &Json, used: &mut BTreeSet<String>) -> Checked<Option<Json>> {
        let none = Kind::default();
        Ok(Some(match v {
            Arg::Value(v) => v.clone(),
            Arg::Variable(name) => {
                let declared = self.vars.get(name).ok_or_else(|| format!("Variable \"${name}\" is not defined."))?;
                used.insert(name.clone());
                let open = |k: &Kind| Kind { must: false, ..k.clone() };
                if open(declared) != open(k) || k.must && !declared.must {
                    return Err(format!("Variable \"${name}\" of type {} used in position expecting type {}.", declared.quoted(), k.quoted()));
                }
                if declared.must && vars.get(name).is_null() {
                    return Err(format!("Variable \"${name}\" of required type {} was not provided.", declared.quoted()));
                }
                return Ok(vars.members().iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()));
            }
            Arg::Object(all) => {
                let mut out = Json::Object(vec![]);
                for (n, x) in all {
                    let inner = schema().get(k.base()).and_then(|d| d.fields.get(n)).map_or(&none, |m| &m.kind);
                    if let Some(x) = self.fill(inner, x, vars, used)? {
                        out.set(n, x);
                    }
                }
                out
            }
            Arg::List(all) => {
                let item = k.list.as_deref().unwrap_or(k);
                Json::Array(all.iter().map(|x| Ok(self.fill(item, x, vars, used)?.unwrap_or_default())).collect::<Checked<_>>()?)
            }
        }))
    }
}

/// Checks a value against its type.
fn coerce(at: &str, k: &Kind, v: &Json) -> Checked<Json> {
    let wrong = || Err(format!("Variable {} got invalid value {}; Expected type {}.", quote(at), v.encode(), k.quoted()));
    if v.is_null() {
        return if k.must { wrong() } else { Ok(Json::Null) };
    }
    if let Some(item) = &k.list {
        let Json::Array(all) = v else { return wrong() };
        return Ok(Json::Array(all.iter().map(|x| coerce(at, item, x)).collect::<Checked<_>>()?));
    }
    if let Some(d) = schema().get(&k.name) {
        if !v.is_object() || !d.input {
            return wrong();
        }
        let mut out = Json::Object(vec![]);
        for (n, x) in v.members() {
            let f = d.fields.get(n).ok_or_else(|| format!("Field {} is not defined by type {}.", quote(n), quote(&k.name)))?;
            out.set(n, coerce(&format!("{at}.{n}"), &f.kind, x)?);
        }
        for (n, f) in d.fields.iter().filter(|(_, f)| f.kind.must) {
            if !v.members().iter().any(|(x, _)| x == n) {
                return Err(format!("Field {} of required type {} was not provided.", quote(n), f.kind.quoted()));
            }
        }
        return Ok(out);
    }
    let ok = match k.name.as_str() {
        "Int" => v.number().is_some_and(|n| n.fract() == 0.0 && n.abs() < 2_147_483_648.0),
        "Float" => v.number().is_some(),
        "Boolean" => v.bool().is_some(),
        "IssueRelationType" => matches!(v.text(), "blocks" | "duplicate" | "related"),
        "TimelessDate" => Time::parse_date(v.text()).is_some(),
        "String" | "ID" | "DateTime" => matches!(v, Json::String(_)),
        _ => true,
    };
    if ok {
        Ok(v.clone())
    } else {
        wrong()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(text: &str) -> Checked<f64> {
        Ok(parse(text)?.check(&Json::Null)?.1)
    }

    /// The numbers come from the examples of <https://linear.app/developers/rate-limiting>. The part inside is a connection of issues there.
    #[test]
    fn the_cost() {
        for (text, want) in [
            ("query A { viewer { name } }", 2.0),
            (r#"query A { issue(id: "x") { comments { nodes { id body createdAt } } } }"#, 66.0),
            (r#"query A { issue(id: "x") { comments(first: 10) { nodes { id body createdAt } } } }"#, 14.0),
        ] {
            assert_eq!(cost(text), Ok(want), "{text}");
        }
    }

    #[test]
    fn a_wrong_request() {
        for (text, want) in [
            ("query A { viewer { fullName } }", r#"Cannot query field "fullName""#),
            ("query A { viewer }", "wrong selection"),
            ("query A { viewer { id { id } } }", "wrong selection"),
            ("query A { issue { id } }", "is required"),
            (r#"query A { issue(key: 1, id: "x") { id } }"#, "Unknown argument"),
            ("query A { issue(id: 1) { id } }", "invalid value"),
            ("query A { issue(id: $id) { id } }", "is not defined"),
            ("query A($id: Int!) { issue(id: $id) { id } }", "used in position"),
            ("query A($id: String) { issue(id: $id) { id } }", "used in position"),
            ("query A($id: String!) { issue(id: $id) { id } }", "was not provided"),
            ("query A($id: String) { viewer { id } }", "is never used"),
            ("query A { teams(first: 251) { nodes { id } } }", "between 1 and 250"),
            ("query A { teams(first: 250) { nodes { projects(first: 250) { nodes { id } } } } }", "too complex"),
            ("query A { viewer { id }", "Syntax Error"),
            ("query A { viewer { id } } }", "Syntax Error"),
            (r#"mutation A { issueCreate(input: { title: "x" }) { success } }"#, r#""teamId" of required type"#),
            (r#"mutation A { issueUpdate(id: "x", input: { estimate: 1.5 }) { success } }"#, "invalid value"),
            (r#"mutation A { issueUpdate(id: "x", input: { due: "2030-01-01" }) { success } }"#, "is not defined by type"),
            (r#"mutation A { issueUpdate(id: "x", input: { dueDate: "2030-01-01T00:00:00Z" }) { success } }"#, "invalid value"),
            (r#"mutation A { issueRelationCreate(input: { issueId: "a", relatedIssueId: "b", type: "near" }) { success } }"#, "invalid value"),
        ] {
            let wrong = cost(text).unwrap_err();
            assert!(wrong.contains(want), "{text}: {wrong}, want {want}");
        }
    }

    #[test]
    fn tokens() {
        assert_eq!(Reader::new("a_1, \"b\\\"c\" -2.5 3 #x\n$é [\"\"]").tokens, ["a_1", "\"b\\\"c\"", "-2.5", "3", "$", "é", "[", "\"\"", "]"]);
    }
}
