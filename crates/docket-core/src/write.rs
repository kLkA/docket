//! Plans for an issue, and the write of one.

use crate::client::{Client, Set};
use crate::issue::{dash, Comment, Issue, Value};
use crate::rules::{labels_like, Write, KEY_LABEL};
use crate::service::{Fields, IssueType, Kind, Move, Relation};
use docket_base::json::{self, record, some, some_list, Mismatch, Value as Json};
use docket_base::text::{or, quote, same_letters};
use docket_base::{apply, clean, files, hash, Account, Change, Code, Ctx, Error, Guard, Plan, Result, Target};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

// The actions of a plan. They are in the plan and in what the rules see, and they do not change.
pub const ACTION_CREATE: &str = "create_issue";
pub const ACTION_COMMENT: &str = "add_comment";
pub const ACTION_EDIT_COMMENT: &str = "edit_comment";
pub const ACTION_SET: &str = "set_fields";
pub const ACTION_ASSIGN: &str = "assign";
pub const ACTION_MOVE: &str = "move";
pub const ACTION_LINK: &str = "link_issues";
pub const ACTION_ATTACH: &str = "add_attachment";

/// The size of the largest file that [`Client::plan_attach`] takes. The site can have a lower limit, and the plan checks that one too.
pub const MAX_ATTACHMENT: u64 = 10 << 20;

const ASSIGNEE: &str = "assignee";

/// An issue to create.
#[derive(Clone, Debug, Default)]
pub struct NewIssue {
    /// The key of the project.
    pub project: String,
    /// The name or the id of the issue type. It is empty for a service without types.
    pub kind: String,
    /// The title is needed. An empty value is left out.
    pub set: Set,
    pub labels: Vec<String>,
}

/// The payload of a plan.
#[derive(Clone, Debug, Default)]
struct Input {
    /// Empty for a new issue.
    key: String,
    project: String,
    kind: String,
    comment: String,
    comment_id: String,
    set: Set,
    add: Vec<String>,
    remove: Vec<String>,
    move_id: String,
    other: String,
    /// The id.
    relation: String,
    /// The full path of a file on this computer.
    file: String,
}

impl Input {
    fn to_json(&self) -> Json {
        let set = Json::Object(self.set.iter().map(|(k, v)| (k.clone(), v.into())).collect());
        record([
            ("key", some(&self.key)),
            ("project", some(&self.project)),
            ("kind", some(&self.kind)),
            ("comment", some(&self.comment)),
            ("comment_id", some(&self.comment_id)),
            ("set", (!self.set.is_empty()).then_some(set)),
            ("add_labels", some_list(&self.add)),
            ("remove_labels", some_list(&self.remove)),
            ("move_id", some(&self.move_id)),
            ("other", some(&self.other)),
            ("relation", some(&self.relation)),
            ("file", some(&self.file)),
        ])
    }

    fn read(text: &str) -> std::result::Result<Input, Mismatch> {
        let v = json::parse(text)?;
        let set = v.read_object("set")?;
        Ok(Input {
            key: v.read_str("key")?,
            project: v.read_str("project")?,
            kind: v.read_str("kind")?,
            comment: v.read_str("comment")?,
            comment_id: v.read_str("comment_id")?,
            set: set.members().iter().map(|(k, _)| Ok((k.clone(), set.read_strings(k)?))).collect::<std::result::Result<_, Mismatch>>()?,
            add: v.read_strings("add_labels")?,
            remove: v.read_strings("remove_labels")?,
            move_id: v.read_str("move_id")?,
            other: v.read_str("other")?,
            relation: v.read_str("relation")?,
            file: v.read_str("file")?,
        })
    }
}

/// A file of this computer in memory. What is hashed is also what is sent.
struct LocalFile {
    path: String,
    name: String,
    data: Vec<u8>,
    sum: String,
}

/// Everything that a write reads before it runs.
#[derive(Default)]
struct Found {
    /// None for a new issue.
    issue: Option<Issue>,
    /// The other end of a link, or the parent of a new issue.
    other: Option<Issue>,
    comment: Option<Comment>,
    /// None when the service does not offer it now.
    to: Option<Move>,
    kind: Option<IssueType>,
    file: Option<LocalFile>,
    warnings: Vec<String>,
}

// The keys of a basis that are not the name of a field.
const KEY_STATUS: &str = "status";
const KEY_COMMENT: &str = "text of the comment";
const KEY_MOVE: &str = "target of the move";
const KEY_KIND: &str = "issue type";
/// Its SHA-256.
const KEY_FILE: &str = "content of the file";
/// The key of the other issue follows.
const KEY_LINKS: &str = "links to ";
/// The key of the other issue follows.
const KEY_OTHER: &str = "the status of ";
/// Their version.
pub(crate) const KEY_RULES: &str = "the rules";
/// Of the module.
pub(crate) const KEY_SETTINGS: &str = "the settings";
/// Its name.
pub(crate) const KEY_PROFILE: &str = "the profile";

impl Found {
    /// The values that make a plan old when they change. A new comment or another field of the issue is not among them.
    fn state<'a>(&self, keys: impl IntoIterator<Item = &'a String>) -> BTreeMap<String, String> {
        let value = |k: &str| -> String {
            if let Some(i) = &self.issue {
                if let Some(pattern) = k.strip_prefix(KEY_LABEL) {
                    return labels_like(&i.labels, pattern);
                }
                if let Some(other) = k.strip_prefix(KEY_LINKS) {
                    return i.relations(other).join(", ");
                }
            }
            match (k, &self.other, &self.comment, &self.to, &self.file, &self.kind) {
                (_, Some(o), ..) if k.starts_with(KEY_OTHER) => o.status.clone(),
                (KEY_COMMENT, _, Some(c), ..) => c.body.clone(),
                (KEY_MOVE, _, _, Some(m), ..) => m.to.clone(),
                (KEY_FILE, _, _, _, Some(f), _) => f.sum.clone(),
                (KEY_KIND, .., Some(t)) => t.name.clone(),
                _ => self.issue.as_ref().map_or(String::new(), |i| i.value(k).to_string()),
            }
        };
        keys.into_iter().map(|k| (k.clone(), brief(&value(k)))).collect()
    }
}

/// Keeps a short value and replaces the rest of a long one with its hash, so that a refusal can show both values.
pub(crate) fn brief(s: &str) -> String {
    if s.chars().count() <= 80 {
        return s.into();
    }
    format!("{}... ({})", s.chars().take(40).collect::<String>(), hash::brief(s.as_bytes()))
}

/// What a write does.
enum Deed {
    Create(IssueType, Fields),
    Comment,
    EditComment,
    Edit(Fields, Vec<String>, Vec<String>),
    Move(Move, Fields),
    Link(Relation),
    Attach,
}

/// Where the value of an [`Expected`] is.
enum Place {
    Field,
    /// The comment, which is read by its id.
    Comment,
    /// One label.
    Label(String),
    /// The links to another issue.
    Links(String),
}

/// One value after a write.
struct Expected {
    field: String,
    before: Value,
    wanted: Value,
    place: Place,
}

/// A write that is ready to run.
struct Step {
    changes: Vec<Change>,
    warnings: Vec<String>,
    /// The values that the plan depends on.
    reads: Vec<String>,
    /// What must be there after the write.
    expect: Vec<Expected>,
    deed: Deed,
}

impl Step {
    fn change(&mut self, field: &str, from: Value, to: Value) {
        self.changes.push(Change::new(field, from.to_string(), to.to_string()));
        self.expect.push(Expected { field: field.into(), before: from, wanted: to, place: Place::Field });
    }
}

/// The result of a write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub key: String,
    pub action: String,
    pub link: String,
    pub comment_id: String,
    /// The id of a new attachment.
    pub attachment_id: String,
    /// The status after the write.
    pub status: String,
    /// The values that are not as the plan showed them. The rest of the plan is there.
    pub different: Vec<Difference>,
    /// Says that the write is done, and that it could not be read again.
    pub note: String,
    /// The issue after the write, or None when it could not be read.
    pub issue: Option<Issue>,
}

/// A value that is not as planned after a write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub field: String,
    pub planned: String,
    pub found: String,
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} is {} and not {}", self.field, quote(&self.found), quote(&self.planned))
    }
}

impl From<Difference> for Json {
    fn from(d: Difference) -> Json {
        record([("field", Some(d.field.into())), ("planned", Some(d.planned.into())), ("found", Some(d.found.into()))])
    }
}

impl Written {
    pub fn to_json(&self) -> Json {
        record([
            ("key", Some((&self.key).into())),
            ("action", Some((&self.action).into())),
            ("link", Some((&self.link).into())),
            ("comment_id", some(&self.comment_id)),
            ("attachment_id", some(&self.attachment_id)),
            ("status", some(&self.status)),
            ("different", some_list(&self.different)),
            ("note", some(&self.note)),
            ("issue", self.issue.as_ref().map(Issue::to_json)),
        ])
    }

    /// The result for a person.
    pub fn text(&self) -> String {
        let of_issue = !crate::manage::manages(&self.action);
        let mut out = format!("done: {} {}", self.action, self.key);
        if of_issue {
            out += &format!(", status {}", dash(&self.status));
        }
        out.push('\n');
        if !self.link.is_empty() || of_issue {
            out += &format!("  {}\n", self.link);
        }
        for d in &self.different {
            out += &format!("  different: {}\n", d.to_string().replace('\n', "\n    "));
        }
        if !self.note.is_empty() {
            out += &format!("  note: {}\n", self.note);
        }
        clean(&out)
    }

    /// The write is done, so a failed read is only a note.
    pub(crate) fn unread(&mut self, e: &Error) {
        self.note = format!("the write is done, but it could not be read again: {e}");
    }
}

/// The name of the profile that made a plan, or "" when it had none.
pub fn profile_of(p: &Plan) -> &str {
    p.basis.get(KEY_PROFILE).map_or("", |n| n)
}

fn profile(name: &str) -> String {
    if name.is_empty() {
        "a profile without a name".into()
    } else {
        format!("the profile {name}")
    }
}

fn empty_or_first<'a>(set: &'a Set, k: &str) -> &'a str {
    set.get(k).and_then(|v| v.first()).map_or("", |v| v)
}

impl Client {
    /// Plans a new comment. The text is sent as it is, in the format of the service.
    pub fn plan_comment(&self, ctx: &Ctx, key: &str, text: &str) -> Result<Plan> {
        if text.trim().is_empty() {
            return self.wrong(&format!("plan a comment on {key}"), "the text is empty", "give a text");
        }
        self.plan(ctx, ACTION_COMMENT, Input { key: key.into(), comment: text.trim().into(), ..Input::default() })
    }

    /// Plans a new text for a comment that this account wrote. The new text replaces the whole old one.
    pub fn plan_edit_comment(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<Plan> {
        let tried = &format!("plan a new text for the comment {id} of {key}");
        if text.trim().is_empty() {
            return self.wrong(tried, "the text is empty", "give a text; this tool does not delete comments");
        }
        if id.is_empty() {
            return self.wrong(tried, "the id is empty", "show the issue with its comments to see the ids");
        }
        self.plan(ctx, ACTION_EDIT_COMMENT, Input { key: key.into(), comment_id: id.into(), comment: text.trim().into(), ..Input::default() })
    }

    /// Plans a change of fields and labels.
    pub fn plan_edit(&self, ctx: &Ctx, key: &str, set: &Set, add: &[String], remove: &[String]) -> Result<Plan> {
        let tried = &format!("plan a change of {key}");
        let set = self.clean(ctx, tried, set)?;
        self.check_labels(tried, add.iter().chain(remove))?;
        if set.is_empty() && add.is_empty() && remove.is_empty() {
            return self.wrong(tried, "there is nothing to change", "give a field or a label");
        }
        self.plan(ctx, ACTION_SET, Input { key: key.into(), set, add: add.to_vec(), remove: remove.to_vec(), ..Input::default() })
    }

    /// Plans a new value for the field assignee. `who` is an account id, `me`, a name after `@` that only one person has, or "" for nobody. A
    /// service can have a right of its own for this, so it can work without the right to edit the issue.
    pub fn plan_assign(&self, ctx: &Ctx, key: &str, who: &str) -> Result<Plan> {
        let set = self.clean(ctx, &format!("plan a new assignee of {key}"), &Set::from([(ASSIGNEE.into(), vec![who.into()])]))?;
        self.plan(ctx, ACTION_ASSIGN, Input { key: key.into(), set, ..Input::default() })
    }

    /// Plans a move to another status. `to` is the name of the status, or the name or the id of a move. `set` gives values to fields that
    /// belong to the move, such as a resolution.
    pub fn plan_move(&self, ctx: &Ctx, key: &str, to: &str, set: &Set) -> Result<Plan> {
        let tried = &format!("plan the move of {key} to {to}");
        let s = self.able(self.service.mover(), tried, "move")?;
        let i = self.read(ctx, tried, key)?;
        // Without the right the list of moves can be empty, so the right comes first.
        self.need(ctx, tried, "", &i.key, &["move"])?;
        let all = s.moves(ctx, &i.key)?;
        let found: Vec<&Move> = all.iter().filter(|m| m.id == to || same_letters(&m.to, to) || same_letters(&m.name, to)).collect();
        // A service can offer a move to the status that the issue has. Only the id or the own name of the move asks for it.
        let elsewhere = found.iter().any(|m| !same_letters(&m.to, to));
        let set = self.clean(ctx, tried, set)?;
        if same_letters(&i.status, to) && !elsewhere {
            // A value that the issue does not have is something to do.
            if self.values(ctx, tried, &set)?.iter().all(|(k, v)| i.value(k).same(v, false)) {
                return Err(self.refuse(Code::Conflict, tried, format!("{} has the status {} already", i.key, quote(&i.status)), "there is nothing to do").into());
            }
        }
        let [m] = found[..] else {
            let cause = match found.len() {
                0 => format!("{} does not offer this move from the status {}", self.info.title, quote(&i.status)),
                _ => "more than one move fits".into(),
            };
            let offered: Vec<_> = all.iter().map(|m| format!("{} (id {})", quote(&m.to), m.id)).collect();
            let next = match offered.len() {
                0 => format!("{} offers no move from this status; look at the settings of the project", self.info.title),
                _ => format!("use one of: {}", offered.join(", ")),
            };
            return self.wrong(tried, cause, next);
        };
        self.plan(ctx, ACTION_MOVE, Input { key: i.key.clone(), move_id: m.id.clone(), set, ..Input::default() })
    }

    /// Plans a new issue. It reads the issue types and the needed fields of the project, so a missing value is found before the write.
    pub fn plan_create(&self, ctx: &Ctx, n: &NewIssue) -> Result<Plan> {
        let tried = &format!("plan a new issue in {}", n.project);
        self.check_project(tried, &n.project)?;
        let mut set = self.clean(ctx, tried, &n.set)?;
        set.retain(|_, v| !v.is_empty());
        if !set.contains_key("title") {
            return self.wrong(tried, "the title is empty", "give the field title");
        }
        if set.contains_key("parent") {
            self.project_of(tried, empty_or_first(&set, "parent"))?;
        }
        self.check_labels(tried, &n.labels)?;
        let mut add = n.labels.clone();
        add.sort();
        add.dedup();
        self.plan(ctx, ACTION_CREATE, Input { project: n.project.clone(), kind: n.kind.trim().into(), set, add, ..Input::default() })
    }

    /// Plans a link between two issues. `relation` is the text that the service shows on the first issue, such as "blocks", "is blocked by" or
    /// "relates to", so the direction is clear: key, relation, other.
    pub fn plan_link(&self, ctx: &Ctx, key: &str, relation: &str, other: &str) -> Result<Plan> {
        let tried = &format!("plan the link {key} {relation} {other}");
        self.project_of(tried, key)?;
        self.project_of(tried, other)?;
        if key == other {
            return self.wrong(tried, "an issue cannot be linked to itself", "give two issues");
        }
        let r = self.relation(ctx, tried, &|r| same_letters(&r.text, relation.trim()), relation)?;
        self.plan(ctx, ACTION_LINK, Input { key: key.into(), other: other.into(), relation: r.id, ..Input::default() })
    }

    /// Plans a new attachment. The plan shows the name that the issue gets, the real path of the file, its size and its SHA-256. A link is
    /// followed first, so the plan names the file itself and not the link. [`Client::apply`] reads the file again and sends it only when the
    /// content is the same.
    pub fn plan_attach(&self, ctx: &Ctx, key: &str, file: &str) -> Result<Plan> {
        let real = files::full(Path::new(file)).and_then(|f| files::real(&f)).ok().and_then(|f| f.into_os_string().into_string().ok());
        let Some(real) = real else {
            return self.unreadable(&format!("plan an attachment for {key}"), file);
        };
        self.plan(ctx, ACTION_ATTACH, Input { key: key.into(), file: real, ..Input::default() })
    }

    fn unreadable<T>(&self, tried: &str, path: &str) -> Result<T> {
        self.wrong(tried, format!("the file {path} cannot be read"), "check the path and the rights")
    }

    fn too_large<T>(&self, tried: &str, path: &str, who: &str, limit: u64) -> Result<T> {
        let cause = format!("the file {path} is larger than the {limit} bytes that {who} allows");
        Err(self.refuse(Code::TooLarge, tried, cause, "make the file smaller, or add it in the browser").into())
    }

    fn read_local(&self, tried: &str, path: &str) -> Result<LocalFile> {
        // The path of a plan is the real one, so a link in it came later, or somebody made the plan by hand.
        let Ok(real) = files::real(Path::new(path)) else { return self.unreadable(tried, path) };
        if real != Path::new(path) {
            let cause = format!("{path} is a link to {}, and the plan does not show that", real.display());
            return Err(self.refuse(Code::PlanUnusable, tried, cause, "make a new plan").into());
        }
        // The kind is checked first, because opening a pipe can wait for ever.
        let Ok(info) = std::fs::metadata(path) else { return self.unreadable(tried, path) };
        if !info.is_file() {
            return self.wrong(tried, format!("{path} is not a regular file"), "give the path of one file");
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.chars().any(char::is_control) {
            return self.wrong(tried, "the name of the file has a line break or another control character", "rename the file");
        }
        if clean(name) != name {
            return self.wrong(tried, "the name of the file has characters that nobody can see", "rename the file");
        }
        let mut data = vec![];
        if std::fs::File::open(path).and_then(|f| f.take(MAX_ATTACHMENT + 1).read_to_end(&mut data)).is_err() {
            return self.unreadable(tried, path);
        }
        if data.len() as u64 > MAX_ATTACHMENT {
            return self.too_large(tried, path, "this tool", MAX_ATTACHMENT);
        }
        Ok(LocalFile { path: path.into(), name: name.into(), sum: hash::sha256(&data), data })
    }

    /// Refuses an action that the module does not have.
    fn can(&self, tried: &str, action: &str) -> Result<()> {
        let s = &self.service;
        let (has, name) = match action {
            ACTION_CREATE => (s.creator().is_some(), "create"),
            ACTION_COMMENT | ACTION_EDIT_COMMENT => (s.commenter().is_some(), "comment"),
            ACTION_SET | ACTION_ASSIGN => (s.editor().is_some(), "set"),
            ACTION_MOVE => (s.mover().is_some(), "move"),
            ACTION_LINK => (s.linker().is_some(), "link"),
            ACTION_ATTACH => (s.attacher().is_some(), "attach"),
            _ => return Err(self.refuse(Code::PlanUnusable, tried, format!("this tool does not know the action {action}"), "make the plan with this tool").into()),
        };
        if has {
            Ok(())
        } else {
            Err(self.lacks(tried, name))
        }
    }

    /// Reads the target of a write.
    fn look(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input) -> Result<Found> {
        let mut t = Found::default();
        let mut other = input.other.as_str();
        if action == ACTION_CREATE {
            // Only an account that may create can get the types, so the right comes first.
            t.warnings = self.need(ctx, tried, &input.project, "", &["create"])?;
            t.kind = Some(self.issue_type(ctx, tried, &input.project, &input.kind)?);
            other = or(empty_or_first(&input.set, "parent"), other);
        } else {
            t.issue = Some(self.read(ctx, tried, &input.key)?);
        }
        if !other.is_empty() {
            t.other = Some(self.read(ctx, tried, other)?);
        }
        let key = t.issue.as_ref().map_or("", |i| &i.key);
        match action {
            ACTION_EDIT_COMMENT => t.comment = Some(self.able(self.service.comments(), tried, "comment")?.comment(ctx, key, &input.comment_id)?),
            ACTION_MOVE => t.to = self.able(self.service.mover(), tried, "move")?.moves(ctx, key)?.into_iter().find(|m| m.id == input.move_id),
            ACTION_ATTACH => t.file = Some(self.read_local(tried, &input.file)?),
            _ => {}
        }
        Ok(t)
    }

    /// Finds an issue type of a project by its id or its name.
    fn issue_type(&self, ctx: &Ctx, tried: &str, project: &str, wanted: &str) -> Result<IssueType> {
        let all = self.able(self.service.creator(), tried, "create")?.types(ctx, project)?;
        if all.is_empty() && wanted.is_empty() {
            return Ok(IssueType::default());
        }
        if let Some(k) = all.iter().find(|k| k.id == wanted) {
            return Ok(k.clone());
        }
        let found: Vec<_> = all.iter().filter(|k| same_letters(&k.name, wanted)).collect();
        if let [k] = found[..] {
            return Ok(k.clone());
        }
        if all.is_empty() {
            return self.wrong(tried, format!("{} has no types of issues, or it named none to this account", self.info.title), "leave the type out");
        }
        let cause = match found.len() {
            _ if wanted.is_empty() => format!("a new issue in {project} needs a type"),
            0 => format!("the project {project} has no issue type {}", quote(wanted)),
            n => format!("the project {project} has {n} issue types with the name {}", quote(wanted)),
        };
        let names: Vec<_> = all.iter().map(|k| format!("{} (id {})", quote(&k.name), k.id)).collect();
        self.wrong(tried, cause, format!("use one of: {}", names.join(", ")))
    }

    /// Finds the only relation that fits.
    fn relation(&self, ctx: &Ctx, tried: &str, fits: &dyn Fn(&Relation) -> bool, name: &str) -> Result<Relation> {
        let all = self.able(self.service.linker(), tried, "link")?.relations(ctx)?;
        let found: Vec<_> = all.iter().filter(|r| fits(r)).collect();
        if let [r] = found[..] {
            return Ok(r.clone());
        }
        let cause = match found.len() {
            0 => format!("{} has no link with the text {}", self.info.title, quote(name)),
            n => format!("{} has {n} types of links with the text {}", self.info.title, quote(name)),
        };
        let texts: Vec<_> = all.iter().map(|r| quote(&r.text)).collect();
        self.wrong(tried, cause, format!("use one of: {}", texts.join(", ")))
    }

    fn plan(&self, ctx: &Ctx, action: &str, mut input: Input) -> Result<Plan> {
        let tried = &if action == ACTION_CREATE { format!("plan {action} in {}", input.project) } else { format!("plan {action} for {}", input.key) };
        self.can(tried, action)?;
        let account = self.service.account(ctx)?;
        let t = self.look(ctx, tried, action, &input)?;
        let mut target = format!("a new issue in {}", input.project);
        if let Some(i) = &t.issue {
            // The key can be an old one of a moved issue, so the answer gives the right key.
            input.key = i.key.clone();
            target = format!("{}: {}", i.key, i.title);
        }
        if let Some(k) = &t.kind {
            input.kind = k.id.clone();
        }
        if let Some(o) = &t.other {
            if action == ACTION_LINK {
                input.other = o.key.clone();
                target += &format!("; and {}: {}", o.key, o.title);
            } else {
                input.other = empty_or_first(&input.set, "parent").into();
                target += &format!(", under {}: {}", o.key, o.title);
            }
        }
        let s = self.prepare(ctx, tried, action, &input, &t).map_err(|e| e.named(self.info.name))?;
        let mut basis = t.state(&s.reads);
        self.base(&mut basis);
        if !self.cfg.profile.is_empty() {
            target += &format!(" (profile {})", self.cfg.profile);
        }
        // A new issue finds its parent in the values, so the payload names it only there.
        if action == ACTION_CREATE {
            input.other.clear();
        }
        self.sealed(Plan { account, action: action.into(), target, changes: s.changes, warnings: s.warnings, basis, ..Plan::default() }, &input.to_json())
    }

    /// Adds the values that every plan depends on.
    pub(crate) fn base(&self, basis: &mut BTreeMap<String, String>) {
        basis.insert(KEY_RULES.into(), self.version());
        for (k, v) in [(KEY_SETTINGS, &self.info.settings), (KEY_PROFILE, &self.cfg.profile)] {
            if !v.is_empty() {
                basis.insert(k.into(), v.clone());
            }
        }
    }

    pub(crate) fn sealed(&self, draft: Plan, payload: &Json) -> Result<Plan> {
        Plan { service: self.info.name.into(), ..draft }.seal(&self.cfg.plans, payload)
    }

    /// Checks the rules and the rights, and returns the changes for a person and the write. It runs for the plan and again directly before the
    /// write.
    fn prepare(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input, t: &Found) -> Result<Step> {
        let set = self.values(ctx, tried, &input.set)?;
        let mut w = Write {
            action: action.into(),
            issue: t.issue.clone(),
            other: t.other.clone(),
            to: t.to.clone(),
            text: input.comment.clone(),
            set: set.clone(),
            add_labels: input.add.clone(),
            remove_labels: input.remove.clone(),
            ..Write::default()
        };
        if action == ACTION_MOVE && t.to.is_none() {
            let cause = format!("{} does not offer the move any more", self.info.title);
            return Err(self.refuse(Code::TargetChanged, tried, cause, "read the issue, then make a new plan").into());
        }
        if let Some(k) = &t.kind {
            w.kind = k.name.clone();
            w.projects.push(input.project.clone());
        }
        for i in t.issue.iter().chain(t.other.iter().filter(|_| action == ACTION_LINK)) {
            let p = self.project_of(tried, &i.key)?;
            if !w.projects.contains(&p) {
                w.projects.push(p);
            }
        }
        match &self.cfg.rules {
            None => w.warn("there are no rules, so no rule limits this change"),
            Some(r) => r.check(ctx, &mut w)?,
        }
        let mut s = Step { changes: vec![], warnings: t.warnings.iter().chain(&w.warnings).cloned().collect(), reads: w.reads, expect: vec![], deed: Deed::Comment };
        let Some(i) = &t.issue else {
            self.prepare_create(ctx, tried, input, t, set, &mut s)?;
            return Ok(s);
        };
        s.reads.push(KEY_STATUS.into());
        match (action, &t.other, &t.comment, &t.to, &t.file) {
            (ACTION_LINK, Some(_), ..) => self.prepare_link(ctx, tried, input, i, &mut s)?,
            (ACTION_COMMENT, ..) => {
                self.allow(ctx, tried, &input.key, &mut s, &["comment"])?;
                s.changes.push(Change::new("new comment", "", &input.comment));
            }
            (ACTION_EDIT_COMMENT, _, Some(c), ..) => self.prepare_edit_comment(ctx, tried, input, c, &mut s)?,
            (ACTION_MOVE, _, _, Some(m), _) => self.prepare_move(ctx, tried, input, i, m, set, &mut s)?,
            (ACTION_ASSIGN | ACTION_SET, ..) => self.prepare_edit(ctx, tried, action, input, i, set, &mut s)?,
            (ACTION_ATTACH, .., Some(f)) => self.prepare_attach(ctx, tried, input, f, &mut s)?,
            _ => return Err(self.refuse(Code::PlanUnusable, tried, "a part of the plan is missing", "make the plan with this tool").into()),
        }
        Ok(s)
    }

    /// Checks rights for the issue and keeps the warnings.
    fn allow(&self, ctx: &Ctx, tried: &str, key: &str, s: &mut Step, names: &[&str]) -> Result<()> {
        s.warnings.extend(self.need(ctx, tried, "", key, names)?);
        Ok(())
    }

    fn prepare_create(&self, ctx: &Ctx, tried: &str, input: &Input, t: &Found, set: Fields, s: &mut Step) -> Result<()> {
        let kind = t.kind.clone().unwrap_or_default();
        s.reads.push(KEY_KIND.into());
        if set.get(ASSIGNEE).is_some_and(|v| !v.is_empty()) {
            s.warnings.extend(self.need(ctx, tried, &input.project, "", &["assign"])?);
        }
        match &t.other {
            Some(o) => s.reads.push(format!("{KEY_OTHER}{}", o.key)),
            None if kind.child => return self.wrong(tried, format!("an issue of the type {} needs a parent", quote(&kind.name)), "give the field parent"),
            None => {}
        }
        s.changes.push(Change::new("project", "", &input.project));
        if !kind.name.is_empty() {
            s.changes.push(Change::new("type", "", &kind.name));
        }
        for (k, v) in &set {
            s.change(k, Value::default(), v.clone());
        }
        if !input.add.is_empty() {
            s.change("labels", Value::default(), Value::texts(&input.add));
        }
        let needs = self.able(self.service.creator(), tried, "create")?.needs(ctx, &input.project, &kind)?;
        let given = |n: &str| set.get(n).is_some_and(|v| !v.is_empty()) || n == "labels" && !input.add.is_empty();
        let empty: Vec<_> = needs.iter().filter(|n| !given(&n.name)).map(|n| n.label.as_str()).collect();
        if !empty.is_empty() {
            return self.wrong(tried, format!("the project {} needs a value for a new {} in: {}", input.project, or(&kind.name, "issue"), empty.join(", ")), "give these fields");
        }
        s.deed = Deed::Create(kind, set);
        Ok(())
    }

    fn prepare_link(&self, ctx: &Ctx, tried: &str, input: &Input, i: &Issue, s: &mut Step) -> Result<()> {
        let r = self.relation(ctx, tried, &|r| r.id == input.relation, &input.relation)?;
        s.reads.extend([format!("{KEY_OTHER}{}", input.other), format!("{KEY_LINKS}{}", input.other)]);
        let mut texts = i.relations(&input.other);
        if texts.contains(&r.text) {
            let cause = format!("{} has the link {} to {} already", input.key, quote(&r.text), input.other);
            return Err(self.refuse(Code::Conflict, tried, cause, "there is nothing to do").into());
        }
        // A service can ask for the right in only one of the two projects, so an account that has it for one of them is not refused.
        let mut refused = vec![];
        for k in [&input.key, &input.other] {
            match self.need(ctx, tried, "", k, &["link"]) {
                Ok(warnings) => s.warnings.extend(warnings),
                Err(e) if e.code() == Some(Code::MissingPermission) => {
                    refused.push(e);
                    s.warnings.push(format!("this account may not link issues in the project of {k}, so {} can refuse the link", self.info.title));
                }
                Err(e) => return Err(e),
            }
        }
        if refused.len() == 2 {
            return Err(refused.remove(0));
        }
        s.changes.push(Change::new("new link", "", format!("{} {} {}", input.key, r.text, input.other)));
        let before = Value::texts(&texts);
        texts.push(r.text.clone());
        s.expect.push(Expected { field: format!("link to {}", input.other), before, wanted: Value::texts(&texts), place: Place::Links(input.other.clone()) });
        s.deed = Deed::Link(r);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_move(&self, ctx: &Ctx, tried: &str, input: &Input, i: &Issue, m: &Move, set: Fields, s: &mut Step) -> Result<()> {
        s.reads.push(KEY_MOVE.into());
        s.reads.extend(set.keys().cloned());
        self.allow(ctx, tried, &input.key, s, &["move"])?;
        // The status comes from the service and not from the plan, so a plan cannot name another one.
        s.change("status", Value::text(&i.status), Value::text(&m.to));
        for (k, v) in &set {
            if !m.takes.contains(k) {
                let takes = if m.takes.is_empty() { String::new() } else { format!("; this move takes: {}", m.takes.join(", ")) };
                return self.wrong(tried, format!("the move to {} does not take the field {k}", quote(&m.to)), format!("set the field with a plan of its own{takes}"));
            }
            s.change(k, i.value(k), v.clone());
        }
        let mut empty = vec![];
        for n in &m.needs {
            if n.name.is_empty() {
                s.warnings.push(format!("the move can need a value in {}, and this tool has no name for this field", n.label));
                continue;
            }
            let there = match set.get(&n.name) {
                Some(v) => !v.is_empty(),
                None => {
                    s.reads.push(n.name.clone());
                    !i.value(&n.name).is_empty()
                }
            };
            if !there {
                empty.push(format!("{} ({})", n.name, n.label));
            }
        }
        if !empty.is_empty() {
            return self.wrong(tried, format!("the move to {} needs a value in: {}", quote(&m.to), empty.join(", ")), "give the value with the move, as field=value");
        }
        s.deed = Deed::Move(m.clone(), set);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_edit(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input, i: &Issue, set: Fields, s: &mut Step) -> Result<()> {
        let need: &[&str] = match (action, set.contains_key(ASSIGNEE)) {
            (ACTION_ASSIGN, true) => &["assign"],
            (_, true) => &["set", "assign"],
            _ => &["set"],
        };
        self.allow(ctx, tried, &input.key, s, need)?;
        // A field that has the new value already counts too: when it changes, the write would do more than the plan shows.
        s.reads.extend(set.keys().cloned());
        let mut changed = Fields::new();
        for (k, v) in set {
            let from = i.value(&k);
            if !self.same(self.is_text(&k), &from, &v) {
                s.change(&k, from, v.clone());
                changed.insert(k, v);
            }
        }
        let (mut add, mut remove, mut after) = (vec![], vec![], i.labels.clone());
        for l in &input.add {
            if !after.contains(l) {
                after.push(l.clone());
                add.push(l.clone());
            }
        }
        for l in &input.remove {
            if let Some(n) = after.iter().position(|x| x == l) {
                after.remove(n);
                remove.push(l.clone());
            }
        }
        if !input.add.is_empty() || !input.remove.is_empty() {
            s.reads.push("labels".into());
        }
        if !add.is_empty() || !remove.is_empty() {
            s.changes.push(Change::new("labels", i.labels.join(", "), after.join(", ")));
        }
        // Another person can change other labels at the same time, so only these ones count.
        for l in add.iter().chain(&remove) {
            let (mut before, mut wanted) = (Value::text(l), Value::default());
            if add.contains(l) {
                std::mem::swap(&mut before, &mut wanted);
            }
            s.expect.push(Expected { field: format!("label {l}"), before, wanted, place: Place::Label(l.clone()) });
        }
        if s.changes.is_empty() {
            return Err(self.refuse(Code::Conflict, tried, "the issue has these values already", "there is nothing to do").into());
        }
        s.deed = Deed::Edit(changed, add, remove);
        Ok(())
    }

    fn is_text(&self, field: &str) -> bool {
        self.field(field).is_some_and(|f| f.kind == Kind::Text)
    }

    fn prepare_edit_comment(&self, ctx: &Ctx, tried: &str, input: &Input, c: &Comment, s: &mut Step) -> Result<()> {
        s.reads.push(KEY_COMMENT.into());
        if c.author_id != self.service.account(ctx)?.id {
            let cause = format!("the comment {} is from {}, and this tool changes only comments of its own account", input.comment_id, dash(&c.author));
            return Err(self.refuse(Code::NoAccess, tried, cause, "ask the author, or write a new comment").into());
        }
        self.allow(ctx, tried, &input.key, s, &["edit-comment"])?;
        if self.same(true, &Value::text(&c.body), &Value::text(&input.comment)) {
            return Err(self.refuse(Code::Conflict, tried, "the comment has this text already", "there is nothing to do").into());
        }
        if !c.audience.is_empty() {
            s.warnings.push(format!("only {} sees this comment, and the plan keeps that", c.audience));
        }
        s.changes.push(Change::new(format!("comment {}", input.comment_id), &c.body, &input.comment));
        s.deed = Deed::EditComment;
        Ok(())
    }

    fn prepare_attach(&self, ctx: &Ctx, tried: &str, input: &Input, f: &LocalFile, s: &mut Step) -> Result<()> {
        s.reads.push(KEY_FILE.into());
        self.allow(ctx, tried, &input.key, s, &["attach"])?;
        let limit = self.able(self.service.attacher(), tried, "attach")?.limit(ctx)?;
        if limit > 0 && f.data.len() as u64 > limit {
            return self.too_large(tried, &f.path, self.info.title, limit);
        }
        for (field, to) in [("name in the issue", &f.name), ("file on this computer", &f.path), ("size in bytes", &f.data.len().to_string()), ("sha256", &f.sum)] {
            s.changes.push(Change::new(field, "", to));
        }
        s.deed = Deed::Attach;
        Ok(())
    }

    /// Makes the write. The result is the id of what is new: an issue, a comment or an attachment.
    fn perform(&self, ctx: &Ctx, tried: &str, input: &Input, t: &Found, deed: &Deed) -> Result<String> {
        let (s, key) = (&self.service, input.key.as_str());
        match deed {
            Deed::Comment => self.able(s.commenter(), tried, "comment")?.add(ctx, key, &input.comment),
            Deed::EditComment => self.able(s.commenter(), tried, "comment")?.edit(ctx, key, &input.comment_id, &input.comment).map(|()| input.comment_id.clone()),
            Deed::Edit(set, add, remove) => self.able(s.editor(), tried, "set")?.edit(ctx, key, set, add, remove).map(|()| String::new()),
            Deed::Move(to, set) => self.able(s.mover(), tried, "move")?.make(ctx, key, to, set).map(|()| String::new()),
            Deed::Link(r) => self.able(s.linker(), tried, "link")?.link(ctx, key, r, &input.other).map(|()| String::new()),
            Deed::Attach => {
                let Some(f) = &t.file else { return self.unreadable(tried, &input.file) };
                self.able(s.attacher(), tried, "attach")?.attach(ctx, key, &f.name, &f.data)
            }
            Deed::Create(kind, set) => {
                let key = self.able(s.creator(), tried, "create")?.create(ctx, &input.project, kind, set, &input.add)?;
                if (self.info.key.0)(&key).is_none() {
                    let next = format!("search the project {} for the title; create the issue again only if it is not there", input.project);
                    return Err(self.refuse(Code::OutcomeUnknown, tried, format!("{} took the new issue and gave no key for it", self.info.title), next).into());
                }
                Ok(key)
            }
        }
    }

    /// Makes the change of a plan once, after a yes of the confirmer. Then it reads the issue again and compares it with the plan. When nothing
    /// of the plan is there, the result is a refusal with `OutcomeUnknown`. When only a part differs, [`Written::different`] names it.
    pub fn apply(&self, ctx: &Ctx, p: &Plan) -> Result<Written> {
        let account = self.service.account(ctx)?;
        let made = profile_of(p);
        if made != self.cfg.profile {
            let cause = format!("the plan belongs to {}, and this is {}", profile(made), profile(&self.cfg.profile));
            return Err(self.refuse(Code::PlanUnusable, format!("apply {}", p.action), cause, "use the profile of the plan, or make a new plan").into());
        }
        if crate::manage::manages(&p.action) {
            return self.apply_manage(ctx, p, account);
        }
        let creates = p.action == ACTION_CREATE;
        let input = Input::read(&p.payload).ok().filter(|i| if creates { (self.info.project.0)(&i.project) } else { (self.info.key.0)(&i.key).is_some() });
        let Some(input) = input else { return Err(self.no_plan_of_this()) };
        let (tried, shown) =
            if creates { (format!("{} in {}", p.action, input.project), format!("a new issue in {}", input.project)) } else { (format!("{} for {}", p.action, input.key), format!("{}: ", input.key)) };
        self.can(&tried, &p.action)?;
        // The hash does not prove who made the plan. A person confirms what the plan shows, so it must be what the payload does. The changes and
        // the warnings are compared directly before the write.
        if !p.target.starts_with(&shown) {
            return Err(self.refuse(Code::PlanUnusable, tried, "the plan does not show the issue that it would change", "make the plan with this tool").into());
        }
        let mut run = Run { client: self, account, plan: p, input, tried, out: None };
        self.run(ctx, p, &mut run)?;
        run.out.ok_or_else(|| Error::other("the write gave no result"))
    }

    pub(crate) fn no_plan_of_this(&self) -> Error {
        self.refuse(Code::PlanUnusable, "apply a plan", format!("this is not the plan of a change in {}", self.info.title), "make the plan with this tool").into()
    }

    pub(crate) fn run(&self, ctx: &Ctx, p: &Plan, to: &mut dyn Target) -> Result<()> {
        apply(ctx, p, to, &Guard { confirm: self.cfg.confirm.as_deref(), ledger: &*self.ledger, now: self.cfg.plans.now.clone() })
    }

    /// Reads what a write has changed and compares it with the plan. The write is done, so a failed read is only a note.
    #[allow(clippy::too_many_arguments)]
    fn written(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input, id: String, t: &Found, mut s: Step) -> Result<Written> {
        let mut w = Written { key: input.key.clone(), action: action.into(), ..Written::default() };
        w.link = t.issue.as_ref().map_or(String::new(), |i| i.link.clone());
        let mut comment = Comment::default();
        match action {
            ACTION_CREATE => w.key = id,
            ACTION_ATTACH => w.attachment_id = id,
            ACTION_COMMENT | ACTION_EDIT_COMMENT => {
                let before = t.comment.as_ref().map_or(Value::default(), |c| Value::text(&c.body));
                s.expect.push(Expected { field: format!("comment {id}"), before, wanted: Value::text(&input.comment), place: Place::Comment });
                match self.able(self.service.comments(), tried, "comment")?.comment(ctx, &input.key, &id) {
                    Ok(c) => {
                        w.link = c.link.clone();
                        comment = c;
                    }
                    Err(e) if e.is_absent() => {}
                    Err(e) => {
                        w.comment_id = id;
                        w.unread(&e);
                        return Ok(w);
                    }
                }
                w.comment_id = id;
            }
            _ => {}
        }
        let i = match self.service.issue(ctx, &w.key) {
            Ok(i) => i,
            Err(e) => {
                w.unread(&e);
                return Ok(w);
            }
        };
        w.status = i.status.clone();
        if w.link.is_empty() {
            w.link = i.link.clone();
        }
        // A value that is the same before and after cannot show that the write is there.
        let (mut untouched, mut moving) = (0, 0);
        for x in s.expect {
            moving += usize::from(!x.before.same(&x.wanted, false));
            let found = match &x.place {
                Place::Field => i.value(&x.field),
                Place::Comment => Value::text(&comment.body),
                Place::Label(l) => Value::text(if i.labels.contains(l) { l } else { "" }),
                Place::Links(other) => Value::texts(i.relations(other)),
            };
            let is_text = match x.place {
                Place::Field => self.is_text(&x.field),
                Place::Comment => true,
                _ => false,
            };
            if self.same(is_text, &found, &x.wanted) {
                continue;
            }
            let same = found.same(&x.before, false);
            // A service can write a name in its own way, such as "High" for "high".
            if !same && found.same(&x.wanted, true) {
                continue;
            }
            untouched += usize::from(same);
            w.different.push(Difference { field: x.field, planned: x.wanted.to_string(), found: found.to_string() });
        }
        w.issue = Some(i);
        if untouched == 0 || untouched < moving || action == ACTION_CREATE {
            return Ok(w);
        }
        let all: Vec<_> = w.different.iter().map(Difference::to_string).collect();
        let cause = format!("{} took the write, and nothing of it is there: {}", self.info.title, all.join("; "));
        let next = format!("look at {}; an automation can be the reason. Write again only if the change is not there", w.link);
        Err(self.refuse(Code::OutcomeUnknown, tried, cause, next).into())
    }
}

/// One run of a plan.
struct Run<'a> {
    client: &'a Client,
    account: Account,
    plan: &'a Plan,
    input: Input,
    tried: String,
    out: Option<Written>,
}

impl Target for Run<'_> {
    fn service(&self) -> &str {
        self.client.info.name
    }

    fn account(&self) -> &Account {
        &self.account
    }

    fn basis(&mut self, ctx: &Ctx) -> Result<BTreeMap<String, String>> {
        let c = self.client;
        let fixed = [(KEY_PROFILE, c.cfg.profile.clone()), (KEY_RULES, c.version()), (KEY_SETTINGS, c.info.settings.clone())];
        for (k, now) in &fixed {
            let made = self.plan.basis.get(*k).map_or("", |v| v);
            if made != now {
                let cause = format!("{k} of the plan ({}) are not the ones in use now ({})", dash(made), dash(now));
                return Err(c.refuse(Code::PlanUnusable, &self.tried, cause, format!("use {k} of the plan, or make a new plan")).into());
            }
        }
        let t = c.look(ctx, &self.tried, &self.plan.action, &self.input)?;
        for (i, planned) in [(&t.issue, &self.input.key), (&t.other, &self.input.other)] {
            if let Some(i) = i.as_ref().filter(|i| !planned.is_empty() && i.key != *planned) {
                let cause = format!("{planned} moved and is {} now, so other rules can hold", i.key);
                return Err(c.refuse(Code::TargetChanged, &self.tried, cause, "read the issue, then make a new plan").into());
            }
        }
        let mut now = t.state(self.plan.basis.keys());
        now.extend(fixed.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v)));
        Ok(now)
    }

    fn write(&mut self, ctx: &Ctx) -> Result<()> {
        let (c, p, tried) = (self.client, self.plan, &self.tried);
        let t = c.look(ctx, tried, &p.action, &self.input)?;
        // The rights can be new since the plan was made.
        let s = c.prepare(ctx, tried, &p.action, &self.input, &t).map_err(|e| e.named(c.info.name))?;
        if s.changes != p.changes || s.warnings != p.warnings {
            return Err(c.refuse(Code::TargetChanged, tried, "the write would now do something else than the plan shows", "read the issue, then make a new plan").into());
        }
        let id = c.perform(ctx, tried, &self.input, &t, &s.deed)?;
        self.out = Some(c.written(ctx, tried, &p.action, &self.input, id, &t, s)?);
        Ok(())
    }
}
