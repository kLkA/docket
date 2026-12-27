//! What a module for a tracker implements.

use crate::issue::{Changelog, Comment, Issue, Issues, Item, Person, Value};
use crate::project::{CustomFields, Detail, Project, Projects};
use docket_base::{Account, Ctx, Error, Refusal, Result};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Values by the name of the field.
pub type Fields = BTreeMap<String, Value>;

/// One site with one account. A module implements it, and so many of the traits below as the tracker has abilities. It gives them with the
/// functions that return an `Option`, and the client refuses a call that needs a missing one.
///
/// A module reads, writes and translates errors. It has no plan, no rule and no question for a person, because the client has them. Every
/// error that a caller can act on is a [`Refusal`] with the name of the service. A write that may have landed is a refusal with
/// `OutcomeUnknown`.
///
/// The module `testing` of this crate has the tests that every module must pass, and a small example.
#[allow(unused_variables)]
pub trait Service: Send + Sync {
    /// Describes the service. It makes no call, and the answer does not change.
    fn info(&self) -> Info;
    /// Says whose token this is.
    fn account(&self, ctx: &Ctx) -> Result<Account>;
    /// Says what the account can do with an issue, or in a project when `key` is empty, or anywhere when both are empty. The abilities have
    /// the names in [`ABILITIES`]; one that is not there counts as unknown.
    fn rights(&self, ctx: &Ctx, project: &str, key: &str) -> Result<Rights>;
    /// Reads an issue with its links and with every field of [`Info::fields`]. An old key of an issue that moved can work; the answer has the
    /// key of today.
    fn issue(&self, ctx: &Ctx, key: &str) -> Result<Issue>;

    /// The address that every request goes to, and with it the token. A person sees it before the token goes there.
    fn endpoint(&self) -> String {
        String::new()
    }

    fn projects(&self) -> Option<&dyn ProjectReader> {
        None
    }
    fn searcher(&self) -> Option<&dyn Searcher> {
        None
    }
    fn comments(&self) -> Option<&dyn CommentReader> {
        None
    }
    fn commenter(&self) -> Option<&dyn Commenter> {
        None
    }
    fn editor(&self) -> Option<&dyn Editor> {
        None
    }
    fn mover(&self) -> Option<&dyn Mover> {
        None
    }
    fn creator(&self) -> Option<&dyn Creator> {
        None
    }
    fn linker(&self) -> Option<&dyn Linker> {
        None
    }
    fn attacher(&self) -> Option<&dyn Attacher> {
        None
    }
    fn historian(&self) -> Option<&dyn Historian> {
        None
    }
    fn finder(&self) -> Option<&dyn Finder> {
        None
    }
    fn project_creator(&self) -> Option<&dyn ProjectCreator> {
        None
    }
    fn project_editor(&self) -> Option<&dyn ProjectEditor> {
        None
    }
    fn project_remover(&self) -> Option<&dyn ProjectRemover> {
        None
    }
    fn status_editor(&self) -> Option<&dyn StatusEditor> {
        None
    }
    fn field_reader(&self) -> Option<&dyn FieldReader> {
        None
    }
    fn field_editor(&self) -> Option<&dyn FieldEditor> {
        None
    }

    /// Says if two texts mean the same, for a service that stores a text in another form, for example as HTML, so that it can come back with
    /// other signs. The client asks it about fields of the type text and about comments, when the texts differ.
    fn same_text(&self, a: &str, b: &str) -> bool {
        false
    }

    /// Refuses values that the service would not take, for fields with limits that [`Field`] does not say, such as a priority from 0 to 5.
    /// The client asks before it shows a plan, so it must make no request.
    fn check_values(&self, set: &Fields) -> Result<()> {
        Ok(())
    }
}

/// Reads the project out of a key, or says that the text is no key.
pub type KeyForm = fn(&str) -> Option<&str>;

/// Says if a text has the right form.
pub type TextForm = fn(&str) -> bool;

/// Describes a service.
#[derive(Clone)]
pub struct Info {
    /// The short name for programs, such as `memory`.
    pub name: &'static str,
    /// The name for a person.
    pub title: &'static str,
    /// The form of the key of an issue, with an example for a person.
    pub key: (KeyForm, &'static str),
    /// The form of the key of a project, and an example.
    pub project: (TextForm, &'static str),
    /// The form of a label, and an example.
    pub label: (TextForm, &'static str),
    /// The fields that a write can set. `title` and `description` are among them with these names.
    pub fields: Vec<Field>,
    /// An example of a search.
    pub query: &'static str,
    /// A short text that changes when the settings of the module change the meaning of a write, for example when a field gets another id. A
    /// plan works only with the settings that it was made with.
    pub settings: String,
    /// Says why an ability is missing, by its name in [`ABILITIES`] or `projects`, when the service itself does not have it. A person reads
    /// the text, for example "Memory keeps no history of an issue". An ability that only the module lacks is not here.
    pub lacks: Vec<(&'static str, &'static str)>,
}

/// The type of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Date,
    /// A name from a list of the service.
    Option,
    Person,
    /// The key of another issue.
    Issue,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Text, Kind::Number, Kind::Date, Kind::Option, Kind::Person, Kind::Issue];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::Date => "date",
            Kind::Option => "option",
            Kind::Person => "person",
            Kind::Issue => "issue",
        }
    }

    pub fn named(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// A field that a write can set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    /// The field can have several values. A write replaces all of them.
    pub many: bool,
    /// The field cannot be empty.
    pub needed: bool,
}

impl Field {
    pub fn new(name: &str, kind: Kind) -> Field {
        Field { name: name.into(), kind, many: false, needed: false }
    }

    pub fn many(mut self) -> Field {
        self.many = true;
        self
    }

    pub fn needed(mut self) -> Field {
        self.needed = true;
        self
    }
}

/// What an account can do.
#[derive(Clone, Debug, Default)]
pub struct Rights {
    /// The rights that the service told.
    pub granted: Vec<String>,
    /// Each one has `missing` with the names of the rights that the service uses.
    pub abilities: Vec<docket_base::Ability>,
}

/// The names in [`Rights`] and in the report of a check.
pub const ABILITIES: [&str; 17] = [
    "show",
    "search",
    "changelog",
    "create",
    "comment",
    "edit-comment",
    "set",
    "assign",
    "move",
    "link",
    "attach",
    "find-person",
    "create-project",
    "edit-project",
    "delete-project",
    "edit-statuses",
    "edit-fields",
];

/// Reads the projects that the account sees.
pub trait ProjectReader {
    /// Gives the projects with their access. Only [`ProjectReader::project`] has to fill the description and the details.
    fn list(&self, ctx: &Ctx) -> Result<Projects>;
    fn project(&self, ctx: &Ctx, project: &str) -> Result<Project>;
}

/// Finds issues.
pub trait Searcher {
    /// Takes a query in the language of the service.
    fn search(&self, ctx: &Ctx, query: &str, limit: usize) -> Result<Issues>;
}

/// Reads comments.
pub trait CommentReader {
    /// Gives the comments, the oldest first. A module can have a limit. Then it gives the last ones, and the second value says that older
    /// ones are missing.
    fn list(&self, ctx: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)>;
    /// Reads one comment of this issue. A comment of another issue is not found.
    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment>;
}

/// Writes comments. A service with it also has [`Service::comments`].
pub trait Commenter {
    /// Gives the id of the new comment.
    fn add(&self, ctx: &Ctx, key: &str, text: &str) -> Result<String>;
    /// Replaces the text. Who may see the comment stays the same.
    fn edit(&self, ctx: &Ctx, key: &str, id: &str, text: &str) -> Result<()>;
}

/// Changes fields and labels.
pub trait Editor {
    /// Makes the whole change in one call. An empty value clears a field. Labels that are not named stay.
    fn edit(&self, ctx: &Ctx, key: &str, set: &Fields, add: &[String], remove: &[String]) -> Result<()>;
}

/// Changes the status.
pub trait Mover {
    /// Gives the moves that the service offers to this account now.
    fn moves(&self, ctx: &Ctx, key: &str) -> Result<Vec<Move>>;
    /// Makes a move, and sets the fields that belong to it in the same call.
    fn make(&self, ctx: &Ctx, key: &str, to: &Move, set: &Fields) -> Result<()>;
}

/// Creates issues.
pub trait Creator {
    /// Gives the types of issues of a project. None at all says that the service has no types, and then a new issue has none.
    fn types(&self, ctx: &Ctx, project: &str) -> Result<Vec<IssueType>>;
    /// Gives the fields that a new issue must have, and for which the service has no value of its own.
    fn needs(&self, ctx: &Ctx, project: &str, kind: &IssueType) -> Result<Vec<Need>>;
    /// Makes the issue in one call and gives its key.
    fn create(&self, ctx: &Ctx, project: &str, kind: &IssueType, set: &Fields, labels: &[String]) -> Result<String>;
}

/// Links two issues.
pub trait Linker {
    /// Gives the texts of links. A link with two directions has two entries.
    fn relations(&self, ctx: &Ctx) -> Result<Vec<Relation>>;
    /// Makes "key relation other", as the first issue shows it.
    fn link(&self, ctx: &Ctx, key: &str, relation: &Relation, other: &str) -> Result<()>;
}

/// Adds files.
pub trait Attacher {
    /// The size in bytes of the largest file, or zero when the service names none.
    fn limit(&self, ctx: &Ctx) -> Result<u64>;
    /// Gives the id of the new attachment.
    fn attach(&self, ctx: &Ctx, key: &str, name: &str, data: &[u8]) -> Result<String>;
}

/// Reads the changes of an issue.
pub trait Historian {
    /// Gives the changes, the oldest first. A field of [`Info::fields`] has its name from there.
    fn history(&self, ctx: &Ctx, key: &str) -> Result<Changelog>;
}

/// The active people that fit a name. The notes say what an empty answer can mean.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct People {
    pub people: Vec<Person>,
    /// They say that several people match, or what an empty result can mean.
    pub notes: Vec<String>,
}

/// Finds persons.
pub trait Finder {
    /// Gives the active people whose name fits, as the service searches.
    fn find(&self, ctx: &Ctx, name: &str) -> Result<People>;
    /// Reads one person by the id.
    fn person(&self, ctx: &Ctx, id: &str) -> Result<Person>;
}

/// A project to create.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewProject {
    pub key: String,
    pub title: String,
    pub description: String,
    /// More values, with the names of [`ProjectCreator::options`].
    pub options: BTreeMap<String, String>,
}

/// A value that only some services need for a new project.
#[derive(Clone, Debug)]
pub struct ProjectOption {
    pub name: &'static str,
    pub help: &'static str,
    /// It is used when nobody gives a value.
    pub default: &'static str,
}

/// Creates projects.
pub trait ProjectCreator {
    fn options(&self) -> Vec<ProjectOption>;
    /// Makes the project in one request and gives its key.
    fn create(&self, ctx: &Ctx, p: &NewProject) -> Result<String>;
}

/// Changes the title and the description of a project.
pub trait ProjectEditor {
    /// Changes the values that are not None, and no other property.
    fn edit(&self, ctx: &Ctx, project: &str, title: Option<&str>, description: Option<&str>) -> Result<()>;
}

/// What a deletion takes away.
#[derive(Clone, Debug, Default)]
pub struct Loss {
    /// They are counted, such as "issues" and "214". They are a part of the plan, so a new issue makes it old.
    pub items: Vec<Detail>,
    /// Says how and until when a person can get it back. Empty means that the deletion is final.
    pub restore: String,
    /// More warnings.
    pub notes: Vec<String>,
}

/// Deletes projects.
pub trait ProjectRemover {
    /// Reads what the deletion takes away.
    fn loss(&self, ctx: &Ctx, project: &str) -> Result<Loss>;
    fn remove(&self, ctx: &Ctx, project: &str) -> Result<()>;
}

/// Changes the statuses of a project, for a service where they are the columns of a board.
pub trait StatusEditor {
    fn add(&self, ctx: &Ctx, project: &str, title: &str) -> Result<()>;
    fn rename(&self, ctx: &Ctx, project: &str, from: &str, to: &str) -> Result<()>;
}

/// Reads custom fields.
pub trait FieldReader {
    /// Gives the custom fields of a project, or all when `project` is empty.
    fn read(&self, ctx: &Ctx, project: &str) -> Result<CustomFields>;
}

/// Creates and deletes custom fields, and connects them with projects. A service with it also has [`Service::field_reader`].
pub trait FieldEditor {
    /// Makes a field and gives its id.
    fn create(&self, ctx: &Ctx, title: &str, kind: Kind, many: bool) -> Result<String>;
    /// Makes a field available in a project.
    fn attach(&self, ctx: &Ctx, project: &str, id: &str) -> Result<()>;
    /// Takes a field away from a project.
    fn detach(&self, ctx: &Ctx, project: &str, id: &str) -> Result<()>;
    /// Warns about what else changes with [`FieldEditor::attach`] and [`FieldEditor::detach`].
    fn notes(&self, ctx: &Ctx, project: &str, id: &str) -> Result<Vec<String>>;
    fn loss(&self, ctx: &Ctx, id: &str) -> Result<Loss>;
    fn remove(&self, ctx: &Ctx, id: &str) -> Result<()>;
}

/// A move to another status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Move {
    /// It belongs to the module. The client only gives it back.
    pub id: String,
    pub name: String,
    /// The status after the move.
    pub to: String,
    /// The service counts this status as the end of the work.
    pub done: bool,
    /// The fields that can be set with the move.
    pub takes: Vec<String>,
    /// The fields that must have a value for the move.
    pub needs: Vec<Need>,
}

/// A field that must have a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Need {
    /// The name in [`Info::fields`], or empty when the module has no name for it.
    pub name: String,
    /// The name that the service shows.
    pub label: String,
}

/// A type of issues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueType {
    pub id: String,
    pub name: String,
    /// An issue of this type needs a parent.
    pub child: bool,
}

/// The text of a link, such as "blocks".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    /// It belongs to the module, and it includes the direction.
    pub id: String,
    pub text: String,
}

impl Person {
    /// The person as a part of a value.
    pub fn item(&self) -> Item {
        Item { id: self.id.clone(), text: self.name.clone() }
    }
}

/// A refusal without a request, for a module that is open only for reading.
pub fn read_only(service: &str, tried: &str) -> Error {
    let r: Refusal = docket_base::refuse(docket_base::Code::RuleViolation, tried, "this program is open only for reading, so the write was not sent", "ask the person who made this setting");
    r.of(service).into()
}

/// A service that several threads can use.
pub type SharedService = Arc<dyn Service>;
