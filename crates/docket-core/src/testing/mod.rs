//! Helps to write a module. [`contract`] has the tests that every module must pass, and [`Memory`] is a small service to read and to copy
//! from.

mod contract;
mod memory;

pub use contract::{client, contract};
pub use memory::Memory;

use crate::client::Set;
use crate::service::SharedService;

/// Changes a field of an issue: key, field, value.
pub type Change = Box<dyn Fn(&str, &str, &str)>;

/// A service in a known state, mostly the module with a fake server. The names in it are the ones of the service. An empty name skips the
/// tests that need it.
pub struct Fixture {
    /// An account with every right.
    pub service: SharedService,
    /// The same data for an account that may only read.
    pub reader: SharedService,
    /// The same data for an account that does not see the issues.
    pub guest: SharedService,
    /// Two issues that are not linked.
    pub issue: &'static str,
    pub other: &'static str,
    /// A key that no issue has.
    pub missing: &'static str,
    /// It holds the issues, and a new issue of the type `kind` needs only a title there.
    pub project: &'static str,
    pub kind: &'static str,
    /// A new issue can be made without a type, for a service without types.
    pub creates: bool,
    /// A key that no project has.
    pub new_project: &'static str,
    /// The name of a status that `issue` can go to with the values in `move_set`.
    pub to: &'static str,
    pub move_set: Set,
    /// A text of a link, and the text that the other issue then shows.
    pub relation: &'static str,
    pub back: &'static str,
    /// The ids of comments of `issue`: one of the account of `service`, and one of another person.
    pub own_comment: &'static str,
    pub other_comment: &'static str,
    /// An account id that `issue` is not assigned to.
    pub person: &'static str,
    /// The start of the name of two people.
    pub several: &'static str,
    /// Finds `issue`.
    pub query: &'static str,
    /// Counts the requests that change something, best where they leave the module.
    pub writes: Box<dyn Fn() -> usize>,
    /// The number of requests after the first one, for a plan by its name (such as "create") that needs several.
    pub more: Vec<(&'static str, usize)>,
    /// Makes the service take each write and do nothing.
    pub drop: Box<dyn Fn()>,
    /// Makes the service do each write and lose the answer; see `docket_base::http::LoseAnswers`.
    pub lose: Box<dyn Fn()>,
    /// Changes title or status of an issue (key, field, value), as another person would do.
    pub change: Change,
    /// The token. No result and no refusal may show it.
    pub secret: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn memory() {
        contract(&|| {
            let m = Memory::new();
            let (writes, drop, lose, change) = (m.clone(), m.clone(), m.clone(), m.clone());
            Fixture {
                reader: Arc::new(m.of("ben")),
                guest: Arc::new(m.of("guest")),
                service: Arc::new(m),
                issue: "garden#1",
                other: "garden#2",
                missing: "garden#99",
                project: "garden",
                kind: "task",
                creates: false,
                new_project: "orchard",
                to: "closed",
                move_set: Set::from([("reason".into(), vec!["done".into()])]),
                relation: "comes before",
                back: "comes after",
                own_comment: "2",
                other_comment: "1",
                person: "ben",
                several: "ben",
                query: "roses",
                writes: Box::new(move || writes.writes()),
                more: vec![],
                drop: Box::new(move || drop.drop_writes()),
                lose: Box::new(move || lose.lose_answers()),
                change: Box::new(move |k, f, v| change.change(k, f, v)),
                secret: String::new(),
            }
        });
    }
}
