//! The settings file of the person who confirms. The caller of docket has no flag and no variable for another place.

use crate::call::{Call, Input};
use docket_base::json::{self, only};
use docket_base::text::quote;
use docket_base::{files, hash, Answer, Approval, Approvers, Clock, ConfirmApproval, ConfirmProgram, ConfirmTerminal, Confirmer, Ctx, Error, Plan, Result};
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NAME: &str = "settings.json";

/// Far more than an approval needs.
const MAX_APPROVAL: u64 = 64 << 10;

/// The content of the file.
#[derive(Debug, Default, PartialEq)]
struct Settings {
    /// It answers in place of the terminal. It is a full path.
    program: String,
    /// Another program for single profiles. An empty one asks in the terminal.
    profiles: BTreeMap<String, String>,
    /// The Ed25519 public keys for signed approvals, in base64, by name.
    approvers: BTreeMap<String, String>,
}

impl Settings {
    /// Refuses an unknown key, which is mostly a typing error.
    fn parse(raw: &[u8]) -> Result<Settings> {
        let v = json::parse_bytes(raw)?;
        only(&v, &["program", "profiles", "approvers"])?;
        let mut profiles = BTreeMap::new();
        for (name, p) in v.read_object("profiles")?.members() {
            only(p, &["program"])?;
            profiles.insert(name.clone(), p.read_str("program")?);
        }
        Ok(Settings { program: v.read_str("program")?, profiles, approvers: v.read_texts("approvers")? })
    }

    /// Reads the file. No file is no settings. A file that others can change, or that has an error, stops the write, because to go on
    /// without it would be weaker than what the person wrote.
    fn read(path: &Path) -> Result<Settings> {
        if fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            return Ok(Settings::default());
        }
        let shown = path.display();
        trusted(path).map_err(|e| Error::other(format!("the settings {shown} are not used: {e}")))?;
        let s = Settings::parse(&files::read(path)?).map_err(|e| Error::other(format!("the settings {shown} are not valid: {e}")))?;
        // One wrong program stops all, because a person who made an error there must learn it before the next write.
        for p in s.profiles.values().chain([&s.program]).filter(|p| !p.is_empty()) {
            if !p.starts_with('/') {
                return Err(Error::other(format!("the settings {shown} name a program without its full path")));
            }
            trusted(Path::new(p)).map_err(|e| Error::other(format!("the program in {shown} is not used: {e}")))?;
        }
        Ok(s)
    }

    /// The program for a profile, or "" for the terminal.
    fn program(&self, profile: &str) -> &str {
        self.profiles.get(profile).unwrap_or(&self.program)
    }
}

/// The name and the home folder of this user, from the database of the system. The caller sets the variable HOME, so it does not count.
fn user() -> Result<(String, String)> {
    let missing = || Error::other("find the home folder of this user: the system does not know the user");
    // SAFETY: getpwuid_r writes only into the buffer and the value that it gets, and the texts are copied before the buffer ends.
    unsafe {
        let mut buffer: Vec<libc::c_char> = vec![0; 64 << 10];
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut found = std::ptr::null_mut();
        let failed = libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found);
        if failed != 0 || found.is_null() || entry.pw_name.is_null() || entry.pw_dir.is_null() {
            return Err(missing());
        }
        let text = |p| CStr::from_ptr(p).to_str().map(String::from).map_err(|_| missing());
        Ok((text(entry.pw_name)?, text(entry.pw_dir)?))
    }
}

/// The path of the settings. The file in /etc wins over the one of the user.
fn path(folder: Option<&Path>) -> Result<PathBuf> {
    if let Some(folder) = folder {
        return Ok(folder.join(NAME));
    }
    let file = Path::new("/etc/docket").join(NAME);
    match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Path::new(&user()?.1).join(".config/docket").join(NAME)),
        Err(e) => Err(files::fault("lstat", &file, &e)),
        Ok(_) => Ok(file),
    }
}

/// Refuses a file that another user can change or replace: the file and every folder above it must belong to this user or to root, and nobody
/// else may write there. A folder with the sticky bit, such as /tmp, is fine, because only the owner can replace a file in it.
fn trusted(path: &Path) -> Result<()> {
    let real = files::real(path)?;
    // The path can be a link, and then the folder of the link counts too.
    let folder = files::real(path.parent().unwrap_or(Path::new("/")))?;
    if !fs::metadata(&real).is_ok_and(|m| m.is_file()) {
        return Err(Error::other(format!("{} is not a regular file", path.display())));
    }
    // SAFETY: geteuid only gives a number.
    let me = unsafe { libc::geteuid() };
    for p in real.ancestors().chain(folder.ancestors()) {
        let m = fs::symlink_metadata(p).map_err(|e| files::fault("lstat", p, &e))?;
        let shown = p.display();
        if m.uid() != 0 && m.uid() != me {
            return Err(Error::other(format!("{shown} belongs to another user")));
        }
        let sticky = m.is_dir() && m.mode() & 0o1000 != 0;
        if m.mode() & 0o022 != 0 && !sticky {
            return Err(Error::other(format!("others can write to {shown}; correct it with: chmod go-w {shown}")));
        }
    }
    Ok(())
}

/// Decides about a write: the signed approval of `--approval`, else the program of the settings file, else a question in the terminal. The
/// caller of docket cannot name another way with a flag or a variable.
pub struct Person {
    folder: Option<PathBuf>,
    profile: String,
    /// The file of the approval, or empty.
    approval: String,
    input: Input,
    now: Option<Clock>,
}

impl Person {
    /// The profile is the one of the plan and not only of the caller, or a caller could choose who confirms.
    pub fn of(c: &Call, profile: &str) -> Arc<dyn Confirmer> {
        let approval = c.flags.get("approval");
        if let Some(confirm) = c.env.confirm.as_ref().filter(|_| approval.is_empty()) {
            return confirm.clone();
        }
        Arc::new(Person { folder: c.env.settings.clone(), profile: profile.into(), approval: approval.into(), input: c.env.input.clone(), now: c.env.plans.now.clone() })
    }

    fn approved(&self, ctx: &Ctx, plan: &Plan, path: &Path, s: Settings) -> Result<Answer> {
        let shown = path.display();
        if s.approvers.is_empty() {
            return Err(Error::other(format!("no person can approve a plan here, because {shown} holds no public key under approvers")));
        }
        let mut raw = vec![];
        let read = if self.approval == "-" {
            self.input.read_all(MAX_APPROVAL).map(|all| raw = all)
        } else {
            fs::File::open(&self.approval).and_then(|f| f.take(MAX_APPROVAL).read_to_end(&mut raw)).map(|_| ())
        };
        read.map_err(|e| files::fault("open", &self.approval, &e))?;
        let approval = Approval::from_json(&raw).map_err(|e| Error::other(format!("the approval cannot be read: {e}")))?;
        let mut approvers = Approvers::new();
        for (name, text) in s.approvers {
            let Some(key) = hash::from_base64(text.trim()).filter(|k| k.len() == 32) else {
                return Err(Error::other(format!("the key of {} in {shown} is not an Ed25519 public key in base64", quote(&name))));
            };
            approvers.insert(name, key);
        }
        ConfirmApproval { approval, approvers, now: self.now.clone() }.confirm(ctx, plan)
    }
}

impl Confirmer for Person {
    fn confirm(&self, ctx: &Ctx, plan: &Plan) -> Result<Answer> {
        let path = path(self.folder.as_deref())?;
        let s = Settings::read(&path)?;
        if !self.approval.is_empty() {
            return self.approved(ctx, plan, &path, s);
        }
        let program = s.program(&self.profile);
        if program.is_empty() {
            return ConfirmTerminal::default().confirm(ctx, plan);
        }
        let (name, home) = user()?;
        // The caller sets the variables of this process, and PATH alone can turn a no into a yes.
        let env = [("PATH", "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"), ("HOME", &home), ("USER", &name), ("LOGNAME", &name)];
        ConfirmProgram { path: program.into(), args: vec![], env: env.map(|(k, v)| (k.to_string(), v.to_string())).to_vec() }.confirm(ctx, plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_the_user_comes_from_the_system() {
        let home = user().unwrap().1;
        let file = path(None).unwrap();
        assert!(home.starts_with('/') && (file == Path::new(&home).join(".config/docket/settings.json") || file.starts_with("/etc/docket")), "{}", file.display());
    }

    #[test]
    fn an_empty_entry_asks_in_the_terminal() {
        let s = Settings::parse(br#"{"program": "/bin/no", "profiles": {"lab": {"program": "/bin/yes"}, "work": {}}}"#).unwrap();
        assert_eq!((s.program("lab"), s.program("work"), s.program("other")), ("/bin/yes", "", "/bin/no"));
        for bad in [r#"{"programm": "x"}"#, r#"{"profiles": {"lab": {"command": "x"}}}"#, r#"{"program": 1}"#, "[]", "{}{}", ""] {
            assert!(Settings::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
