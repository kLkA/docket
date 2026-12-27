use crate::errors::FILE_TOO_LARGE;
use crate::read::{comments_path, date, state, Folder, Label, Task, DONE};
use crate::text::to_server;
use crate::{get, refuse, send, Read, Service};
use docket_base::http::Body;
use docket_base::json::{map, Value as Json};
use docket_base::text::{number as number_text, parse_number};
use docket_base::url::{values, Values};
use docket_base::{hash, Code, Ctx, Result};
use docket_core::{Attacher, Commenter, Creator, Editor, Field, Fields, IssueType, Kind, Linker, Move, Mover, Need, Relation, Value};

/// A field of docket with its form in the API.
pub(crate) struct Row {
    pub name: &'static str,
    kind: Kind,
    id: &'static str,
    pub read: Option<fn(&Task) -> Value>,
}

fn number(n: f64) -> Value {
    if n == 0.0 {
        return Value::default();
    }
    Value::text(number_text(n))
}

/// The fields that a write can set. Vikunja has no custom ones.
pub(crate) const ROWS: [Row; 8] = [
    Row { name: "title", kind: Kind::Text, id: "title", read: None },
    Row { name: "description", kind: Kind::Text, id: "description", read: None },
    Row { name: "assignee", kind: Kind::Person, id: "assignees", read: Some(|t| Value(t.assignees.iter().map(|u| u.person().item()).collect())) },
    Row { name: "priority", kind: Kind::Number, id: "priority", read: Some(|t| number(t.priority as f64)) },
    Row { name: "due_date", kind: Kind::Date, id: "due_date", read: Some(|t| date(&t.due)) },
    Row { name: "start_date", kind: Kind::Date, id: "start_date", read: Some(|t| date(&t.start)) },
    Row { name: "end_date", kind: Kind::Date, id: "end_date", read: Some(|t| date(&t.end)) },
    Row { name: "percent_done", kind: Kind::Number, id: "percent_done", read: Some(|t| number((t.percent * 1e4).round() / 1e2)) },
];

pub(crate) fn fields() -> Vec<Field> {
    ROWS.iter().map(|f| Field { many: f.name == "assignee", needed: f.name == "title", ..Field::new(f.name, f.kind) }).collect()
}

pub(crate) fn check_values(set: &Fields) -> Result<()> {
    for (name, last) in [("priority", 5.0), ("percent_done", 100.0)] {
        // The client has checked that it is a number, or empty.
        let n = set.get(name).and_then(|v| parse_number(&v.to_string())).unwrap_or(0.0);
        if n < 0.0 || n > last || name == "priority" && n != n.trunc() {
            let cause = format!("the value of {name} must be a number from 0 to {last}, and a priority is a whole one");
            return Err(refuse(Code::InvalidInput, "check the values", cause, "correct the value").into());
        }
    }
    Ok(())
}

/// The kinds of links. The task of the link "blocking" stops the other one.
pub(crate) const RELATIONS: [&str; 11] = ["subtask", "parenttask", "related", "duplicateof", "duplicates", "blocking", "blocked", "precedes", "follows", "copiedfrom", "copiedto"];

const BULK: &str = "tasks.update_bulk";

// The ids of the moves that change only "done". The id of a move into a column is board/column.
const MOVE_DONE: &str = "done";
const MOVE_OPEN: &str = "open";

/// The board and the column of a move, or None for a move that changes only "done".
fn bucket_move(id: &str) -> Option<(&str, &str)> {
    let number = |s: &str| !s.starts_with('0') && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    id.split_once('/').filter(|(board, column)| number(board) && number(column))
}

fn numbers(ids: &[i64]) -> Json {
    ids.iter().map(|n| Json::from(*n)).collect()
}

fn id_of(v: &Json) -> Read<i64> {
    v.read_int("id")
}

/// The changes of one task in one request.
#[derive(Default)]
struct Change {
    names: Vec<&'static str>,
    values: Json,
    add: Vec<i64>,
    remove: Vec<i64>,
}

impl Service {
    /// Turns values into the JSON of a task, with the names of its fields.
    fn encode(&self, ctx: &Ctx, set: &Fields) -> Result<(Json, Vec<&'static str>)> {
        let (mut out, mut names) = (map([]), Vec::new());
        for f in ROWS {
            let Some(v) = set.get(f.name) else { continue };
            let text = v.to_string();
            let value = match f.name {
                "title" => text.into(),
                "description" => to_server(&text).into(),
                "assignee" => v.0.iter().map(|i| Ok(map([("id", self.user_named(ctx, &i.id)?.id.into())]))).collect::<Result<Vec<_>>>()?.into_iter().collect(),
                // The client has checked the number.
                "priority" => parse_number(&text).unwrap_or(0.0).into(),
                "percent_done" => (parse_number(&text).unwrap_or(0.0) / 100.0).into(),
                _ if text.is_empty() => Json::Null,
                _ => format!("{text}T12:00:00Z").into(),
            };
            out.set(f.id, value);
            names.push(f.id);
        }
        Ok((out, names))
    }

    /// The numbers of labels by their titles. A label that is not there is made.
    fn label_ids(&self, ctx: &Ctx, tried: &str, titles: &[String]) -> Result<Vec<i64>> {
        let mut ids = Vec::new();
        for title in titles {
            let (mut list, _) = self.pages(ctx, get(tried, "/labels", values([("q", title)]), "labels.read_all", ""), usize::MAX, Label::read)?;
            let me = self.me(ctx)?;
            list.retain(|l| l.title == *title);
            // Two people can have a label with one title. The own one comes first.
            let own = list.iter().find(|l| l.author.as_ref().is_some_and(|a| a.id == me.id));
            ids.push(match own.or(list.first()) {
                Some(l) => l.id,
                None => self.call(ctx, &send("POST", tried, "/labels", Body::Json(map([("title", title.into())])), "labels.create", ""), id_of)?,
            });
        }
        Ok(ids)
    }

    /// Changes one task with the request for many tasks, because only this one takes fields, people and labels together, and it leaves all
    /// others as they are.
    fn update(&self, ctx: &Ctx, tried: &str, key: &str, task: i64, c: Change) -> Result<()> {
        let mut body = map([("task_ids", numbers(&[task]))]);
        if !c.names.is_empty() {
            body.set("fields", c.names.into_iter().map(Json::from).collect());
            body.set("values", c.values);
        }
        if !c.add.is_empty() || !c.remove.is_empty() {
            let remove = if c.remove.is_empty() { Json::Null } else { numbers(&c.remove) };
            body.set("label_changes", map([("add", numbers(&c.add)), ("remove", remove)]));
        }
        self.run(ctx, &send("PUT", tried, "/tasks/bulk", Body::Json(body), BULK, key)).map(drop)
    }
}

impl Editor for Service {
    /// A label that does not exist is made first, with a request of its own.
    fn edit(&self, ctx: &Ctx, key: &str, set: &Fields, add: &[String], remove: &[String]) -> Result<()> {
        let tried = format!("change {key}");
        let (values, names) = self.encode(ctx, set)?;
        let t = self.task(ctx, &tried, key)?;
        // The labels of the task, because another label can have the same title.
        let off = t.labels.iter().filter(|l| remove.contains(&l.title)).map(|l| l.id).collect();
        let on = self.label_ids(ctx, &tried, add)?;
        self.update(ctx, &tried, key, t.id, Change { names, values, add: on, remove: off })
    }
}

/// Vikunja allows every move, so the moves are all other columns.
impl Mover for Service {
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        let tried = format!("read the moves of {key}");
        let mut t = self.task(ctx, &tried, key)?;
        let p = self.project_by_id(ctx, &tried, t.project)?;
        let board = self.board(&p);
        let now = state(&t, board);
        let mut out = Vec::new();
        if let Some(v) = board {
            for b in self.buckets(ctx, &tried, p.id, v.id)? {
                if b.title != now {
                    out.push(Move { id: format!("{}/{}", v.id, b.id), name: b.title.clone(), to: b.title, done: b.id == v.done_bucket, ..Move::default() });
                }
            }
            if v.done_bucket != 0 {
                return Ok(out);
            }
        }
        if !t.done {
            out.push(Move { id: MOVE_DONE.into(), name: "mark as done".into(), to: DONE.into(), done: true, ..Move::default() });
            return Ok(out);
        }
        // Without a column for done tasks, a done task stays in its column, and opening it shows that one again.
        t.done = false;
        Ok(vec![Move { id: MOVE_OPEN.into(), name: "open again".into(), to: state(&t, board), ..Move::default() }])
    }

    fn make(&self, ctx: &Ctx, key: &str, to: &Move, _: &Fields) -> Result<()> {
        let tried = format!("move {key} to {}", to.to);
        let t = self.task(ctx, &tried, key)?;
        if let Some((board, column)) = bucket_move(&to.id) {
            let path = format!("/projects/{}/views/{board}/buckets/{column}/tasks", t.project);
            let body = Body::Json(map([("task_id", t.id.into())]));
            return self.run(ctx, &send("PUT", &tried, &path, body, "projects.views_buckets_tasks_update", &format!("{key} or its column"))).map(drop);
        }
        let values = map([("done", (to.id == MOVE_DONE).into())]);
        self.update(ctx, &tried, key, t.id, Change { names: vec!["done"], values, ..Change::default() })
    }
}

impl Commenter for Service {
    fn add(&self, ctx: &Ctx, key: &str, text: &str) -> Result<String> {
        let tried = format!("write a comment on {key}");
        let t = self.task(ctx, &tried, key)?;
        let body = Body::Json(map([("comment", to_server(text).into())]));
        Ok(self.call(ctx, &send("POST", &tried, &comments_path(&t, ""), body, "tasks_comments.create", key), id_of)?.to_string())
    }

    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()> {
        let tried = format!("change the comment {id} of {key}");
        let t = self.task(ctx, &tried, key)?;
        let body = Body::Json(map([("comment", to_server(text).into())]));
        self.run(ctx, &send("PUT", &tried, &comments_path(&t, &format!("/{id}")), body, "tasks_comments.update", &format!("the comment {id} of {key}"))).map(drop)
    }
}

/// Vikunja has no types of tasks.
impl Creator for Service {
    fn types(&self, _: &Ctx, _: &str) -> Result<Vec<IssueType>> {
        Ok(vec![])
    }

    fn needs(&self, _: &Ctx, _: &str, _: &IssueType) -> Result<Vec<Need>> {
        Ok(vec![Need { name: "title".into(), label: "title".into() }])
    }

    /// The request for a new task does not take labels, so they come with a second one. When that one fails, the task is there without them,
    /// and docket shows the difference.
    fn create(&self, ctx: &Ctx, project: &str, _: &IssueType, set: &Fields, labels: &[String]) -> Result<String> {
        let tried = format!("create an issue in {project}");
        let (values, _) = self.encode(ctx, set)?;
        let p: Folder = self.project_of(ctx, &tried, project)?;
        let r = send("POST", &tried, &format!("/projects/{}/tasks", p.id), Body::Json(values), "tasks.create", &format!("the project {project}"));
        let t = self.call(ctx, &r, Task::read)?;
        let key = self.key_of(ctx, &t);
        if !labels.is_empty() {
            if let Ok(add) = self.label_ids(ctx, &tried, labels) {
                let _ = self.update(ctx, &tried, &key, t.id, Change { add, ..Change::default() });
            }
        }
        Ok(key)
    }
}

/// The words are the ones of the API.
impl Linker for Service {
    fn relations(&self, _: &Ctx) -> Result<Vec<Relation>> {
        Ok(RELATIONS.iter().map(|r| Relation { id: r.to_string(), text: r.to_string() }).collect())
    }

    fn link(&self, ctx: &Ctx, key: &str, relation: &Relation, other: &str) -> Result<()> {
        let tried = format!("link {key} {} {other}", relation.text);
        let a = self.task(ctx, &tried, key)?;
        let b = self.task(ctx, &tried, other)?;
        let body = Body::Json(map([("other_task_id", b.id.into()), ("relation_kind", (&relation.id).into())]));
        self.run(ctx, &send("POST", &tried, &format!("/tasks/{}/relations", a.id), body, "tasks_relations.create", &format!("{key} or {other}"))).map(drop)
    }
}

/// Reads a size such as `20MB` in bytes. Zero stands for a text that is no size.
fn size(text: &str) -> u64 {
    let text = text.trim_ascii().to_ascii_uppercase();
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let Ok(n) = text[..end].parse::<i32>() else { return 0 };
    let unit = text[end..].trim_ascii_start();
    let power = "KMGT".chars().position(|c| unit.starts_with(c)).map_or(0, |i| i + 1);
    let rest = &unit[power.min(1)..];
    let rest = rest.strip_prefix('I').unwrap_or(rest);
    if !matches!(rest, "" | "B") {
        return 0;
    }
    (n as u64) << (10 * power)
}

/// A form with one file, and its boundary.
fn form(name: &str, data: &[u8]) -> (Vec<u8>, String) {
    let boundary = hash::random_text();
    let name = name.replace('\\', "\\\\").replace('"', "\\\"").replace('\r', "%0D").replace('\n', "%0A");
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (body, boundary)
}

impl Attacher for Service {
    fn limit(&self, ctx: &Ctx) -> Result<u64> {
        let tried = "read the largest size of a file";
        let (text, off) = self.call(ctx, &get(tried, "/info", Values::new(), "", ""), |v| {
            let on = v.read_bool("task_attachments_enabled")?;
            Ok((v.read_str("max_file_size")?, !on && !v.get("task_attachments_enabled").is_null()))
        })?;
        if off {
            return Err(refuse(Code::ServiceRefused, tried, "files are switched off on this server", "ask an admin of the server").into());
        }
        Ok(size(&text))
    }

    fn attach(&self, ctx: &Ctx, key: &str, name: &str, data: &[u8]) -> Result<String> {
        let tried = format!("add the file {name} to {key}");
        let t = self.task(ctx, &tried, key)?;
        let (body, boundary) = form(name, data);
        let mut r = send("POST", &tried, &format!("/tasks/{}/attachments", t.id), Body::Bytes(body), "tasks_attachments.create", key);
        r.request.query = Values::new();
        r.request.headers = vec![("Content-Type".into(), format!("multipart/form-data; boundary={boundary}"))];
        // The status is 201 also when the server refused the file.
        let (ids, errors) = self.call(ctx, &r, |v| {
            let ids = v.read_list("success")?.iter().map(id_of).collect::<Read<Vec<i64>>>()?;
            let errors = v.read_list("errors")?.iter().map(|e| Ok((e.read_int("code")?, e.read_str("message")?))).collect::<Read<Vec<_>>>()?;
            Ok((ids, errors))
        })?;
        match (errors.first(), ids.as_slice()) {
            (Some((FILE_TOO_LARGE, _)), _) => Err(refuse(Code::TooLarge, &tried, "the file is larger than the server allows", "make the file smaller").into()),
            (Some((_, why)), _) => Err(refuse(Code::InvalidInput, &tried, format!("Vikunja did not take the file: {why}"), "correct the file").into()),
            (None, [id]) => Ok(id.to_string()),
            _ => Err(refuse(Code::OutcomeUnknown, &tried, "Vikunja took the file and gave no id for it", "look at the issue in the browser; send it again only if it is not there").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        for (text, want) in [("20MB", 20 << 20), (" 5 gib ", 5 << 30), ("100", 100), ("7B", 7), ("1k", 1024), ("2T", 2 << 40), ("", 0), ("MB", 0), ("20 MBs", 0), ("99999999999", 0), ("1.5MB", 0)] {
            assert_eq!(size(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_name_cannot_leave_its_header() {
        let (body, boundary) = form("a\"\\\r\nX: y", b"\x00data");
        let want =
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"a\\\"\\\\%0D%0AX: y\"\r\nContent-Type: application/octet-stream\r\n\r\n\0data\r\n--{boundary}--\r\n");
        assert_eq!(body, want.as_bytes());
    }
}
