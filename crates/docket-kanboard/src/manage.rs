//! Changes of projects.

use crate::read::{Column, CLOSED};
use crate::rpc::{call, list};
use crate::{is_id, refuse, Service};
use docket_base::json::map;
use docket_base::text::{quote, same_letters};
use docket_base::{Code, Ctx, Result};
use docket_core::{Detail, Loss, NewProject, ProjectCreator, ProjectEditor, ProjectOption, ProjectRemover, StatusEditor};

impl ProjectCreator for Service {
    fn options(&self) -> Vec<ProjectOption> {
        vec![]
    }

    /// The server makes a board with four columns, and the account becomes the manager.
    fn create(&self, ctx: &Ctx, p: &NewProject) -> Result<String> {
        let tried = format!("create the project {}", p.key);
        if is_id(&p.key) {
            return Err(refuse(Code::InvalidInput, tried, "an identifier of digits looks like the number of a project", "start it with a letter").into());
        }
        let params = map([("name", (&p.title).into()), ("identifier", (&p.key).into()), ("description", (&p.description).into())]);
        self.send(ctx, &tried, vec![call("createProject", params)])?;
        Ok(p.key.clone())
    }
}

impl ProjectEditor for Service {
    fn edit(&self, ctx: &Ctx, project: &str, title: Option<&str>, description: Option<&str>) -> Result<()> {
        let tried = format!("change the project {project}");
        let mut params = map([("project_id", self.project_of(ctx, &tried, project)?.id.into())]);
        for (name, value) in [("name", title), ("description", description)] {
            if let Some(v) = value {
                params.set(name, v.into());
            }
        }
        self.send(ctx, &tried, vec![call("updateProject", params).about(format!("the project {project}"))])?;
        Ok(())
    }
}

impl ProjectRemover for Service {
    /// Kanboard has no trash.
    fn loss(&self, ctx: &Ctx, project: &str) -> Result<Loss> {
        let tried = format!("count what is in the project {project}");
        let id = self.project_of(ctx, &tried, project)?.id;
        let tasks = |status: i64| call("getAllTasks", map([("project_id", id.into()), ("status_id", status.into())]));
        let mut a = self.send(ctx, &tried, vec![tasks(1), tasks(0)])?;
        let mut count = |name: &str| Ok::<_, docket_base::Error>(Detail::new(name, a.read(list(|_| Ok(())))?.len().to_string()));
        Ok(Loss { items: vec![count("open tasks")?, count("closed tasks")?], ..Loss::default() })
    }

    fn remove(&self, ctx: &Ctx, project: &str) -> Result<()> {
        let tried = format!("delete the project {project}");
        let id = self.project_of(ctx, &tried, project)?.id;
        self.send(ctx, &tried, vec![call("removeProject", map([("project_id", id.into())])).about(format!("the project {project}"))])?;
        Ok(())
    }
}

impl StatusEditor for Service {
    /// Kanboard puts a new column at the end.
    fn add(&self, ctx: &Ctx, project: &str, title: &str) -> Result<()> {
        let tried = format!("add a column to the project {project}");
        let id = self.project_of(ctx, &tried, project)?.id;
        self.send(ctx, &tried, vec![call("addColumn", map([("project_id", id.into()), ("title", title.into())])).about(format!("the project {project}"))])?;
        Ok(())
    }

    fn rename(&self, ctx: &Ctx, project: &str, from: &str, to: &str) -> Result<()> {
        let tried = format!("rename a column of the project {project}");
        if same_letters(from, CLOSED) {
            return Err(refuse(Code::InvalidInput, tried, format!("{CLOSED} is the state of a closed task and no column"), "rename another one").into());
        }
        let id = self.project_of(ctx, &tried, project)?.id;
        let columns = self.send(ctx, &tried, vec![call("getColumns", map([("project_id", id.into())]))])?.read(list(Column::read))?;
        let Some(c) = columns.iter().find(|c| same_letters(&c.title, from)) else {
            return Err(refuse(Code::InvalidInput, tried, format!("there is no column {}", quote(from)), "docket project show names the statuses").into());
        };
        self.send(ctx, &tried, vec![call("updateColumn", map([("column_id", c.id.into()), ("title", to.into())])).about(format!("the project {project}"))])?;
        Ok(())
    }
}
