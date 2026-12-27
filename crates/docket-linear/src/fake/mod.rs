//! A fake of the parts of the API of Linear that the module calls. It holds an invented workspace, keeps changes in memory, and needs no
//! network.
//!
//! The answers follow the public documentation and the public schema of Linear. They were never compared with the real service. The fake
//! checks each request against a part of the schema, so a wrong name of a field is an error here too.
//!
//! The token chooses the account: [`token`] turns the name of an account into its token.

mod graphql;

use crate::Config;
use docket_base::http::{Fake, Handler, Response, Wire};
use docket_base::json::{map, Value as Json};
use docket_base::static_token;
use docket_base::text::{lower, number};
use graphql::Field;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// The accounts of the fake, the one with every right first.
///
/// - `linear-reader` has a key that may only read
/// - `linear-guest` sees no team
/// - `linear-member` may write and is no admin
/// - `linear-unnamed` has a key with full access, and nobody named its permissions
/// - `linear-expired` has a key that Linear does not accept
/// - `linear-busy` gets the answer that there were too many calls
pub const ACCOUNTS: &[&str] = &["linear", "linear-reader", "linear-guest", "linear-member", "linear-unnamed", "linear-expired", "linear-busy"];

/// The address of the invented workspace.
pub const ADDRESS: &str = "https://linear.app/demo";
/// The address of the fake. No such server exists.
pub const API_URL: &str = "https://api.linear.example";
/// The server that takes the files.
pub const STORAGE: &str = "https://storage.linear.example";
/// A secret part of the address for a file.
pub const SIGNATURE: &str = "invented-signature";

/// The token of an account.
pub fn token(account: &str) -> String {
    format!("demo_key_{account}")
}

/// The id of an object by its number. Ana is 1, Ben 2 and Benita 3, and the two comments are 41 and 42.
pub fn id(n: usize) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

/// What the fake got.
#[derive(Clone, Debug)]
pub struct Got {
    /// The name of the operation, or `PUT` for a file.
    pub name: String,
    pub authorization: String,
    /// The points that the query costs.
    pub cost: f64,
}

/// The fake. A clone is the same fake.
#[derive(Clone)]
pub struct Server(Arc<Mutex<World>>);

struct World {
    people: Vec<Json>,
    teams: Vec<Team>,
    issues: Vec<Issue>,
    labels: Vec<Json>,
    /// Source, type and target.
    links: Vec<[String; 3]>,
    uploads: BTreeMap<String, String>,
    got: Vec<Got>,
    writes: usize,
    last: usize,
    drop: bool,
    page: usize,
    answer: Option<(String, Response)>,
}

struct Team {
    values: Json,
    states: Vec<Json>,
    /// The membership of Ana.
    member: Json,
}

#[derive(Default)]
struct Issue {
    values: Json,
    number: usize,
    state: String,
    assignee: Json,
    /// The place of a person in the list.
    creator: usize,
    /// The key of another issue.
    parent: String,
    project: Json,
    labels: Vec<String>,
    comments: Vec<Json>,
    history: Vec<Json>,
    files: BTreeMap<String, String>,
}

impl Issue {
    fn key(&self) -> String {
        format!("GARDEN-{}", self.number)
    }
}

/// An object of the workspace. Its fields are read when a request selects them.
#[derive(Clone)]
enum Node {
    Plain(Json),
    /// Places in the lists.
    Team(usize),
    Issue(usize),
    List(Vec<Node>),
    /// A plain object with more fields.
    With(Json, Vec<(&'static str, Node)>),
}

const NULL: Node = Node::Plain(Json::Null);

fn plain(all: &[Json]) -> Vec<Node> {
    all.iter().cloned().map(Node::Plain).collect()
}

fn by_id<'a>(all: &'a [Json], id: &Json) -> Option<&'a Json> {
    all.iter().find(|o| o.get("id") == id)
}

fn found(all: &[Json], id: &Json) -> Node {
    by_id(all, id).cloned().map_or(NULL, Node::Plain)
}

/// An error in the list "errors". The documentation does not say more about its extensions than the code RATELIMITED.
fn problem(path: &str, kind: &str, code: &str, text: &str) -> Json {
    let more = map([("type", kind.into()), ("code", code.into()), ("userError", (kind == "invalid input").into()), ("userPresentableMessage", text.into())]);
    let mut out = map([("message", text.into()), ("extensions", more)]);
    if !path.is_empty() {
        out.set("path", [path].into_iter().collect());
    }
    out
}

fn missing(field: &str, what: &str) -> Json {
    problem(field, "invalid input", "INPUT_ERROR", &format!("Entity not found: {what}"))
}

fn refused(status: u16, problem: Json) -> Response {
    Response::of(status, &map([("errors", [problem].into_iter().collect())]))
}

fn person(n: usize, name: &str, display: &str, admin: bool) -> Json {
    map([
        ("id", id(n).into()),
        ("name", name.into()),
        ("displayName", display.into()),
        ("email", format!("{display}@demo.example").into()),
        ("active", true.into()),
        ("admin", admin.into()),
        ("owner", false.into()),
        ("guest", false.into()),
        ("app", false.into()),
        ("url", format!("{ADDRESS}/profiles/{display}").into()),
    ])
}

fn state(n: usize, name: &str, kind: &str, position: usize) -> Json {
    map([("id", id(n).into()), ("name", name.into()), ("type", kind.into()), ("position", position.into()), ("color", "#95a2b3".into())])
}

fn label(n: usize, name: &str, group: bool, team: Json) -> Json {
    map([("id", id(n).into()), ("name", name.into()), ("isGroup", group.into()), ("team", team)])
}

fn spring() -> Json {
    map([("id", id(71).into()), ("name", "Spring planting".into()), ("slugId", "spring".into())])
}

fn team(n: usize, key: Json, name: Json, description: Json, retired: Json, priority: bool) -> Json {
    map([("id", id(n).into()), ("key", key), ("name", name), ("description", description), ("retiredAt", retired), ("requirePriorityToLeaveTriage", priority.into())])
}

fn member(n: usize) -> Json {
    map([("id", id(n).into()), ("owner", true.into())])
}

fn change<const N: usize>(n: usize, by: &Json, more: [(&str, Json); N]) -> Json {
    let mut out = map([("id", id(n).into()), ("createdAt", format!("2030-01-01T{:02}:00:00Z", n - 80).into()), ("actor", by.clone())]);
    for (k, v) in more {
        out.set(k, v);
    }
    out
}

fn relation(code: &str) -> Json {
    map([("type", code.into()), ("identifier", "GARDEN-2".into())])
}

impl World {
    /// The invented team GARDEN with two issues, and a team that is retired.
    fn new() -> World {
        let garden = team(7, "GARDEN".into(), "Garden".into(), "Everything for the garden.".into(), Json::Null, true);
        // The order here is not the one of the board, because the API promises none.
        let states = vec![
            state(54, "Done", "completed", 0),
            state(52, "In Progress", "started", 1),
            state(53, "In Review", "started", 2),
            state(51, "Todo", "unstarted", 0),
            state(50, "Triage", "triage", 0),
            state(55, "Canceled", "canceled", 0),
        ];
        let kitchen = team(8, "KITCHEN".into(), "Kitchen".into(), Json::Null, "2029-12-01T08:00:00Z".into(), false);
        let mut w = World {
            people: vec![person(1, "Ana Demo", "ana", true), person(2, "Ben Demo", "ben", false), person(3, "Benita Demo", "benita", false)],
            labels: vec![label(61, "needs docs", false, Json::Null), label(62, "leak", false, garden.clone()), label(63, "area", true, Json::Null)],
            teams: vec![Team { values: garden, states, member: member(81) }, Team { values: kitchen, states: vec![state(60, "Todo", "unstarted", 0)], member: Json::Null }],
            issues: vec![],
            links: vec![],
            uploads: BTreeMap::new(),
            got: vec![],
            writes: 0,
            last: 900,
            drop: false,
            page: 0,
            answer: None,
        };
        w.add("The hose leaks", id(52));
        w.add("Plant the beans", id(51));
        let comments = vec![w.comment(41, 1, "I saw it too.", "2030-01-02T09:00:00Z"), w.comment(42, 0, "A new ring is on the way.", "2030-01-02T09:30:00Z")];
        let states = &w.teams[0].states;
        let history = vec![
            change(91, &w.people[1], [("fromState", states[3].clone()), ("toState", states[1].clone()), ("toAssignee", w.people[0].clone())]),
            change(
                92,
                &Json::Null,
                [
                    ("botActor", map([("name", "Rain bot".into())])),
                    ("fromPriority", 0.into()),
                    ("toPriority", 2.into()),
                    ("addedLabels", Json::Array(vec![w.labels[0].clone()])),
                    ("updatedDescription", true.into()),
                ],
            ),
            change(93, &w.people[0], [("relationChanges", ["ax", "rx", "br"].map(relation).into_iter().collect()), ("toEstimate", 3.into()), ("toDueDate", "2030-02-01".into())]),
        ];
        let hose = &mut w.issues[0];
        hose.values.set("description", "Water runs out at the tap.".into());
        hose.values.set("priority", 2.into());
        (hose.assignee, hose.creator, hose.labels, hose.comments, hose.history) = (id(1).into(), 1, vec![id(61)], comments, history);
        w
    }

    fn next(&mut self) -> usize {
        self.last += 1;
        self.last
    }

    /// Makes an issue of Ana and gives its place.
    fn add(&mut self, title: &str, state: String) -> usize {
        let number = self.issues.len() + 1;
        let values = map([
            ("id", id(100 + number).into()),
            ("title", title.into()),
            ("description", Json::Null),
            ("priority", 0.into()),
            ("estimate", Json::Null),
            ("dueDate", Json::Null),
            ("createdAt", "2030-01-01T08:00:00Z".into()),
            ("updatedAt", "2030-01-02T10:00:00Z".into()),
            ("archivedAt", Json::Null),
        ]);
        self.issues.push(Issue { values, number, state, ..Issue::default() });
        number - 1
    }

    fn comment(&self, n: usize, by: usize, text: &str, at: &str) -> Json {
        map([
            ("id", id(n).into()),
            ("body", text.into()),
            ("url", format!("{ADDRESS}/issue/GARDEN-1#comment-{n}").into()),
            ("createdAt", at.into()),
            ("user", self.people[by].clone()),
            ("botActor", Json::Null),
            ("externalUser", Json::Null),
        ])
    }

    /// The place of an issue by its key or its id.
    fn find(&self, id: &str) -> Option<usize> {
        self.issues.iter().position(|i| i.key() == id || i.values.get("id").text() == id)
    }

    fn team(&self, id: &Json) -> Option<usize> {
        self.teams.iter().position(|t| t.values.get("id") == id)
    }

    /// Reads a field of an object. `me` is the place of the person who asks.
    fn field(&self, on: &Node, name: &str, args: &Json, me: usize) -> Node {
        match on {
            Node::List(_) => NULL,
            Node::Plain(v) => Node::Plain(v.get(name).clone()),
            Node::With(v, more) => more.iter().find(|(n, _)| *n == name).map_or_else(|| Node::Plain(v.get(name).clone()), |(_, n)| n.clone()),
            Node::Team(n) => {
                let t = &self.teams[*n];
                let garden = t.values.get("key").text() == "GARDEN";
                match name {
                    "states" => self.connection(plain(&t.states), args, me),
                    "projects" => self.connection(if garden { vec![Node::Plain(spring())] } else { vec![] }, args, me),
                    "issueCount" => Node::Plain(if garden { self.issues.len() } else { 0 }.into()),
                    "viewerMembership" => Node::Plain(if me == 0 { t.member.clone() } else { Json::Null }),
                    _ => Node::Plain(t.values.get(name).clone()),
                }
            }
            Node::Issue(n) => {
                let i = &self.issues[*n];
                let newest = |all: &[Json]| self.connection(plain(all).into_iter().rev().collect(), args, me);
                match name {
                    "identifier" => Node::Plain(i.key().into()),
                    "number" => Node::Plain(i.number.into()),
                    "url" => Node::Plain(format!("{ADDRESS}/issue/{}", i.key()).into()),
                    "state" => found(&self.teams[0].states, &(&i.state).into()),
                    "team" => Node::Team(0),
                    "assignee" => found(&self.people, &i.assignee),
                    "creator" => Node::Plain(self.people[i.creator].clone()),
                    "parent" => self.find(&i.parent).map_or(NULL, Node::Issue),
                    "project" => found(&[spring()], &i.project),
                    "labels" => self.connection(i.labels.iter().map(|l| found(&self.labels, &l.into())).collect(), args, me),
                    "relations" => self.connection(self.links_of(i, 0), args, me),
                    "inverseRelations" => self.connection(self.links_of(i, 2), args, me),
                    "comments" => newest(&i.comments),
                    "history" => newest(&i.history),
                    _ => Node::Plain(i.values.get(name).clone()),
                }
            }
        }
    }

    /// The links that have an issue at one end.
    fn links_of(&self, i: &Issue, end: usize) -> Vec<Node> {
        let issue = |id: &str| self.find(id).map_or(NULL, Node::Issue);
        let all = self.links.iter().enumerate().filter(|(_, l)| l[end] == i.values.get("id").text());
        all.map(|(n, l)| Node::With(map([("id", id(700 + n).into()), ("type", (&l[1]).into())]), vec![("issue", issue(&l[0])), ("relatedIssue", issue(&l[2]))])).collect()
    }

    /// A list with pages. The cursor is the number of entries before the next page.
    fn connection(&self, all: Vec<Node>, args: &Json, me: usize) -> Node {
        let mut size = args.get("first").int().unwrap_or(50) as usize;
        if self.page > 0 {
            size = size.min(self.page);
        }
        let from: usize = args.get("after").text().trim_start_matches("cursor-").parse().unwrap_or(0);
        let found: Vec<Node> = all.into_iter().filter(|n| self.fits(n, args.get("filter"), me)).collect();
        let total = found.len();
        let from = from.min(total);
        let to = (from + size).min(total);
        let cursor = |n: usize| (to > from).then(|| format!("cursor-{n}")).into();
        let page = map([("hasNextPage", (to < total).into()), ("hasPreviousPage", (from > 0).into()), ("startCursor", cursor(from)), ("endCursor", cursor(to))]);
        Node::With(map([("pageInfo", page), ("totalCount", total.into())]), vec![("nodes", Node::List(found[from..to].to_vec()))])
    }

    /// Says if an object matches a filter.
    fn fits(&self, on: &Node, filter: &Json, me: usize) -> bool {
        let value = match on {
            Node::Plain(v) if !v.is_object() => Some(v),
            _ => None,
        };
        let show = |v: &Json| v.number().map_or_else(|| v.plain(), number);
        let small = |v: &Json| lower(v.text());
        filter.members().iter().all(|(n, x)| match (n.as_str(), value) {
            ("or", _) => x.list().iter().any(|f| self.fits(on, f, me)),
            ("and", _) => x.list().iter().all(|f| self.fits(on, f, me)),
            (_, None) => self.fits(&self.field(on, n, &Json::Null, me), x, me),
            ("null", Some(v)) => x.bool() == Some(v.is_null()),
            ("eq", Some(v)) => show(v) == show(x),
            ("neq", Some(v)) => show(v) != show(x),
            ("in", Some(v)) => x.list().contains(v),
            ("eqIgnoreCase", Some(v)) => small(v) == small(x),
            ("containsIgnoreCase", Some(v)) => small(v).contains(&small(x)),
            ("startsWithIgnoreCase", Some(v)) => small(v).starts_with(&small(x)),
            _ => false,
        })
    }

    /// Keeps the selected fields of a value.
    fn pick(&self, on: &Node, sub: &[Field], me: usize) -> Json {
        match on {
            Node::List(all) => all.iter().map(|n| self.pick(n, sub, me)).collect(),
            Node::Plain(Json::Array(all)) => all.iter().map(|v| self.pick(&Node::Plain(v.clone()), sub, me)).collect(),
            Node::Plain(v) if !v.is_object() => v.clone(),
            _ => {
                let mut out = Json::Object(vec![]);
                for f in sub {
                    out.set(&f.name, self.pick(&self.field(on, &f.name, &f.args, me), &f.sub, me));
                }
                out
            }
        }
    }

    /// Answers one field of a query. `blind` is an account that sees no team.
    fn read(&self, field: &str, args: &Json, me: usize, blind: bool) -> Result<Node, Json> {
        let id = args.get("id");
        let seen = |n: usize| if blind { 0 } else { n };
        let issues = || (0..seen(self.issues.len())).map(Node::Issue);
        let teams = || (0..seen(self.teams.len())).map(Node::Team).collect();
        Ok(match field {
            "viewer" => Node::Plain(self.people[me].clone()),
            "organization" => Node::Plain(map([("id", crate::fake::id(6).into()), ("name", "Demo".into()), ("urlKey", "demo".into())])),
            "issue" => self.find(id.text()).filter(|_| !blind).map(Node::Issue).ok_or_else(|| missing(field, "Issue"))?,
            "issues" => self.connection(issues().collect(), args, me),
            "searchIssues" => {
                let term = lower(args.get("term").text());
                let fits = |n: &Node| matches!(n, Node::Issue(i) if lower(self.issues[*i].values.get("title").text()).contains(&term));
                self.connection(issues().filter(fits).collect(), args, me)
            }
            "comment" => {
                let all = self.issues.iter().enumerate().filter(|_| !blind);
                let mut fits = all.filter_map(|(n, i)| Some(Node::With(by_id(&i.comments, id)?.clone(), vec![("issue", Node::Issue(n))])));
                fits.next().ok_or_else(|| missing(field, "Comment"))?
            }
            "teams" => self.connection(teams(), args, me),
            "administrableTeams" => self.connection(if self.people[me].get("admin").bool() == Some(true) { teams() } else { vec![] }, args, me),
            "issueLabels" => self.connection(plain(&self.labels), args, me),
            "users" => self.connection(plain(&self.people), args, me),
            "user" => Node::Plain(by_id(&self.people, id).ok_or_else(|| missing(field, "User"))?.clone()),
            _ => return Err(missing(field, field)),
        })
    }

    /// Sets the fields of an issue.
    fn set(&mut self, n: usize, field: &str, input: &Json) -> Result<(), Json> {
        for (name, v) in input.members() {
            let parent = self.find(v.text()).map(|p| self.issues[p].key());
            let known = by_id(&self.teams[0].states, v).is_some();
            let ids = || v.list().iter().map(|x| x.text().to_string());
            let i = &mut self.issues[n];
            match name.as_str() {
                "title" | "dueDate" | "estimate" | "priority" => i.values.set(name, v.clone()),
                // An empty text clears it, and null keeps it.
                "description" if !v.is_null() => i.values.set(name, v.clone()),
                "assigneeId" => i.assignee = v.clone(),
                "projectId" => i.project = v.clone(),
                "parentId" if parent.is_none() && !v.is_null() => return Err(missing(field, "Issue")),
                "parentId" => i.parent = parent.unwrap_or_default(),
                "stateId" if !known => return Err(missing(field, "WorkflowState")),
                "stateId" => i.state = v.text().into(),
                "labelIds" => i.labels = ids().collect(),
                "addedLabelIds" => i.labels.extend(ids()),
                "removedLabelIds" => i.labels.retain(|l| !ids().any(|x| x == *l)),
                _ => {}
            }
        }
        Ok(())
    }

    /// Answers one field of a mutation.
    fn write(&mut self, field: &str, args: &Json, me: usize) -> Result<Node, Json> {
        let done = |name: &'static str, v: Node| Ok(Node::With(map([("success", true.into())]), vec![(name, v)]));
        let input = args.get("input");
        let target = args.get("id");
        if self.drop {
            let new = || Node::Plain(map([("id", id(999).into())]));
            let place = self.place(args);
            let team = Node::Plain(map([("key", "GARDEN".into())]));
            let all = vec![("issue", Node::Issue(0)), ("comment", new()), ("attachment", new()), ("team", team), ("uploadFile", Node::Plain(place))];
            return Ok(Node::With(map([("success", true.into())]), all));
        }
        match field {
            "issueCreate" => {
                self.team(input.get("teamId")).ok_or_else(|| missing(field, "Team"))?;
                let n = self.add("", id(51));
                self.set(n, field, input)?;
                done("issue", Node::Issue(n))
            }
            "issueUpdate" => {
                let n = self.find(target.text()).ok_or_else(|| missing(field, "Issue"))?;
                self.set(n, field, input)?;
                done("issue", Node::Issue(n))
            }
            "commentCreate" => {
                let n = self.find(input.get("issueId").text()).ok_or_else(|| missing(field, "Issue"))?;
                let new = self.next();
                let c = self.comment(new, me, input.get("body").text(), "2030-01-02T12:00:00Z");
                self.issues[n].comments.push(c.clone());
                done("comment", Node::Plain(c))
            }
            "commentUpdate" => {
                let c = self.issues.iter_mut().flat_map(|i| &mut i.comments).find(|c| c.get("id") == target).ok_or_else(|| missing(field, "Comment"))?;
                c.set("body", input.get("body").clone());
                done("comment", Node::Plain(c.clone()))
            }
            "issueRelationCreate" => {
                let end = |name: &str| self.find(input.get(name).text()).map(|n| self.issues[n].values.get("id").text().to_string()).ok_or_else(|| missing(field, "Issue"));
                let link = [end("issueId")?, input.get("type").text().into(), end("relatedIssueId")?];
                self.links.push(link);
                done("issueRelation", NULL)
            }
            "fileUpload" => {
                let place = self.place(args);
                done("uploadFile", Node::Plain(place))
            }
            "attachmentCreate" => {
                let place = self.find(input.get("issueId").text()).zip(self.uploads.get(input.get("url").text()).cloned());
                let (n, text) = place.ok_or_else(|| missing(field, "Issue or file"))?;
                self.issues[n].files.insert(input.get("title").text().into(), text);
                done("attachment", Node::Plain(map([("id", id(self.next()).into())])))
            }
            "teamCreate" => {
                self.last += 10;
                let n = self.last;
                let values = team(n, input.get("key").clone(), input.get("name").clone(), input.get("description").clone(), Json::Null, false);
                let states = vec![state(n + 2, "Todo", "unstarted", 0), state(n + 3, "In Progress", "started", 0), state(n + 4, "Done", "completed", 0)];
                self.teams.push(Team { values, states, member: member(n + 1) });
                done("team", Node::Team(self.teams.len() - 1))
            }
            "teamUpdate" => {
                let n = self.team(target).ok_or_else(|| missing(field, "Team"))?;
                for (k, v) in input.members() {
                    self.teams[n].values.set(k, v.clone());
                }
                done("team", Node::Team(n))
            }
            "teamDelete" => {
                self.teams.retain(|t| t.values.get("id") != target);
                done("entityId", Node::Plain(target.clone()))
            }
            "workflowStateCreate" => {
                let n = self.team(input.get("teamId")).ok_or_else(|| missing(field, "Team"))?;
                let new = state(self.next(), input.get("name").text(), input.get("type").text(), self.teams[n].states.len());
                self.teams[n].states.push(new.clone());
                done("workflowState", Node::Plain(new))
            }
            "workflowStateUpdate" => {
                let x = self.teams.iter_mut().flat_map(|t| &mut t.states).find(|x| x.get("id") == target).ok_or_else(|| missing(field, field))?;
                for (k, v) in input.members() {
                    x.set(k, v.clone());
                }
                done("workflowState", Node::Plain(x.clone()))
            }
            _ => Err(missing(field, field)),
        }
    }

    /// The signed address for a file.
    fn place(&mut self, args: &Json) -> Json {
        if args.get("filename").is_null() {
            return Json::Null;
        }
        let at = format!("{STORAGE}/{}/file", self.next());
        let size = map([("key", "X-Demo-Size".into()), ("value", args.get("size").int().unwrap_or(0).to_string().into())]);
        map([
            ("filename", args.get("filename").clone()),
            ("contentType", args.get("contentType").clone()),
            ("size", args.get("size").clone()),
            ("uploadUrl", format!("{at}?signature={SIGNATURE}").into()),
            ("assetUrl", at.into()),
            ("headers", Json::Array(vec![size])),
        ])
    }

    /// The answer that a test has set for an operation.
    fn own_answer(&self, operation: &str) -> Option<Response> {
        self.answer.as_ref().filter(|(name, _)| name == operation).map(|(_, r)| r.clone())
    }

    fn store(&mut self, r: &Wire) -> Response {
        self.got.push(Got { name: r.method.clone(), authorization: r.headers.get("Authorization").into(), cost: 0.0 });
        if let Some(out) = self.own_answer(&r.method) {
            return out;
        }
        // The signature covers the headers.
        let signed = r.param("signature") == SIGNATURE && r.headers.get("X-Demo-Size") == r.body.len().to_string();
        if r.method != "PUT" || !signed || r.headers.get("Content-Type").is_empty() {
            return Response::status(403);
        }
        self.uploads.insert(format!("{STORAGE}{}", r.plain_path()), String::from_utf8_lossy(&r.body).into());
        Response::status(200)
    }

    fn handle(&mut self, r: &Wire) -> Response {
        if r.origin == STORAGE {
            return self.store(r);
        }
        if r.path != "/graphql" || r.method != "POST" {
            return Response::status(404);
        }
        let body = r.json();
        if !body.is_object() {
            return Response::status(400);
        }
        let authorization = r.headers.get("Authorization");
        let account = authorization.strip_prefix("Bearer oauth_").unwrap_or(authorization).strip_prefix(&token("")).unwrap_or("");
        if account == "linear-expired" || !ACCOUNTS.contains(&account) {
            return refused(401, problem("", "authentication error", "AUTHENTICATION_ERROR", "Authentication required, not authenticated"));
        }
        if account == "linear-busy" {
            return refused(429, problem("", "ratelimited", "RATELIMITED", "Rate limit exceeded")).with("Retry-After", "30");
        }
        let checked = graphql::parse(body.get("query").text()).and_then(|d| Ok((d.check(body.get("variables"))?, d)));
        let ((fields, cost), d) = match checked {
            Ok(x) => x,
            Err(wrong) => return refused(400, problem("", "graphql error", "GRAPHQL_VALIDATION_FAILED", &wrong)),
        };
        self.got.push(Got { name: d.name.clone(), authorization: authorization.into(), cost });
        if let Some(out) = self.own_answer(&d.name) {
            return out;
        }
        let me = match account {
            "linear-reader" | "linear-guest" => 2,
            "linear-member" => 1,
            _ => 0,
        };
        let (mut data, mut problems) = (Json::Object(vec![]), Vec::new());
        for f in &fields {
            let out = if !d.mutation {
                self.read(&f.name, &f.args, me, account == "linear-guest")
            } else if me == 2 {
                Err(problem(&f.name, "forbidden", "FORBIDDEN", "This key may only read"))
            } else {
                self.writes += 1;
                self.write(&f.name, &f.args, me)
            };
            match out {
                Ok(n) => data.set(&f.name, self.pick(&n, &f.sub, me)),
                Err(p) => problems.push(p),
            }
        }
        // An error comes with the status 200.
        let body = if problems.is_empty() { map([("data", data)]) } else { map([("data", Json::Null), ("errors", problems.into())]) };
        Response::of(200, &body).with("X-Complexity", &number(cost))
    }
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    pub fn new() -> Server {
        Server(Arc::new(Mutex::new(World::new())))
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The settings of a service that talks to this fake with an account.
    pub fn config(&self, account: &str) -> Config {
        let permissions: &[&str] = match account {
            "linear-reader" => &["read"],
            "linear-member" => &["read", "write"],
            "linear-unnamed" => &[],
            _ => &["full"],
        };
        Config {
            address: ADDRESS.into(),
            api_url: API_URL.into(),
            token: Some(static_token(&token(account))),
            permissions: permissions.iter().map(|p| p.to_string()).collect(),
            transport: Some(Arc::new(Fake(Arc::new(self.clone())))),
            ..Config::default()
        }
    }

    /// The number of changes.
    pub fn writes(&self) -> usize {
        self.world().writes
    }

    /// The requests that fit the schema, and the files.
    pub fn requests(&self) -> Vec<Got> {
        self.world().got.clone()
    }

    /// Makes the fake take every write and do nothing.
    pub fn drop_writes(&self) {
        self.world().drop = true;
    }

    /// Sets the largest number of entries in one answer.
    pub fn per_page(&self, n: usize) {
        self.world().page = n;
    }

    /// Sets the answer to an operation by its name, for a test of errors. It replaces the one that was set before.
    pub fn answer(&self, operation: &str, with: Response) {
        self.world().answer = Some((operation.into(), with));
    }

    /// The content of a file of an issue.
    pub fn file(&self, key: &str, name: &str) -> Option<String> {
        let w = self.world();
        w.issues[w.find(key)?].files.get(name).cloned()
    }

    /// Changes title, archivedAt or status of an issue, as another person would do. A new status is made in the team.
    pub fn change(&self, key: &str, field: &str, value: &str) {
        let mut w = self.world();
        let Some(n) = w.find(key) else { return };
        if field != "status" {
            w.issues[n].values.set(field, value.into());
            return;
        }
        let known = w.teams[0].states.iter().find(|s| s.get("name").text() == value).map(|s| s.get("id").text().to_string());
        w.issues[n].state = known.unwrap_or_else(|| {
            let new = w.next();
            w.teams[0].states.push(state(new, value, "started", 9));
            id(new)
        });
    }

    /// Adds comments of Ben to an issue.
    pub fn comment(&self, key: &str, texts: &[String]) {
        let mut w = self.world();
        let Some(n) = w.find(key) else { return };
        for t in texts {
            let new = w.next();
            let c = w.comment(new, 1, t, "2030-01-03T09:00:00Z");
            w.issues[n].comments.push(c);
        }
    }

    /// Makes labels and puts them on an issue.
    pub fn label(&self, key: &str, names: &[String]) {
        let mut w = self.world();
        let Some(n) = w.find(key) else { return };
        for name in names {
            let new = w.next();
            w.labels.push(label(new, name, false, Json::Null));
            w.issues[n].labels.push(id(new));
        }
    }
}

impl Handler for Server {
    fn handle(&self, r: &Wire) -> Response {
        self.world().handle(r)
    }
}
