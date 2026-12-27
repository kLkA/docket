//! The client of one service: what it reads, and what it knows about names and rights.

use crate::issue::{Changelog, Issue, Issues, Item, Person, Value};
use crate::project::{CustomFields, Project, Projects};
use crate::rules::Rules;
use crate::service::{Field, Fields, Info, Kind, People, SharedService, ABILITIES};
use docket_base::text::{self, quote, same_letters};
use docket_base::{refuse, Ability, Can, Code, Confirmer, Ctx, Error, Ledger, MemoryLedger, PlanOptions, Refusal, Report, Result, Time};
use std::collections::BTreeMap;
use std::sync::Arc;

/// New values by the name of the field. A person is an account id, `me`, or a name after `@` that only one person has. No value, or an empty
/// one, clears the field. A field with several values gets all of them, because the new values replace the old ones.
pub type Set = BTreeMap<String, Vec<String>>;

/// Reads values in the form `field=value`. A field with several values has one pair for each.
pub fn parse_pairs(pairs: &[String]) -> Result<Set> {
    let mut out = Set::new();
    for p in pairs {
        match p.split_once('=') {
            Some((k, v)) if !k.is_empty() => out.entry(k.into()).or_default().push(v.into()),
            _ => return Err(refuse(Code::InvalidInput, format!("read {p}"), "this is not a value in the form field=value", "for example: due_date=2030-01-31").into()),
        }
    }
    Ok(out)
}

/// Describes how a client writes. The default reads and plans, and refuses every write.
#[derive(Clone, Default)]
pub struct Config {
    /// They limit the writes. None has no limits, and then each plan carries a warning.
    pub rules: Option<Arc<dyn Rules>>,
    /// It is asked before every write. None refuses every write.
    pub confirm: Option<Arc<dyn Confirmer>>,
    /// The name that a person gave to this service with this account. A plan shows it and runs only in it. Empty is no name.
    pub profile: String,
    /// It remembers which plans ran. None keeps them in memory, for the life of the client.
    pub ledger: Option<Arc<dyn Ledger>>,
    /// How long a plan works, and for a test the time and the nonce.
    pub plans: PlanOptions,
}

/// Reads and changes the issues of one service.
pub struct Client {
    pub(crate) service: SharedService,
    pub(crate) info: Info,
    pub(crate) cfg: Config,
    pub(crate) ledger: Arc<dyn Ledger>,
}

impl Client {
    /// Makes no call.
    pub fn new(service: SharedService, cfg: Config) -> Result<Client> {
        let info = service.info();
        if let Some(r) = &cfg.rules {
            r.fits(&info).map_err(|e| e.named(info.name))?;
        }
        let ledger = cfg.ledger.clone().unwrap_or_else(|| Arc::new(MemoryLedger::default()));
        Ok(Client { service, info, cfg, ledger })
    }

    /// A refusal with the name of the service.
    pub(crate) fn refuse(&self, code: Code, tried: impl Into<String>, cause: impl Into<String>, next: impl Into<String>) -> Refusal {
        refuse(code, tried, cause, next).of(self.info.name)
    }

    pub(crate) fn wrong<T>(&self, tried: &str, cause: impl Into<String>, next: impl Into<String>) -> Result<T> {
        Err(self.refuse(Code::InvalidInput, tried, cause, next).into())
    }

    /// The service with an ability, or a refusal when the module does not have it. `name` is the one in [`Info::lacks`].
    pub(crate) fn able<T>(&self, ability: Option<T>, tried: &str, name: &str) -> Result<T> {
        ability.ok_or_else(|| self.lacks(tried, name))
    }

    pub(crate) fn lacks(&self, tried: &str, name: &str) -> Error {
        let (cause, next) = self.why(name);
        self.refuse(Code::ServiceRefused, tried, cause, next).into()
    }

    fn why(&self, name: &str) -> (String, &'static str) {
        match self.info.lacks.iter().find(|(n, _)| *n == name) {
            Some((_, cause)) => (cause.to_string(), "work without it; no right and no setting of the account changes this"),
            None => (format!("the module for {} cannot do this", self.info.title), "do it in the browser"),
        }
    }

    /// Says if the module has an ability.
    fn has(&self, name: &str) -> bool {
        let s = &self.service;
        match name {
            "search" => s.searcher().is_some(),
            "changelog" => s.historian().is_some(),
            "create" => s.creator().is_some(),
            "comment" | "edit-comment" => s.commenter().is_some(),
            "set" | "assign" => s.editor().is_some(),
            "move" => s.mover().is_some(),
            "link" => s.linker().is_some(),
            "attach" => s.attacher().is_some(),
            "find-person" => s.finder().is_some(),
            "create-project" => s.project_creator().is_some(),
            "edit-project" => s.project_editor().is_some(),
            "delete-project" => s.project_remover().is_some(),
            "edit-statuses" => s.status_editor().is_some(),
            "edit-fields" => s.field_editor().is_some(),
            _ => true,
        }
    }

    /// The project of a key, or a refusal when the text is no key.
    pub(crate) fn project_of(&self, tried: &str, key: &str) -> Result<String> {
        match (self.info.key.0)(key) {
            Some(p) => Ok(p.into()),
            None => self.wrong(tried, format!("{} is not the key of an issue", quote(key)), format!("give a key such as {}", self.info.key.1)),
        }
    }

    pub(crate) fn check_project(&self, tried: &str, project: &str) -> Result<()> {
        if (self.info.project.0)(project) {
            return Ok(());
        }
        self.wrong(tried, format!("{} is not the key of a project", quote(project)), format!("give a key such as {}", self.info.project.1))
    }

    pub(crate) fn read(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<Issue> {
        self.project_of(tried, key)?;
        self.service.issue(ctx, key)
    }

    /// Reports whose token this is and what works with it. Without a project the service can say "partly" for a right that the account has
    /// only in some projects. An ability that the module does not have is there too, with the reason.
    pub fn check(&self, ctx: &Ctx, project: &str) -> Result<Report> {
        if !project.is_empty() {
            self.check_project(&format!("check the project {project}"), project)?;
        }
        let account = self.service.account(ctx)?;
        let r = self.service.rights(ctx, project, "")?;
        let mut abilities: Vec<Ability> = r.abilities.into_iter().filter(|a| self.has(&a.name)).collect();
        for n in ABILITIES.into_iter().filter(|n| !self.has(n)) {
            abilities.push(Ability { note: format!("({})", self.why(n).0), ..Ability::new(n, Can::No) });
        }
        Ok(Report { service: self.info.name.into(), account, granted: r.granted, abilities })
    }

    /// Refuses when one of the abilities is missing in a report of [`Client::check`], and says if the account or the service lacks it.
    pub fn require(&self, r: &Report, names: &[&str]) -> Result<()> {
        match names.iter().find(|n| !self.has(n)) {
            Some(n) => Err(self.lacks(&format!("check the ability {n}"), n)),
            None => r.require(names),
        }
    }

    /// Refuses when the account lacks one of the abilities for the issue, or for the project when `key` is empty. It returns a warning when
    /// the service does not say it.
    pub(crate) fn need(&self, ctx: &Ctx, tried: &str, project: &str, key: &str, names: &[&str]) -> Result<Vec<String>> {
        let r = self.service.rights(ctx, project, key)?;
        let (mut lack, mut unknown): (Vec<String>, Vec<&str>) = (vec![], vec![]);
        for n in names {
            match r.abilities.iter().find(|a| a.name == *n) {
                Some(a) if a.can == Can::Yes => {}
                Some(a) if a.can == Can::No && a.missing.is_empty() => lack.push(n.to_string()),
                Some(a) if a.can == Can::No => {
                    for m in &a.missing {
                        if !lack.contains(m) {
                            lack.push(m.clone());
                        }
                    }
                }
                _ => unknown.push(n),
            }
        }
        if !lack.is_empty() {
            let place = if key.is_empty() { format!("the project {project}") } else { key.to_string() };
            let cause = format!("this account lacks the right {} for {place}", lack.join(" and "));
            let mut x = self.refuse(Code::MissingPermission, tried, cause, "ask an admin of the project to give this right to the account");
            (x.missing, x.granted) = (lack, r.granted);
            return Err(x.into());
        }
        Ok(if unknown.is_empty() { vec![] } else { vec![format!("{} does not say if this account may do this: {}", self.info.title, unknown.join(", "))] })
    }

    /// Reads an issue with the moves that it offers. With `comments` it also reads the comments.
    pub fn show(&self, ctx: &Ctx, key: &str, comments: bool) -> Result<Issue> {
        let mut i = self.read(ctx, &format!("read the issue {key}"), key)?;
        // The key can be an old one of a moved issue, so the answer gives the right key.
        if let Some(m) = self.service.mover() {
            i.moves = m.moves(ctx, &i.key)?;
        }
        if comments {
            let s = self.able(self.service.comments(), &format!("read the comments of {key}"), "comment")?;
            (i.comments, i.more_comments) = s.list(ctx, &i.key)?;
        }
        Ok(i)
    }

    /// Finds issues with a query in the language of the service. The limit 0 is 50. The text of the result shows the given fields too: the
    /// name of a field, or "type", "labels", "created", "updated" or "reporter". The issues always hold all of them.
    pub fn search(&self, ctx: &Ctx, query: &str, limit: i64, fields: &[String]) -> Result<Issues> {
        let tried = &format!("search with {query}");
        let s = self.able(self.service.searcher(), tried, "search")?;
        if query.trim().is_empty() {
            return self.wrong(tried, "the query is empty", format!("give a query, for example: {}", self.info.query));
        }
        let limit = match limit {
            0 => 50,
            1..=1000 => limit as usize,
            _ => return self.wrong(tried, "the limit is out of range", "use 1 to 1000"),
        };
        // A search does not read the description.
        let own = self.info.fields.iter().map(|f| f.name.as_str()).filter(|n| *n != "description");
        let names: Vec<&str> = ["type", "labels", "created", "updated", "reporter"].into_iter().chain(own).collect();
        if let Some(f) = fields.iter().find(|f| !names.contains(&f.as_str())) {
            return self.wrong(tried, format!("there is no field {f} in a search"), format!("use one of: {}", names.join(", ")));
        }
        let mut out = s.search(ctx, query, limit)?;
        out.show = fields.to_vec();
        Ok(out)
    }

    /// Reads the history of an issue. With fields it keeps only the changes of these fields: a name of docket, such as "status", or a name or
    /// an id of the service.
    pub fn changelog(&self, ctx: &Ctx, key: &str, fields: &[String]) -> Result<Changelog> {
        let tried = &format!("read the changelog of {key}");
        self.project_of(tried, key)?;
        let mut l = self.able(self.service.historian(), tried, "changelog")?.history(ctx, key)?;
        if !fields.is_empty() {
            l.entries.retain(|e| fields.iter().any(|f| same_letters(f, &e.field) || !f.is_empty() && *f == e.field_id));
        }
        Ok(l)
    }

    /// Reads the projects that the account sees, with what it may do in each.
    pub fn projects(&self, ctx: &Ctx) -> Result<Projects> {
        self.able(self.service.projects(), "read the projects", "projects")?.list(ctx)
    }

    /// Reads one project with its details.
    pub fn project(&self, ctx: &Ctx, project: &str) -> Result<Project> {
        let tried = &format!("read the project {project}");
        self.check_project(tried, project)?;
        self.able(self.service.projects(), tried, "projects")?.project(ctx, project)
    }

    /// Reads the custom fields of a project, or of the whole service when `project` is empty.
    pub fn custom_fields(&self, ctx: &Ctx, project: &str) -> Result<CustomFields> {
        let tried = "read the custom fields";
        if !project.is_empty() {
            self.check_project(tried, project)?;
        }
        self.able(self.service.field_reader(), tried, "edit-fields")?.read(ctx, project)
    }

    /// Finds the active people of the service whose name fits. The service does the search.
    pub fn find_people(&self, ctx: &Ctx, name: &str) -> Result<People> {
        let name = without_sign(name);
        let tried = &format!("find the person {}", quote(name));
        let s = self.able(self.service.finder(), tried, "find-person")?;
        if name.is_empty() {
            return self.wrong(tried, "the name is empty", "give a name or the start of it");
        }
        let mut out = s.find(ctx, name)?;
        match out.people.len() {
            0 if out.notes.is_empty() => out.notes.push(format!("{} gave no active person for this name", self.info.title)),
            0 | 1 => {}
            n => out.notes.push(format!("{n} people match; use the account id of the right one")),
        }
        Ok(out)
    }

    /// Finds the only person who matches the name. When several match, it refuses and names them, because a guess would choose the wrong
    /// person. One case is no guess: the text has two or more words and is the full name of exactly one of them.
    pub fn one_person(&self, ctx: &Ctx, name: &str) -> Result<Person> {
        let mut found = self.find_people(ctx, name)?;
        let tried = &format!("find the person {}", quote(name));
        let n = found.people.len();
        if n == 0 {
            return Err(self.refuse(Code::NotVisibleOrNotFound, tried, found.notes.join("; "), "check the name, or give the account id").into());
        }
        if n == 1 {
            return Ok(found.people.remove(0));
        }
        let words: Vec<&str> = without_sign(name).split_whitespace().collect();
        let whole = words.join(" ");
        let mut full = found.people.iter().filter(|p| words.len() > 1 && same_letters(&whole, &p.name));
        if let (Some(p), None) = (full.next(), full.next()) {
            return Ok(p.clone());
        }
        let mut names: Vec<String> = found.people.iter().take(10).map(|p| p.item().to_string()).collect();
        if n > names.len() {
            names.push(format!("and {} more", n - names.len()));
        }
        self.wrong(tried, format!("{n} people match: {}", names.join(", ")), "give the account id of the right one, or a longer name")
    }

    /// Turns the ways to name a person into an account id: an id, `me`, or a name after `@`.
    fn person_id(&self, ctx: &Ctx, who: &str) -> Result<String> {
        match who {
            "me" => Ok(self.service.account(ctx)?.id),
            _ if who.starts_with('@') => Ok(self.one_person(ctx, who)?.id),
            _ => Ok(who.into()),
        }
    }

    pub(crate) fn field(&self, name: &str) -> Option<&Field> {
        self.info.fields.iter().find(|f| f.name == name)
    }

    /// Checks the names of the fields, removes empty values, and turns each person into an account id.
    pub(crate) fn clean(&self, ctx: &Ctx, tried: &str, set: &Set) -> Result<Set> {
        let mut out = Set::new();
        for (k, given) in set {
            let Some(f) = self.field(k) else {
                let names: Vec<_> = self.info.fields.iter().map(|f| f.name.as_str()).collect();
                return self.wrong(tried, format!("there is no field {k}"), format!("use one of: {}", names.join(", ")));
            };
            let mut values: Vec<String> = vec![];
            for v in given.iter().map(|v| v.trim()).filter(|v| !v.is_empty()) {
                let v = if f.kind == Kind::Person { self.person_id(ctx, v)? } else { v.to_string() };
                if !values.contains(&v) {
                    values.push(v);
                }
            }
            if values.len() > 1 && !f.many {
                return self.wrong(tried, format!("the field {k} takes one value"), "give one value");
            }
            out.insert(k.clone(), values);
        }
        Ok(out)
    }

    /// Checks the texts of a set and turns them into values. For an account it reads the name, so that a plan shows who it is.
    pub(crate) fn values(&self, ctx: &Ctx, tried: &str, set: &Set) -> Result<Fields> {
        let mut out = Fields::new();
        for (k, texts) in set {
            let (kind, needed) = self.field(k).map_or((Kind::Text, false), |f| (f.kind, f.needed));
            let bad = |cause: String| self.wrong(tried, format!("the value of {k} {cause}"), "correct the value");
            if needed && texts.is_empty() {
                return bad("cannot be empty".into());
            }
            let mut v = Value::default();
            for t in texts {
                let mut item = Item { id: String::new(), text: t.clone() };
                match kind {
                    Kind::Number => match text::parse_number(t) {
                        Some(n) => item.text = text::number(n),
                        None => return bad("is not a number".into()),
                    },
                    Kind::Date if Time::parse_date(t).is_none() => return bad("is not a date such as 2030-01-31".into()),
                    Kind::Issue if self.project_of(tried, t).is_err() => return bad(format!("is not the key of an issue, such as {}", self.info.key.1)),
                    Kind::Person => item = self.able(self.service.finder(), tried, "find-person")?.person(ctx, t)?.item(),
                    _ => {}
                }
                v.0.push(item);
            }
            out.insert(k.clone(), v);
        }
        self.service.check_values(&out).map_err(|e| e.named(self.info.name))?;
        Ok(out)
    }

    pub(crate) fn check_labels<'a>(&self, tried: &str, labels: impl IntoIterator<Item = &'a String>) -> Result<()> {
        match labels.into_iter().find(|l| !(self.info.label.0)(l)) {
            Some(l) => self.wrong(tried, format!("{} is not a label", quote(l)), format!("give a label such as {}", self.info.label.1)),
            None => Ok(()),
        }
    }

    /// Compares two values of a field. For a text the service can have a rule of its own.
    pub(crate) fn same(&self, is_text: bool, a: &Value, b: &Value) -> bool {
        a.same(b, false) || is_text && self.service.same_text(&a.to_string(), &b.to_string())
    }

    /// The version of the rules.
    pub(crate) fn version(&self) -> String {
        self.cfg.rules.as_ref().map_or_else(|| "none".into(), |r| r.version())
    }
}

/// A name without the sign `@` before it.
fn without_sign(name: &str) -> &str {
    let name = name.trim();
    name.strip_prefix('@').unwrap_or(name).trim()
}
