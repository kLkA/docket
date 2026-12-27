//! Which writes are allowed.

use crate::issue::{Issue, Value};
use crate::service::{Fields, Info, Move};
use crate::{ACTION_DELETE_FIELD, ACTION_DELETE_PROJECT};
use docket_base::json::{record, some_true, Value as Json};
use docket_base::text::{quote, same_letters};
use docket_base::yaml::{self, Kind, Node, Problems};
use docket_base::{files, hash, refuse, Code, Ctx, Error, Result};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Decide which writes are allowed. [`RulesFile`] is one kind of rules. A program with rules of its own implements the trait; [`AllRules`]
/// joins several.
pub trait Rules: Send + Sync {
    /// A short text that changes with the rules. A plan runs only with the rules that it was made with, so new rules make every open plan
    /// invalid.
    fn version(&self) -> String;
    /// Refuses a write with an error, best a refusal with `RuleViolation`. It runs for the plan and again directly before the write, each
    /// time with the issue as it is then.
    fn check(&self, ctx: &Ctx, w: &mut Write) -> Result<()>;
    /// Refuses names that the service does not know. The client asks once, when it is made.
    fn fits(&self, _info: &Info) -> Result<()> {
        Ok(())
    }
}

/// Refuses a write that one of the rules refuses.
pub struct AllRules(pub Vec<Arc<dyn Rules>>);

impl Rules for AllRules {
    fn version(&self) -> String {
        self.0.iter().map(|r| r.version()).collect::<Vec<_>>().join(" and ")
    }

    fn check(&self, ctx: &Ctx, w: &mut Write) -> Result<()> {
        self.0.iter().try_for_each(|r| r.check(ctx, w))
    }

    fn fits(&self, info: &Info) -> Result<()> {
        self.0.iter().try_for_each(|r| r.fits(info))
    }
}

/// A write that [`Rules`] check. Rules only read it.
#[derive(Clone, Debug, Default)]
pub struct Write {
    /// The name of the action, as a plan has it.
    pub action: String,
    /// The projects that the write changes: one, or two for a link.
    pub projects: Vec<String>,
    /// The issue as it is now, or None for a new one.
    pub issue: Option<Issue>,
    /// The other issue of a link, or the parent of a new issue.
    pub other: Option<Issue>,
    /// It is set for a move.
    pub to: Option<Move>,
    /// The type of a new issue.
    pub kind: String,
    /// The text of a comment.
    pub text: String,
    /// The new values.
    pub set: Fields,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,

    pub(crate) reads: Vec<String>,
    pub(crate) warnings: Vec<String>,
}

/// The start of the name of a value in a plan. A pattern of labels follows.
pub(crate) const KEY_LABEL: &str = "label for ";

impl Write {
    /// A field as it is after the write. The plan then depends on the present value: when another person changes it, the plan does not run.
    pub fn value(&mut self, field: &str) -> Value {
        self.reads.push(field.into());
        match (self.set.get(field), &self.issue) {
            (Some(v), _) => v.clone(),
            (None, Some(i)) => i.value(field),
            _ => Value::default(),
        }
    }

    /// The present labels of the issue that fit a pattern; a star stands for any text. The plan then depends on these labels and on no other
    /// one.
    pub fn labels_like(&mut self, pattern: &str) -> String {
        let Some(i) = &self.issue else { return String::new() };
        self.reads.push(format!("{KEY_LABEL}{pattern}"));
        labels_like(&i.labels, pattern)
    }

    /// Adds a warning to the plan. The person who confirms sees it.
    pub fn warn(&mut self, text: &str) {
        self.warnings.push(text.into());
    }

    fn violation(&self, cause: impl Into<String>, next: impl Into<String>) -> Error {
        let place = self.issue.as_ref().map_or_else(|| self.projects.join(" and "), |i| i.key.clone());
        refuse(Code::RuleViolation, format!("{} for {place}", self.action), cause, next).into()
    }
}

/// The labels that fit a pattern, or "".
pub(crate) fn labels_like(labels: &[String], pattern: &str) -> String {
    let mut out: Vec<&str> = labels.iter().filter(|l| fits(pattern, l) == Some(true)).map(String::as_str).collect();
    out.sort_unstable();
    out.join(", ")
}

/// Says if a text fits a pattern: `*` stands for any text without `/`, `?` for one character, and `[a-z]` for one of several. None means that
/// the pattern is broken.
pub(crate) fn fits(pattern: &str, text: &str) -> Option<bool> {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let valid = check_pattern(&p);
    valid.then(|| fits_chars(&p, &t))
}

/// One character of a set, with its backslash. It gives the place after it.
fn set_char(p: &[char], at: usize) -> Option<(char, usize)> {
    match p.get(at)? {
        '-' | ']' => None,
        '\\' => Some((*p.get(at + 1)?, at + 2)),
        c => Some((*c, at + 1)),
    }
}

/// Reads a set from the place after `[`: its ranges, if it is negated, and the place after `]`.
#[allow(clippy::type_complexity)]
fn set(p: &[char], mut at: usize) -> Option<(Vec<(char, char)>, bool, usize)> {
    let not = p.get(at) == Some(&'^');
    at += usize::from(not);
    let mut ranges = vec![];
    loop {
        if p.get(at) == Some(&']') && !ranges.is_empty() {
            return Some((ranges, not, at + 1));
        }
        let (low, next) = set_char(p, at)?;
        let (mut high, mut end) = (low, next);
        if p.get(next) == Some(&'-') {
            (high, end) = set_char(p, next + 1)?;
        }
        ranges.push((low, high));
        at = end;
    }
}

fn check_pattern(p: &[char]) -> bool {
    let mut at = 0;
    while at < p.len() {
        at = match p[at] {
            '\\' if at + 1 == p.len() => return false,
            '\\' => at + 2,
            '[' => match set(p, at + 1) {
                Some((.., next)) => next,
                None => return false,
            },
            _ => at + 1,
        };
    }
    true
}

fn fits_chars(p: &[char], t: &[char]) -> bool {
    let (mut at, mut from) = (0, 0);
    // The last star, and the place in the text that it reaches.
    let mut star: Option<(usize, usize)> = None;
    loop {
        let step = match (p.get(at), t.get(from)) {
            (None, None) => return true,
            (Some('*'), _) => {
                star = Some((at + 1, from));
                at += 1;
                continue;
            }
            (Some('?'), Some(c)) if *c != '/' => Some(at + 1),
            (Some('['), Some(c)) => set(p, at + 1).filter(|(ranges, not, _)| ranges.iter().any(|(a, b)| a <= c && c <= b) != *not).map(|(.., next)| next),
            (Some('\\'), Some(c)) if p.get(at + 1) == Some(c) => Some(at + 2),
            (Some(x), Some(c)) if x == c && *x != '\\' && *x != '?' => Some(at + 1),
            _ => None,
        };
        match (step, star) {
            (Some(next), _) => (at, from) = (next, from + 1),
            (None, Some((after, reached))) if t.get(reached).is_some_and(|c| *c != '/') => {
                star = Some((after, reached + 1));
                (at, from) = (after, reached + 1);
            }
            _ => return false,
        }
    }
}

/// A list of texts, or None when the file does not have it.
type List = Option<Vec<String>>;
/// Lists by the name of a status.
type ByStatus = Option<BTreeMap<String, List>>;

/// Rules from YAML. No rule is built in. When it names a project, a write to any other one is refused, so a typing error in a key does not
/// switch the rules off. An empty entry allows everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RulesFile {
    /// The rules for each project key.
    pub projects: Option<BTreeMap<String, ProjectRules>>,
    /// Allows to delete custom fields. They belong to no project.
    pub delete_fields: bool,
}

/// The rules of one project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectRules {
    /// The allowed target statuses for each status. When it is set, every other move is refused.
    pub moves: ByStatus,
    /// The fields that must have a value for a move to a status.
    pub require: ByStatus,
    /// Label patterns for a target status. Before the move the issue must have a label for each of them. A star stands for any text.
    pub require_labels: ByStatus,
    /// The labels that may be added or removed. A star stands for any text. Empty allows every label.
    pub labels: List,
    /// The fields that must not be changed.
    pub fixed: List,
    /// Allows to delete the project. Without it a deletion is refused.
    pub delete: bool,
}

fn bad(cause: impl Into<String>) -> Error {
    refuse(Code::InvalidInput, "read the rules", cause, "correct the rules file").into()
}

fn list(n: &Node, problems: &mut Problems) -> List {
    (n.kind != Kind::Null).then(|| n.texts(problems))
}

fn by_status(n: &Node, problems: &mut Problems) -> ByStatus {
    (n.kind != Kind::Null).then(|| n.map("map[string][]string", problems).into_iter().map(|(k, v)| (k.to_string(), list(v, problems))).collect())
}

fn all(list: &List) -> &[String] {
    list.as_deref().unwrap_or(&[])
}

impl RulesFile {
    /// Reads a rules file.
    pub fn load(file: &str) -> Result<RulesFile> {
        let tried = format!("read the rules file {file}");
        let raw = files::read(file).map_err(|_| refuse(Code::InvalidInput, &tried, "the file cannot be read", "check the path"))?;
        RulesFile::parse(&raw).map_err(|e| e.map(|r| r.tried = tried))
    }

    /// Reads rules in YAML. An unknown key is an error, because a rule with a wrong name would protect nothing. The client also checks the
    /// names of the fields and of the projects.
    pub fn parse(raw: &[u8]) -> Result<RulesFile> {
        let documents = yaml::documents(raw).map_err(bad)?;
        let mut out = RulesFile::default();
        let mut p = Problems::default();
        if let Some(n) = documents.first() {
            const NAME: &str = "docket.RulesFile";
            for (k, v) in n.map(NAME, &mut p) {
                match k {
                    "projects" if v.kind == Kind::Null => {}
                    "projects" => out.projects = Some(v.map("map[string]docket.ProjectRules", &mut p).into_iter().map(|(k, v)| (k.to_string(), ProjectRules::read(v, &mut p))).collect()),
                    "delete_fields" => out.delete_fields = v.bool(&mut p),
                    _ => n.unknown(k, NAME, &mut p),
                }
            }
        }
        p.end().map_err(bad)?;
        if documents.len() > 1 {
            return Err(bad("the file holds more than one document"));
        }
        for (k, p) in out.projects.iter().flatten() {
            let needed: Vec<_> = p.require_labels.iter().flatten().flat_map(|(_, l)| all(l)).collect();
            if needed.iter().any(|l| l.is_empty()) {
                return Err(bad(format!("the rules of {k} require an empty label")));
            }
            if let Some(l) = all(&p.labels).iter().chain(needed).find(|l| fits(l, "").is_none()) {
                return Err(bad(format!("the label pattern {l} is not valid")));
            }
        }
        Ok(out)
    }

    fn of(&self, project: &str) -> Option<&ProjectRules> {
        self.projects.as_ref()?.get(project)
    }
}

impl Rules for RulesFile {
    /// A short hash of what the rules say. Comments, the order of the keys and the place of the file do not change it.
    fn version(&self) -> String {
        let projects = self.projects.as_ref().map(|all| Json::Object(all.iter().map(|(k, p)| (k.clone(), p.to_json())).collect()));
        hash::brief(record([("Projects", Some(projects.into())), ("DeleteFields", some_true(self.delete_fields))]).encode().as_bytes())
    }

    fn fits(&self, info: &Info) -> Result<()> {
        for (k, p) in self.projects.iter().flatten() {
            if !(info.project.0)(k) {
                return Err(bad(format!("{} is not the key of a project", quote(k))));
            }
            let needed = p.require.iter().flatten().flat_map(|(_, l)| all(l));
            if let Some(n) = all(&p.fixed).iter().chain(needed).find(|n| *n != "labels" && !info.fields.iter().any(|f| f.name == **n)) {
                let cause = format!("the rules of {k} name the field {n}, and {} has none with this name here", info.title);
                return Err(refuse(Code::InvalidInput, "read the rules", cause, "correct the rules file, or give the field a name in the settings of the module").into());
            }
        }
        Ok(())
    }

    fn check(&self, _: &Ctx, w: &mut Write) -> Result<()> {
        if w.action == ACTION_DELETE_FIELD && !self.delete_fields {
            return Err(w.violation("the rules file does not allow to delete a custom field", "a person can allow it with: delete_fields: true"));
        }
        if w.action == ACTION_DELETE_PROJECT {
            let k = w.projects.first().cloned().unwrap_or_default();
            if !self.of(&k).is_some_and(|p| p.delete) {
                return Err(w.violation(format!("the rules file does not allow to delete the project {k}"), format!("a person can allow it with: {k}: {{delete: true}}")));
            }
        }
        if self.projects.as_ref().is_none_or(BTreeMap::is_empty) {
            w.warn("the rules file names no project, so no rule limits this change");
            return Ok(());
        }
        if let Some(k) = w.projects.iter().find(|k| self.of(k).is_none()) {
            let next = format!("check the keys in the rules file; to allow every write in this project add: {k}: {{}}");
            return Err(w.violation(format!("the rules file has rules for other projects and does not name the project {k}"), next));
        }
        // A custom field belongs to no project.
        let Some(p) = w.projects.first().and_then(|k| self.of(k)) else { return Ok(()) };
        let labels: Vec<_> = w.add_labels.iter().chain(&w.remove_labels).collect();
        let fields = w.set.keys().map(String::as_str).chain((!labels.is_empty()).then_some("labels"));
        for f in fields {
            if all(&p.fixed).iter().any(|x| x == f) {
                return Err(w.violation(format!("the rules file does not allow a change of the field {f}"), "change it in the browser, or change the rules"));
            }
        }
        let allowed = all(&p.labels);
        for l in labels {
            if !allowed.is_empty() && !allowed.iter().any(|pattern| fits(pattern, l) == Some(true)) {
                return Err(w.violation(format!("the rules file does not allow the label {l}"), format!("the rules allow: {}", allowed.join(", "))));
            }
        }
        match (&w.issue, &w.to) {
            (Some(i), Some(m)) => {
                let (from, to) = (i.status.clone(), m.to.clone());
                p.check_move(w, &from, &to)
            }
            _ => Ok(()),
        }
    }
}

impl ProjectRules {
    fn read(n: &Node, problems: &mut Problems) -> ProjectRules {
        const NAME: &str = "docket.ProjectRules";
        let mut out = ProjectRules::default();
        for (k, v) in n.map(NAME, problems) {
            match k {
                "moves" => out.moves = by_status(v, problems),
                "require" => out.require = by_status(v, problems),
                "require_labels" => out.require_labels = by_status(v, problems),
                "labels" => out.labels = list(v, problems),
                "fixed" => out.fixed = list(v, problems),
                "delete" => out.delete = v.bool(problems),
                _ => n.unknown(k, NAME, problems),
            }
        }
        out
    }

    fn to_json(&self) -> Json {
        let list = |l: &List| l.as_ref().map_or(Json::Null, Json::from);
        let map = |m: &ByStatus| m.as_ref().map_or(Json::Null, |m| Json::Object(m.iter().map(|(k, l)| (k.clone(), list(l))).collect()));
        record([
            ("Moves", Some(map(&self.moves))),
            ("Require", Some(map(&self.require))),
            ("RequireLabels", Some(map(&self.require_labels))),
            ("Labels", Some(list(&self.labels))),
            ("Fixed", Some(list(&self.fixed))),
            ("Delete", some_true(self.delete)),
        ])
    }

    fn check_move(&self, w: &mut Write, from: &str, to: &str) -> Result<()> {
        if self.moves.is_some() {
            let allowed = for_status(&self.moves, from);
            if !allowed.iter().any(|s| same_letters(s, to)) {
                let next = if allowed.is_empty() { "the rules allow no move from this status".into() } else { format!("the rules allow: {}", allowed.join(", ")) };
                return Err(w.violation(format!("the rules file does not allow the move from {} to {}", quote(from), quote(to)), next));
            }
        }
        let empty: Vec<_> = for_status(&self.require, to).into_iter().filter(|f| w.value(f).is_empty()).collect();
        if !empty.is_empty() {
            let cause = format!("the rules file requires a value before the move to {}, and these fields are empty: {}", quote(to), empty.join(", "));
            return Err(w.violation(cause, "set the fields first"));
        }
        let absent: Vec<_> = for_status(&self.require_labels, to).into_iter().filter(|p| w.labels_like(p).is_empty()).collect();
        if !absent.is_empty() {
            let key = w.issue.as_ref().map_or("", |i| &i.key);
            let cause = format!("the rules file requires a label before the move to {}, and {key} has none for: {}", quote(to), absent.join(", "));
            return Err(w.violation(cause, "add the label first, if what it says is true"));
        }
        Ok(())
    }
}

/// The entries of a status. Upper and lower case are the same.
fn for_status(m: &ByStatus, status: &str) -> Vec<String> {
    m.iter().flatten().filter(|(k, _)| same_letters(k, status)).flat_map(|(_, l)| all(l).to_vec()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, text, want) in [
            ("area-*", "area-export", Some(true)),
            ("area-*", "area", Some(false)),
            ("*", "", Some(true)),
            ("a*b*c", "axxbyybzc", Some(true)),
            ("a*b*c", "axxbyybz", Some(false)),
            ("*/x", "a/b/x", Some(false)),
            ("a?c", "aüc", Some(true)),
            ("a?c", "a/c", Some(false)),
            ("[a-c]x", "bx", Some(true)),
            ("[^a-c]x", "bx", Some(false)),
            ("\\*", "*", Some(true)),
            ("[\\]]", "]", Some(true)),
            ("[", "", None),
            ("a[", "b", None),
            ("[]a]", "a", None),
            ("[a-]", "a", None),
            ("a\\", "a", None),
        ] {
            assert_eq!(fits(pattern, text), want, "{pattern} {text}");
        }
    }

    #[test]
    fn files() {
        for (name, text) in [
            ("unknown key", "projects: {garden: {label: [a]}}"),
            ("wrong pattern", "projects: {garden: {labels: ['[']}}"),
            ("wrong needed", "projects: {garden: {require_labels: {closed: ['[']}}}"),
            ("empty needed", "projects: {garden: {require_labels: {closed: ['']}}}"),
            ("two documents", "projects: {}\n---\nprojects: {}"),
            ("not YAML", "a: ["),
        ] {
            assert_eq!(RulesFile::parse(text.as_bytes()).unwrap_err().code(), Some(Code::InvalidInput), "{name}");
        }
        assert_eq!(RulesFile::parse(b"").unwrap(), RulesFile::default());
        assert_eq!(RulesFile::load("/no/such/file").unwrap_err().code(), Some(Code::InvalidInput));
    }

    /// These versions come from the first program that read rules files. A plan that it made must still run.
    #[test]
    fn the_version_does_not_change() {
        let one = RulesFile::parse(b"projects: {DEMO: {fixed: [priority], labels: ['area-*']}}").unwrap();
        let two = RulesFile::parse(b"# a comment\nprojects: {DEMO: {labels: ['area-*'], fixed: [priority]}}").unwrap();
        assert_eq!(one.version(), two.version());
        assert_eq!(RulesFile::default().version(), hash::brief(br#"{"Projects":null}"#));
        assert_eq!(one.version(), hash::brief(br#"{"Projects":{"DEMO":{"Moves":null,"Require":null,"RequireLabels":null,"Labels":["area-*"],"Fixed":["priority"]}}}"#));
    }
}
