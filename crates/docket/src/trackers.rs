//! The trackers that docket knows. A new one is one more entry in [`TRACKERS`].

use docket_base::json::Value;
use docket_base::{http, no_token, Ctx, Result, TokenSource};
use docket_core::{Info, RulesFile, SharedService};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a tracker needs to open a service.
#[derive(Clone, Default)]
pub struct Settings {
    pub address: String,
    pub account: String,
    pub token: Option<TokenSource>,
    pub options: BTreeMap<String, String>,
    pub read_only: bool,
    pub trace: Option<http::Tracer>,
}

impl Settings {
    fn option(&self, name: &str) -> String {
        self.options.get(name).cloned().unwrap_or_default()
    }
}

/// Proposes names for the custom fields whose title has a text: as JSON, and as the text of a file.
pub type FieldNames = Box<dyn Fn(&Ctx, &str) -> Result<(Value, String)>>;

/// A service that is ready for calls.
pub struct Opened {
    pub service: SharedService,
    pub rules: Option<RulesFile>,
    /// Only the module for Jira has it.
    pub names: Option<FieldNames>,
}

impl Opened {
    fn new(service: impl docket_core::Service + 'static) -> Opened {
        Opened { service: Arc::new(service), rules: None, names: None }
    }

    fn jira(service: docket_jira::Service) -> Opened {
        let service = Arc::new(service);
        let same = service.clone();
        let names = move |ctx: &Ctx, matching: &str| same.custom_fields(ctx, matching).map(|f| (f.to_json(), f.text()));
        Opened { service, rules: None, names: Some(Box::new(names)) }
    }
}

/// One module for the command.
pub struct Tracker {
    pub name: &'static str,
    pub title: &'static str,
    /// An example.
    pub address: &'static str,
    /// Asks for the account. Empty means that the token is enough.
    pub account: &'static str,
    /// Says where a person gets the token.
    pub token: &'static str,
    /// The page for it, when it has a fixed address.
    pub token_url: &'static str,
    /// The names of more settings. The value of one in `files` is the path of a file.
    pub options: &'static [&'static str],
    pub files: &'static [&'static str],
    pub open: fn(Settings) -> Result<Opened>,
    /// The accounts of the fake service, and how to open it.
    pub demos: &'static [&'static str],
    pub demo: fn(&str, Settings) -> Result<Opened>,
}

pub static TRACKERS: &[Tracker] = &[
    Tracker {
        name: "jira",
        title: "Jira Cloud",
        address: "https://example.atlassian.net",
        account: "E-mail of the account",
        token: "An API token of your Atlassian account",
        token_url: "https://id.atlassian.com/manage-profile/security/api-tokens",
        options: &["api-url", "fields"],
        files: &["fields"],
        open: |s| {
            let (file, api_url) = (s.option("fields"), s.option("api-url"));
            let fields = if file.is_empty() { Default::default() } else { docket_jira::load_fields(&file)? };
            let cfg = docket_jira::Config { site: s.address, api_url, email: s.account, token: s.token, trace: s.trace, read_only: s.read_only, fields, ..Default::default() };
            Ok(Opened::jira(docket_jira::Service::new(cfg)?))
        },
        demos: docket_jira::fake::ACCOUNTS,
        demo: |account, s| {
            let cfg = docket_jira::Config { trace: s.trace, read_only: s.read_only, ..docket_jira::fake::Server::new().config(account) };
            let mut opened = Opened::jira(docket_jira::Service::new(cfg)?);
            opened.rules = Some(RulesFile::parse(docket_jira::fake::RULES.as_ref())?);
            Ok(opened)
        },
    },
    Tracker {
        name: "vikunja",
        title: "Vikunja",
        address: "https://tasks.example.com",
        account: "",
        token: "In Vikunja under Settings, API Tokens; it starts with tk_",
        token_url: "",
        options: &["board"],
        files: &[],
        open: |s| {
            let board = s.option("board");
            let cfg = docket_vikunja::Config { address: s.address, token: s.token, board, trace: s.trace, read_only: s.read_only, ..Default::default() };
            Ok(Opened::new(docket_vikunja::Service::new(cfg)?))
        },
        demos: &docket_vikunja::fake::ACCOUNTS,
        demo: |account, s| {
            let cfg = docket_vikunja::Config { trace: s.trace, read_only: s.read_only, ..docket_vikunja::fake::Server::new().config(account) };
            Ok(Opened::new(docket_vikunja::Service::new(cfg)?))
        },
    },
    Tracker {
        name: "kanboard",
        title: "Kanboard",
        address: "https://board.example.com",
        account: "Your user name",
        token: "In Kanboard under My profile, API; your password works too",
        token_url: "",
        options: &["pairs"],
        files: &["pairs"],
        open: |s| {
            let file = s.option("pairs");
            let pairs = if file.is_empty() { Default::default() } else { docket_kanboard::load_pairs(&file)? };
            let cfg = docket_kanboard::Config { address: s.address, user: s.account, token: s.token, pairs, trace: s.trace, read_only: s.read_only, ..Default::default() };
            Ok(Opened::new(docket_kanboard::Service::new(cfg)?))
        },
        demos: &docket_kanboard::fake::ACCOUNTS,
        demo: |account, s| {
            let cfg = docket_kanboard::Config { trace: s.trace, read_only: s.read_only, ..docket_kanboard::fake::Server::new().config(account) };
            Ok(Opened::new(docket_kanboard::Service::new(cfg)?))
        },
    },
    Tracker {
        name: "linear",
        title: "Linear",
        address: "https://linear.app/example",
        account: "",
        token: "A personal API key of Linear, from Settings, Account, Security & access",
        token_url: "https://linear.app/settings/account/security",
        options: &["permissions"],
        files: &[],
        open: |s| {
            let named = s.option("permissions");
            let permissions = if named.is_empty() { vec![] } else { named.split(',').map(String::from).collect() };
            let cfg = docket_linear::Config { address: s.address, token: s.token, permissions, trace: s.trace, read_only: s.read_only, ..Default::default() };
            Ok(Opened::new(docket_linear::Service::new(cfg)?))
        },
        demos: docket_linear::fake::ACCOUNTS,
        demo: |account, s| {
            let cfg = docket_linear::Config { trace: s.trace, read_only: s.read_only, ..docket_linear::fake::Server::new().config(account) };
            Ok(Opened::new(docket_linear::Service::new(cfg)?))
        },
    },
];

pub fn named(name: &str) -> Option<&'static Tracker> {
    TRACKERS.iter().find(|t| t.name == name)
}

pub fn names() -> String {
    TRACKERS.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")
}

/// The accounts of every fake service. The first one is the default.
pub fn demos() -> Vec<&'static str> {
    TRACKERS.iter().flat_map(|t| t.demos).copied().collect()
}

impl Tracker {
    /// Describes the service. It makes no call, and the token is never read.
    pub fn info(&self) -> Info {
        let s = Settings { address: self.address.into(), account: "nobody".into(), token: Some(no_token()), ..Settings::default() };
        match (self.open)(s) {
            Ok(opened) => opened.service.info(),
            Err(e) => panic!("the example address is a part of this program: {e}"),
        }
    }
}
