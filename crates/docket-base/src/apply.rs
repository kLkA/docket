use crate::confirm::Confirmer;
use crate::ctx::Ctx;
use crate::plan::{difference, now, Clock, Plan};
use crate::refusal::{refuse, Code, Error, Result};
use crate::report::Account;
use crate::time::Time;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Duration;

/// The part of a plan that only the client of the service knows.
pub trait Target {
    fn service(&self) -> &str;
    fn account(&self) -> &Account;
    /// Reads the state of the target again, with the same keys as [`Plan::basis`].
    fn basis(&mut self, ctx: &Ctx) -> Result<BTreeMap<String, String>>;
    /// Sends the write, and keeps the result. It gives a refusal with `OutcomeUnknown` when the write may have landed.
    fn write(&mut self, ctx: &Ctx) -> Result<()>;
}

/// Holds what decides if a write may run.
pub struct Guard<'a> {
    /// It is asked once for each plan. Its context ends with the plan. None means no.
    pub confirm: Option<&'a dyn Confirmer>,
    /// It remembers which plans ran.
    pub ledger: &'a dyn Ledger,
    /// Replaces the time in tests.
    pub now: Option<Clock>,
}

/// Runs a plan at most once. It refuses a plan that was changed, is too old, ran before, was made by another account, was not confirmed, or
/// whose target changed.
pub fn apply(ctx: &Ctx, p: &Plan, to: &mut dyn Target, g: &Guard) -> Result<()> {
    let service = to.service().to_string();
    run(ctx, p, to, g).map_err(|e| e.named(&service))
}

fn run(ctx: &Ctx, p: &Plan, to: &mut dyn Target, g: &Guard) -> Result<()> {
    p.verify(now(&g.now))?;
    let me = to.account();
    if p.service != to.service() || p.account.id != me.id || p.account.site != me.site {
        let cause = format!("the plan was made for {} as {}, and this is {} as {me}", p.service, p.account, to.service());
        return Err(refuse(Code::PlanUnusable, p.tried(), cause, "use the account of the plan, or make a new plan").into());
    }
    ran_before(g.ledger, p)?;
    let mut same = || {
        let d = difference(&p.basis, &to.basis(ctx)?);
        if !d.is_empty() {
            let cause = format!("the target changed after the plan was made: {d}");
            return Err(Error::from(refuse(Code::TargetChanged, p.tried(), cause, "read the target, then make a new plan")));
        }
        Ok(())
    };
    same()?;
    let Some(confirm) = g.confirm else {
        return Err(refuse(Code::NotConfirmed, p.tried(), "no confirmation is set up, and no answer is a no", "give a confirmer").into());
    };
    let answer = {
        // The time of a person does not count for the limit of the calls.
        let _pause = ctx.pause();
        // One second more, so that the plan is surely too old when the wait ends.
        let left = p.expires.add(1_000_000_000).since(now(&g.now)).max(0) as u64;
        confirm.confirm(&ctx.with_timeout(Duration::from_nanos(left)), p)
    };
    let answer = match answer {
        Ok(a) => a,
        Err(e) => {
            // The question ends with the plan, and then that is the cause.
            p.verify(now(&g.now))?;
            return Err(refuse(Code::NotConfirmed, p.tried(), format!("the confirmation did not give an answer: {e}"), "correct the confirmation, then apply the same plan again").into());
        }
    };
    if !answer.yes {
        let cause = if answer.reason.is_empty() { "the answer was no".into() } else { format!("the answer was no: {}", answer.reason) };
        return Err(refuse(Code::NotConfirmed, p.tried(), cause, "ask what must change, then make a new plan").into());
    }
    // The answer can come after hours.
    p.verify(now(&g.now))?;
    same()?;
    if !g.ledger.begin(&p.hash, p.expires)? {
        ran_before(g.ledger, p)?;
        return Err(Error::other("the plan was started before"));
    }
    match to.write(ctx) {
        Ok(()) => {
            // When this fails, the plan stays started, and it still cannot run again.
            let _ = g.ledger.settle(&p.hash, State::Done);
            Ok(())
        }
        Err(e) => {
            // Only a clear refusal of the service proves that nothing was written.
            let clear = e.code().is_some_and(|c| c != Code::OutcomeUnknown);
            let _ = g.ledger.settle(&p.hash, if clear { State::Free } else { State::Uncertain });
            Err(e)
        }
    }
}

pub(crate) fn ran_before(l: &dyn Ledger, p: &Plan) -> Result<()> {
    Err(match l.state(&p.hash)? {
        State::Free => return Ok(()),
        State::Done => refuse(Code::AlreadyApplied, p.tried(), "this plan was applied before, and a plan runs once", "make a new plan if you want the same write again"),
        State::Discarded => p.unusable("a person discarded this plan"),
        State::Started | State::Uncertain => {
            refuse(Code::OutcomeUnknown, p.tried(), "this plan was started before, and its result is not known", "read the target; make a new plan only if the write is not there")
        }
    }
    .into())
}

/// What a ledger knows about a plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Free,
    Started,
    Done,
    Uncertain,
    /// A person closed the plan, and it does not run.
    Discarded,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Free => "",
            State::Started => "started",
            State::Done => "done",
            State::Uncertain => "uncertain",
            State::Discarded => "discarded",
        }
    }
}

/// Remembers which plans ran. It may forget a plan that is done after the end of the plan. A plan that is started or uncertain must stay until
/// a person closes it.
pub trait Ledger: Send + Sync {
    fn state(&self, hash: &str) -> Result<State>;
    /// Marks a free plan as started, and says false when it is not free. `end` is when the plan stops working. Two calls at the same time must
    /// not both get true.
    fn begin(&self, hash: &str, end: Time) -> Result<bool>;
    fn settle(&self, hash: &str, s: State) -> Result<()>;
}

/// A ledger for one process.
#[derive(Default)]
pub struct MemoryLedger(Mutex<HashMap<String, State>>);

impl MemoryLedger {
    fn states(&self) -> std::sync::MutexGuard<'_, HashMap<String, State>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Ledger for MemoryLedger {
    fn state(&self, hash: &str) -> Result<State> {
        Ok(self.states().get(hash).copied().unwrap_or_default())
    }

    fn begin(&self, hash: &str, _: Time) -> Result<bool> {
        let mut states = self.states();
        let free = states.get(hash).copied().unwrap_or_default() == State::Free;
        if free {
            states.insert(hash.into(), State::Started);
        }
        Ok(free)
    }

    fn settle(&self, hash: &str, s: State) -> Result<()> {
        self.states().insert(hash.into(), s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confirm::Answer;
    use crate::files::tests::folder;
    use crate::plan::tests::{alice, clock, plan, NOON};
    use crate::store::Store;
    use crate::text::{HOUR, SECOND};
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct X {
        rev: Arc<Mutex<String>>,
        me: Account,
        writes: Arc<AtomicUsize>,
        error: RefCell<Option<Error>>,
    }

    impl Target for X {
        fn service(&self) -> &str {
            "s"
        }
        fn account(&self) -> &Account {
            &self.me
        }
        fn basis(&mut self, _: &Ctx) -> Result<BTreeMap<String, String>> {
            Ok([("rev".to_string(), self.rev.lock().unwrap().clone())].into())
        }
        fn write(&mut self, _: &Ctx) -> Result<()> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            self.error.take().map_or(Ok(()), Err)
        }
    }

    fn x() -> X {
        X { rev: Arc::new(Mutex::new("1".into())), me: alice(), writes: Arc::default(), error: RefCell::new(None) }
    }

    fn yes(_: &Ctx, _: &Plan) -> Result<Answer> {
        Ok(Answer::yes())
    }

    fn go(p: &Plan, x: &mut X, confirm: Option<&dyn Confirmer>, ledger: &dyn Ledger, at: Time) -> Option<Code> {
        apply(&Ctx::background(), p, x, &Guard { confirm, ledger, now: clock(at) }).err().map(|e| {
            let r = e.refusal().unwrap_or_else(|| panic!("no refusal: {e}"));
            assert!(r.service == "s" && !r.tried.is_empty() && !r.next.is_empty());
            r.code
        })
    }

    #[test]
    fn a_plan_runs_once() {
        for ledger in [&MemoryLedger::default() as &dyn Ledger, &Store::new(folder())] {
            let (p, mut x) = (plan(), x());
            assert_eq!(go(&p, &mut x, Some(&yes), ledger, NOON), None);
            assert_eq!(go(&p, &mut x, Some(&yes), ledger, NOON), Some(Code::AlreadyApplied));
            assert_eq!(x.writes.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn refused_before_the_write() {
        let no = |_: &Ctx, _: &Plan| Ok(Answer::no("wrong text"));
        let broken = |_: &Ctx, _: &Plan| Err(Error::other("broken"));
        type Change = fn(&mut Plan, &mut X);
        type Case<'a> = (&'static str, Code, Option<&'a dyn Confirmer>, Time, Change);
        let nothing: Change = |_, _| {};
        let cases: [Case; 9] = [
            ("changed text", Code::PlanUnusable, Some(&yes), NOON, |p, _| p.changes[0].to = "c".into()),
            ("changed payload", Code::PlanUnusable, Some(&yes), NOON, |p, _| p.payload = "{}".into()),
            ("too old", Code::PlanUnusable, Some(&yes), NOON.add(2 * HOUR), nothing),
            ("other account", Code::PlanUnusable, Some(&yes), NOON, |_, x| x.me.id = "u2".into()),
            ("other site", Code::PlanUnusable, Some(&yes), NOON, |_, x| x.me.site = "https://other.example".into()),
            ("target changed", Code::TargetChanged, Some(&yes), NOON, |_, x| *x.rev.lock().unwrap() = "2".into()),
            ("answer no", Code::NotConfirmed, Some(&no), NOON, nothing),
            ("broken confirmer", Code::NotConfirmed, Some(&broken), NOON, nothing),
            ("no confirmer", Code::NotConfirmed, None, NOON, nothing),
        ];
        for (name, code, confirm, at, change) in cases {
            let (mut p, mut x) = (plan(), x());
            change(&mut p, &mut x);
            assert_eq!(go(&p, &mut x, confirm, &MemoryLedger::default(), at), Some(code), "{name}");
            assert_eq!(x.writes.load(Ordering::SeqCst), 0, "{name}");
        }
    }

    #[test]
    fn what_changes_during_the_question() {
        let mut x = x();
        let rev = x.rev.clone();
        let slow = move |_: &Ctx, _: &Plan| {
            *rev.lock().unwrap() = "2".into();
            Ok(Answer::yes())
        };
        let guard = MemoryLedger::default();
        let e = apply(&Ctx::background(), &plan(), &mut x, &Guard { confirm: Some(&slow), ledger: &guard, now: clock(NOON) }).unwrap_err();
        assert!(e.cause().contains(r#"rev was "1" and is "2""#), "{e}");
        // The plan ends while the person thinks.
        for (answer, code) in [(Answer::yes(), Code::PlanUnusable), (Answer::no(""), Code::NotConfirmed)] {
            let time = Arc::new(Mutex::new(NOON));
            let (set, get) = (time.clone(), time.clone());
            let late = move |_: &Ctx, _: &Plan| {
                *set.lock().unwrap() = NOON.add(26 * HOUR);
                Ok(answer.clone())
            };
            let mut x = super::tests::x();
            let e = apply(&Ctx::background(), &plan(), &mut x, &Guard { confirm: Some(&late), ledger: &guard, now: Some(Arc::new(move || *get.lock().unwrap())) }).unwrap_err();
            assert_eq!((e.code(), x.writes.load(Ordering::SeqCst)), (Some(code), 0));
        }
    }

    #[test]
    fn the_question_ends_with_the_plan_and_not_with_the_limit() {
        let p = plan();
        let at = p.expires.add(-SECOND * 9 / 10);
        let patient = |ctx: &Ctx, _: &Plan| {
            let left = ctx.left().unwrap();
            assert!(left > Duration::from_millis(1800) && left < Duration::from_secs(2), "{left:?}");
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(ctx.end(), None);
            Ok(Answer::yes())
        };
        let ctx = Ctx::background().with_limit(Duration::from_millis(80));
        // The question is asked inside of the limit, and its time does not count.
        let ledger = MemoryLedger::default();
        let guard = Guard { confirm: Some(&patient), ledger: &ledger, now: clock(at) };
        let e = apply(&ctx, &p, &mut x(), &guard);
        assert!(e.is_ok() && ctx.end().is_none(), "{e:?}");
    }

    #[test]
    fn a_failed_write() {
        for (error, again) in [
            (refuse(Code::NoAccess, "t", "c", "n").into(), None),
            (refuse(Code::OutcomeUnknown, "t", "c", "n").into(), Some(Code::OutcomeUnknown)),
            (Error::other("other"), Some(Code::OutcomeUnknown)),
        ] {
            for ledger in [&MemoryLedger::default() as &dyn Ledger, &Store::new(folder())] {
                let (p, mut x) = (plan(), x());
                x.error = RefCell::new(Some(error.clone()));
                assert!(apply(&Ctx::background(), &p, &mut x, &Guard { confirm: Some(&yes), ledger, now: clock(NOON) }).is_err());
                assert_eq!(go(&p, &mut x, Some(&yes), ledger, NOON), again, "{error}");
            }
        }
    }

    #[test]
    fn two_at_the_same_time() {
        let (store, p, writes) = (Store::new(folder()), plan(), Arc::new(AtomicUsize::new(0)));
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    let mut x = X { writes: writes.clone(), ..x() };
                    let _ = apply(&Ctx::background(), &p, &mut x, &Guard { confirm: Some(&yes), ledger: &store, now: clock(NOON) });
                });
            }
        });
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }
}
