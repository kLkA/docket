//! The reads.

use crate::rpc::{call, list, Call, Read};
use crate::write::FIELDS;
use crate::zone::Zone;
use crate::{access, is_id, is_project, refuse, split_key, Service, ADMIN};
use docket_base::json::{map, Value as Json};
use docket_base::text::{lower, or, quote};
use docket_base::{Code, Ctx, Result, Time};
use docket_core::{Comment, CommentReader, Detail, Finder, Issue, Issues, Link, People, Person, Project, ProjectReader, Projects, Searcher, Value};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(crate) struct Task {
    pub id: i64,
    title: String,
    description: String,
    pub project: i64,
    pub column: i64,
    pub swimlane: i64,
    pub category: i64,
    pub owner: i64,
    creator: i64,
    pub active: bool,
    pub priority: i64,
    pub score: f64,
    pub reference: String,
    pub due: i64,
    pub started: i64,
    created: i64,
    modified: i64,
}

impl Task {
    fn read(v: &Json) -> Read<Task> {
        Ok(Task {
            id: v.read_int("id")?,
            title: v.read_str("title")?,
            description: v.read_str("description")?,
            project: v.read_int("project_id")?,
            column: v.read_int("column_id")?,
            swimlane: v.read_int("swimlane_id")?,
            category: v.read_int("category_id")?,
            owner: v.read_int("owner_id")?,
            creator: v.read_int("creator_id")?,
            active: v.read_int("is_active")? != 0,
            priority: v.read_int("priority")?,
            score: v.read_number("score")?,
            reference: v.read_str("reference")?,
            due: v.read_int("date_due")?,
            started: v.read_int("date_started")?,
            created: v.read_int("date_creation")?,
            modified: v.read_int("date_modification")?,
        })
    }
}

/// A project as Kanboard has it.
#[derive(Clone, Default)]
pub(crate) struct Board {
    pub id: i64,
    name: String,
    identifier: String,
    description: String,
    active: bool,
    owner: i64,
    lowest: i64,
    highest: i64,
}

impl Board {
    fn read(v: &Json) -> Read<Board> {
        Ok(Board {
            id: v.read_int("id")?,
            name: v.read_str("name")?,
            identifier: v.read_str("identifier")?,
            description: v.read_str("description")?,
            active: v.read_int("is_active")? != 0,
            owner: v.read_int("owner_id")?,
            lowest: v.read_int("priority_start")?,
            highest: v.read_int("priority_end")?,
        })
    }

    /// The identifier, or the number when there is none. The identifier can be only digits, and then it would look like a number.
    pub fn key(&self) -> String {
        if is_project(&self.identifier) && !is_id(&self.identifier) {
            return self.identifier.clone();
        }
        self.id.to_string()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Column {
    pub id: i64,
    pub title: String,
}

impl Column {
    pub fn read(v: &Json) -> Read<Column> {
        Ok(Column { id: v.read_int("id")?, title: v.read_str("title")? })
    }
}

#[derive(Clone, Default)]
pub(crate) struct Category {
    pub id: i64,
    pub name: String,
}

impl Category {
    pub fn read(v: &Json) -> Read<Category> {
        Ok(Category { id: v.read_int("id")?, name: v.read_str("name")? })
    }
}

#[derive(Clone, Default)]
struct TaskLink {
    task: i64,
    label: String,
    title: String,
    active: bool,
    project: i64,
    column: String,
}

impl TaskLink {
    fn read(v: &Json) -> Read<TaskLink> {
        Ok(TaskLink {
            task: v.read_int("task_id")?,
            label: v.read_str("label")?,
            title: v.read_str("title")?,
            active: v.read_int("is_active")? != 0,
            project: v.read_int("project_id")?,
            column: v.read_str("column_title")?,
        })
    }
}

/// Texts by number, or by the name of a pair.
pub(crate) type Names = BTreeMap<String, String>;

pub(crate) fn names(v: &Json) -> Read<Names> {
    v.object()?.members().iter().map(|(k, _)| Ok((k.clone(), v.read_str(k)?))).collect()
}

/// The state of a closed task. An open one has the title of its column.
pub(crate) const CLOSED: &str = "closed";

fn state(active: bool, column: &str) -> String {
    if active { column } else { CLOSED }.to_string()
}

/// What belongs to a task and stands in other answers.
#[derive(Default)]
pub(crate) struct Parts {
    project: Board,
    columns: Vec<Column>,
    pub categories: Vec<Category>,
    /// By number.
    pub people: Names,
    tags: Names,
    links: Vec<TaskLink>,
    pairs: Names,
}

fn when(seconds: i64) -> String {
    if seconds == 0 {
        String::new()
    } else {
        Time::at(seconds).rfc3339()
    }
}

/// The day in the time zone of the server, with the time when it is not midnight.
pub(crate) fn date(seconds: i64, zone: &Zone) -> Value {
    if seconds == 0 {
        return Value::default();
    }
    let t = zone.local(seconds);
    let (_, _, _, hour, minute, _) = t.parts();
    Value::text(if (hour, minute) == (0, 0) { t.date() } else { format!("{} {hour:02}:{minute:02}", t.date()) })
}

pub(crate) fn person(id: i64, people: &Names) -> Person {
    let id = id.to_string();
    let name = people.get(&id).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("user {id}"));
    Person { id, name, email: String::new() }
}

fn lines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn in_project(method: &'static str, project: i64) -> Call {
    call(method, map([("project_id", project.into())]))
}

fn of_task(method: &'static str, task: i64) -> Call {
    call(method, map([("task_id", task.into())]))
}

impl Service {
    fn link_to(&self, id: i64) -> String {
        format!("{}/task/{id}", self.address)
    }

    /// Finds a project by its key.
    pub(crate) fn project_of(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<Board> {
        let c = match key.parse::<i64>() {
            Ok(id) => in_project("getProjectById", id),
            Err(_) => call("getProjectByIdentifier", map([("identifier", key.into())])),
        };
        let p = self.send(ctx, tried, vec![c.about(format!("the project {key}"))])?.read(Board::read)?;
        if p.id == 0 {
            let cause = format!("the project {key} does not exist, or this account may not see it");
            return Err(refuse(Code::NotVisibleOrNotFound, tried, cause, "docket project list shows the projects of this account").into());
        }
        Ok(p)
    }

    /// Reads a task by its key. The number alone finds it, so another project in the key is an error and not a reason to guess.
    pub(crate) fn task(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<Task> {
        let Some((project, id)) = split_key(key) else {
            return Err(refuse(Code::InvalidInput, tried, format!("{} is not the key of a task", quote(key)), "give a key such as GARDEN-1").into());
        };
        // The server checks the password again for each request, which takes a third of a second, so docket asks for everything at once.
        let mut calls = vec![of_task("getTask", id).about(key)];
        let mut named = self.known().projects.get(project).copied().unwrap_or(0);
        let ask = named == 0 && !is_id(project);
        if ask {
            calls.push(call("getProjectByIdentifier", map([("identifier", project.into())])));
        }
        let mut a = self.send(ctx, tried, calls)?;
        let t = a.read(Task::read)?;
        if ask {
            named = a.read(Board::read)?.id;
        }
        if t.id == 0 {
            return Err(refuse(Code::NotVisibleOrNotFound, tried, format!("{key} does not exist, or this account may not see it"), "check the key").into());
        }
        if project != t.project.to_string() && named != t.project {
            let p = self.project_of(ctx, tried, &t.project.to_string())?;
            let cause = format!("the task {} is not in the project {project}; it is in the project {} ({})", t.id, p.key(), p.name);
            return Err(refuse(Code::NotFound, tried, cause, format!("use {}-{}, if this is the task that you mean", p.key(), t.id)).into());
        }
        if named != 0 {
            self.known().projects.insert(project.into(), named); // the pair of identifier and number does not change during a command
        }
        Ok(t)
    }

    fn parts(&self, ctx: &Ctx, tried: &str, t: &Task) -> Result<Parts> {
        let mut calls = vec![
            in_project("getProjectById", t.project),
            in_project("getColumns", t.project),
            in_project("getAllCategories", t.project),
            in_project("getProjectUsers", t.project),
            of_task("getTaskTags", t.id),
            of_task("getAllTaskLinks", t.id),
        ];
        if !self.pairs.is_empty() {
            calls.push(of_task("getTaskMetadata", t.id));
        }
        let ask = self.known().zone.is_none();
        if ask {
            calls.push(call("getTimezone", map([])));
        }
        let mut a = self.send(ctx, tried, calls)?;
        let mut x = Parts {
            project: a.read(Board::read)?,
            columns: a.read(list(Column::read))?,
            categories: a.read(list(Category::read))?,
            people: a.read(names)?,
            tags: a.read(names)?,
            links: a.read(list(TaskLink::read))?,
            pairs: Names::new(),
        };
        if !self.pairs.is_empty() {
            x.pairs = a.read(names)?;
        }
        if ask {
            self.set_zone(tried, &a.read(crate::rpc::text)?)?;
        }
        Ok(x)
    }

    /// Makes an issue. `keys` has the key of each project that a link leads to.
    fn make_issue(&self, t: &Task, x: &Parts, zone: &Zone, keys: &BTreeMap<i64, String>) -> Issue {
        let column = x.columns.iter().rev().find(|c| c.id == t.column).map_or("", |c| &c.title);
        let mut labels: Vec<String> = x.tags.values().cloned().collect();
        labels.sort();
        let mut fields: docket_core::Fields = FIELDS.iter().filter_map(|f| Some((f.name.to_string(), (f.read?)(t, x, zone)))).collect();
        for (name, p) in &self.pairs {
            fields.insert(name.clone(), Value::text(x.pairs.get(&p.key).cloned().unwrap_or_default()));
        }
        let link = |l: &TaskLink| Link {
            relation: l.label.clone(),
            key: format!("{}-{}", keys.get(&l.project).map_or("", String::as_str), l.task),
            title: l.title.clone(),
            status: state(l.active, &l.column),
        };
        Issue {
            key: format!("{}-{}", x.project.key(), t.id),
            link: self.link_to(t.id),
            title: t.title.clone(),
            status: state(t.active, column),
            labels,
            nulls: self.pairs.keys().cloned().chain(["reference".to_string()]).collect(),
            created: when(t.created),
            updated: when(t.modified),
            reporter: (t.creator != 0).then(|| person(t.creator, &x.people)),
            description: lines(&t.description),
            fields,
            links: x.links.iter().map(link).collect(),
            ..Issue::default()
        }
    }

    pub(crate) fn read_issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        let tried = format!("read the issue {key}");
        let t = self.task(ctx, &tried, key)?;
        let x = self.parts(ctx, &tried, &t)?;
        let zone = self.zone(ctx)?;
        let mut keys = BTreeMap::from([(x.project.id, x.project.key())]);
        for l in &x.links {
            if !keys.contains_key(&l.project) {
                let p = self.project_of(ctx, &tried, &l.project.to_string())?;
                keys.insert(p.id, p.key());
            }
        }
        Ok(self.make_issue(&t, &x, &zone, &keys))
    }

    fn my_projects(&self, ctx: &Ctx, tried: &str) -> Result<Vec<Board>> {
        let mut all = self.send(ctx, tried, vec![call("getMyProjects", map([]))])?.read(list(Board::read))?;
        all.sort_by_key(|p| p.id);
        Ok(all)
    }

    fn make_comment(&self, c: Note) -> Comment {
        Comment {
            id: c.id.to_string(),
            link: format!("{}#comment-{}", self.link_to(c.task), c.id),
            author: or(&c.name, or(&c.username, "nobody")).into(),
            author_id: c.user.to_string(),
            created: when(c.created),
            audience: match c.visibility.as_str() {
                "app-manager" => "managers of the server",
                ADMIN => "administrators of the server",
                _ => "",
            }
            .into(),
            body: lines(&c.comment),
        }
    }

    fn make_project(&self, p: &Board, role: &str) -> Project {
        Project { key: p.key(), link: format!("{}/board/{}", self.address, p.id), title: p.name.clone(), access: access(role), archived: !p.active, ..Project::default() }
    }

    /// Reads the names of everybody who can get a task in the projects of this account. Only an administrator may list all users.
    fn people(&self, ctx: &Ctx, tried: &str) -> Result<Names> {
        let mut all = Names::new();
        for part in self.my_projects(ctx, tried)?.chunks(100) {
            let mut a = self.send(ctx, tried, part.iter().map(|p| in_project("getAssignableUsers", p.id)).collect())?;
            for _ in part {
                all.extend(a.read(names)?);
            }
        }
        let me = self.user(ctx)?;
        all.insert(me.id.to_string(), me.title().into());
        Ok(all)
    }
}

impl Searcher for Service {
    /// Takes the query of the search field of Kanboard. Its API searches in one project, so docket asks for each open project of the account.
    fn search(&self, ctx: &Ctx, query: &str, limit: usize) -> Result<Issues> {
        let tried = format!("search with {query}");
        let projects = self.my_projects(ctx, &tried)?;
        let mut out = Issues::default();
        let mut hits: Vec<(Task, Parts)> = vec![];
        for part in projects.chunks(20) {
            let calls = part.iter().flat_map(|p| {
                [
                    call("searchTasks", map([("project_id", p.id.into()), ("query", query.into())])),
                    in_project("getProjectUsers", p.id),
                    in_project("getColumns", p.id),
                    in_project("getAllCategories", p.id),
                ]
            });
            let mut a = self.send(ctx, &tried, calls.collect())?;
            for p in part {
                let found = a.read(list(Task::read))?;
                let (people, columns, categories) = (a.read(names)?, a.read(list(Column::read))?, a.read(list(Category::read))?);
                out.more |= hits.len() + found.len() > limit;
                for t in found.into_iter().take(limit - hits.len()) {
                    hits.push((t, Parts { project: p.clone(), columns: columns.clone(), categories: categories.clone(), people: people.clone(), ..Parts::default() }));
                }
            }
        }
        let zone = self.zone(ctx)?;
        for part in hits.chunks_mut(50) {
            let mut calls = vec![];
            for (t, _) in part.iter() {
                calls.push(of_task("getTaskTags", t.id));
                if !self.pairs.is_empty() {
                    calls.push(of_task("getTaskMetadata", t.id));
                }
            }
            let mut a = self.send(ctx, &tried, calls)?;
            for (_, x) in part {
                x.tags = a.read(names)?;
                if !self.pairs.is_empty() {
                    x.pairs = a.read(names)?;
                }
            }
        }
        for (t, x) in &hits {
            out.issues.push(Issue { description: String::new(), ..self.make_issue(t, x, &zone, &BTreeMap::new()) });
        }
        if hits.is_empty() {
            out.notes.push("Kanboard ignores a word of the query that it does not know, and it leaves out closed projects".into());
        }
        Ok(out)
    }
}

/// A comment as Kanboard has it.
#[derive(Default)]
struct Note {
    id: i64,
    task: i64,
    user: i64,
    created: i64,
    comment: String,
    visibility: String,
    username: String,
    name: String,
}

impl Note {
    fn read(v: &Json) -> Read<Note> {
        Ok(Note {
            id: v.read_int("id")?,
            task: v.read_int("task_id")?,
            user: v.read_int("user_id")?,
            created: v.read_int("date_creation")?,
            comment: v.read_str("comment")?,
            visibility: v.read_str("visibility")?,
            username: v.read_str("username")?,
            name: v.read_str("name")?,
        })
    }
}

impl CommentReader for Service {
    fn list(&self, ctx: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)> {
        let tried = format!("read the comments of {key}");
        let t = self.task(ctx, &tried, key)?;
        let all = self.send(ctx, &tried, vec![of_task("getAllComments", t.id).about(key)])?.read(list(Note::read))?;
        Ok((all.into_iter().map(|c| self.make_comment(c)).collect(), false))
    }

    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment> {
        let tried = format!("read the comment {id} of {key}");
        let Some(number) = id.parse::<i64>().ok().filter(|_| is_id(id)) else {
            return Err(refuse(Code::InvalidInput, tried, "this is not the id of a comment", "give a number; show the issue with its comments to see the ids").into());
        };
        let t = self.task(ctx, &tried, key)?;
        let about = format!("the comment {id} of {key}");
        let c = self.send(ctx, &tried, vec![call("getComment", map([("comment_id", number.into())])).about(&about)])?.read(Note::read)?;
        if c.id == 0 || c.task != t.id {
            return Err(refuse(Code::NotFound, tried, about + " does not exist", "show the issue with its comments to see the ids").into());
        }
        Ok(self.make_comment(c))
    }
}

impl ProjectReader for Service {
    /// Kanboard names only open projects.
    fn list(&self, ctx: &Ctx) -> Result<Projects> {
        let tried = "read the projects";
        let me = self.user(ctx)?;
        let mut out = Projects::default();
        for part in self.my_projects(ctx, tried)?.chunks(100) {
            let role = |p: &Board| call("getProjectUserRole", map([("project_id", p.id.into()), ("user_id", me.id.into())]));
            let mut a = self.send(ctx, tried, part.iter().map(role).collect())?;
            for p in part {
                out.projects.push(self.make_project(p, &a.read(crate::rpc::text)?));
            }
        }
        Ok(out)
    }

    fn project(&self, ctx: &Ctx, project: &str) -> Result<Project> {
        let tried = format!("read the project {project}");
        let me = self.user(ctx)?;
        let p = self.project_of(ctx, &tried, project)?;
        let role = call("getProjectUserRole", map([("project_id", p.id.into()), ("user_id", me.id.into())]));
        let mut a = self.send(ctx, &tried, vec![role, in_project("getColumns", p.id), in_project("getProjectUsers", p.id)])?;
        let mut out = self.make_project(&p, &a.read(crate::rpc::text)?);
        out.statuses = a.read(list(Column::read))?.into_iter().map(|c| c.title).collect();
        out.statuses.push(CLOSED.into());
        let people = a.read(names)?;
        out.owner = (p.owner != 0).then(|| person(p.owner, &people));
        out.details = vec![Detail::new("number", p.id.to_string()), Detail::new("priorities", format!("{} to {}", p.lowest, p.highest))];
        out.description = p.description;
        Ok(out)
    }
}

impl Finder for Service {
    /// A name fits when it, or a word in it, starts with the text.
    fn find(&self, ctx: &Ctx, name: &str) -> Result<People> {
        let all = self.people(ctx, &format!("find the person {}", quote(name)))?;
        let start = format!(" {}", lower(name));
        let people = all.into_iter().filter(|(_, n)| format!(" {}", lower(n)).contains(&start)).map(|(id, name)| Person { id, name, email: String::new() }).collect();
        let mut out = People { people, notes: vec![] };
        if out.people.is_empty() {
            out.notes.push("nobody with this name can get a task in the projects of this account".into());
        }
        Ok(out)
    }

    fn person(&self, ctx: &Ctx, id: &str) -> Result<Person> {
        let tried = format!("read the person {id}");
        match self.people(ctx, &tried)?.remove(id).filter(|n| !n.is_empty()) {
            Some(name) => Ok(Person { id: id.into(), name, email: String::new() }),
            None => {
                let cause = format!("no user with the number {id} can get a task in the projects of this account");
                Err(refuse(Code::NotVisibleOrNotFound, tried, cause, "give the number of the user, or the name after @").into())
            }
        }
    }
}
