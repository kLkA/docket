//! The writes that change a project or a custom field and no issue.

use crate::client::Client;
use crate::issue::Value;
use crate::project::{CustomField, Project};
use crate::rules::Write;
use crate::service::{Kind, Loss, NewProject};
use crate::write::{brief, Difference, Written};
use docket_base::json::{self, record, some, some_true, Mismatch, Value as Json};
use docket_base::text::{or, quote, same_letters};
use docket_base::{Account, Change, Code, Ctx, Error, Plan, Result, Target};
use std::collections::BTreeMap;

pub const ACTION_CREATE_PROJECT: &str = "create_project";
pub const ACTION_EDIT_PROJECT: &str = "edit_project";
pub const ACTION_DELETE_PROJECT: &str = "delete_project";
pub const ACTION_ADD_STATUS: &str = "add_status";
pub const ACTION_RENAME_STATUS: &str = "rename_status";
pub const ACTION_CREATE_FIELD: &str = "create_field";
pub const ACTION_ATTACH_FIELD: &str = "attach_field";
pub const ACTION_DETACH_FIELD: &str = "detach_field";
pub const ACTION_DELETE_FIELD: &str = "delete_field";

/// Says if an action belongs to this file.
pub(crate) fn manages(action: &str) -> bool {
    [ACTION_CREATE_PROJECT, ACTION_EDIT_PROJECT, ACTION_DELETE_PROJECT, ACTION_ADD_STATUS, ACTION_RENAME_STATUS, ACTION_CREATE_FIELD, ACTION_ATTACH_FIELD, ACTION_DETACH_FIELD, ACTION_DELETE_FIELD]
        .contains(&action)
}

/// The payload of these plans.
#[derive(Clone, Debug, Default)]
struct Input {
    project: String,
    new: Option<NewProject>,
    title: Option<String>,
    description: Option<String>,
    status: String,
    to: String,
    field: String,
    kind: String,
    many: bool,
}

impl Input {
    fn of(project: &str) -> Input {
        Input { project: project.into(), ..Input::default() }
    }

    fn to_json(&self) -> Json {
        let new = |n: &NewProject| {
            let options = (!n.options.is_empty()).then(|| (&n.options).into());
            record([("key", Some((&n.key).into())), ("title", Some((&n.title).into())), ("description", some(&n.description)), ("options", options)])
        };
        record([
            ("project", some(&self.project)),
            ("new", self.new.as_ref().map(new)),
            ("title", self.title.as_ref().map(Into::into)),
            ("description", self.description.as_ref().map(Into::into)),
            ("status", some(&self.status)),
            ("to", some(&self.to)),
            ("field", some(&self.field)),
            ("type", some(&self.kind)),
            ("many", some_true(self.many)),
        ])
    }

    fn read(text: &str) -> std::result::Result<Input, Mismatch> {
        let v = json::parse(text)?;
        let n = v.read_object("new")?;
        let given = |k: &str| if v.get(k).is_null() { Ok(None) } else { v.read_str(k).map(Some) };
        let new =
            if n.is_null() { None } else { Some(NewProject { key: n.read_str("key")?, title: n.read_str("title")?, description: n.read_str("description")?, options: n.read_texts("options")? }) };
        Ok(Input {
            project: v.read_str("project")?,
            new,
            title: given("title")?,
            description: given("description")?,
            status: v.read_str("status")?,
            to: v.read_str("to")?,
            field: v.read_str("field")?,
            kind: v.read_str("type")?,
            many: v.read_bool("many")?,
        })
    }

    fn tried(&self, action: &str) -> String {
        format!("{action} for {}", or(&self.project, &self.field))
    }
}

/// What a write does, with the values that it was prepared for.
enum Deed {
    CreateProject(NewProject),
    EditProject(String),
    DeleteProject(Project),
    AddStatus(String, String),
    RenameStatus(String, String),
    CreateField(Kind),
    /// Attach when true, and detach when false.
    Connect(String, bool),
    DeleteField(String),
}

/// One of these writes, ready to run.
struct Step {
    target: String,
    changes: Vec<Change>,
    warnings: Vec<String>,
    basis: BTreeMap<String, String>,
    deed: Option<Deed>,
}

impl Step {
    fn change(&mut self, field: impl Into<String>, from: impl Into<String>, to: impl Into<String>) {
        self.changes.push(Change::new(field, from, to));
    }

    fn loses(&mut self, l: Loss) {
        for d in l.items {
            self.basis.insert(format!("lost {}", d.name), d.value.clone());
            self.change(d.name, d.value, "");
        }
        self.warnings.push(if l.restore.is_empty() { "this is final: nobody can bring it back".into() } else { l.restore });
        self.warnings.extend(l.notes);
    }
}

fn there(yes: bool) -> &'static str {
    if yes {
        "there"
    } else {
        "not there"
    }
}

fn differs(field: &str, planned: impl Into<String>, found: impl Into<String>) -> Vec<Difference> {
    vec![Difference { field: field.into(), planned: planned.into(), found: found.into() }]
}

impl Client {
    /// Plans a new project.
    pub fn plan_create_project(&self, ctx: &Ctx, n: &NewProject) -> Result<Plan> {
        let tried = &format!("plan the project {}", n.key);
        self.check_project(tried, &n.key)?;
        let n = NewProject { title: n.title.trim().into(), description: n.description.trim().into(), ..n.clone() };
        if n.title.is_empty() {
            return self.wrong(tried, "the title is empty", "give title=...");
        }
        self.plan_manage(ctx, ACTION_CREATE_PROJECT, Input { new: Some(n.clone()), ..Input::of(&n.key) })
    }

    /// Plans a new title or a new description. None leaves a value as it is.
    pub fn plan_edit_project(&self, ctx: &Ctx, project: &str, title: Option<&str>, description: Option<&str>) -> Result<Plan> {
        if title.is_some_and(|t| t.trim().is_empty()) {
            return self.wrong(&format!("plan a change of the project {project}"), "the title is empty", "give a title");
        }
        self.plan_manage(ctx, ACTION_EDIT_PROJECT, Input { title: title.map(Into::into), description: description.map(Into::into), ..Input::of(project) })
    }

    /// Plans the deletion of a project. The plan names what is lost. The rules must allow it, and without rules it is refused.
    pub fn plan_delete_project(&self, ctx: &Ctx, project: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_DELETE_PROJECT, Input::of(project))
    }

    /// Plans a new status, for a service where the columns of a board are the statuses.
    pub fn plan_add_status(&self, ctx: &Ctx, project: &str, status: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_ADD_STATUS, Input { status: status.trim().into(), ..Input::of(project) })
    }

    /// Plans a new title for a status.
    pub fn plan_rename_status(&self, ctx: &Ctx, project: &str, status: &str, to: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_RENAME_STATUS, Input { status: status.trim().into(), to: to.trim().into(), ..Input::of(project) })
    }

    /// Plans a new custom field. `kind` is the name of a [`Kind`].
    pub fn plan_create_field(&self, ctx: &Ctx, title: &str, kind: &str, many: bool) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_CREATE_FIELD, Input { field: title.trim().into(), kind: kind.into(), many, ..Input::default() })
    }

    /// Plans that a project gets a custom field.
    pub fn plan_attach_field(&self, ctx: &Ctx, project: &str, id: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_ATTACH_FIELD, Input { field: id.into(), ..Input::of(project) })
    }

    /// Plans that a project loses a custom field.
    pub fn plan_detach_field(&self, ctx: &Ctx, project: &str, id: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_DETACH_FIELD, Input { field: id.into(), ..Input::of(project) })
    }

    /// Plans the deletion of a custom field with its values in all projects. The rules must allow it.
    pub fn plan_delete_field(&self, ctx: &Ctx, id: &str) -> Result<Plan> {
        self.plan_manage(ctx, ACTION_DELETE_FIELD, Input { field: id.into(), ..Input::default() })
    }

    fn plan_manage(&self, ctx: &Ctx, action: &str, mut input: Input) -> Result<Plan> {
        let tried = format!("plan {}", input.tried(action));
        let account = self.service.account(ctx)?;
        let s = self.manage(ctx, &tried, action, &mut input).map_err(|e| e.named(self.info.name))?;
        self.sealed(Plan { account, action: action.into(), target: s.target, changes: s.changes, warnings: s.warnings, basis: s.basis, ..Plan::default() }, &input.to_json())
    }

    /// Checks everything and prepares the write. It runs for the plan and again directly before the write.
    fn manage(&self, ctx: &Ctx, tried: &str, action: &str, input: &mut Input) -> Result<Step> {
        let mut s = Step { target: String::new(), changes: vec![], warnings: vec![], basis: BTreeMap::new(), deed: None };
        self.base(&mut s.basis);
        if !input.project.is_empty() {
            self.check_project(tried, &input.project)?;
        }
        match action {
            ACTION_CREATE_PROJECT => self.manage_new(ctx, tried, input, &mut s)?,
            ACTION_EDIT_PROJECT | ACTION_DELETE_PROJECT | ACTION_ADD_STATUS | ACTION_RENAME_STATUS => self.manage_project(ctx, tried, action, input, &mut s)?,
            _ => self.manage_field(ctx, tried, action, input, &mut s)?,
        }
        self.allowed(ctx, tried, action, input, &mut s)?;
        if !self.cfg.profile.is_empty() {
            s.target += &format!(" (profile {})", self.cfg.profile);
        }
        Ok(s)
    }

    /// Checks the rules for a write without an issue.
    fn allowed(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input, s: &mut Step) -> Result<()> {
        let Some(rules) = &self.cfg.rules else {
            if matches!(action, ACTION_DELETE_PROJECT | ACTION_DELETE_FIELD) {
                let next = format!("make a rules file with: projects: {{{}: {{delete: true}}}}", or(&input.project, self.info.project.1));
                return Err(self.refuse(Code::RuleViolation, tried, "there are no rules, and a deletion needs one that allows it", next).into());
            }
            s.warnings.push("there are no rules, so no rule limits this change".into());
            return Ok(());
        };
        let mut w = Write { action: action.into(), ..Write::default() };
        if !input.project.is_empty() {
            w.projects.push(input.project.clone());
        }
        rules.check(ctx, &mut w)?;
        s.warnings.append(&mut w.warnings);
        Ok(())
    }

    /// Asks for the right in a project, or anywhere when `project` is empty.
    fn may_manage(&self, ctx: &Ctx, tried: &str, project: &str, name: &str, s: &mut Step) -> Result<()> {
        s.warnings.extend(self.need(ctx, tried, project, "", &[name])?);
        Ok(())
    }

    fn manage_new(&self, ctx: &Ctx, tried: &str, input: &Input, s: &mut Step) -> Result<()> {
        let x = self.able(self.service.project_creator(), tried, "create-project")?;
        let read = self.able(self.service.projects(), tried, "projects")?;
        let mut n = input.new.clone().unwrap_or_default();
        s.target = format!("a new project {}", n.key);
        self.may_manage(ctx, tried, "", "create-project", s)?;
        match read.project(ctx, &n.key) {
            Err(e) if e.is_absent() => {}
            Err(e) => return Err(e),
            Ok(p) => return Err(self.refuse(Code::Conflict, tried, format!("the project {} exists: {}", p.key, p.title), "use another key").into()),
        }
        s.change("key", "", &n.key);
        s.change("title", "", &n.title);
        if !n.description.is_empty() {
            s.change("description", "", &n.description);
        }
        let (mut known, mut options) = (vec![], BTreeMap::new());
        for o in x.options() {
            known.push(format!("{} ({})", o.name, o.help));
            let v = or(n.options.get(o.name).map_or("", |v| v), o.default).to_string();
            if !v.is_empty() {
                s.change(o.name, "", &v);
                options.insert(o.name.to_string(), v);
            }
        }
        if let Some(k) = n.options.keys().find(|k| !options.contains_key(*k)) {
            let more = if known.is_empty() { String::new() } else { format!(", and as you need: {}", known.join(", ")) };
            return self.wrong(tried, format!("a new project in {} has no value {k}", self.info.title), format!("give title and description{more}"));
        }
        n.options = options;
        s.deed = Some(Deed::CreateProject(n));
        Ok(())
    }

    fn compare_project(&self, ctx: &Ctx, w: &mut Written, key: &str, title: Option<&str>, description: Option<&str>) -> Result<Vec<Difference>> {
        let p = self.able(self.service.projects(), "read the project", "projects")?.project(ctx, key)?;
        w.link = p.link;
        let mut out = vec![];
        for (name, wanted, found) in [("title", title, p.title), ("description", description, p.description)] {
            if let Some(wanted) = wanted.filter(|x| !self.same(true, &Value::text(&found), &Value::text(*x))) {
                out.extend(differs(name, wanted, found));
            }
        }
        Ok(out)
    }

    fn manage_project(&self, ctx: &Ctx, tried: &str, action: &str, input: &mut Input, s: &mut Step) -> Result<()> {
        let (has, name) = match action {
            ACTION_EDIT_PROJECT => (self.service.project_editor().is_some(), "edit-project"),
            ACTION_DELETE_PROJECT => (self.service.project_remover().is_some(), "delete-project"),
            _ => (self.service.status_editor().is_some(), "edit-statuses"),
        };
        if !has {
            return Err(self.lacks(tried, name));
        }
        let p = self.able(self.service.projects(), tried, "projects")?.project(ctx, &input.project)?;
        input.project = p.key.clone(); // a module can take another form of the key
        s.target = format!("the project {}: {}", p.key, p.title);
        self.may_manage(ctx, tried, &p.key, name, s)?;
        match action {
            ACTION_EDIT_PROJECT => {
                for (name, from, to) in [("title", &p.title, &input.title), ("description", &p.description, &input.description)] {
                    let Some(to) = to else { continue };
                    s.basis.insert(format!("project {name}"), brief(from));
                    if !self.same(true, &Value::text(from), &Value::text(to)) {
                        s.change(name, from, to);
                    }
                }
                if s.changes.is_empty() {
                    return Err(self.refuse(Code::Conflict, tried, "the project has these values already", "there is nothing to do").into());
                }
                s.deed = Some(Deed::EditProject(p.key));
                Ok(())
            }
            ACTION_DELETE_PROJECT => {
                let loss = self.able(self.service.project_remover(), tried, name)?.loss(ctx, &p.key)?;
                s.change("project", format!("{}: {}", p.key, p.title), "");
                s.loses(loss);
                s.deed = Some(Deed::DeleteProject(p));
                Ok(())
            }
            _ => self.manage_status(tried, action, input, p, s),
        }
    }

    fn manage_status(&self, tried: &str, action: &str, input: &mut Input, p: Project, s: &mut Step) -> Result<()> {
        let find = |name: &str| p.statuses.iter().find(|t| same_letters(t, name));
        let adds = action == ACTION_ADD_STATUS;
        let mut wanted = input.status.clone();
        if !adds {
            wanted = input.to.clone();
            match find(&input.status) {
                Some(real) => input.status = real.clone(),
                None => return self.wrong(tried, format!("the project {} has no status {}", p.key, quote(&input.status)), format!("use one of: {}", p.statuses.join(", "))),
            }
        }
        if wanted.is_empty() || wanted.contains('\n') {
            return self.wrong(tried, "the title of the status is empty or has several lines", "give a title");
        }
        if let Some(t) = find(&wanted).filter(|t| adds || **t != input.status || input.status == wanted) {
            return Err(self.refuse(Code::Conflict, tried, format!("the project has the status {t} already"), "there is nothing to do, or use another title").into());
        }
        let now = p.statuses.join(", ");
        s.basis.insert("statuses".into(), now.clone());
        if adds {
            let after = p.statuses.iter().chain([&wanted]).cloned().collect::<Vec<_>>().join(", ");
            s.change("statuses", now, after);
            s.deed = Some(Deed::AddStatus(p.key, wanted));
        } else {
            s.change("title of the status", &input.status, &wanted);
            s.deed = Some(Deed::RenameStatus(p.key, wanted));
        }
        Ok(())
    }

    /// Finds a custom field of a project, or of the whole service when `project` is empty.
    fn find_field(&self, ctx: &Ctx, tried: &str, project: &str, id: &str) -> Result<Option<CustomField>> {
        let all = self.able(self.service.field_reader(), tried, "edit-fields")?.read(ctx, project)?;
        Ok(all.fields.into_iter().find(|f| f.id == id))
    }

    fn manage_field(&self, ctx: &Ctx, tried: &str, action: &str, input: &Input, s: &mut Step) -> Result<()> {
        let x = self.able(self.service.field_editor(), tried, "edit-fields")?;
        self.may_manage(ctx, tried, &input.project, "edit-fields", s)?;
        if action == ACTION_CREATE_FIELD {
            s.target = "a new custom field".into();
            if input.field.is_empty() || input.field.contains('\n') {
                return self.wrong(tried, "the title of the field is empty or has several lines", "give a title");
            }
            // A custom field cannot hold the key of an issue.
            let types: Vec<Kind> = Kind::ALL.into_iter().filter(|k| *k != Kind::Issue).collect();
            let Some(kind) = types.iter().copied().find(|k| k.name() == input.kind) else {
                let names: Vec<_> = types.iter().map(|k| k.name()).collect();
                return self.wrong(tried, format!("{} is not a type", quote(&input.kind)), format!("use one of: {}", names.join(", ")));
            };
            let all = self.able(self.service.field_reader(), tried, "edit-fields")?.read(ctx, "")?;
            if let Some(f) = all.fields.iter().find(|f| same_letters(&f.title, &input.field)) {
                return Err(self.refuse(Code::Conflict, tried, format!("there is a field with this title already: {}", f.id), "use it, or choose another title").into());
            }
            s.change("title", "", &input.field);
            s.change("type", "", &input.kind);
            if input.many {
                s.change("several values", "", "yes");
            }
            s.deed = Some(Deed::CreateField(kind));
            return Ok(());
        }
        // The form is wide: the module knows its own ids.
        if input.field.is_empty() || !input.field.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)) {
            return self.wrong(tried, format!("{} is not the id of a field", quote(&input.field)), "docket field list shows the ids");
        }
        let Some(f) = self.find_field(ctx, tried, "", &input.field)? else {
            let cause = format!("there is no custom field {}, or this account may not see it", input.field);
            return Err(self.refuse(Code::NotVisibleOrNotFound, tried, cause, "docket field list shows the ids").into());
        };
        s.target = format!("the field {}: {}", f.id, f.title);
        s.basis.insert("title of the field".into(), brief(&f.title));
        if action == ACTION_DELETE_FIELD {
            let loss = x.loss(ctx, &f.id)?;
            s.change("field", f.title, "");
            s.loses(loss);
            s.deed = Some(Deed::DeleteField(f.id));
            return Ok(());
        }
        if input.project.is_empty() {
            return self.wrong(tried, "the project is empty", "give the key of a project");
        }
        s.target += &format!(" in the project {}", input.project);
        let attach = action == ACTION_ATTACH_FIELD;
        if self.find_field(ctx, tried, &input.project, &f.id)?.is_some() == attach {
            return Err(self.refuse(Code::Conflict, tried, "the project is in this state already", "there is nothing to do").into());
        }
        s.warnings.extend(x.notes(ctx, &input.project, &f.id)?);
        s.change("the field in the project", there(!attach), there(attach));
        s.deed = Some(Deed::Connect(f.id, attach));
        Ok(())
    }

    /// Makes the write. The result is the key or the id of what is new.
    fn perform_manage(&self, ctx: &Ctx, tried: &str, input: &Input, deed: &Deed) -> Result<String> {
        let s = &self.service;
        let done = |r: Result<()>| r.map(|()| String::new());
        let fields = || self.able(s.field_editor(), tried, "edit-fields");
        let statuses = || self.able(s.status_editor(), tried, "edit-statuses");
        match deed {
            Deed::CreateProject(n) => self.able(s.project_creator(), tried, "create-project")?.create(ctx, n),
            Deed::EditProject(key) => done(self.able(s.project_editor(), tried, "edit-project")?.edit(ctx, key, input.title.as_deref(), input.description.as_deref())),
            Deed::DeleteProject(p) => done(self.able(s.project_remover(), tried, "delete-project")?.remove(ctx, &p.key)),
            Deed::AddStatus(key, title) => done(statuses()?.add(ctx, key, title)),
            Deed::RenameStatus(key, title) => done(statuses()?.rename(ctx, key, &input.status, title)),
            Deed::CreateField(kind) => fields()?.create(ctx, &input.field, *kind, input.many),
            Deed::Connect(id, true) => done(fields()?.attach(ctx, &input.project, id)),
            Deed::Connect(id, false) => done(fields()?.detach(ctx, &input.project, id)),
            Deed::DeleteField(id) => done(fields()?.remove(ctx, id)),
        }
    }

    /// Reads the result again. It fills the link, and it returns what is not as planned.
    fn after_manage(&self, ctx: &Ctx, tried: &str, input: &Input, deed: &Deed, new: String, w: &mut Written) -> Result<Vec<Difference>> {
        let read = |key: &str| self.able(self.service.projects(), tried, "projects")?.project(ctx, key);
        match deed {
            Deed::CreateProject(n) => {
                w.key = new;
                let key = w.key.clone();
                self.compare_project(ctx, w, &key, Some(&n.title), Some(&n.description))
            }
            Deed::EditProject(key) => self.compare_project(ctx, w, key, input.title.as_deref(), input.description.as_deref()),
            Deed::DeleteProject(p) => match read(&p.key) {
                Err(e) if e.is_absent() => Ok(vec![]),
                Err(e) => Err(e),
                Ok(_) => {
                    w.link = p.link.clone();
                    Ok(differs("project", "deleted", "there"))
                }
            },
            Deed::AddStatus(key, title) | Deed::RenameStatus(key, title) => {
                let now = read(key)?;
                w.link = now.link;
                Ok(if now.statuses.contains(title) { vec![] } else { differs("statuses", title, now.statuses.join(", ")) })
            }
            Deed::CreateField(_) => {
                w.key = new;
                Ok(if self.find_field(ctx, tried, "", &w.key)?.is_some() { vec![] } else { differs("field", &input.field, "") })
            }
            Deed::Connect(id, attach) => {
                let is = self.find_field(ctx, tried, &input.project, id)?.is_some();
                Ok(if is == *attach { vec![] } else { differs("the field in the project", there(*attach), there(is)) })
            }
            Deed::DeleteField(id) => Ok(if self.find_field(ctx, tried, "", id)?.is_none() { vec![] } else { differs("field", "deleted", "there") }),
        }
    }

    /// [`Client::apply`] for these plans.
    pub(crate) fn apply_manage(&self, ctx: &Ctx, p: &Plan, account: Account) -> Result<Written> {
        let Some(input) = Input::read(&p.payload).ok().filter(|i| p.action != ACTION_CREATE_PROJECT || i.new.is_some()) else {
            return Err(self.no_plan_of_this());
        };
        let tried = input.tried(&p.action);
        let mut run = Run { client: self, account, plan: p, input, tried, out: None };
        self.run(ctx, p, &mut run)?;
        run.out.ok_or_else(|| Error::other("the write gave no result"))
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
        self.client.manage(ctx, &self.tried, &self.plan.action, &mut self.input).map(|s| s.basis)
    }

    fn write(&mut self, ctx: &Ctx) -> Result<()> {
        let (c, p) = (self.client, self.plan);
        let s = c.manage(ctx, &self.tried, &p.action, &mut self.input)?;
        let (Some(deed), true) = (&s.deed, s.target == p.target && s.changes == p.changes && s.warnings == p.warnings) else {
            return Err(c.refuse(Code::TargetChanged, &self.tried, "the write would now do something else than the plan shows", "make a new plan").into());
        };
        let new = c.perform_manage(ctx, &self.tried, &self.input, deed)?;
        let mut w = Written { key: or(&self.input.project, &self.input.field).into(), action: p.action.clone(), ..Written::default() };
        match c.after_manage(ctx, &self.tried, &self.input, deed, new, &mut w) {
            Ok(different) => w.different = different,
            Err(e) => w.unread(&e),
        }
        let n = w.different.len();
        if n > 0 && (n == s.changes.len() || p.action == ACTION_DELETE_PROJECT) {
            let cause = format!("{} took the write, and nothing of it is there: {}", c.info.title, w.different[0]);
            return Err(c.refuse(Code::OutcomeUnknown, &self.tried, cause, "look at it in the browser. Write again only if the change is not there").into());
        }
        self.out = Some(w);
        Ok(())
    }
}
