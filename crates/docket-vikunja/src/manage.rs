use crate::read::{Bucket, Folder};
use crate::text::to_server;
use crate::{get, id_form, refuse, send, Service};
use docket_base::http::Body;
use docket_base::json::map;
use docket_base::text::{quote, same_letters};
use docket_base::url::Values;
use docket_base::{Code, Ctx, Result};
use docket_core::{Detail, Loss, NewProject, ProjectCreator, ProjectEditor, ProjectOption, ProjectRemover, StatusEditor};

/// The server makes a board with three columns for a new project.
impl ProjectCreator for Service {
    fn options(&self) -> Vec<ProjectOption> {
        vec![ProjectOption { name: "parent", help: "key of the project above it", default: "" }]
    }

    fn create(&self, ctx: &Ctx, n: &NewProject) -> Result<String> {
        let tried = format!("create the project {}", n.key);
        if id_form(&n.key) {
            return Err(refuse(Code::InvalidInput, &tried, "an identifier of digits looks like the number of a project", "start it with a letter").into());
        }
        let mut body = map([("title", (&n.title).into()), ("identifier", (&n.key).into()), ("description", to_server(&n.description).into())]);
        if let Some(key) = n.options.get("parent").filter(|k| !k.is_empty()) {
            body.set("parent_project_id", self.project_of(ctx, &tried, key)?.id.into());
        }
        Ok(self.call(ctx, &send("POST", &tried, "/projects", Body::Json(body), "projects.create", ""), Folder::read)?.key())
    }
}

impl ProjectEditor for Service {
    fn edit(&self, ctx: &Ctx, project: &str, title: Option<&str>, description: Option<&str>) -> Result<()> {
        let tried = format!("change the project {project}");
        let p = self.project_of(ctx, &tried, project)?;
        let mut body = map([]);
        if let Some(title) = title {
            body.set("title", title.into());
        }
        if let Some(text) = description {
            body.set("description", to_server(text).into());
        }
        let mut r = send("PATCH", &tried, &format!("/projects/{}", p.id), Body::Json(body), "projects.update", &format!("the project {project}"));
        if description.is_none() {
            // The server would write the description back from Markdown, and lose what Markdown cannot say.
            r.request.query = Values::new();
        }
        self.run(ctx, &r).map(drop)
    }
}

impl ProjectRemover for Service {
    fn loss(&self, ctx: &Ctx, project: &str) -> Result<Loss> {
        let tried = format!("count what is in the project {project}");
        let p = self.project_of(ctx, &tried, project)?;
        let r = get(&tried, &format!("/projects/{}/count", p.id), Values::new(), "projects.count", &format!("the project {project}"));
        let (tasks, projects) = self.call(ctx, &r, |v| Ok((v.read_int("tasks")?, v.read_int("sub_projects")?)))?;
        Ok(Loss {
            items: vec![Detail::new("tasks", tasks.to_string()), Detail::new("projects under it", projects.to_string())],
            restore: "Vikunja keeps it in the trash for 30 days, and a person can bring it back in the browser until then".into(),
            notes: vec![],
        })
    }

    fn remove(&self, ctx: &Ctx, project: &str) -> Result<()> {
        let tried = format!("delete the project {project}");
        let p = self.project_of(ctx, &tried, project)?;
        self.run(ctx, &send("DELETE", &tried, &format!("/projects/{}", p.id), Body::None, "projects.delete", &format!("the project {project}"))).map(drop)
    }
}

/// The columns of the board of a project.
struct Columns {
    path: String,
    /// The column for done tasks, or 0.
    done: i64,
    list: Vec<Bucket>,
}

impl Service {
    fn columns(&self, ctx: &Ctx, tried: &str, project: &str) -> Result<Columns> {
        let p = self.project_of(ctx, tried, project)?;
        let Some(v) = self.board(&p) else {
            return Err(refuse(Code::ServiceRefused, tried, format!("the project {project} has no board with columns"), "make a Kanban view in the browser").into());
        };
        Ok(Columns { path: format!("/projects/{}/views/{}/buckets", p.id, v.id), done: v.done_bucket, list: self.buckets(ctx, tried, p.id, v.id)? })
    }
}

impl StatusEditor for Service {
    /// The new column stands before the one for done tasks.
    fn add(&self, ctx: &Ctx, project: &str, title: &str) -> Result<()> {
        let tried = format!("add a column to the project {project}");
        let c = self.columns(ctx, &tried, project)?;
        let mut body = map([("title", title.into())]);
        let mut before = 0.0;
        for b in &c.list {
            if b.id == c.done {
                body.set("position", ((before + b.position) / 2.0).into());
            }
            before = b.position;
        }
        self.run(ctx, &send("POST", &tried, &c.path, Body::Json(body), "projects.views_buckets_create", &format!("the project {project}"))).map(drop)
    }

    fn rename(&self, ctx: &Ctx, project: &str, from: &str, to: &str) -> Result<()> {
        let tried = format!("rename a column of the project {project}");
        let c = self.columns(ctx, &tried, project)?;
        let Some(b) = c.list.iter().find(|b| same_letters(&b.title, from)) else {
            return Err(refuse(Code::InvalidInput, &tried, format!("there is no column {}", quote(from)), "docket project show names the statuses").into());
        };
        let body = Body::Json(map([("title", to.into()), ("limit", b.limit.into()), ("position", b.position.into())]));
        self.run(ctx, &send("PUT", &tried, &format!("{}/{}", c.path, b.id), body, "projects.views_buckets_update", &format!("the project {project}"))).map(drop)
    }
}
