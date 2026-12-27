//! The profiles of this computer, and which one a command uses.

use crate::trackers::{self, Tracker};
use crate::work::Work;
use docket_base::text::quote;
use docket_base::yaml::{self, scalar, Node, Problems};
use docket_base::{describe, files, refuse, Code, Error, Result, Store};
use docket_core::{profile_of, RulesFile};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// An address with one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub tracker: String,
    pub address: String,
    pub account: String,
    /// Prints the token. Empty means the keychain.
    pub token_command: String,
    /// The keys that belong to this profile. Empty means every key of the form of the tracker.
    pub projects: Vec<String>,
    /// The file with the rules.
    pub rules: String,
    pub options: BTreeMap<String, String>,
}

/// The file with all profiles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub default: String,
    pub profiles: BTreeMap<String, Profile>,
}

/// The name of the profile that the variables make.
pub const ENVIRONMENT: &str = "environment";

pub const FOLDER_FILE: &str = ".docket.yaml";

pub fn free_name(name: &str) -> bool {
    describe::profile_name(name) && name != ENVIRONMENT
}

/// Reads one YAML document. `read` takes it apart.
fn decode<T>(file: &Path, raw: &[u8], next: &str, read: impl FnOnce(&Node, &mut Problems) -> T) -> Result<T> {
    let parse = || {
        let mut bad = Problems::default();
        let out = read(&yaml::first(raw)?, &mut bad);
        bad.end().map(|()| out)
    };
    parse().map_err(|e: String| refuse(Code::InvalidInput, format!("read the file {}", file.display()), e, next).into())
}

impl Profile {
    fn read(node: &Node, bad: &mut Problems) -> Profile {
        let mut p = Profile::default();
        for (key, v) in node.map("main.profile", bad) {
            match key {
                "tracker" => p.tracker = v.text(bad),
                "address" => p.address = v.text(bad),
                "account" => p.account = v.text(bad),
                "token_command" => p.token_command = v.text(bad),
                "projects" => p.projects = v.texts(bad),
                "rules" => p.rules = v.text(bad),
                "options" => p.options = v.map("map[string]string", bad).into_iter().map(|(k, v)| (k.to_string(), v.text(bad))).collect(),
                _ => node.unknown(key, "main.profile", bad),
            }
        }
        p
    }

    fn write(&self, out: &mut String) {
        let mut row = |key: &str, value: &str| *out += &format!("        {key}: {}\n", scalar(value));
        row("tracker", &self.tracker);
        row("address", &self.address);
        for (key, value) in [("account", &self.account), ("token_command", &self.token_command)] {
            if !value.is_empty() {
                row(key, value);
            }
        }
        if !self.projects.is_empty() {
            *out += "        projects:\n";
            for p in &self.projects {
                *out += &format!("            - {}\n", scalar(p));
            }
        }
        if !self.rules.is_empty() {
            *out += &format!("        rules: {}\n", scalar(&self.rules));
        }
        if !self.options.is_empty() {
            *out += "        options:\n";
            for (name, value) in &self.options {
                *out += &format!("            {}: {}\n", scalar(name), scalar(value));
            }
        }
    }

    pub fn load_rules(&self) -> Result<Option<RulesFile>> {
        (!self.rules.is_empty()).then(|| RulesFile::load(&self.rules)).transpose()
    }

    /// The same tracker, address and account.
    pub fn same_login(&self, other: &Profile) -> bool {
        (&self.tracker, &self.address, &self.account) == (&other.tracker, &other.address, &other.account)
    }

    /// Says if a key can belong to this profile.
    fn fits(&self, t: &Target) -> bool {
        let Some(tracker) = trackers::named(&self.tracker) else { return false };
        let info = tracker.info();
        let project = if t.project { Some(t.key.as_str()).filter(|k| (info.project.0)(k)) } else { (info.key.0)(&t.key) };
        project.is_some_and(|project| self.projects.is_empty() || self.projects.iter().any(|p| p == project))
    }
}

impl Book {
    /// Reads the profiles. `list` is the key that holds them.
    fn read(node: &Node, list: &str, of: &str, bad: &mut Problems) -> Book {
        let mut b = Book::default();
        for (key, v) in node.map(of, bad) {
            match key {
                "default" => b.default = v.text(bad),
                _ if key == list => b.profiles = v.map("map[string]main.profile", bad).into_iter().map(|(n, p)| (n.to_string(), Profile::read(p, bad))).collect(),
                _ => node.unknown(key, of, bad),
            }
        }
        b
    }

    fn text(&self) -> String {
        let mut out = String::new();
        if !self.default.is_empty() {
            out += &format!("default: {}\n", scalar(&self.default));
        }
        out += if self.profiles.is_empty() { "profiles: {}\n" } else { "profiles:\n" };
        for (name, p) in &self.profiles {
            out += &format!("    {}:\n", scalar(name));
            p.write(&mut out);
        }
        out
    }

    pub fn names(&self) -> String {
        list(&self.profiles)
    }
}

/// The names of some values, with a comma between them.
pub fn list<V>(all: &BTreeMap<String, V>) -> String {
    all.keys().map(String::as_str).collect::<Vec<_>>().join(", ")
}

/// The profile of one command.
#[derive(Clone, Debug, Default)]
pub struct Chosen {
    pub profile: Profile,
    pub name: String,
    /// Says in words what chose it.
    pub why: String,
    /// A person or a file named it, so it is no guess.
    named: bool,
    /// The project that the file of the folder names.
    pub project: String,
}

impl Chosen {
    pub fn new(name: &str, profile: Profile) -> Chosen {
        Chosen { profile, name: name.into(), ..Chosen::default() }
    }

    pub fn tracker(&self) -> Result<&'static Tracker> {
        let known = trackers::named(&self.profile.tracker);
        known.ok_or_else(|| {
            let cause = format!("this docket has no module for the tracker {}", self.profile.tracker);
            refuse(Code::InvalidInput, format!("use the profile {}", self.name), cause, format!("use one of: {}", trackers::names())).into()
        })
    }

    /// The name in a plan. The profile of the variables has none, as before there were names.
    pub fn label(&self) -> &str {
        if self.name == ENVIRONMENT {
            ""
        } else {
            &self.name
        }
    }
}

/// What a command works on.
#[derive(Clone, Debug, Default)]
pub struct Target {
    /// The key of an issue or of a project, or empty.
    pub key: String,
    /// The key is the one of a project.
    pub project: bool,
    pub write: bool,
}

/// The file .docket.yaml. It only names a profile and a project, because a repository from somebody else must not choose an address or a
/// program.
#[derive(Debug, Default)]
struct Folder {
    profile: String,
    project: String,
    path: PathBuf,
}

fn is_missing(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(files::fault("lstat", path, &e)),
    }
}

fn choice(cause: String, next: String) -> Error {
    refuse(Code::InvalidInput, "choose the profile", cause, next).into()
}

impl Work<'_> {
    fn book_path(&self) -> Option<PathBuf> {
        let (root, home) = (self.c.var("XDG_CONFIG_HOME"), self.c.var("HOME"));
        let root = match (root.as_str(), home.as_str()) {
            ("", "") => return None,
            ("", home) => Path::new(home).join(".config"),
            (root, _) => root.into(),
        };
        Some(root.join("docket/profiles.yaml"))
    }

    pub fn read_book(&self) -> Result<Book> {
        let Some(file) = self.book_path() else { return Ok(Book::default()) };
        self.take_over(&file)?;
        let Some(raw) = files::read_if_there(&file)? else { return Ok(Book::default()) };
        let b = decode(&file, &raw, "correct the file", |n, bad| Book::read(n, "profiles", "main.book", bad))?;
        if let Some(n) = b.profiles.keys().find(|n| !free_name(n)) {
            return Err(refuse(Code::InvalidInput, format!("read the file {}", file.display()), format!("{} cannot be the name of a profile", quote(n)), "correct the file").into());
        }
        Ok(b)
    }

    /// Reads the file of the first versions, where a profile was a connection. The old file stays with another name.
    fn take_over(&self, file: &Path) -> Result<()> {
        if !is_missing(file)? {
            return Ok(());
        }
        let old = file.with_file_name("connections.yaml");
        let Some(raw) = files::read_if_there(&old)? else { return Ok(()) };
        let b = decode(&old, &raw, "correct the file", |n, bad| Book::read(n, "connections", "struct", bad))?;
        self.write_book(&b)?;
        if let Ok(root) = self.state_folder() {
            // The plans are only an hour old at most, so a failure here is no loss.
            let _ = fs::rename(root.join("connections"), root.join("profiles"));
        }
        let _ = writeln!(self.c.env.err.clone(), "docket: took over the profiles {} from {}; no new login is needed", b.names(), old.display());
        fs::rename(&old, old.with_file_name("connections.yaml.old")).map_err(|e| files::fault("rename", &old, &e))
    }

    /// Replaces the file as a whole, so another run never sees a half of it.
    pub fn write_book(&self, b: &Book) -> Result<()> {
        let file = self.book_path().ok_or_else(|| Error::other("no folder for the profiles: set HOME or XDG_CONFIG_HOME"))?;
        files::replace(&file, b.text().as_bytes())
    }

    /// Looks for the file in this folder and in the ones above it, up to the root of the repository or the home folder.
    fn read_folder(&self) -> Result<Folder> {
        let start = self.c.full(".")?;
        let home = self.c.var("HOME");
        for dir in start.ancestors() {
            let path = dir.join(FOLDER_FILE);
            if let Some(raw) = files::read_if_there(&path)? {
                let next = "it can have only the keys profile and project; an address and a token belong to docket login";
                let mut f = decode(&path, &raw, next, |node, bad| {
                    let mut f = Folder::default();
                    for (key, v) in node.map("main.folder", bad) {
                        match key {
                            "profile" => f.profile = v.text(bad),
                            "project" => f.project = v.text(bad),
                            _ => node.unknown(key, "main.folder", bad),
                        }
                    }
                    f
                })?;
                f.path = path;
                return Ok(f);
            }
            if fs::symlink_metadata(dir.join(".git")).is_ok() || dir == Path::new(&home) {
                break;
            }
        }
        Ok(Folder::default())
    }

    /// The profile of the variables.
    pub fn variables(&self) -> Option<Profile> {
        let address = self.c.var("DOCKET_SITE");
        if address.is_empty() {
            return None;
        }
        let tracker = Some(self.c.var("DOCKET_TRACKER")).filter(|t| !t.is_empty()).unwrap_or_else(|| "jira".into());
        let options = [("api-url", "DOCKET_API_URL"), ("fields", "DOCKET_FIELDS")].map(|(k, v)| (k.to_string(), self.c.var(v))).into();
        Some(Profile { tracker, address, account: self.c.var("DOCKET_EMAIL"), rules: self.c.var("DOCKET_RULES"), options, ..Profile::default() })
    }

    /// Every profile by name, with the one of the variables.
    pub fn all_profiles(&self, b: &Book) -> BTreeMap<String, Profile> {
        let mut out = b.profiles.clone();
        out.extend(self.variables().map(|p| (ENVIRONMENT.to_string(), p)));
        out
    }

    /// The profile for a command. The order is: the flag, DOCKET_PROFILE, the file of the folder, and then the default one. A key that fits
    /// another profile too stops a write, because the default would be a guess.
    pub fn choose(&self, flag: &str, t: &Target) -> Result<Chosen> {
        let b = self.read_book()?;
        let here = self.read_folder()?;
        let all = self.all_profiles(&b);
        let found = |name: &str, why: String, named: bool| {
            let x = Chosen { profile: all[name].clone(), name: name.into(), why, named, project: here.project.clone() };
            x.tracker().map(|_| x)
        };
        let variable = self.c.var("DOCKET_PROFILE");
        let ways = [(flag, "the flag --profile".to_string()), (&variable, "the variable DOCKET_PROFILE".into()), (&here.profile, format!("the file {}", here.path.display()))];
        if let Some((name, by)) = ways.into_iter().find(|(name, _)| !name.is_empty()) {
            if !all.contains_key(name) {
                let next = format!("use one of: {}, or make it with: docket login {name}", list(&all));
                return Err(choice(format!("{by} names the profile {name}, and there is none with this name here"), next));
            }
            return found(name, by, true);
        }
        let Some(first) = all.keys().next() else {
            return Err(choice("there is no profile".into(), "make one with: docket login; or set DOCKET_SITE to the address of a Jira site".into()));
        };
        let (mut standard, mut why) = if all.contains_key(ENVIRONMENT) {
            (ENVIRONMENT, "the variable DOCKET_SITE".to_string())
        } else if all.len() == 1 {
            (first.as_str(), "the only profile".into())
        } else {
            (b.default.as_str(), "the default profile".into())
        };
        if !t.key.is_empty() && all.len() > 1 {
            let fitting: Vec<&str> = all.iter().filter(|(_, p)| p.fits(t)).map(|(n, _)| n.as_str()).collect();
            match fitting[..] {
                [] => return Err(choice(format!("{} fits none of the profiles {}", t.key, list(&all)), "name the profile with --profile".into())),
                [one] => (standard, why) = (one, format!("the only profile that {} fits", t.key)),
                [one, ..] if t.write => {
                    let cause = format!("{} can belong to each of these profiles: {}; a write does not use the default one then", t.key, fitting.join(", "));
                    return Err(choice(cause, format!("name it with --profile, or put a file {FOLDER_FILE} with the line \"profile: {one}\" into this folder")));
                }
                _ if !fitting.contains(&standard) => standard = "",
                _ => {}
            }
        }
        if !all.contains_key(standard) {
            let next = format!("name one with --profile, or choose the default one with: docket switch {first}");
            return Err(choice(format!("there are several profiles and no default one: {}", list(&all)), next));
        }
        found(standard, why, false)
    }

    /// Finds the profile of a saved plan. Its hash is exact, so this is no guess.
    pub fn of_plan(&self, flag: &str, hash: &str) -> Result<Chosen> {
        let all = self.all_profiles(&self.read_book()?);
        let mut owner = None;
        for (name, p) in &all {
            let x = Chosen::new(name, p.clone());
            match Store::new(self.folder_of(name)?).load(hash) {
                Err(e) if matches!(e.code(), Some(Code::PlanUnusable | Code::InvalidInput)) => continue,
                // With --state-dir all profiles share one folder, and then the plan itself says whose it is.
                Ok(plan) if profile_of(&plan) != x.label() => continue,
                _ => {}
            }
            owner = Some(x);
            break;
        }
        let chosen = self.choose(flag, &Target::default());
        let Some(mut owner) = owner else { return chosen };
        match chosen {
            Ok(x) if x.named && x.name == owner.name => Ok(x),
            Ok(x) if x.named => {
                let cause = format!("{} names the profile {}, and the plan belongs to the profile {}", x.why, x.name, owner.name);
                Err(refuse(Code::PlanUnusable, format!("find the plan {hash}"), cause, format!("use --profile {}", owner.name)).into())
            }
            _ => {
                owner.why = "the profile of the plan".into();
                owner.tracker().map(|_| owner.clone())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_comes_back() {
        let home = Profile {
            tracker: "jira".into(),
            address: "https://example.atlassian.net".into(),
            account: "a: b #c".into(),
            token_command: "pass show \"x\"\nexit 0".into(),
            projects: vec!["DEMO".into(), "123".into()],
            rules: "/a/rules.yaml".into(),
            options: [("fields".to_string(), "true".to_string())].into(),
        };
        let b = Book { default: "home".into(), profiles: [("home".to_string(), home), ("null".into(), Profile::default())].into() };
        let text = b.text();
        assert!(text.starts_with("default: home\nprofiles:\n    home:\n        tracker: jira\n        address: https://example.atlassian.net\n"), "{text}");
        let read = |text: &str| decode(Path::new("x"), text.as_bytes(), "", |n, bad| Book::read(n, "profiles", "main.book", bad));
        assert_eq!(read(&text).unwrap(), b);
        assert_eq!(read(&Book::default().text()).unwrap(), Book::default());
        assert_eq!(read("").unwrap(), Book::default());
        assert!(read("profiles: {home: {adress: x}}").unwrap_err().to_string().contains("field adress not found in type main.profile"));
    }
}
