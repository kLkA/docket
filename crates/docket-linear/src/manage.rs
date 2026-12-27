//! Changes of a team, which is a project of docket.

use crate::{refusal, Operation, Service};
use docket_base::json::{map, Value as Json};
use docket_base::text::{quote, same_letters};
use docket_base::{Code, Ctx, Result};
use docket_core::{Detail, Loss, NewProject, ProjectCreator, ProjectEditor, ProjectOption, ProjectRemover, StatusEditor};

impl ProjectCreator for Service {
    fn options(&self) -> Vec<ProjectOption> {
        vec![]
    }

    /// Linear gives the new team its first statuses and labels.
    fn create(&self, ctx: &Ctx, n: &NewProject) -> Result<String> {
        let tried = format!("create the team {}", n.key);
        let input = map([("key", (&n.key).into()), ("name", (&n.title).into()), ("description", (&n.description).into())]);
        let o = Operation::new(tried.as_str(), "mutation TeamCreate($input: TeamCreateInput!) { teamCreate(input: $input) { success team { key } } }").var("input", input);
        self.made(ctx, &o, "teamCreate", "team", "key")?
            .ok_or_else(|| refusal(Code::OutcomeUnknown, &tried, "Linear took the new team and gave no key for it", "docket project list shows if it is there").into())
    }
}

impl ProjectEditor for Service {
    fn edit(&self, ctx: &Ctx, key: &str, title: Option<&str>, description: Option<&str>) -> Result<()> {
        let tried = format!("change the team {key}");
        let t = self.team(ctx, &tried, key)?;
        let mut input = Json::Object(vec![]);
        for (name, value) in [("name", title), ("description", description)] {
            if let Some(v) = value {
                input.set(name, v.into());
            }
        }
        let o = Operation::new(tried, "mutation TeamUpdate($id: String!, $input: TeamUpdateInput!) { teamUpdate(id: $id, input: $input) { success } }");
        self.change(ctx, &o.var("id", t.team.id).var("input", input), "teamUpdate")
    }
}

impl ProjectRemover for Service {
    fn loss(&self, ctx: &Ctx, key: &str) -> Result<Loss> {
        let t = self.team(ctx, &format!("count what is in the team {key}"), key)?;
        let restore = "Linear keeps the team for 30 days, and a person can bring it back in the browser until then, under Settings, Teams, Recently deleted";
        Ok(Loss { items: vec![Detail::new("issues", t.issues.to_string())], restore: restore.into(), notes: vec![] })
    }

    fn remove(&self, ctx: &Ctx, key: &str) -> Result<()> {
        let tried = format!("delete the team {key}");
        let t = self.team(ctx, &tried, key)?;
        self.change(ctx, &Operation::new(tried, "mutation TeamDelete($id: String!) { teamDelete(id: $id) { success } }").var("id", t.team.id), "teamDelete")
    }
}

// Linear wants a type and a color for each status, and a type cannot change later. docket has no word for them, so a new status is one for work
// that has started, in gray.
const NEW_TYPE: &str = "started";
const NEW_COLOR: &str = "#95a2b3";

impl StatusEditor for Service {
    fn add(&self, ctx: &Ctx, key: &str, title: &str) -> Result<()> {
        let tried = format!("add a status to the team {key}");
        let t = self.team(ctx, &tried, key)?;
        let input = map([("teamId", t.team.id.into()), ("name", title.into()), ("type", NEW_TYPE.into()), ("color", NEW_COLOR.into())]);
        let o = Operation::new(tried, "mutation WorkflowStateCreate($input: WorkflowStateCreateInput!) { workflowStateCreate(input: $input) { success } }");
        self.change(ctx, &o.var("input", input), "workflowStateCreate")
    }

    fn rename(&self, ctx: &Ctx, key: &str, from: &str, to: &str) -> Result<()> {
        let tried = format!("rename a status of the team {key}");
        let t = self.team(ctx, &tried, key)?;
        let found: Vec<_> = t.states.iter().filter(|x| same_letters(&x.name, from)).collect();
        let [state] = found[..] else {
            return Err(refusal(Code::InvalidInput, &tried, format!("the team has not exactly one status {}", quote(from)), "docket project show names the statuses").into());
        };
        let o = Operation::new(tried, "mutation WorkflowStateUpdate($id: String!, $input: WorkflowStateUpdateInput!) { workflowStateUpdate(id: $id, input: $input) { success } }");
        self.change(ctx, &o.var("id", &state.id).var("input", map([("name", to.into())])), "workflowStateUpdate")
    }
}
