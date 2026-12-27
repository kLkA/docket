//! One run of a command: its profile, its service and its log.

use crate::call::{Around, Call, Command, Output};
use crate::keychain::Keychain;
use crate::log::{Entry, Journal};
use crate::profiles::{Chosen, Target, ENVIRONMENT};
use crate::settings::Person;
use crate::trackers::{Opened, Settings, TRACKERS};
use docket_base::{command_token, http, refuse, static_token, Answer, Code, Confirmer, Ctx, Error, Plan, Result, Store, TokenSource};
use docket_core::{Client, Config, Rules};
use std::path::PathBuf;
use std::sync::Arc;

/// Reads a text from the terminal without showing it. None means that there is no terminal.
pub type ReadSecret = Arc<dyn Fn(&Ctx, &str) -> Result<Option<String>> + Send + Sync>;

/// What a test replaces.
#[derive(Clone)]
pub struct App {
    pub keychain: Arc<dyn Keychain>,
    pub secret: ReadSecret,
}

pub struct Work<'a> {
    pub app: &'a App,
    pub c: Call,
    pub target: Target,
    /// The hash of the plan that the command names, or empty.
    pub hash: String,
    /// The profile, as soon as it is known.
    pub now: Option<Chosen>,
    /// The project that the file of the folder names.
    pub project: String,
    /// The length of a query, for the log.
    pub query: usize,
    pub journal: Option<Arc<Journal>>,
    /// The folder of the plans of the profile.
    plans: Option<PathBuf>,
}

/// Says which argument of a command is a key.
fn target(name: &str) -> Option<Target> {
    let of = |project, write| Some(Target { key: String::new(), project, write });
    match name {
        "show" | "changelog" => of(false, false),
        "project show" => of(true, false),
        "plan create" | "plan project-create" | "plan project-set" | "plan project-delete" | "plan status-add" | "plan status-rename" | "plan field-attach" | "plan field-detach" => of(true, true),
        "plan comment" | "plan edit-comment" | "plan assign" | "plan link" | "plan set" | "plan move" | "plan attach" => of(false, true),
        _ => None,
    }
}

/// Says no without a question. Without it the refusal would come after the question, and the plan would count as used.
fn only_reads(_: &Ctx, _: &Plan) -> Result<Answer> {
    Ok(Answer::no("DOCKET_READ_ONLY is set, so this program only reads"))
}

impl<'a> Work<'a> {
    pub fn new(app: &'a App, c: Call) -> Work<'a> {
        Work { app, c, target: Target::default(), hash: String::new(), now: None, project: String::new(), query: 0, journal: None, plans: None }
    }

    pub fn execute(&mut self, cmd: &Command) -> Result<Output> {
        if cmd.around == Around::Nothing {
            return (cmd.run)(self);
        }
        self.journal = Journal::begin(self, cmd);
        let result = self.prepare(cmd).and_then(|()| (cmd.run)(self));
        self.end(&result);
        result
    }

    /// Finds what a command works on.
    fn prepare(&mut self, cmd: &Command) -> Result<()> {
        if cmd.around != Around::Profile {
            return Ok(());
        }
        let first = self.c.args.first().cloned().unwrap_or_default();
        if let Some(t) = target(cmd.name).filter(|_| !self.c.args.is_empty()) {
            self.target = Target { key: first.clone(), ..t };
        }
        match cmd.name {
            "apply" | "discard" => self.hash = first,
            "search" => self.query = first.len(),
            _ => {}
        }
        if matches!(cmd.name, "plans" | "discard" | "apply") && self.c.demo().is_empty() {
            self.chosen()?;
        }
        Ok(())
    }

    /// The profile of this command. The command uses the plans of this profile from now on.
    pub fn chosen(&mut self) -> Result<Chosen> {
        if let Some(x) = &self.now {
            return Ok(x.clone());
        }
        let flag = self.c.flags.get("profile").to_string();
        let x = if self.hash.is_empty() { self.choose(&flag, &self.target)? } else { self.of_plan(&flag, &self.hash)? };
        self.now = Some(x.clone());
        self.chose(&x);
        self.plans = Some(self.folder_of(&x.name)?);
        Ok(x)
    }

    /// The state folder: `--state-dir`, DOCKET_STATE_DIR, or a folder under the state folder of the user, which is XDG_STATE_HOME or
    /// ~/.local/state. There a demo has its own folder.
    pub fn state_folder(&self) -> Result<PathBuf> {
        for given in [self.c.flags.get("state-dir"), &self.c.var("DOCKET_STATE_DIR")] {
            if !given.is_empty() {
                return Ok(given.into());
            }
        }
        let mut root = PathBuf::from(self.c.var("XDG_STATE_HOME"));
        if root.as_os_str().is_empty() {
            let home = self.c.var("HOME");
            if home.is_empty() {
                return Err(Error::other("no folder for the plans: set --state-dir"));
            }
            root = PathBuf::from(home).join(".local/state");
        }
        root.push("docket");
        if !self.c.demo().is_empty() {
            root.push("demo");
        }
        Ok(root)
    }

    /// The folder of the plans of a profile. The one of the variables keeps the folder that docket always had. A folder that `--state-dir`
    /// names is used as it is.
    pub fn folder_of(&self, profile: &str) -> Result<PathBuf> {
        let root = self.state_folder()?;
        let own = profile != ENVIRONMENT && self.c.flags.get("state-dir").is_empty();
        Ok(if own { root.join("profiles").join(profile) } else { root })
    }

    /// The plans of this command.
    pub fn store(&self) -> Result<Store> {
        Ok(Store::new(match &self.plans {
            Some(folder) => folder.clone(),
            None => self.state_folder()?,
        }))
    }

    fn read_only(&self) -> bool {
        !self.c.var("DOCKET_READ_ONLY").is_empty()
    }

    fn token_of(&self, x: &Chosen) -> TokenSource {
        if x.name != ENVIRONMENT {
            return match x.profile.token_command.as_str() {
                "" => self.app.keychain.get(&x.name),
                command => command_token("sh", &["-c", command]),
            };
        }
        let (token, command) = (self.c.var("DOCKET_TOKEN"), self.c.var("DOCKET_TOKEN_COMMAND"));
        if !token.is_empty() {
            return static_token(&token);
        }
        if !command.is_empty() {
            return command_token("sh", &["-c", &command]);
        }
        Arc::new(|_| {
            let next = "set DOCKET_TOKEN_COMMAND to a command that prints the token, or set DOCKET_TOKEN";
            Err(refuse(Code::TokenMissing, "get the token", "neither DOCKET_TOKEN nor DOCKET_TOKEN_COMMAND is set", next).into())
        })
    }

    /// Sees each call to a tracker: it writes the log, and it prints with `--trace`.
    pub fn calls(&self) -> http::Tracer {
        let (show, journal) = (self.c.trace.clone(), self.journal.clone());
        Arc::new(move |t| {
            if let Some(show) = &show {
                show(t);
            }
            if let Some(j) = &journal {
                j.add(Entry::of_call(t));
            }
        })
    }

    /// Makes the service of a profile.
    pub fn open(&self, x: &Chosen) -> Result<Opened> {
        let p = &x.profile;
        let s = Settings { address: p.address.clone(), account: p.account.clone(), token: Some(self.token_of(x)), options: p.options.clone(), read_only: self.read_only(), trace: Some(self.calls()) };
        (x.tracker()?.open)(s)
    }

    /// Opens the service of this command with its rules.
    pub fn service(&mut self) -> Result<Opened> {
        if let Some(t) = TRACKERS.iter().find(|t| t.demos.contains(&self.c.demo())) {
            return (t.demo)(self.c.demo(), Settings { read_only: self.read_only(), trace: self.c.trace.clone(), ..Settings::default() });
        }
        let x = self.chosen()?;
        self.project = x.project.clone();
        let mut opened = self.open(&x)?;
        opened.rules = x.profile.load_rules()?;
        Ok(opened)
    }

    pub fn client(&mut self) -> Result<Client> {
        let opened = self.service()?;
        let (name, label) = self.now.as_ref().map_or(("", ""), |x| (x.name.as_str(), x.label()));
        let confirm: Arc<dyn Confirmer> = if self.read_only() { Arc::new(only_reads) } else { Person::of(&self.c, name) };
        let rules = opened.rules.map(|r| Arc::new(r) as Arc<dyn Rules>);
        let cfg = Config { rules, confirm: Some(confirm), ledger: Some(Arc::new(self.store()?)), profile: label.into(), plans: self.c.env.plans.clone() };
        Client::new(opened.service, cfg)
    }
}
