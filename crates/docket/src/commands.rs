//! The commands that read and change issues and projects.

use crate::call::{Around, Command, Output};
use crate::flags::Kind;
use crate::profiles::FOLDER_FILE;
use crate::work::Work;
use crate::{log, login, plans};
use docket_base::text::or;
use docket_base::{refuse, Code, Plan, Result};
use docket_core::{parse_pairs, Client, NewIssue, NewProject, Set};
use std::collections::BTreeMap;

/// Shows a value of the library.
macro_rules! show {
    ($value:expr) => {{
        let value = $value;
        Ok(Output::Shown { json: value.to_json(), text: value.text() })
    }};
}

pub(crate) use show;

type Make = fn(&mut Work, &Client) -> Result<Plan>;

/// A command that saves a plan. `$make` gets the work and the client.
macro_rules! plan {
    ($name:literal, $args:literal, $count:expr, $help:literal, $make:expr) => {
        Command::new($name, $args, $count, $help, |w| {
            let make: Make = $make;
            let client = w.client()?;
            let plan = make(w, &client)?;
            w.store()?.save(&plan)?;
            Ok(Output::Plan(Box::new(plan)))
        })
    };
}

/// The title and the description of a project, and the other values.
type ProjectValues = (Option<String>, Option<String>, BTreeMap<String, String>);

fn project_values(pairs: &[String]) -> Result<ProjectValues> {
    let mut options: BTreeMap<String, String> = parse_pairs(pairs)?.into_iter().map(|(name, v)| (name, v.join(" "))).collect();
    Ok((options.remove("title"), options.remove("description"), options))
}

/// The values of the command line and the description of the file.
fn values(w: &Work, pairs: &[String]) -> Result<Set> {
    let mut out = parse_pairs(pairs)?;
    let file = w.c.flags.get("description-file");
    if !file.is_empty() {
        let given = out.get("description").map(|v| v.concat()).unwrap_or_default();
        out.insert("description".into(), vec![w.c.read_text(&given, file)?]);
    }
    Ok(out)
}

/// The text of a comment.
fn text(w: &Work) -> Result<String> {
    w.c.read_text(w.c.flags.get("text"), w.c.flags.get("text-file"))
}

fn with_text(c: Command) -> Command {
    c.flag("text", Kind::Text, "the text, in the format of the tracker").flag("text-file", Kind::Text, "file with the text, - for standard input")
}

fn with_description(c: Command) -> Command {
    c.flag("description-file", Kind::Text, "file with the description, - for standard input")
}

/// Every command but `version` and `completion`, in the order of the help.
pub fn all() -> Vec<Command> {
    let mut out = login::commands();
    for c in &mut out {
        c.around = Around::Log;
    }
    let mut own = reads();
    own.extend(project_plans());
    own.extend(issue_plans());
    own.extend(plans::commands());
    for c in &mut own {
        c.around = Around::Profile;
    }
    out.extend(own);
    out.push(log::command());
    out
}

fn reads() -> Vec<Command> {
    vec![
        Command::new("check", "", (0, 0), "whose token is this, and what works with it", |w| {
            let t = w.client()?;
            let r = t.check(&w.c.ctx, or(w.c.flags.get("project"), &w.project))?;
            let need = w.c.flags.get("need");
            if !need.is_empty() {
                t.require(&r, &need.split(',').collect::<Vec<_>>())?;
            }
            show!(r)
        })
        .example("--project DEMO --need comment,move")
        .flag("project", Kind::Text, format!("check the permissions in this project; empty takes the one of the file {FOLDER_FILE}"))
        .flag("need", Kind::Text, "fail when one of these abilities is missing, for example comment,move"),
        Command::new("project list", "", (0, 0), "list the projects that this account sees, and what it may do in each", |w| show!(w.client()?.projects(&w.c.ctx)?)),
        Command::new("project show", "[project]", (0, 1), format!("read a project with its details; without a key the one of the file {FOLDER_FILE}"), |w| {
            let t = w.client()?;
            show!(t.project(&w.c.ctx, or(&w.c.args.concat(), &w.project))?)
        })
        .example("DEMO"),
        Command::new("field list", "", (0, 0), "list the custom fields with their ids", |w| show!(w.client()?.custom_fields(&w.c.ctx, w.c.flags.get("project"))?)).example("--project DEMO").flag(
            "project",
            Kind::Text,
            "only the fields of this project",
        ),
        Command::new("show", "<key>", (1, 1), "read an issue and the moves that it offers", |w| show!(w.client()?.show(&w.c.ctx, &w.c.args[0], w.c.flags.on("comments"))?))
            .example("DEMO-1\nDEMO-1 --comments --json")
            .flag("comments", Kind::Bool, "read the comments too, at most the last 1000"),
        Command::new("search", "<query>", (1, 1), "find issues with a query in the language of the tracker, for example JQL", |w| {
            let limit = w.c.flags.get("limit").parse().unwrap_or(0);
            show!(w.client()?.search(&w.c.ctx, &w.c.args[0], limit, w.c.flags.all("field"))?)
        })
        .example("\"project = DEMO AND status = 'To Do'\" --limit 20")
        .flag("limit", Kind::Int, "largest number of issues (default 50)")
        .flag("field", Kind::Many, "show this field too, for example assignee or updated; can be repeated; --json has all fields"),
        Command::new("changelog", "<key>", (1, 1), "read the history of an issue, the oldest change first", |w| show!(w.client()?.changelog(&w.c.ctx, &w.c.args[0], w.c.flags.all("field"))?))
            .example("DEMO-1 --field status")
            .flag("field", Kind::Many, "only changes of this field, for example status; can be repeated"),
        Command::new("find-person", "<name>", (1, 1), "find people by the start of the name", |w| {
            let t = w.client()?;
            if w.c.flags.on("one") {
                return show!(t.one_person(&w.c.ctx, &w.c.args[0])?);
            }
            show!(t.find_people(&w.c.ctx, &w.c.args[0])?)
        })
        .example("\"Ben Demo\" --one")
        .flag("one", Kind::Bool, "fail when nobody or more than one person matches"),
        Command::new("fields", "", (0, 0), "propose names for the custom fields of a Jira site, in the form of the file with the fields", |w| {
            let opened = w.service()?;
            let Some(names) = opened.names else {
                let cause = format!("{} has no custom fields that docket can name", opened.service.info().title);
                return Err(refuse(Code::ServiceRefused, "read the custom fields", cause, "docket show names the fields of an issue").into());
            };
            let (json, text) = names(&w.c.ctx, w.c.flags.get("match"))?;
            Ok(Output::Shown { json, text })
        })
        .example("--match review")
        .flag("match", Kind::Text, "only the fields whose title has this text"),
    ]
}

fn project_plans() -> Vec<Command> {
    vec![
        plan!("plan project-create", "<key> title=... [description=...] [name=value ...]", (2, 20), "show a new project", |w, t| {
            let (title, description, options) = project_values(&w.c.args[1..])?;
            let n = NewProject { key: w.c.args[0].clone(), title: title.unwrap_or_default(), description: description.unwrap_or_default(), options };
            t.plan_create_project(&w.c.ctx, &n)
        })
        .example("GARDEN title=\"The garden\""),
        plan!("plan project-set", "<project> [title=...] [description=...]", (2, 3), "show a new title or description of a project", |w, t| {
            let (title, description, options) = project_values(&w.c.args[1..])?;
            if let Some(name) = options.keys().next() {
                return Err(refuse(Code::InvalidInput, "read the values", format!("a project has no value {name} that docket can change"), "give title=... or description=...").into());
            }
            t.plan_edit_project(&w.c.ctx, &w.c.args[0], title.as_deref(), description.as_deref())
        })
        .example("DEMO title=\"The new name\""),
        plan!("plan project-delete", "<project>", (1, 1), "show what a deletion of a project takes away; the rules file must allow it with delete: true", |w, t| t
            .plan_delete_project(&w.c.ctx, &w.c.args[0]))
        .example("DEMO"),
        plan!("plan status-add", "<project> <title>", (2, 2), "show a new status, for a tracker where the statuses are the columns of a board", |w, t| t.plan_add_status(
            &w.c.ctx,
            &w.c.args[0],
            &w.c.args[1]
        ))
        .example("DEMO \"In Review\""),
        plan!("plan status-rename", "<project> <status> <new title>", (3, 3), "show a new title of a status", |w, t| t.plan_rename_status(&w.c.ctx, &w.c.args[0], &w.c.args[1], &w.c.args[2]))
            .example("DEMO \"Doing\" \"In Progress\""),
        plan!("plan field-create", "<title> <text | number | date | option | person>", (2, 2), "show a new custom field", |w, t| t.plan_create_field(
            &w.c.ctx,
            &w.c.args[0],
            &w.c.args[1],
            w.c.flags.on("many")
        ))
        .example("\"Steps to repeat\" text")
        .flag("many", Kind::Bool, "the field can have several values"),
        plan!("plan field-attach", "<project> <field id>", (2, 2), "show that a project gets a custom field", |w, t| t.plan_attach_field(&w.c.ctx, &w.c.args[0], &w.c.args[1]))
            .example("DEMO customfield_10010"),
        plan!("plan field-detach", "<project> <field id>", (2, 2), "show that a project loses a custom field", |w, t| t.plan_detach_field(&w.c.ctx, &w.c.args[0], &w.c.args[1]))
            .example("DEMO customfield_10010"),
        plan!("plan field-delete", "<field id>", (1, 1), "show what a deletion of a custom field takes away; the rules file must allow it with delete_fields: true", |w, t| t
            .plan_delete_field(&w.c.ctx, &w.c.args[0]))
        .example("customfield_10010"),
    ]
}

fn issue_plans() -> Vec<Command> {
    vec![
        with_description(
            plan!("plan create", "<project> [type] title=... [field=value ...]", (2, 50), "show a new issue; a tracker without types takes none", |w, t| {
                // Without a type the second argument is a value already.
                let typed = !w.c.args[1].contains('=');
                let kind = if typed { w.c.args[1].clone() } else { String::new() };
                let set = values(w, &w.c.args[1 + usize::from(typed)..])?;
                t.plan_create(&w.c.ctx, &NewIssue { project: w.c.args[0].clone(), kind, set, labels: w.c.flags.all("label").to_vec() })
            })
            .example("DEMO Task title=\"Add a header row\" --label area-export")
            .flag("label", Kind::Many, "label of the issue; can be repeated"),
        ),
        with_text(plan!("plan comment", "<key>", (1, 1), "show a new comment", |w, t| t.plan_comment(&w.c.ctx, &w.c.args[0], &text(w)?)))
            .example("DEMO-1 --text \"The fix is in version 1.4.\"\nDEMO-1 --text-file comment.txt"),
        with_text(plan!("plan edit-comment", "<key> <comment id>", (2, 2), "show a new text for a comment of this account", |w, t| t.plan_edit_comment(
            &w.c.ctx,
            &w.c.args[0],
            &w.c.args[1],
            &text(w)?
        )))
        .example("DEMO-1 101 --text \"The fix is in version 1.5.\""),
        plan!("plan assign", "<key> <account id | me | @name>", (2, 2), "show a new assignee; an empty text means nobody", |w, t| t.plan_assign(&w.c.ctx, &w.c.args[0], &w.c.args[1]))
            .example("DEMO-1 \"@Ben Demo\""),
        plan!("plan link", "<key> <relation> <other key>", (3, 3), "show a new link, for example: DEMO-1 blocks DEMO-2", |w, t| t.plan_link(&w.c.ctx, &w.c.args[0], &w.c.args[1], &w.c.args[2]))
            .example("DEMO-1 blocks DEMO-2"),
        with_description(
            plan!("plan set", "<key> [field=value ...]", (1, 50), "show a change of fields and labels; an empty value clears a field, and a field with several values has a pair for each", |w, t| {
                let set = values(w, &w.c.args[1..])?;
                t.plan_edit(&w.c.ctx, &w.c.args[0], &set, w.c.flags.all("add-label"), w.c.flags.all("remove-label"))
            })
            .example("DEMO-1 due_date=2030-02-01 --add-label area-import")
            .flag("add-label", Kind::Many, "label to add; can be repeated")
            .flag("remove-label", Kind::Many, "label to remove; can be repeated"),
        ),
        plan!("plan move", "<key> <status> [field=value ...]", (2, 50), "show a move to another status, with values for the fields that the move takes", |w, t| {
            t.plan_move(&w.c.ctx, &w.c.args[0], &w.c.args[1], &parse_pairs(&w.c.args[2..])?)
        })
        .example("DEMO-1 \"To Do\""),
        plan!("plan attach", "<key> <file>", (2, 2), "show a new attachment; apply sends the file only with the same content", |w, t| t.plan_attach(&w.c.ctx, &w.c.args[0], &w.c.args[1]))
            .example("DEMO-1 screen.png"),
    ]
}
