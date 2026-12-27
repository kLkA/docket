use crate::apply::{ran_before, Ledger, State};
use crate::files;
use crate::json;
use crate::plan::{short, Plan};
use crate::refusal::{refuse, Code, Error, Result};
use crate::text::HOUR;
use crate::time::Time;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Keeps plans and their states as files in one folder, so that a later process can apply a plan. It is a [`Ledger`]. Only the owner can read
/// the files.
///
/// The file of a plan holds the text of the write. It is deleted after a success. [`Store::save`] deletes what is of no more use an hour after
/// the end of a plan: a plan that never ran, and the note that a plan is done. A plan that was started, or whose result is not known, stays
/// until [`Store::discard`].
#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
}

const PLAN_END: &str = ".plan.json";
const STATE_END: &str = ".state";
/// How long a file stays after the end of its plan, so that an apply in that time can say that the plan is too old.
const KEEP: i64 = HOUR;
/// The start of the name of a file that is not complete yet.
const TEMP_START: &str = "tmp-";

/// A plan in a [`Store`].
#[derive(Clone, Debug)]
pub struct Saved {
    pub hash: String,
    pub state: State,
    /// None when its file is missing or damaged.
    pub plan: Option<Plan>,
}

fn is_hash(s: &str) -> bool {
    (12..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A plan of which only the hash is known.
fn unknown(hash: &str) -> Plan {
    Plan { hash: hash.into(), action: "write".into(), expires: Time::ZERO, ..Plan::default() }
}

fn old(end: Time) -> bool {
    !end.is_zero() && Time::now().since(end) > KEEP
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    fn plan_file(&self, hash: &str) -> PathBuf {
        self.dir.join(format!("{hash}{PLAN_END}"))
    }

    fn state_file(&self, hash: &str) -> PathBuf {
        self.dir.join(format!("{hash}{STATE_END}"))
    }

    /// Writes a plan and deletes the old files.
    pub fn save(&self, p: &Plan) -> Result<()> {
        files::make_folder(&self.dir)?;
        self.clean()?;
        self.replace(&self.plan_file(&p.hash), &json::indent(&p.to_json().encode()))
    }

    fn clean(&self) -> Result<()> {
        for f in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let left = f.file_name().to_string_lossy().starts_with(TEMP_START);
            if left && f.metadata().and_then(|m| m.modified()).is_ok_and(|t| old(t.into())) {
                let _ = fs::remove_file(f.path());
            }
        }
        for h in self.hashes("")? {
            match self.read(&h) {
                Ok((State::Free, _)) => {
                    if self.text(&h).is_some_and(|p| old(p.expires)) {
                        let _ = fs::remove_file(self.plan_file(&h));
                    }
                }
                // The plan itself is too old to run, so nobody needs the note.
                Ok((State::Done | State::Discarded, end)) if old(end) => {
                    let _ = fs::remove_file(self.state_file(&h));
                    let _ = fs::remove_file(self.plan_file(&h));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The plans that have a file, with a hash that starts with the prefix, in the order of the names.
    fn hashes(&self, prefix: &str) -> Result<Vec<String>> {
        let all = match fs::read_dir(&self.dir) {
            Ok(all) => all,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(files::fault("open", &self.dir, &e)),
        };
        let mut out: Vec<String> = all
            .flatten()
            .filter_map(|f| {
                let name = f.file_name().into_string().ok()?;
                let hash = name.strip_suffix(PLAN_END).or_else(|| name.strip_suffix(STATE_END))?;
                (hash.starts_with(prefix) && is_hash(hash)).then(|| hash.to_string())
            })
            .collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// Reads the file of a plan. It gives None when there is none or when it is damaged.
    fn text(&self, hash: &str) -> Option<Plan> {
        let raw = fs::read_to_string(self.plan_file(hash)).ok()?;
        Plan::from_json(&raw).ok().filter(|p| p.hash == hash)
    }

    /// The only hash that starts with these characters.
    fn find(&self, tried: &str, hash: &str) -> Result<String> {
        if !is_hash(hash) {
            return Err(refuse(Code::InvalidInput, tried, "this is not the hash of a plan", "give the hash that the plan printed, or its first 12 or more characters").into());
        }
        let mut found = self.hashes(hash)?;
        let cause = match found.len() {
            1 => return Ok(found.remove(0)),
            0 => "there is no such plan here; it was never made, it was made in another state folder, or it was deleted because of its age",
            _ => "more than one plan starts with these characters",
        };
        Err(refuse(Code::PlanUnusable, tried, cause, "make a new plan, or give the full hash").into())
    }

    /// Reads a plan by its hash or by the first 12 or more characters of it.
    pub fn load(&self, hash: &str) -> Result<Plan> {
        let tried = format!("find the plan {hash}");
        let hash = self.find(&tried, hash)?;
        if let Some(p) = self.text(&hash) {
            return Ok(p);
        }
        ran_before(self, &unknown(&hash))?;
        Err(refuse(Code::PlanUnusable, tried, "the file of the plan is damaged", "make a new plan").into())
    }

    /// The plans that did not run and those with an unknown result, the oldest first. A plan that is done or discarded is not in it.
    pub fn list(&self) -> Result<Vec<Saved>> {
        let mut out = vec![];
        for hash in self.hashes("")? {
            let (state, _) = self.read(&hash)?;
            if !matches!(state, State::Done | State::Discarded) {
                let plan = self.text(&hash);
                out.push(Saved { hash, state, plan });
            }
        }
        out.sort_by_key(|x| x.plan.as_ref().map_or(Time::ZERO, |p| p.created));
        Ok(out)
    }

    /// Closes a plan that did not run: its text is deleted, and it never runs from this folder. It returns the whole hash. A plan that was
    /// started, or whose result is not known, is refused; see [`Store::discard_checked`].
    pub fn discard(&self, hash: &str) -> Result<String> {
        self.close(hash, false)
    }

    /// [`Store::discard`] also for a plan that was started or whose result is not known. Call it only after a person looked at the target.
    pub fn discard_checked(&self, hash: &str) -> Result<String> {
        self.close(hash, true)
    }

    fn close(&self, hash: &str, checked: bool) -> Result<String> {
        let hash = self.find(&format!("discard the plan {hash}"), hash)?;
        let p = self.text(&hash).unwrap_or_else(|| unknown(&hash));
        // The state appears in one step, so only one of an apply and a discard at the same time goes on, and a crash does not leave the plan as
        // started.
        if self.create(&self.state_file(&hash), &state_text(State::Discarded, p.expires))? {
            self.forget(&hash)?;
            return Ok(hash);
        }
        match self.read(&hash)?.0 {
            State::Done => ran_before(self, &p)?,
            State::Discarded => {}
            _ if !checked => {
                let tried = format!("discard the plan {}", short(&hash));
                return Err(refuse(
                    Code::OutcomeUnknown,
                    tried,
                    "this plan was started before, and its result is not known",
                    "read the target; then discard the plan with the word that you checked it",
                )
                .into());
            }
            _ => {}
        }
        self.settle(&hash, State::Discarded)?;
        Ok(hash)
    }

    /// Deletes the text of a plan.
    fn forget(&self, hash: &str) -> Result<()> {
        let file = self.plan_file(hash);
        match fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(files::fault("remove", &file, &e)),
            _ => Ok(()),
        }
    }

    /// The state and the end of a plan. The end is zero when the file does not hold it.
    fn read(&self, hash: &str) -> Result<(State, Time)> {
        let Some(raw) = files::read_if_there(self.state_file(hash))? else { return Ok((State::Free, Time::ZERO)) };
        let raw = String::from_utf8_lossy(&raw);
        let (word, end) = raw.split_once(' ').unwrap_or((&raw, ""));
        // Every other word, also none after a crash, means started.
        let state = [State::Done, State::Uncertain, State::Discarded].into_iter().find(|s| s.name() == word).unwrap_or(State::Started);
        Ok((state, Time::parse(end).unwrap_or(Time::ZERO)))
    }

    /// Makes a file that must not exist, and says false when it does. The file appears with its whole text.
    fn create(&self, path: &Path, text: &str) -> Result<bool> {
        let temp = files::write_temp(&self.dir, TEMP_START, text.as_bytes(), false)?;
        let linked = fs::hard_link(&temp, path);
        let _ = fs::remove_file(&temp);
        match linked {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
            // Some file systems have no links. There a crash can leave an empty file, and that means started.
            Err(_) => {}
        }
        match files::create_new(path) {
            Ok(mut f) => f.write_all(text.as_bytes()).map(|()| true).map_err(|e| files::fault("write", path, &e)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(files::fault("open", path, &e)),
        }
    }

    /// Writes a file in one step.
    fn replace(&self, path: &Path, text: &str) -> Result<()> {
        let temp = files::write_temp(&self.dir, TEMP_START, text.as_bytes(), false)?;
        fs::rename(&temp, path).map_err(|e| {
            let _ = fs::remove_file(&temp);
            files::fault("rename", path, &e)
        })
    }
}

fn state_text(s: State, end: Time) -> String {
    if end.is_zero() {
        s.name().into()
    } else {
        format!("{} {}", s.name(), end.rfc3339())
    }
}

impl Ledger for Store {
    fn state(&self, hash: &str) -> Result<State> {
        Ok(self.read(hash)?.0)
    }

    fn begin(&self, hash: &str, end: Time) -> Result<bool> {
        self.create(&self.state_file(hash), &state_text(State::Started, end)).map_err(|e| Error::Other(format!("mark the plan as started: {e}")))
    }

    fn settle(&self, hash: &str, s: State) -> Result<()> {
        let file = self.state_file(hash);
        if s == State::Free {
            return fs::remove_file(&file).map_err(|e| files::fault("remove", &file, &e));
        }
        let (_, end) = self.read(hash)?;
        self.replace(&file, &state_text(s, end))?;
        if matches!(s, State::Done | State::Discarded) {
            self.forget(hash)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::folder;
    use crate::json::Value;
    use crate::plan::tests::draft;
    use crate::plan::PlanOptions;
    use crate::text::MINUTE;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    fn saved(s: &Store, age: i64, life: i64) -> Plan {
        let p = draft().seal(&PlanOptions { now: Some(Arc::new(move || Time::now().add(-age))), life, nonce: None }, &Value::Null).unwrap();
        s.save(&p).unwrap();
        p
    }

    #[test]
    fn a_plan_in_a_file() {
        let s = Store::new(folder().join("plans"));
        assert!(s.list().unwrap().is_empty());
        let p = saved(&s, 0, 0);
        assert_eq!(s.load(&p.hash[..12]).unwrap(), p);
        assert_eq!(fs::metadata(s.plan_file(&p.hash)).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&s.dir).unwrap().permissions().mode() & 0o777, 0o700);
        for (hash, code) in [("../../../etc", Code::InvalidInput), ("abc", Code::InvalidInput), (&"0".repeat(64), Code::PlanUnusable)] {
            assert_eq!(s.load(hash).unwrap_err().code(), Some(code));
        }
        assert!(s.begin(&p.hash, p.expires).unwrap() && !s.begin(&p.hash, p.expires).unwrap());
        s.settle(&p.hash, State::Done).unwrap();
        assert!(!s.plan_file(&p.hash).exists());
        assert_eq!(s.load(&p.hash).unwrap_err().code(), Some(Code::AlreadyApplied));
        let p = saved(&s, 0, 0);
        fs::write(s.plan_file(&p.hash), "{").unwrap();
        assert_eq!(s.load(&p.hash).unwrap_err().code(), Some(Code::PlanUnusable));
        assert!(s.list().unwrap()[0].plan.is_none());
    }

    #[test]
    fn only_what_is_finished_goes_away() {
        let s = Store::new(folder());
        let day = 24 * HOUR;
        let cases = [
            ("old done", day, State::Done, false, false),
            ("old discarded", day, State::Discarded, false, false),
            ("new done", 0, State::Done, false, true),
            ("just ended", 90 * MINUTE, State::Done, false, true),
            ("old uncertain", day, State::Uncertain, true, true),
            ("old started", day, State::Started, true, true),
            ("old free", day, State::Free, false, false),
            ("free, just ended", 90 * MINUTE, State::Free, true, false),
        ];
        let plans: Vec<_> = cases
            .iter()
            .map(|(_, age, state, ..)| {
                let p = saved(&s, *age, 0);
                if *state != State::Free {
                    assert!(s.begin(&p.hash, p.expires).unwrap());
                }
                if !matches!(state, State::Free | State::Started) {
                    s.settle(&p.hash, *state).unwrap();
                }
                p
            })
            .collect();
        let long = saved(&s, 10 * HOUR, 12 * HOUR);
        for ((name, _, _, text, note), p) in cases.iter().zip(&plans) {
            assert_eq!((s.plan_file(&p.hash).exists(), s.state_file(&p.hash).exists()), (*text, *note), "{name}");
        }
        assert!(s.load(&long.hash).is_ok());
        assert!(!fs::read_dir(&s.dir).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with(TEMP_START)));
    }

    #[test]
    fn a_person_closes_a_plan() {
        let s = Store::new(folder());
        let p = saved(&s, 0, 0);
        assert_eq!(s.discard(&p.hash[..20]).unwrap(), p.hash);
        assert!(!s.plan_file(&p.hash).exists() && s.list().unwrap().is_empty());
        assert_eq!(s.discard(&p.hash).unwrap(), p.hash);
        assert!(s.load(&p.hash).unwrap_err().cause().contains("discarded"));
        let p = saved(&s, 0, 0);
        assert!(s.begin(&p.hash, p.expires).unwrap());
        assert_eq!(s.discard(&p.hash).unwrap_err().code(), Some(Code::OutcomeUnknown));
        s.discard_checked(&p.hash).unwrap();
        let p = saved(&s, 0, 0);
        assert!(s.begin(&p.hash, p.expires).unwrap());
        s.settle(&p.hash, State::Done).unwrap();
        assert_eq!(s.discard_checked(&p.hash).unwrap_err().code(), Some(Code::AlreadyApplied));
        // An empty state is a crash in the middle of a write.
        let p = saved(&s, 0, 0);
        fs::write(s.state_file(&p.hash), "").unwrap();
        assert_eq!(s.state(&p.hash).unwrap(), State::Started);
    }
}
