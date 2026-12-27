//! The writes on issues.

use crate::read::{date, names, person, Category, Column, Parts, Task, CLOSED};
use crate::rpc::{call, list, number};
use crate::zone::Zone;
use crate::{refuse, Service, ADMIN};
use docket_base::json::{map, Value as Json};
use docket_base::text::{self, parse_number, quote, same_letters};
use docket_base::{hash, Code, Ctx, Result};
use docket_core::{Attacher, CommentReader, Commenter, Creator, Editor, Fields, IssueType, Kind, Linker, Move, Mover, Need, Relation, Value};

/// A field of docket with its form in the API.
pub(crate) struct Own {
    pub name: &'static str,
    pub kind: Kind,
    id: &'static str,
    /// None for a field that has its own place in an issue.
    pub read: Option<fn(&Task, &Parts, &Zone) -> Value>,
}

fn amount(n: f64) -> Value {
    if n == 0.0 {
        return Value::default();
    }
    Value::text(text::number(n))
}

const fn own(name: &'static str, kind: Kind, id: &'static str, read: Option<fn(&Task, &Parts, &Zone) -> Value>) -> Own {
    Own { name, kind, id, read }
}

pub(crate) static FIELDS: [Own; 9] = [
    own("title", Kind::Text, "title", None),
    own("description", Kind::Text, "description", None),
    own("assignee", Kind::Person, "owner_id", Some(|t, x, _| if t.owner == 0 { Value::default() } else { Value(vec![person(t.owner, &x.people).item()]) })),
    own("priority", Kind::Number, "priority", Some(|t, _, _| amount(t.priority as f64))),
    own("due_date", Kind::Date, "date_due", Some(|t, _, zone| date(t.due, zone))),
    own("start_date", Kind::Date, "date_started", Some(|t, _, zone| date(t.started, zone))),
    own("score", Kind::Number, "score", Some(|t, _, _| amount(t.score))),
    own("reference", Kind::Text, "reference", Some(|t, _, _| Value::text(&t.reference))),
    own("category", Kind::Option, "category_id", Some(|t, x, _| Value::text(x.categories.iter().find(|c| c.id == t.category).map_or("", |c| &c.name)))),
];

// The ids of the moves that are no move to a column. A column has its number.
const CLOSE: &str = "close";
const OPEN: &str = "open";

impl Service {
    pub(crate) fn check_set(&self, set: &Fields) -> Result<()> {
        let tried = "check the values";
        let (mut pairs, mut others) = (false, false);
        for (name, v) in set {
            if self.pairs.contains_key(name) {
                pairs = true;
                continue;
            }
            others = true;
            if matches!(name.as_str(), "priority" | "score") && parse_number(&v.to_string()).is_some_and(|n| n.fract() != 0.0) {
                return Err(refuse(Code::InvalidInput, tried, format!("the value of {name} must be a whole number"), "correct the value").into());
            }
        }
        // A new issue always has a title. There the pairs come with a second request, and a difference is shown.
        if pairs && others && !set.contains_key("title") {
            let names: Vec<_> = self.pairs.keys().map(String::as_str).collect();
            let next = format!("make a plan for {} and another one for the rest", names.join(", "));
            return Err(refuse(Code::InvalidInput, tried, "Kanboard takes free pairs and other fields only in two requests, and a plan is one", next).into());
        }
        Ok(())
    }

    /// Turns values into the parameters of a task, and the pairs into their own.
    fn encode(&self, ctx: &Ctx, tried: &str, project: i64, set: &Fields) -> Result<(Json, Json)> {
        let (mut params, mut pairs) = (map([]), map([]));
        for (name, v) in set {
            let text = v.to_string();
            if let Some(p) = self.pairs.get(name) {
                pairs.set(&p.key, text.into());
                continue;
            }
            let Some(f) = FIELDS.iter().find(|f| f.name == name) else {
                return Err(refuse(Code::InvalidInput, tried, format!("there is no field {name}"), "use a field of this service").into());
            };
            let value = match f.kind {
                Kind::Person => v.0.first().and_then(|p| p.id.parse::<i64>().ok()).unwrap_or(0).into(),
                Kind::Number => (parse_number(&text).unwrap_or(0.0) as i64).into(), // the core has checked it
                Kind::Date if !text.is_empty() => format!("{text} 00:00").into(),   // without a time the server adds the present one
                Kind::Option if text.is_empty() => 0.into(),
                Kind::Option => self.category(ctx, tried, project, &text)?.into(),
                _ => text.into(),
            };
            params.set(f.id, value);
        }
        Ok((params, pairs))
    }

    /// The number of a category.
    fn category(&self, ctx: &Ctx, tried: &str, project: i64, name: &str) -> Result<i64> {
        let all = self.send(ctx, tried, vec![call("getAllCategories", map([("project_id", project.into())]))])?.read(list(Category::read))?;
        if let Some(c) = all.iter().rev().find(|c| same_letters(&c.name, name)) {
            return Ok(c.id);
        }
        let next = if all.is_empty() {
            "this project has no categories; make one in the browser".into()
        } else {
            format!("use one of: {}", all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "))
        };
        Err(refuse(Code::InvalidInput, tried, format!("the project has no category {}", quote(name)), next).into())
    }
}

impl Editor for Service {
    /// Kanboard takes all tags of a task and no change of them, so docket reads them directly before. A tag that somebody adds between the
    /// two requests gets lost.
    fn edit(&self, ctx: &Ctx, key: &str, set: &Fields, add: &[String], remove: &[String]) -> Result<()> {
        let tried = format!("change {key}");
        let t = self.task(ctx, &tried, key)?;
        let (mut params, pairs) = self.encode(ctx, &tried, t.project, set)?;
        if !add.is_empty() || !remove.is_empty() {
            let now = self.send(ctx, &tried, vec![call("getTaskTags", map([("task_id", t.id.into())]))])?.read(names)?;
            let mut tags: Vec<String> = now.into_values().filter(|l| !remove.contains(l)).collect();
            for l in add {
                if !tags.contains(l) {
                    tags.push(l.clone());
                }
            }
            params.set("tags", (&tags).into());
        }
        if !pairs.members().is_empty() {
            if !params.members().is_empty() {
                let cause = "Kanboard takes free pairs and other changes only in two requests, and a plan is one";
                return Err(refuse(Code::InvalidInput, tried, cause, "make a plan for each").into());
            }
            self.send(ctx, &tried, vec![call("saveTaskMetadata", map([("task_id", t.id.into()), ("values", pairs)])).about(key)])?;
            return Ok(());
        }
        params.set("id", t.id.into());
        self.send(ctx, &tried, vec![call("updateTask", params).about(key)])?;
        Ok(())
    }
}

impl Mover for Service {
    /// Kanboard allows every move, so these are all other columns and the closing.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        let tried = format!("read the moves of {key}");
        let t = self.task(ctx, &tried, key)?;
        let columns = self.send(ctx, &tried, vec![call("getColumns", map([("project_id", t.project.into())]))])?.read(list(Column::read))?;
        let mut out = vec![];
        for c in columns {
            if !t.active && c.id == t.column {
                return Ok(vec![Move { id: OPEN.into(), name: "open again".into(), to: c.title, ..Move::default() }]);
            }
            if t.active && c.id != t.column {
                out.push(Move { id: c.id.to_string(), name: c.title.clone(), to: c.title, ..Move::default() });
            }
        }
        out.push(Move { id: CLOSE.into(), name: "close".into(), to: CLOSED.into(), done: true, ..Move::default() });
        Ok(out)
    }

    /// The task comes to the top of the column and stays in its swimlane.
    fn make(&self, ctx: &Ctx, key: &str, to: &Move, _set: &Fields) -> Result<()> {
        let tried = format!("move {key} to {}", to.to);
        let t = self.task(ctx, &tried, key)?;
        let c = match to.id.as_str() {
            CLOSE => call("closeTask", map([("task_id", t.id.into())])),
            OPEN => call("openTask", map([("task_id", t.id.into())])),
            id => {
                let Ok(column) = id.parse::<i64>() else {
                    return Err(refuse(Code::InvalidInput, tried, format!("there is no move {id}"), "make a new plan").into());
                };
                call("moveTaskPosition", map([("project_id", t.project.into()), ("task_id", t.id.into()), ("column_id", column.into()), ("position", 1.into()), ("swimlane_id", t.swimlane.into())]))
            }
        };
        self.send(ctx, &tried, vec![c.about(key)])?;
        Ok(())
    }
}

impl Commenter for Service {
    fn add(&self, ctx: &Ctx, key: &str, text: &str) -> Result<String> {
        let tried = format!("write a comment on {key}");
        let me = self.user(ctx)?;
        let t = self.task(ctx, &tried, key)?;
        let c = call("createComment", map([("task_id", t.id.into()), ("user_id", me.id.into()), ("content", text.into())])).about(key);
        Ok(self.send(ctx, &tried, vec![c])?.read(number)?.to_string())
    }

    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()> {
        let c = self.comment(ctx, key, id)?; // the request does not name the task
        let number: i64 = c.id.parse().unwrap_or(0);
        let about = format!("the comment {id} of {key}");
        self.send(ctx, &format!("change {about}"), vec![call("updateComment", map([("id", number.into()), ("content", text.into())])).about(&about)])?;
        Ok(())
    }
}

impl Creator for Service {
    /// Kanboard has no types of tasks.
    fn types(&self, _: &Ctx, _: &str) -> Result<Vec<IssueType>> {
        Ok(vec![])
    }

    fn needs(&self, _: &Ctx, _: &str, _: &IssueType) -> Result<Vec<Need>> {
        Ok(vec![Need { name: "title".into(), label: "title".into() }])
    }

    /// Pairs come with a second request. When it fails, the task is there without them, and docket shows the difference.
    fn create(&self, ctx: &Ctx, project: &str, _: &IssueType, set: &Fields, labels: &[String]) -> Result<String> {
        let tried = format!("create an issue in {project}");
        let p = self.project_of(ctx, &tried, project)?;
        let (mut params, pairs) = self.encode(ctx, &tried, p.id, set)?;
        params.set("project_id", p.id.into());
        params.set("tags", labels.into());
        let id = self.send(ctx, &tried, vec![call("createTask", params).about(format!("the project {project}"))])?.read(number)?;
        if !pairs.members().is_empty() {
            let _ = self.send(ctx, &tried, vec![call("saveTaskMetadata", map([("task_id", id.into()), ("values", pairs)]))]);
        }
        Ok(format!("{}-{id}", p.key()))
    }
}

impl Linker for Service {
    fn relations(&self, ctx: &Ctx) -> Result<Vec<Relation>> {
        let tried = "read the types of links";
        let me = self.user(ctx)?;
        if me.role != ADMIN {
            let cause = "only an administrator of the server may read the types of links";
            let mut r = refuse(Code::MissingPermission, tried, cause, "make the link in the browser, or ask for the role").missing(vec![ADMIN.into()]);
            r.granted = vec![me.role];
            return Err(r.into());
        }
        self.send(ctx, tried, vec![call("getAllLinks", map([]))])?.read(list(|v| Ok(Relation { id: v.read_int("id")?.to_string(), text: v.read_str("label")? })))
    }

    fn link(&self, ctx: &Ctx, key: &str, relation: &Relation, other: &str) -> Result<()> {
        let tried = format!("link {key} {} {other}", relation.text);
        let a = self.task(ctx, &tried, key)?;
        let b = self.task(ctx, &tried, other)?;
        let kind = relation.id.parse::<i64>().unwrap_or(0);
        let c = call("createTaskLink", map([("task_id", a.id.into()), ("opposite_task_id", b.id.into()), ("link_id", kind.into())]));
        self.send(ctx, &tried, vec![c.about(format!("{key} or {other}"))])?;
        Ok(())
    }
}

impl Attacher for Service {
    /// The API does not tell the limit of the server.
    fn limit(&self, _: &Ctx) -> Result<u64> {
        Ok(0)
    }

    fn attach(&self, ctx: &Ctx, key: &str, name: &str, data: &[u8]) -> Result<String> {
        let tried = format!("add the file {name} to {key}");
        let t = self.task(ctx, &tried, key)?;
        let params = map([("project_id", t.project.into()), ("task_id", t.id.into()), ("filename", name.into()), ("blob", hash::to_base64(data).into())]);
        Ok(self.send(ctx, &tried, vec![call("createTaskFile", params).about(key)])?.read(number)?.to_string())
    }
}
