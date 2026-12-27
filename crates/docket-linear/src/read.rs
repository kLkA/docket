//! Reads of issues, comments, teams and people.

use crate::write::{in_text, out_text, FIELDS, LINEAR_PROJECT};
use crate::{is_id, maybe, maybe_number, must, never, nodes, refusal, List, Operation, Part, Read, Service, User, ADMIN, ISSUES, PAGE_INFO, USER_FIELDS, WRITE};
use docket_base::json::{self, Value as Json};
use docket_base::text::quote;
use docket_base::{Can, Code, Ctx, Result};
use docket_core::{Access, Comment, CommentReader, Detail, Finder, Issue, Issues, Link, People, Person, Project, ProjectReader, Projects, Searcher};

pub(crate) const EXAMPLE: &str = r#"{"state": {"name": {"eq": "In Progress"}}}"#;

#[derive(Clone)]
pub(crate) struct Named {
    pub(crate) id: String,
    pub(crate) name: String,
}

impl Named {
    pub(crate) fn read(v: &Json) -> Read<Named> {
        Ok(Named { id: must(v, "id")?, name: must(v, "name")? })
    }
}

/// A status of a team.
pub(crate) struct State {
    pub(crate) id: String,
    pub(crate) name: String,
    /// The place of its type in [`STATE_TYPES`], or -1 for a type that is not there.
    kind: i32,
    position: f64,
}

/// The order of the statuses. The last three end the work.
const STATE_TYPES: [&str; 7] = ["triage", "backlog", "unstarted", "started", "completed", "canceled", "duplicate"];

impl State {
    fn read(v: &Json) -> Read<State> {
        let kind = v.read_str("type")?;
        let kind = STATE_TYPES.iter().position(|t| *t == kind).map_or(-1, |n| n as i32);
        Ok(State { id: must(v, "id")?, name: must(v, "name")?, kind, position: v.read_number("position")? })
    }

    pub(crate) fn done(&self) -> bool {
        self.kind >= 4
    }

    /// The statuses of a team, in the order of the board.
    pub(crate) fn all(team: &Json) -> Read<Vec<State>> {
        let mut out = nodes(team, "states", State::read)?;
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.position.total_cmp(&b.position)));
        Ok(out)
    }
}

pub(crate) struct Team {
    pub(crate) id: String,
    pub(crate) key: String,
    name: String,
    description: String,
    pub(crate) retired: String,
    /// The account is an owner of the team.
    pub(crate) owned: bool,
}

/// A team with its content.
pub(crate) struct FullTeam {
    pub(crate) team: Team,
    /// In the order of the board.
    pub(crate) states: Vec<State>,
    pub(crate) issues: i64,
}

impl FullTeam {
    fn read(v: &Json) -> Read<FullTeam> {
        v.need("issueCount")?; // the plan of a deletion shows it
        Ok(FullTeam { team: Team::read(v)?, states: State::all(v)?, issues: v.read_int("issueCount")? })
    }
}

const TEAM_FIELDS: &str = "id key name description retiredAt viewerMembership { owner }";

impl Team {
    fn read(v: &Json) -> Read<Team> {
        Ok(Team {
            id: must(v, "id")?,
            key: must(v, "key")?,
            name: v.read_str("name")?,
            description: v.read_str("description")?,
            retired: v.read_str("retiredAt")?,
            owned: v.read_object("viewerMembership")?.read_bool("owner")?,
        })
    }
}

/// Another issue, as a parent or in a link.
#[derive(Clone)]
pub(crate) struct Other {
    pub(crate) key: String,
    title: String,
    status: String,
}

impl Other {
    pub(crate) fn read(v: &Json) -> Read<Other> {
        Ok(Other { key: must(v, "identifier")?, title: v.read_str("title")?, status: v.read_object("state")?.read_str("name")? })
    }
}

/// A link, with the text that this issue shows.
pub(crate) struct Relation {
    text: String,
    other: Other,
}

impl Relation {
    fn outer(v: &Json) -> Read<Relation> {
        Ok(Relation { text: out_text(&must(v, "type")?), other: Other::read(v.read_object("relatedIssue")?)? })
    }

    fn inner(v: &Json) -> Read<Relation> {
        Ok(Relation { text: in_text(&must(v, "type")?), other: Other::read(v.read_object("issue")?)? })
    }
}

pub(crate) struct RawIssue {
    id: String,
    key: String,
    title: String,
    url: String,
    description: String,
    pub(crate) priority: f64,
    pub(crate) estimate: Option<f64>,
    pub(crate) due: String,
    created: String,
    updated: String,
    pub(crate) archived: String,
    status: String,
    pub(crate) team: Team,
    pub(crate) assignee: Option<User>,
    creator: Option<User>,
    pub(crate) parent: Option<Other>,
    pub(crate) project: Option<Named>,
    pub(crate) labels: List<Named>,
    outer: List<Relation>,
    inner: List<Relation>,
}

const LABELS: Part<Named> = Part { field: "labels", nodes: "id name", item: Named::read };
const OUTER: Part<Relation> = Part { field: "relations", nodes: "type relatedIssue { identifier title state { name } }", item: Relation::outer };
const INNER: Part<Relation> = Part { field: "inverseRelations", nodes: "type issue { identifier title state { name } }", item: Relation::inner };

/// The fields that a search reads too. They keep a page of a search far below the 10,000 points that one query may cost.
fn found_fields() -> String {
    format!(
        "id identifier title url priority estimate dueDate createdAt updatedAt archivedAt state {{ id name type }} team {{ id key retiredAt }} assignee {{ {USER_FIELDS} }} creator {{ {USER_FIELDS} }} parent {{ identifier }} project {{ id name }} labels(first: 20) {{ nodes {{ {} }}{PAGE_INFO} }}",
        LABELS.nodes
    )
}

/// Ends the reading of a list inside an issue.
fn rest<T>(s: &Service, ctx: &Ctx, tried: &str, id: &str, p: &Part<T>, list: &mut List<T>) -> Result<()> {
    let first = List { nodes: std::mem::take(&mut list.nodes), more: list.more, end: std::mem::take(&mut list.end) };
    list.nodes = s.part(ctx, tried, id, p, first, &never)?.0;
    Ok(())
}

impl RawIssue {
    /// Reads an issue with its links.
    fn full(v: &Json) -> Read<RawIssue> {
        Ok(RawIssue { outer: List::read(v, OUTER.field, OUTER.item)?, inner: List::read(v, INNER.field, INNER.item)?, ..RawIssue::found(v)? })
    }

    /// Reads an issue of a search, which has no links and no description.
    fn found(v: &Json) -> Read<RawIssue> {
        Ok(RawIssue {
            id: must(v, "id")?,
            key: must(v, "identifier")?,
            title: v.read_str("title")?,
            url: v.read_str("url")?,
            description: v.read_str("description")?,
            priority: v.read_number("priority")?,
            estimate: maybe_number(v, "estimate")?,
            due: v.read_str("dueDate")?,
            created: v.read_str("createdAt")?,
            updated: v.read_str("updatedAt")?,
            archived: v.read_str("archivedAt")?,
            status: must(v.read_object("state")?, "name")?,
            team: Team::read(v.read_object("team")?)?,
            assignee: maybe(v, "assignee", User::read)?,
            creator: maybe(v, "creator", User::read)?,
            parent: maybe(v, "parent", Other::read)?,
            project: maybe(v, "project", Named::read)?,
            labels: List::read(v, LABELS.field, LABELS.item)?,
            outer: List::none(),
            inner: List::none(),
        })
    }

    pub(crate) fn issue(&self) -> Issue {
        let mut labels: Vec<String> = self.labels.nodes.iter().map(|l| l.name.clone()).collect();
        labels.sort();
        let link = |r: &Relation| Link { relation: r.text.clone(), key: r.other.key.clone(), title: r.other.title.clone(), status: r.other.status.clone() };
        Issue {
            key: self.key.clone(),
            link: self.url.clone(),
            title: self.title.clone(),
            status: self.status.clone(),
            description: self.description.clone(),
            created: self.created.clone(),
            updated: self.updated.clone(),
            labels,
            reporter: self.creator.as_ref().map(User::person),
            fields: FIELDS.iter().filter_map(|f| Some((f.name.to_string(), f.read?(self)))).collect(),
            links: self.outer.nodes.iter().chain(&self.inner.nodes).map(link).collect(),
            nulls: ["due_date", "estimate", LINEAR_PROJECT, "parent", "priority"].map(String::from).into(),
            ..Issue::default()
        }
    }
}

impl Service {
    /// Reads an issue with all its labels and links.
    pub(crate) fn raw(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<RawIssue> {
        let text = format!(
            "query Issue($id: String!) {{ issue(id: $id) {{ {} description relations(first: 50) {{ nodes {{ {} }}{PAGE_INFO} }} inverseRelations(first: 50) {{ nodes {{ {} }}{PAGE_INFO} }} }} }}",
            found_fields(),
            OUTER.nodes,
            INNER.nodes
        );
        let o = Operation::new(tried, text).var("id", key).about(key);
        let mut i = self.call(ctx, &o, &["issue"], |data| RawIssue::full(data.read_object("issue")?))?;
        rest(self, ctx, tried, &i.id, &LABELS, &mut i.labels)?;
        rest(self, ctx, tried, &i.id, &OUTER, &mut i.outer)?;
        rest(self, ctx, tried, &i.id, &INNER, &mut i.inner)?;
        Ok(i)
    }

    /// Finds a team by its key. A team is a project of docket.
    pub(crate) fn team(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<FullTeam> {
        let text = format!(
            "query Team($key: String!, $after: String) {{ teams(first: 2, after: $after, filter: {{ key: {{ eq: $key }} }}) {{ nodes {{ {TEAM_FIELDS} issueCount(includeArchived: true) states(first: 250) {{ nodes {{ id name type position }} }} }}{PAGE_INFO} }} }}"
        );
        let (all, _) = self.pages(ctx, &Operation::new(tried, text).var("key", key), "teams", FullTeam::read, &never)?;
        all.into_iter().find(|t| t.team.key == key).ok_or_else(|| {
            let next = "docket project list shows the teams of this account; an API key can be limited to some of them";
            refusal(Code::NotVisibleOrNotFound, tried, format!("the team {key} does not exist, or this account may not see it"), next).into()
        })
    }

    /// Turns a team into a project. The documentation has no address for the page of a team, so the link is the one of the workspace.
    fn as_project(&self, t: &Team, settings: bool) -> Project {
        let archived = !t.retired.is_empty();
        let access = match self.may(&[WRITE, ISSUES]) {
            _ if archived => Access::Read,
            Can::No => Access::Read,
            Can::Yes if settings && self.may(&[ADMIN]) == Can::Yes => Access::Admin,
            Can::Yes => Access::Write,
            _ => Access::Unknown,
        };
        Project { key: t.key.clone(), link: self.cfg.address.clone(), title: t.name.clone(), access, archived, ..Project::default() }
    }
}

impl Searcher for Service {
    /// A query that starts with { is an IssueFilter of the API in JSON. Any other one is a text for the search of Linear.
    fn search(&self, ctx: &Ctx, query: &str, limit: usize) -> Result<Issues> {
        let tried = format!("search with {query}");
        let (q, nodes) = (query.trim(), found_fields());
        let (field, mut o) = if q.starts_with('{') {
            let filter = json::parse(q).map_err(|e| refusal(Code::InvalidInput, &tried, format!("the filter is not valid JSON: {e}"), format!("for example: {EXAMPLE}")))?;
            let text = format!("query Issues($filter: IssueFilter, $first: Int, $after: String) {{ issues(filter: $filter, first: $first, after: $after) {{ nodes {{ {nodes} }}{PAGE_INFO} }} }}");
            ("issues", Operation::new(tried, text).var("filter", filter))
        } else {
            let text = format!("query SearchIssues($term: String!, $first: Int, $after: String) {{ searchIssues(term: $term, first: $first, after: $after) {{ nodes {{ {nodes} }}{PAGE_INFO} }} }}");
            ("searchIssues", Operation::new(tried, text).var("term", q))
        };
        o.input = true;
        let o = o.var("first", limit.min(50));
        let (found, more) = self.pages(ctx, &o, field, RawIssue::found, &|n| n >= limit)?;
        let mut out = Issues { more: more || found.len() > limit, ..Issues::default() };
        for mut i in found.into_iter().take(limit) {
            rest(self, ctx, &o.tried, &i.id, &LABELS, &mut i.labels)?;
            out.issues.push(i.issue());
        }
        Ok(out)
    }
}

const COMMENT_FIELDS: &str = "id body url createdAt user { id name displayName email } botActor { name } externalUser { name }";

fn comment(v: &Json) -> Read<Comment> {
    let mut out = Comment { id: must(v, "id")?, link: v.read_str("url")?, created: v.read_str("createdAt")?, body: v.read_str("body")?, ..Comment::default() };
    let name = |v: &Json| v.read_str("name");
    let (user, external, bot) = (maybe(v, "user", User::read)?, maybe(v, "externalUser", name)?, maybe(v, "botActor", name)?);
    if let Some(u) = user {
        (out.author, out.author_id) = (u.name().into(), u.id);
    } else {
        out.author = external.or(bot).unwrap_or_default();
    }
    Ok(out)
}

/// The largest number of comments that a call reads.
const MAX_COMMENTS: usize = 1000;

impl CommentReader for Service {
    /// Linear gives the newest comments first, so the limit leaves out the oldest ones.
    fn list(&self, ctx: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)> {
        let p = Part { field: "comments", nodes: COMMENT_FIELDS, item: comment };
        let (mut all, more) = self.part(ctx, &format!("read the comments of {key}"), key, &p, List::start(), &|n| n >= MAX_COMMENTS)?;
        all.reverse();
        Ok((all, more))
    }

    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment> {
        const LOOK: &str = "show the issue with its comments to see the ids";
        let tried = format!("read the comment {id} of {key}");
        if !is_id(id) {
            return Err(refusal(Code::InvalidInput, &tried, "this is not the id of a comment", LOOK).into());
        }
        let text = format!("query Comment($id: String!, $issue: String!) {{ comment(id: $id) {{ {COMMENT_FIELDS} issue {{ id }} }} issue(id: $issue) {{ id }} }}");
        let o = Operation::new(tried.as_str(), text).var("id", id).var("issue", key).about(format!("the comment {id} of {key}"));
        let (c, of, issue) = self.call(ctx, &o, &["comment", "issue"], |data| {
            let c = data.read_object("comment")?;
            Ok((comment(c)?, maybe(c, "issue", |v| must(v, "id"))?, must(data.read_object("issue")?, "id")?))
        })?;
        if of != Some(issue) {
            return Err(refusal(Code::NotFound, &tried, format!("the comment {id} belongs to something else"), LOOK).into());
        }
        Ok(c)
    }
}

impl ProjectReader for Service {
    fn list(&self, ctx: &Ctx) -> Result<Projects> {
        const TRIED: &str = "read the teams";
        let me = self.viewer(ctx)?;
        let o = Operation::new(TRIED, format!("query Teams($after: String) {{ teams(first: 50, after: $after) {{ nodes {{ {TEAM_FIELDS} }}{PAGE_INFO} }} }}"));
        let (all, _) = self.pages(ctx, &o, "teams", Team::read, &never)?;
        let o = Operation::new(TRIED, format!("query AdministrableTeams($after: String) {{ administrableTeams(first: 50, after: $after) {{ nodes {{ id }}{PAGE_INFO} }} }}"));
        let (mine, _) = self.pages(ctx, &o, "administrableTeams", |v| must(v, "id"), &never)?;
        let mut projects: Vec<Project> = all.iter().map(|t| self.as_project(t, me.manages || mine.contains(&t.id))).collect();
        projects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(Projects { projects, more: false })
    }

    fn project(&self, ctx: &Ctx, key: &str) -> Result<Project> {
        let me = self.viewer(ctx)?;
        let t = self.team(ctx, &format!("read the team {key}"), key)?;
        let mut p = self.as_project(&t.team, self.administers(ctx, &me, &t.team)?);
        p.statuses = t.states.into_iter().map(|x| x.name).collect();
        p.details = vec![Detail::new("issues", t.issues.to_string())];
        p.description = t.team.description;
        Ok(p)
    }
}

impl Finder for Service {
    /// Linear leaves out people whose account is switched off.
    fn find(&self, ctx: &Ctx, name: &str) -> Result<People> {
        let text = format!(
            "query Users($name: String!, $after: String) {{ users(first: 100, after: $after, filter: {{ or: [{{ name: {{ containsIgnoreCase: $name }} }}, {{ displayName: {{ containsIgnoreCase: $name }} }}, {{ email: {{ eqIgnoreCase: $name }} }}] }}) {{ nodes {{ {USER_FIELDS} }}{PAGE_INFO} }} }}"
        );
        let (all, _) = self.pages(ctx, &Operation::new(format!("find the person {}", quote(name)), text).var("name", name), "users", User::read, &never)?;
        Ok(People { people: all.iter().map(User::person).collect(), notes: vec![] })
    }

    fn person(&self, ctx: &Ctx, id: &str) -> Result<Person> {
        let tried = format!("read the person {id}");
        if !is_id(id) {
            return Err(refusal(Code::InvalidInput, &tried, "this is not the id of a person in Linear", "give a name after @, or find the id with docket find-person").into());
        }
        let o = Operation::new(tried, format!("query User($id: String!) {{ user(id: $id) {{ {USER_FIELDS} }} }}")).var("id", id).about(format!("the person {id}"));
        self.call(ctx, &o, &["user"], |data| Ok(User::read(data.get("user"))?.person()))
    }
}
