//! The commands for saved plans: apply, plans and discard.

use crate::call::{Command, Output};
use crate::commands::show;
use crate::flags::Kind;
use crate::work::Work;
use docket_base::json::{record, some, some_number, Value};
use docket_base::text::{duration, SECOND};
use docket_base::{line, Result, State, Time};

const EXAMPLE: &str = "4a92b0597e2eabd608c99c9ecd8f884f4a121890fd9f7a4d999d09500ae8c861";

pub fn commands() -> Vec<Command> {
    vec![
        Command::new("apply", "<hash>", (1, 1), "make the change of a plan, after a confirmation", |w| {
            let client = w.client()?;
            let plan = w.store()?.load(&w.c.args[0])?;
            Ok(Output::Written(Box::new(client.apply(&w.c.ctx, &plan)?)))
        })
        .example(EXAMPLE)
        .flag("approval", Kind::Text, "file with the signed approval of a person, - for standard input"),
        Command::new("plans", "", (0, 0), "list the saved plans that did not run, or whose result is not known", |w| show!(Plans::read(w)?)),
        Command::new("discard", "<hash>", (1, 1), "delete a saved plan, so that it does not run", |w| {
            let store = w.store()?;
            let hash = if w.c.flags.on("checked") { store.discard_checked(&w.c.args[0])? } else { store.discard(&w.c.args[0])? };
            Ok(Output::Shown { text: format!("discarded: {hash}\n"), json: record([("hash", Some(hash.into()))]) })
        })
        .example(EXAMPLE)
        .flag("checked", Kind::Bool, "a person looked at the target; needed when the plan was started or its result is not known"),
    ]
}

/// The saved plans, without the texts of their writes.
struct Plans(Vec<Line>);

struct Line {
    hash: String,
    /// It is ready, too_old, started, uncertain or damaged.
    state: &'static str,
    /// The values of the plan, when its file can be read.
    plan: Option<About>,
}

struct About {
    age: i64,
    expires: Time,
    action: String,
    target: String,
}

impl Plans {
    fn read(w: &Work) -> Result<Plans> {
        let now = w.c.env.plans.now.as_ref().map_or_else(Time::now, |now| now());
        let line = |x: docket_base::Saved| {
            let state = match (&x.plan, x.state) {
                (None, State::Free) => "damaged",
                (Some(p), State::Free) if now > p.expires => "too_old",
                (Some(_), State::Free) => "ready",
                (_, state) => state.name(),
            };
            Line { hash: x.hash, state, plan: x.plan.map(|p| About { age: now.since(p.created) / SECOND, expires: p.expires, action: p.action, target: p.target }) }
        };
        Ok(Plans(w.store()?.list()?.into_iter().map(line).collect()))
    }

    fn to_json(&self) -> Value {
        let line = |l: &Line| {
            let p = l.plan.as_ref();
            record([
                ("hash", Some((&l.hash).into())),
                ("state", Some(l.state.into())),
                ("age_seconds", p.and_then(|p| some_number(p.age))),
                ("expires", p.map(|p| p.expires.exact().into())),
                ("action", p.and_then(|p| some(&p.action))),
                ("target", p.and_then(|p| some(&p.target))),
            ])
        };
        record([("plans", Some(self.0.iter().map(line).collect()))])
    }

    fn text(&self) -> String {
        if self.0.is_empty() {
            return "no plans\n".into();
        }
        let row = |l: &Line| {
            let about = match &l.plan {
                None => "the file of the plan cannot be read".into(),
                Some(p) => format!("made {} ago  {}: {}", duration(p.age * SECOND), line(&p.action), line(&p.target)),
            };
            format!("{:.12}  {:<9}  {about}\n", l.hash, l.state)
        };
        self.0.iter().map(row).collect()
    }
}
