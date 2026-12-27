use crate::text::from_server;
use crate::write::{RELATIONS, ROWS};
use crate::{get, id_form, key_parts, markdown, project_form, refuse, Read, Service, User};
use docket_base::json::Value as Json;
use docket_base::text::{quote, same_letters};
use docket_base::url::{values, Values};
use docket_base::{Code, Ctx, Result, Time};
use docket_core::{Access, Comment, CommentReader, Detail, Finder, Issue, Issues, Link, People, Person, Project, ProjectReader, Projects, Searcher, Value};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Task {
    pub id: i64,
    title: String,
    description: String,
    pub project: i64,
    index: i64,
    identifier: String,
    pub done: bool,
    pub priority: i64,
    pub percent: f64,
    pub due: String,
    pub start: String,
    pub end: String,
    pub assignees: Vec<User>,
    pub labels: Vec<Label>,
    related: BTreeMap<String, Vec<Task>>,
    buckets: Vec<Bucket>,
    author: Option<User>,
    created: String,
    updated: String,
    pub permission: i64,
}

fn all<T>(v: &Json, key: &str, read: fn(&Json) -> Read<T>) -> Read<Vec<T>> {
    v.read_list(key)?.iter().map(read).collect()
}

impl Task {
    pub fn read(v: &Json) -> Read<Task> {
        v.need("index")?; // the key of an issue needs it
        let related = v.read_object("related_tasks")?;
        Ok(Task {
            id: v.read_int("id")?,
            title: v.read_str("title")?,
            description: v.read_str("description")?,
            project: v.read_int("project_id")?,
            index: v.read_int("index")?,
            identifier: v.read_str("identifier")?,
            done: v.read_bool("done")?,
            priority: v.read_int("priority")?,
            percent: v.read_number("percent_done")?,
            due: v.read_str("due_date")?,
            start: v.read_str("start_date")?,
            end: v.read_str("end_date")?,
            assignees: all(v, "assignees", User::read)?,
            labels: all(v, "labels", Label::read)?,
            related: related.members().iter().map(|(kind, _)| Ok((kind.clone(), all(related, kind, Task::read)?))).collect::<Read<_>>()?,
            buckets: all(v, "buckets", Bucket::read)?,
            author: User::below(v, "created_by")?,
            created: v.read_str("created")?,
            updated: v.read_str("updated")?,
            permission: v.read_int("max_permission")?,
        })
    }
}

pub(crate) struct Label {
    pub id: i64,
    pub title: String,
    pub author: Option<User>,
}

impl Label {
    pub fn read(v: &Json) -> Read<Label> {
        Ok(Label { id: v.read_int("id")?, title: v.read_str("title")?, author: User::below(v, "created_by")? })
    }
}

/// A column of a board.
pub(crate) struct Bucket {
    pub id: i64,
    pub title: String,
    view: i64,
    pub limit: i64,
    pub position: f64,
}

impl Bucket {
    fn read(v: &Json) -> Read<Bucket> {
        Ok(Bucket { id: v.read_int("id")?, title: v.read_str("title")?, view: v.read_int("project_view_id")?, limit: v.read_int("limit")?, position: v.read_number("position")? })
    }
}

pub(crate) struct View {
    pub id: i64,
    title: String,
    kind: String,
    mode: String,
    /// The column for done tasks, or 0.
    pub done_bucket: i64,
    position: f64,
}

impl View {
    fn read(v: &Json) -> Read<View> {
        Ok(View {
            id: v.read_int("id")?,
            title: v.read_str("title")?,
            kind: v.read_str("view_kind")?,
            mode: v.read_str("bucket_configuration_mode")?,
            done_bucket: v.read_int("done_bucket_id")?,
            position: v.read_number("position")?,
        })
    }
}

pub(crate) struct Folder {
    pub id: i64,
    title: String,
    identifier: String,
    description: String,
    archived: bool,
    parent: i64,
    owner: Option<User>,
    shared: bool,
    pub permission: Option<i64>,
    views: Vec<View>,
}

impl Folder {
    pub fn read(v: &Json) -> Read<Folder> {
        v.need("id")?;
        let permission = v.read_int("max_permission")?;
        Ok(Folder {
            id: v.read_int("id")?,
            title: v.read_str("title")?,
            identifier: v.read_str("identifier")?,
            description: v.read_str("description")?,
            archived: v.read_bool("is_archived")?,
            parent: v.read_int("parent_project_id")?,
            owner: User::below(v, "owner")?,
            shared: v.read_bool("is_shared")?,
            permission: (!v.get("max_permission").is_null()).then_some(permission),
            views: all(v, "views", View::read)?,
        })
    }

    /// The identifier. The API reads a project of digits as a number, so such an identifier is not used.
    pub fn key(&self) -> String {
        if project_form(&self.identifier) && !id_form(&self.identifier) {
            return self.identifier.clone();
        }
        self.id.to_string()
    }
}

// The states of a task that is in no bucket.
pub(crate) const OPEN: &str = "open";
pub(crate) const DONE: &str = "done";

fn done_name(done: bool) -> &'static str {
    if done {
        DONE
    } else {
        OPEN
    }
}

pub(crate) fn state(t: &Task, board: Option<&View>) -> String {
    let column = board.and_then(|v| t.buckets.iter().find(|b| b.view == v.id && (!t.done || b.id == v.done_bucket)));
    column.map_or_else(|| done_name(t.done).into(), |b| b.title.clone())
}

struct Note {
    id: i64,
    text: String,
    author: Option<User>,
    created: String,
}

impl Note {
    fn read(v: &Json) -> Read<Note> {
        Ok(Note { id: v.read_int("id")?, text: v.read_str("comment")?, author: User::below(v, "author")?, created: v.read_str("created")? })
    }
}

/// The largest number of comments that docket reads.
const MAX_COMMENTS: usize = 1000;
/// The number of shared projects whose people docket looks at.
const MAX_SHARED: usize = 20;

/// The path of the comments of a task, or of one of them with an id after a slash.
pub(crate) fn comments_path(t: &Task, id: &str) -> String {
    format!("/tasks/{}/comments{id}", t.id)
}

impl Service {
    /// The view whose buckets are the states, or None when the project has none.
    pub(crate) fn board<'a>(&self, p: &'a Folder) -> Option<&'a View> {
        let boards = p.views.iter().filter(|v| v.kind == "kanban" && v.mode == "manual" && (self.board.is_empty() || same_letters(&v.title, &self.board)));
        boards.min_by(|a, b| a.position.total_cmp(&b.position).then(a.id.cmp(&b.id)))
    }

    fn link_of(&self, task: i64) -> String {
        format!("{}/tasks/{task}", self.address)
    }

    /// Reads a project with its views.
    pub(crate) fn project_by_id(&self, ctx: &Ctx, tried: &str, id: i64) -> Result<Folder> {
        let p = self.call(ctx, &get(tried, &format!("/projects/{id}"), markdown(), "projects.read_one", &format!("the project {id}")), Folder::read)?;
        self.known().keys.insert(p.id, p.key());
        Ok(p)
    }

    /// Finds a project by its key.
    pub(crate) fn project_of(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<Folder> {
        if let Ok(id) = key.parse() {
            return self.project_by_id(ctx, tried, id);
        }
        let q = values([("q", key), ("is_archived", "true")]);
        let (mut list, _) = self.pages(ctx, get(tried, "/projects", q, "projects.read_all", ""), usize::MAX, Folder::read)?;
        list.retain(|p| p.id >= 1 && p.identifier == key);
        match list.as_slice() {
            [] => {
                Err(refuse(Code::NotVisibleOrNotFound, tried, format!("the project {key} does not exist, or this account may not see it"), "docket project list shows the projects of this account")
                    .into())
            }
            [one] => self.project_by_id(ctx, tried, one.id),
            _ => {
                let numbers: Vec<String> = list.iter().map(|p| format!("{} ({})", p.id, p.title)).collect();
                let next = format!("use the number in place of the identifier: {}", numbers.join(", "));
                Err(refuse(Code::InvalidInput, tried, format!("several projects have the identifier {key}"), next).into())
            }
        }
    }

    /// Reads a task by its key. The server sends an old key of a task that moved to the new one.
    pub(crate) fn task(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<Task> {
        let Some((project, index)) = key_parts(key) else {
            return Err(refuse(Code::InvalidInput, tried, format!("{} is not the key of a task", quote(key)), "give a key such as GARDEN-1").into());
        };
        let q = values([("format", "markdown"), ("expand", "buckets")]);
        self.call(ctx, &get(tried, &format!("/projects/{project}/tasks/by-index/{index}"), q, "projects.tasks_by_index", key), Task::read)
    }

    /// The key of a task. A linked task comes without its identifier, so its project gives it.
    pub(crate) fn key_of(&self, ctx: &Ctx, t: &Task) -> String {
        if key_parts(&t.identifier).is_some_and(|(project, _)| !id_form(project)) {
            return t.identifier.clone();
        }
        let known = self.known().keys.get(&t.project).cloned();
        let name = known.unwrap_or_else(|| self.project_by_id(ctx, &format!("read the project {}", t.project), t.project).map_or_else(|_| t.project.to_string(), |p| p.key()));
        format!("{name}-{}", t.index)
    }

    fn issue_of(&self, ctx: &Ctx, t: &Task, p: &Folder) -> Issue {
        let mut links = Vec::new();
        for kind in RELATIONS {
            for o in t.related.get(kind).into_iter().flatten() {
                // The answer has no bucket for a linked task.
                links.push(Link { relation: kind.into(), key: self.key_of(ctx, o), title: o.title.clone(), status: done_name(o.done).into() });
            }
        }
        Issue {
            key: self.key_of(ctx, t),
            link: self.link_of(t.id),
            title: t.title.clone(),
            status: state(t, self.board(p)),
            labels: t.labels.iter().map(|l| l.title.clone()).collect(),
            created: t.created.clone(),
            updated: t.updated.clone(),
            reporter: t.author.as_ref().map(User::person),
            description: from_server(&t.description),
            fields: ROWS.iter().filter_map(|f| Some((f.name.to_string(), f.read?(t)))).collect(),
            links,
            ..Issue::default()
        }
    }

    pub(crate) fn read_issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        let tried = format!("read the issue {key}");
        let t = self.task(ctx, &tried, key)?;
        let p = self.project_by_id(ctx, &tried, t.project)?;
        Ok(self.issue_of(ctx, &t, &p))
    }

    fn comment_of(&self, t: &Task, c: &Note) -> Comment {
        let author = c.author.as_ref().map(User::person).unwrap_or_default();
        Comment {
            id: c.id.to_string(),
            link: format!("{}#comment-{}", self.link_of(t.id), c.id),
            author: author.name,
            author_id: author.id,
            created: c.created.clone(),
            audience: String::new(),
            body: from_server(&c.text),
        }
    }

    fn describe(&self, p: &Folder) -> Project {
        let access = match p.permission {
            Some(0) => Access::Read,
            Some(1) => Access::Write,
            Some(2) => Access::Admin,
            _ => Access::Unknown,
        };
        Project { key: p.key(), link: format!("{}/projects/{}", self.address, p.id), title: p.title.clone(), access, archived: p.archived, ..Project::default() }
    }

    fn all_projects(&self, ctx: &Ctx, tried: &str) -> Result<Vec<Folder>> {
        let q = values([("expand", "permissions"), ("is_archived", "true")]);
        let (mut list, _) = self.pages(ctx, get(tried, "/projects", q, "projects.read_all", ""), usize::MAX, Folder::read)?;
        // The favorites and the saved filters look like projects with a number below one.
        list.retain(|p| p.id >= 1);
        Ok(list)
    }

    pub(crate) fn buckets(&self, ctx: &Ctx, tried: &str, project: i64, view: i64) -> Result<Vec<Bucket>> {
        let r = get(tried, &format!("/projects/{project}/views/{view}/buckets"), Values::new(), "projects.views_buckets", "");
        Ok(self.pages(ctx, r, usize::MAX, Bucket::read)?.0)
    }

    fn users(&self, ctx: &Ctx, tried: &str, name: &str) -> Result<Vec<User>> {
        Ok(self.pages(ctx, get(tried, "/users", values([("q", name)]), "other.users", ""), usize::MAX, User::read)?.0)
    }

    /// Finds a user by the whole user name.
    pub(crate) fn user_named(&self, ctx: &Ctx, name: &str) -> Result<User> {
        let tried = format!("read the person {name}");
        let me = self.me(ctx)?;
        if me.username == name {
            return Ok(me);
        }
        let found = self.users(ctx, &tried, name)?.into_iter().find(|u| same_letters(&u.username, name));
        found.ok_or_else(|| refuse(Code::NotVisibleOrNotFound, &tried, format!("there is no user {name}, or this account may not see it"), "give the user name, or a name after @").into())
    }
}

/// It searches with a filter of Vikunja; see <https://vikunja.io/docs/filters>.
impl Searcher for Service {
    fn search(&self, ctx: &Ctx, query: &str, limit: usize) -> Result<Issues> {
        let tried = format!("search with {query}");
        let q = values([("format", "markdown"), ("filter", query), ("expand", "buckets")]);
        let (list, more) = self.pages(ctx, get(&tried, "/tasks", q, "tasks.read_all", ""), limit, Task::read)?;
        let mut out = Issues { more: more || list.len() > limit, ..Issues::default() };
        let mut projects: BTreeMap<i64, Folder> = BTreeMap::new();
        for t in list.iter().take(limit) {
            let p = match projects.entry(t.project) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(self.project_by_id(ctx, &tried, t.project)?),
            };
            let mut i = self.issue_of(ctx, t, p);
            i.description.clear();
            out.issues.push(i);
        }
        Ok(out)
    }
}

impl CommentReader for Service {
    /// Reads the newest comments first, so the limit leaves out the oldest ones.
    fn list(&self, ctx: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)> {
        let tried = format!("read the comments of {key}");
        let t = self.task(ctx, &tried, key)?;
        let q = values([("format", "markdown"), ("order_by", "desc")]);
        let (list, more) = self.pages(ctx, get(&tried, &comments_path(&t, ""), q, "tasks_comments.read_all", key), MAX_COMMENTS, Note::read)?;
        // A new comment moves the others to the next page, so one of them can come twice.
        let mut seen = BTreeSet::new();
        let mut out: Vec<Comment> = list.iter().filter(|c| seen.insert(c.id)).map(|c| self.comment_of(&t, c)).collect();
        out.reverse();
        Ok((out, more))
    }

    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment> {
        let tried = format!("read the comment {id} of {key}");
        if !id_form(id) {
            return Err(refuse(Code::InvalidInput, &tried, "this is not the id of a comment", "give a number; show the issue with its comments to see the ids").into());
        }
        let t = self.task(ctx, &tried, key)?;
        let r = get(&tried, &comments_path(&t, &format!("/{id}")), markdown(), "tasks_comments.read_one", &format!("the comment {id} of {key}"));
        Ok(self.comment_of(&t, &self.call(ctx, &r, Note::read)?))
    }
}

impl ProjectReader for Service {
    fn list(&self, ctx: &Ctx) -> Result<Projects> {
        let list = self.all_projects(ctx, "read the projects")?;
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        for p in &list {
            *count.entry(p.key()).or_default() += 1;
        }
        let describe = |p: &Folder| {
            let mut x = self.describe(p);
            if count[&x.key] > 1 {
                // Two owners can use one identifier, and only the number is clear then.
                x.key = p.id.to_string();
            }
            x
        };
        Ok(Projects { projects: list.iter().map(describe).collect(), more: false })
    }

    fn project(&self, ctx: &Ctx, project: &str) -> Result<Project> {
        let tried = format!("read the project {project}");
        let p = self.project_of(ctx, &tried, project)?;
        let mut x = self.describe(&p);
        x.description = from_server(&p.description);
        x.owner = p.owner.as_ref().map(User::person);
        x.details.push(Detail::new("number", p.id.to_string()));
        if p.parent > 0 {
            x.details.push(Detail::new("parent project", p.parent.to_string()));
        }
        if let Some(v) = self.board(&p) {
            x.statuses = self.buckets(ctx, &tried, p.id, v.id)?.into_iter().map(|b| b.title).collect();
            if v.done_bucket == 0 {
                x.statuses.push(DONE.into());
            }
            x.details.push(Detail::new("board", &v.title));
        } else {
            x.statuses = vec![OPEN.into(), DONE.into()];
        }
        Ok(x)
    }
}

/// The search of the server finds the whole user name, and a full name only when the person allows it. So docket also looks at the people of
/// the shared projects.
impl Finder for Service {
    fn find(&self, ctx: &Ctx, name: &str) -> Result<People> {
        let tried = format!("find the person {}", quote(name));
        let mut found = self.users(ctx, &tried, name)?;
        let mut list = self.all_projects(ctx, &tried)?;
        list.retain(|p| p.shared);
        let mut out = People::default();
        if list.len() > MAX_SHARED {
            list.truncate(MAX_SHARED);
            out.notes.push(format!("docket looked at the people of {MAX_SHARED} shared projects and not at the other ones"));
        }
        for p in list {
            let r = get(&tried, &format!("/projects/{}/users/search", p.id), values([("q", name)]), "projects.users_search", "");
            found.extend(self.pages(ctx, r, usize::MAX, User::read)?.0);
        }
        let me = self.me(ctx)?;
        if starts(&me.username, name) || starts(&me.name, name) {
            found.push(me);
        }
        let mut seen = BTreeSet::new();
        out.people = found.iter().filter(|u| seen.insert(u.id)).map(User::person).collect();
        if out.people.is_empty() {
            out.notes
                .push("Vikunja gave no person for this name; it finds a user name only as a whole, a full name only if the person allows it, and docket looks at the people of shared projects".into());
        }
        Ok(out)
    }

    fn person(&self, ctx: &Ctx, id: &str) -> Result<Person> {
        Ok(self.user_named(ctx, id)?.person())
    }
}

fn starts(text: &str, name: &str) -> bool {
    text.get(..name.len()).is_some_and(|start| same_letters(start, name))
}

/// The day of a time. docket writes a date as noon in UTC, because this is the same day in nearly every time zone. A time of another hour is
/// shown as it is, so nobody takes it for a date without a time.
pub(crate) fn date(text: &str) -> Value {
    let Some(t) = Time::parse(text) else { return Value::text(text) };
    if matches!(&text[..4], "0000" | "0001") {
        return Value::default();
    }
    match t.parts() {
        (_, _, _, 0 | 12, 0, 0) => Value::text(t.date()),
        _ => Value::text(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (given, want) in [
            ("", ""),
            ("0001-01-01T00:00:00Z", ""),
            ("2030-01-31T12:00:00Z", "2030-01-31"),
            ("2030-01-31T01:00:00+01:00", "2030-01-31"),
            ("2030-01-31T12:30:00Z", "2030-01-31T12:30:00Z"),
            ("soon", "soon"),
        ] {
            assert_eq!(date(given).to_string(), want, "{given}");
        }
    }
}
