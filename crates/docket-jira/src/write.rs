use crate::{change, entries, get, issue_path, refused, Call, Read, Service};
use docket_base::hash;
use docket_base::http::{Body, Request};
use docket_base::json::{map, Value as Json};
use docket_base::url::{escape_path, values};
use docket_base::{Code, Ctx, Result};
use docket_core::{Attacher, Commenter, Creator, Editor, Fields, IssueType, Linker, Move, Mover, Need, Relation};

/// A field that a screen of Jira shows.
struct Shown {
    id: String,
    name: String,
    /// It needs a value, and Jira has none of its own.
    needed: bool,
}

impl Shown {
    fn read(v: &Json) -> Read<Shown> {
        let (required, default) = (v.read_bool("required")?, v.read_bool("hasDefaultValue")?);
        Ok(Shown { id: v.read_str("fieldId")?, name: v.read_str("name")?, needed: required && !default })
    }
}

impl Service {
    fn encode(&self, set: &Fields) -> Json {
        let mut all: Vec<_> = set.iter().filter_map(|(n, v)| self.fields.get(n).map(|f| (f.id.clone(), f.encode(v)))).collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        Json::Object(all)
    }

    fn need(&self, f: &Shown) -> Need {
        let own = self.fields.values().find(|x| x.id == f.id).map(|x| x.field.name.clone());
        let name = own.unwrap_or_else(|| if f.id == "labels" { f.id.clone() } else { String::new() });
        let more = if name.is_empty() { ", which has no name in the file with the fields" } else { "" };
        Need { name, label: format!("{} ({}{more})", f.name, f.id) }
    }

    /// Reads a whole list of the metadata for new issues.
    fn pages(&self, ctx: &Ctx, project: &str, rest: &str, list: &str) -> Result<Vec<Json>> {
        let mut out: Vec<Json> = vec![];
        loop {
            let path = format!("/rest/api/2/issue/createmeta/{}/issuetypes{rest}", escape_path(project));
            let c = get(format!("read what a new issue in {project} needs"), path, values([("startAt", &out.len().to_string()), ("maxResults", "200")])).about(format!("the project {project}"));
            let (total, page) = self.call(ctx, &c, |v| {
                // An answer with a wrong form in either list is no answer of this call.
                v.need_list(list)?;
                let (types, fields) = (v.read_list("issueTypes")?, v.read_list("fields")?);
                Ok((v.read_int("total")?, if list == "fields" { fields } else { types }.to_vec()))
            })?;
            let empty = page.is_empty();
            out.extend(page);
            if empty || out.len() as i64 >= total {
                return Ok(out);
            }
        }
    }

    /// Reads the entries of [`Service::pages`].
    fn read_pages<T>(&self, project: &str, all: &[Json], read: impl Fn(&Json) -> Read<T>) -> Result<Vec<T>> {
        let c = get(format!("read what a new issue in {project} needs"), "", values([]));
        all.iter().map(read).collect::<Read<_>>().map_err(|e| self.unreadable(&c, 200, &e).into())
    }
}

impl Commenter for Service {
    /// The text is in the wiki format of Jira.
    fn add(&self, ctx: &Ctx, key: &str, text: &str) -> Result<String> {
        let c = change(format!("add a comment to {key}"), "POST", key, "/comment", Body::Json(map([("body", text.into())])));
        let id = self.call(ctx, &c, |v| v.read_str("id"))?;
        if id.is_empty() {
            return Err(refused(Code::OutcomeUnknown, &c.http.tried, "Jira took the comment and gave no id for it", c.after()).into());
        }
        Ok(id)
    }

    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()> {
        let old = self.raw_comment(ctx, key, id)?;
        let mut body = map([("body", text.into())]);
        if !old.visibility.is_null() {
            // Without it the comment could become visible for everybody.
            body.set("visibility", old.visibility.canonical());
        }
        self.tell(ctx, &change(format!("change the comment {id} of {key}"), "PUT", key, &format!("/comment/{id}"), Body::Json(body)))
    }
}

impl Editor for Service {
    fn edit(&self, ctx: &Ctx, key: &str, set: &Fields, add: &[String], remove: &[String]) -> Result<()> {
        let tried = format!("change {key}");
        if let (Some(who), 1) = (set.get("assignee"), set.len() + add.len() + remove.len()) {
            // This call needs only the permission to assign, and not the one to edit.
            let id = who.0.first().map_or(Json::Null, |i| (&i.id).into());
            return self.tell(ctx, &change(tried, "PUT", key, "/assignee", Body::Json(map([("accountId", id)]))));
        }
        let mut body = map([]);
        if !set.is_empty() {
            body.set("fields", self.encode(set));
        }
        let steps = add.iter().map(|l| ("add", l)).chain(remove.iter().map(|l| ("remove", l)));
        let steps: Vec<Json> = steps.map(|(what, l)| map([(what, l.into())])).collect();
        if !steps.is_empty() {
            body.set("update", map([("labels", Json::Array(steps))]));
        }
        self.tell(ctx, &change(tried, "PUT", key, "", Body::Json(body)))
    }
}

impl Mover for Service {
    /// Gives the transitions of the workflow.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        let c = get(format!("read the transitions of {key}"), issue_path(key, "/transitions"), values([("expand", "transitions.fields")])).about(key);
        self.call(ctx, &c, |v| {
            let mut out = vec![];
            for t in v.need_list("transitions")? {
                let to = t.read_object("to")?;
                let done = to.get("statusCategory").get("key").text() == "done";
                let mut m = Move { id: t.read_str("id")?, name: t.read_str("name")?, to: to.get("name").text().into(), done, ..Move::default() };
                let mut fields: Vec<_> = t.read_object("fields")?.members().iter().collect();
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                for (id, f) in fields {
                    let f = Shown { id: id.clone(), ..Shown::read(f)? };
                    let n = self.need(&f);
                    if !n.name.is_empty() {
                        m.takes.push(n.name.clone());
                    }
                    if f.needed {
                        m.needs.push(n);
                    }
                }
                out.push(m);
            }
            Ok(out)
        })
    }

    fn make(&self, ctx: &Ctx, key: &str, to: &Move, set: &Fields) -> Result<()> {
        let mut body = map([("transition", map([("id", (&to.id).into())]))]);
        if !set.is_empty() {
            body.set("fields", self.encode(set));
        }
        self.tell(ctx, &change(format!("move {key} to {}", to.to), "POST", key, "/transitions", Body::Json(body)))
    }
}

impl Creator for Service {
    fn types(&self, ctx: &Ctx, project: &str) -> Result<Vec<IssueType>> {
        let all = self.pages(ctx, project, "", "issueTypes")?;
        self.read_pages(project, &all, |t| Ok(IssueType { id: t.read_str("id")?, name: t.read_str("name")?, child: t.read_bool("subtask")? }))
    }

    fn needs(&self, ctx: &Ctx, project: &str, kind: &IssueType) -> Result<Vec<Need>> {
        let all = self.pages(ctx, project, &format!("/{}", escape_path(&kind.id)), "fields")?;
        let all = self.read_pages(project, &all, Shown::read)?;
        // The first two come from the call, and Jira fills the reporter with the account that creates the issue.
        Ok(all.iter().filter(|f| f.needed && !["project", "issuetype", "reporter"].contains(&f.id.as_str())).map(|f| self.need(f)).collect())
    }

    fn create(&self, ctx: &Ctx, project: &str, kind: &IssueType, set: &Fields, labels: &[String]) -> Result<String> {
        let mut fields = self.encode(set);
        fields.set("project", map([("key", project.into())]));
        fields.set("issuetype", map([("id", (&kind.id).into())]));
        if !labels.is_empty() {
            fields.set("labels", labels.iter().map(Json::from).collect());
        }
        let http = Request {
            tried: format!("create an issue in {project}"),
            method: "POST",
            path: "/rest/api/2/issue".into(),
            body: Body::Json(map([("fields", fields)])),
            write: true,
            ..Request::default()
        };
        let look = format!("search the project {project} for the title; create the issue again only if it is not there");
        self.call(ctx, &Call { http, scope: "write:jira-work", about: format!("the project {project}"), look, gone: None }, |v| v.read_str("key"))
    }
}

impl Linker for Service {
    /// Gives the types of links of the site.
    fn relations(&self, ctx: &Ctx) -> Result<Vec<Relation>> {
        let c = get("read the types of links", "/rest/api/2/issueLinkType", values([]))
            .gone("links between issues are switched off on this site, or this account sees no project", "ask an admin of the site");
        self.call(ctx, &c, |v| {
            let mut out = vec![];
            for t in v.need_list("issueLinkTypes")? {
                let (id, inward, outward) = (t.read_str("id")?, t.read_str("inward")?, t.read_str("outward")?);
                let one_way = inward != outward;
                out.push(Relation { id: format!("{id} outward"), text: outward });
                if one_way {
                    out.push(Relation { id: format!("{id} inward"), text: inward });
                }
            }
            Ok(out)
        })
    }

    fn link(&self, ctx: &Ctx, key: &str, r: &Relation, other: &str) -> Result<()> {
        let (id, side) = r.id.split_once(' ').unwrap_or((&r.id, ""));
        // The issue in inwardIssue shows the outward text: with the type "Blocks" it blocks the other one.
        let (first, second) = if side == "inward" { (other, key) } else { (key, other) };
        let body = map([("type", map([("id", id.into())])), ("inwardIssue", map([("key", first.into())])), ("outwardIssue", map([("key", second.into())]))]);
        let mut c = change(format!("link {key} and {other}"), "POST", key, "", Body::Json(body)).gone(
            "Jira did not make the link, and its answer has several meanings: an issue is hidden or gone, the account may not link issues, the type of the link is gone, or links are switched off",
            "show both issues; then ask an admin of the project for the permission LINK_ISSUES",
        );
        c.http.path = "/rest/api/2/issueLink".into();
        self.tell(ctx, &c)
    }
}

impl Attacher for Service {
    fn limit(&self, ctx: &Ctx) -> Result<u64> {
        let c = get("read the settings for attachments", "/rest/api/2/attachment/meta", values([]));
        let (enabled, limit) = self.call(ctx, &c, |v| Ok((v.read_bool("enabled")?, v.read_int("uploadLimit")?)))?;
        if !enabled {
            return Err(refused(Code::ServiceRefused, c.http.tried, "this site does not allow attachments", "ask an admin of the site").into());
        }
        Ok(limit.max(0) as u64)
    }

    fn attach(&self, ctx: &Ctx, key: &str, name: &str, data: &[u8]) -> Result<String> {
        let mark = hash::random_text();
        let file = name.replace('\\', "\\\\").replace('"', "\\\"").replace('\r', "%0D").replace('\n', "%0A");
        let mut body = format!("--{mark}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{mark}--\r\n").as_bytes());
        let mut c = change(format!("attach {name} to {key}"), "POST", key, "/attachments", Body::Bytes(body));
        // Without the second header Jira refuses the call as a possible forged request of a browser.
        c.http.headers = vec![("Content-Type".into(), format!("multipart/form-data; boundary={mark}")), ("X-Atlassian-Token".into(), "no-check".into())];
        c.look = "look at the attachments of the issue in the browser; add the file again only if it is not there".into();
        let ids = self.call(ctx, &c, |v| entries(v)?.iter().map(|a| a.read_str("id")).collect::<Read<Vec<_>>>())?;
        match &ids[..] {
            [id] if !id.is_empty() => Ok(id.clone()),
            _ => Err(refused(Code::OutcomeUnknown, &c.http.tried, "Jira took the file and did not name one new attachment", c.after()).into()),
        }
    }
}
