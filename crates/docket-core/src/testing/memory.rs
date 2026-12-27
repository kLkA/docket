use crate::*;
use docket_base::{refuse, Ability, Account, Can, Code, Ctx, Error, Result};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// An invented service that keeps its issues in memory. It is an example for the author of a module, and a service for the tests of a program
/// that uses docket. It has no attachments and no history, and docket refuses these two for it.
///
/// The key of an issue is `garden#1`: the project, and a number.
#[derive(Clone)]
pub struct Memory {
    data: Arc<Mutex<Data>>,
    /// It is `ana` with every right, `ben` who may only read, or `guest` who sees no issue.
    account: String,
}

#[derive(Default)]
struct Data {
    issues: BTreeMap<String, Issue>,
    comments: BTreeMap<String, Vec<Comment>>,
    projects: BTreeMap<String, Project>,
    writes: usize,
    drop: bool,
    lose: bool,
}

fn people() -> [Person; 4] {
    [("ana", "Ana Demo"), ("ben", "Ben Demo"), ("benita", "Benita Sample"), ("guest", "Gus Demo")].map(|(id, name)| Person { id: id.into(), name: name.into(), email: String::new() })
}

fn no(code: Code, tried: impl Into<String>, cause: impl Into<String>, next: &str) -> Error {
    refuse(code, tried, cause, next).of("memory").into()
}

fn comment(id: &str, author: &str, created: &str, body: &str) -> Comment {
    let name = people().into_iter().find(|p| p.id == author).map_or(String::new(), |p| p.name);
    Comment { id: id.into(), author: name, author_id: author.into(), created: created.into(), body: body.into(), ..Comment::default() }
}

fn new_project(title: &str, description: &str, detail: Detail) -> Project {
    let owner = people().into_iter().next();
    Project { title: title.into(), description: description.into(), owner, statuses: vec!["open".into(), "closed".into()], details: vec![detail], ..Project::default() }
}

impl Default for Memory {
    fn default() -> Memory {
        Memory::new()
    }
}

impl Memory {
    /// The service for the account ana, with the issues garden#1 and garden#2.
    pub fn new() -> Memory {
        let issue = |title: &str| Issue { title: title.into(), status: "open".into(), kind: "task".into(), ..Issue::default() };
        let mut roses = Issue { labels: vec!["every day".into()], ..issue("Water the roses") };
        roses.fields.insert("assignee".into(), Value(vec![people()[0].item()]));
        let data = Data {
            issues: [("garden#1".into(), roses), ("garden#2".into(), issue("Buy a new hose"))].into(),
            projects: [("garden".into(), new_project("The garden", "Roses and beans.", Detail::new("beds", "3")))].into(),
            comments: [("garden#1".into(), vec![comment("1", "ben", "2030-01-01", "The can is empty."), comment("2", "ana", "2030-01-02", "I filled it.")])].into(),
            ..Data::default()
        };
        Memory { data: Arc::new(Mutex::new(data)), account: "ana".into() }
    }

    /// The same service for another account.
    pub fn of(&self, account: &str) -> Memory {
        Memory { data: self.data.clone(), account: account.into() }
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sees(&self, key: &str) -> Result<()> {
        if self.account == "guest" || !self.data().issues.contains_key(key) {
            return Err(no(Code::NotVisibleOrNotFound, format!("read the issue {key}"), format!("{key} does not exist, or this account may not see it"), "check the key"));
        }
        Ok(())
    }

    /// Makes one change. Every write of this service goes through it.
    fn write(&self, what: String, change: impl FnOnce(&mut Data)) -> Result<()> {
        if self.account != "ana" {
            return Err(no(Code::NoAccess, format!("change {what}"), "this account may only read", "use another account"));
        }
        let mut data = self.data();
        data.writes += 1;
        if !data.drop {
            change(&mut data);
        }
        if data.lose {
            return Err(no(Code::OutcomeUnknown, format!("change {what}"), "the answer did not arrive", "read the issue first"));
        }
        Ok(())
    }

    fn write_issue(&self, key: &str, change: impl FnOnce(&mut Issue)) -> Result<()> {
        self.sees(key)?;
        self.write(key.into(), |d| change(d.issues.entry(key.into()).or_default()))
    }

    fn write_project(&self, key: &str, change: impl FnOnce(&mut Project)) -> Result<()> {
        self.write(format!("the project {key}"), |d| change(d.projects.entry(key.into()).or_default()))
    }

    /// The number of writes that the service got.
    pub fn writes(&self) -> usize {
        self.data().writes
    }

    /// Makes the service take every write and do nothing.
    pub fn drop_writes(&self) {
        self.data().drop = true;
    }

    /// Makes the service do every write and lose the answer.
    pub fn lose_answers(&self) {
        self.data().lose = true;
    }

    /// Changes a field, as another person would do.
    pub fn change(&self, key: &str, field: &str, value: &str) {
        let mut data = self.data();
        let i = data.issues.entry(key.into()).or_default();
        if field == "status" {
            i.status = value.into();
        } else {
            set(i, &Fields::from([(field.into(), Value::text(value))]));
        }
    }
}

fn set(i: &mut Issue, values: &Fields) {
    for (k, v) in values {
        match k.as_str() {
            "title" => i.title = v.to_string(),
            "description" => i.description = v.to_string(),
            _ => {
                i.fields.insert(k.clone(), v.clone());
            }
        }
    }
}

fn small(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())
}

fn key(s: &str) -> Option<&str> {
    let (project, n) = s.split_once('#')?;
    (small(project) && !n.starts_with('0') && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(project)
}

fn label(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.contains('\n')
}

impl Service for Memory {
    fn info(&self) -> Info {
        Info {
            name: "memory",
            title: "Memory",
            key: (key, "garden#1"),
            project: (small, "garden"),
            label: (label, "every day"),
            fields: vec![
                Field::new("title", Kind::Text).needed(),
                Field::new("description", Kind::Text),
                Field::new("assignee", Kind::Person).many(),
                Field::new("weight", Kind::Number),
                Field::new("parent", Kind::Issue),
                Field::new("reason", Kind::Option),
            ],
            query: "roses",
            settings: String::new(),
            lacks: vec![],
        }
    }

    fn account(&self, _: &Ctx) -> Result<Account> {
        let Some(p) = people().into_iter().find(|p| p.id == self.account) else {
            return Err(no(Code::TokenRejected, "find out who this is", format!("there is no account {}", self.account), "use another account"));
        };
        Ok(Account { id: p.id, name: p.name, kind: "user".into(), site: "https://memory.example".into() })
    }

    fn rights(&self, _: &Ctx, _: &str, key: &str) -> Result<Rights> {
        if !key.is_empty() {
            self.sees(key)?;
        }
        let ability = |name: &str| {
            let reads = matches!(name, "show" | "search" | "find-person");
            if reads || self.account == "ana" {
                Ability::new(name, Can::Yes)
            } else {
                Ability { missing: vec!["write".into()], ..Ability::new(name, Can::No) }
            }
        };
        let names = ["show", "search", "find-person", "create", "comment", "edit-comment", "set", "assign", "move", "link", "create-project", "edit-project", "delete-project", "edit-statuses"];
        Ok(Rights { granted: vec!["read".into()], abilities: names.map(ability).to_vec() })
    }

    fn issue(&self, _: &Ctx, key: &str) -> Result<Issue> {
        self.sees(key)?;
        let mut out = self.data().issues.get(key).cloned().unwrap_or_default();
        out.key = key.into();
        out.link = format!("https://memory.example/{key}");
        for f in ["assignee", "weight", "parent", "reason"] {
            out.fields.entry(f.into()).or_default();
        }
        Ok(out)
    }

    fn projects(&self) -> Option<&dyn ProjectReader> {
        Some(self)
    }
    fn searcher(&self) -> Option<&dyn Searcher> {
        Some(self)
    }
    fn comments(&self) -> Option<&dyn CommentReader> {
        Some(self)
    }
    fn commenter(&self) -> Option<&dyn Commenter> {
        Some(self)
    }
    fn editor(&self) -> Option<&dyn Editor> {
        Some(self)
    }
    fn mover(&self) -> Option<&dyn Mover> {
        Some(self)
    }
    fn creator(&self) -> Option<&dyn Creator> {
        Some(self)
    }
    fn linker(&self) -> Option<&dyn Linker> {
        Some(self)
    }
    fn finder(&self) -> Option<&dyn Finder> {
        Some(self)
    }
    fn project_creator(&self) -> Option<&dyn ProjectCreator> {
        Some(self)
    }
    fn project_editor(&self) -> Option<&dyn ProjectEditor> {
        Some(self)
    }
    fn project_remover(&self) -> Option<&dyn ProjectRemover> {
        Some(self)
    }
    fn status_editor(&self) -> Option<&dyn StatusEditor> {
        Some(self)
    }
}

impl ProjectReader for Memory {
    fn list(&self, ctx: &Ctx) -> Result<Projects> {
        let keys: Vec<String> = self.data().projects.keys().cloned().collect();
        Ok(Projects { projects: keys.iter().filter_map(|k| self.project(ctx, k).ok()).collect(), more: false })
    }

    fn project(&self, _: &Ctx, key: &str) -> Result<Project> {
        let found = self.data().projects.get(key).cloned().filter(|_| self.account != "guest");
        let Some(p) = found else {
            return Err(no(Code::NotVisibleOrNotFound, format!("read the project {key}"), format!("{key} does not exist, or this account may not see it"), "check the key"));
        };
        let access = if self.account == "ana" { Access::Write } else { Access::Read };
        Ok(Project { key: key.into(), link: format!("https://memory.example/{key}"), access, ..p })
    }
}

impl ProjectCreator for Memory {
    fn options(&self) -> Vec<ProjectOption> {
        vec![ProjectOption { name: "soil", help: "sand or clay", default: "clay" }]
    }

    fn create(&self, _: &Ctx, p: &NewProject) -> Result<String> {
        let soil = p.options.get("soil").cloned().unwrap_or_default();
        self.write(format!("the project {}", p.key), |d| {
            d.projects.insert(p.key.clone(), new_project(&p.title, &p.description, Detail::new("soil", soil)));
        })?;
        Ok(p.key.clone())
    }
}

impl ProjectEditor for Memory {
    fn edit(&self, _: &Ctx, key: &str, title: Option<&str>, description: Option<&str>) -> Result<()> {
        self.write_project(key, |p| {
            if let Some(t) = title {
                p.title = t.into();
            }
            if let Some(t) = description {
                p.description = t.into();
            }
        })
    }
}

impl ProjectRemover for Memory {
    fn loss(&self, _: &Ctx, key: &str) -> Result<Loss> {
        let start = format!("{key}#");
        let n = self.data().issues.keys().filter(|k| k.starts_with(&start)).count();
        Ok(Loss { items: vec![Detail::new("issues", n.to_string())], ..Loss::default() })
    }

    fn remove(&self, _: &Ctx, key: &str) -> Result<()> {
        self.write(format!("the project {key}"), |d| {
            d.projects.remove(key);
        })
    }
}

impl StatusEditor for Memory {
    fn add(&self, _: &Ctx, key: &str, title: &str) -> Result<()> {
        self.write_project(key, |p| p.statuses.push(title.into()))
    }

    fn rename(&self, _: &Ctx, key: &str, from: &str, to: &str) -> Result<()> {
        self.write_project(key, |p| p.statuses.iter_mut().filter(|s| *s == from).for_each(|s| *s = to.into()))
    }
}

impl Editor for Memory {
    fn edit(&self, _: &Ctx, key: &str, values: &Fields, add: &[String], remove: &[String]) -> Result<()> {
        self.write_issue(key, |i| {
            set(i, values);
            i.labels.extend_from_slice(add);
            i.labels.retain(|l| !remove.contains(l));
        })
    }
}

impl Mover for Memory {
    /// Gives one move. An issue is closed with a reason.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>> {
        if self.issue(ctx, key)?.status != "open" {
            return Ok(vec![Move { id: "open".into(), name: "Open again".into(), to: "open".into(), ..Move::default() }]);
        }
        let needs = vec![Need { name: "reason".into(), label: "Reason".into() }];
        Ok(vec![Move { id: "close".into(), name: "Close".into(), to: "closed".into(), done: true, takes: vec!["reason".into()], needs }])
    }

    fn make(&self, _: &Ctx, key: &str, to: &Move, values: &Fields) -> Result<()> {
        self.write_issue(key, |i| {
            i.status = to.to.clone();
            set(i, values);
        })
    }
}

impl Creator for Memory {
    fn types(&self, _: &Ctx, _: &str) -> Result<Vec<IssueType>> {
        Ok(vec![IssueType { id: "t".into(), name: "task".into(), child: false }, IssueType { id: "s".into(), name: "step".into(), child: true }])
    }

    fn needs(&self, _: &Ctx, _: &str, _: &IssueType) -> Result<Vec<Need>> {
        Ok(vec![Need { name: "title".into(), label: "Title".into() }])
    }

    fn create(&self, _: &Ctx, project: &str, kind: &IssueType, values: &Fields, labels: &[String]) -> Result<String> {
        let key = {
            let mut data = self.data();
            let key = format!("{project}#{}", data.issues.len() + 1);
            data.issues.insert(key.clone(), Issue { status: "open".into(), kind: kind.name.clone(), labels: labels.to_vec(), ..Issue::default() });
            key
        };
        self.write_issue(&key, |i| set(i, values))?;
        Ok(key)
    }
}

impl Linker for Memory {
    fn relations(&self, _: &Ctx) -> Result<Vec<Relation>> {
        Ok([("before", "comes before"), ("after", "comes after")].map(|(id, text)| Relation { id: id.into(), text: text.into() }).to_vec())
    }

    fn link(&self, ctx: &Ctx, key: &str, r: &Relation, other: &str) -> Result<()> {
        let (first, second) = (self.issue(ctx, key)?, self.issue(ctx, other)?);
        let back = if r.id == "before" { "comes after" } else { "comes before" };
        let link = |relation: &str, i: &Issue| Link { relation: relation.into(), key: i.key.clone(), title: i.title.clone(), status: i.status.clone() };
        self.write(key.into(), |d| {
            d.issues.entry(key.into()).or_default().links.push(link(&r.text, &second));
            d.issues.entry(other.into()).or_default().links.push(link(back, &first));
        })
    }
}

impl CommentReader for Memory {
    fn list(&self, _: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)> {
        self.sees(key)?;
        Ok((self.data().comments.get(key).cloned().unwrap_or_default(), false))
    }

    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment> {
        let found = CommentReader::list(self, ctx, key)?.0.into_iter().find(|c| c.id == id);
        found.ok_or_else(|| no(Code::NotFound, format!("read the comment {id} of {key}"), "there is no such comment", "show the issue with its comments"))
    }
}

impl Commenter for Memory {
    fn add(&self, _: &Ctx, key: &str, text: &str) -> Result<String> {
        self.sees(key)?;
        let mut id = "new".to_string();
        self.write(key.into(), |d| {
            let all = d.comments.entry(key.into()).or_default();
            id = (all.len() + 1).to_string();
            all.push(comment(&id, "ana", "2030-01-03", text));
        })?;
        Ok(id)
    }

    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()> {
        self.comment(ctx, key, id)?;
        self.write(key.into(), |d| d.comments.entry(key.into()).or_default().iter_mut().filter(|c| c.id == id).for_each(|c| c.body = text.into()))
    }
}

impl Searcher for Memory {
    /// Finds the issues that have the text in the title.
    fn search(&self, ctx: &Ctx, text: &str, limit: usize) -> Result<Issues> {
        let text = text.to_lowercase();
        let keys: Vec<String> = self.data().issues.iter().filter(|(_, i)| self.account != "guest" && i.title.to_lowercase().contains(&text)).map(|(k, _)| k.clone()).collect();
        let mut out = Issues { more: keys.len() > limit, ..Issues::default() };
        for k in keys.iter().take(limit) {
            out.issues.push(Issue { description: String::new(), ..self.issue(ctx, k)? });
        }
        Ok(out)
    }
}

impl Finder for Memory {
    fn find(&self, _: &Ctx, name: &str) -> Result<People> {
        let name = name.to_lowercase();
        Ok(People { people: people().into_iter().filter(|p| p.name.to_lowercase().starts_with(&name)).collect(), notes: vec![] })
    }

    fn person(&self, _: &Ctx, id: &str) -> Result<Person> {
        let found = people().into_iter().find(|p| p.id == id);
        found.ok_or_else(|| no(Code::NotFound, format!("read the person {id}"), "there is no such person", "find the person by name"))
    }
}
