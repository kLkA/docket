use crate::{ask, entries, get, is_number, issue_path, key_of, refused, Call, Read, Service, SEARCH_PATH};
use docket_base::json::{map, Value as Json};
use docket_base::text::quote;
use docket_base::url::values;
use docket_base::{Code, Ctx, Result};
use docket_core::{Changelog, Comment, CommentReader, Entry, Finder, Historian, Issue, Issues, Link, People, Person, Searcher, Service as _};
use std::collections::{HashMap, HashSet};

/// The largest number of comments that a call reads.
const MAX_COMMENTS: usize = 1000;
/// The largest number of changes that a call reads.
const MAX_CHANGES: usize = 10_000;
const PEOPLE_PAGE: usize = 100;
/// Jira searches only in its first thousand matches.
const MAX_PEOPLE: usize = 1000;

fn name(v: &Json) -> String {
    v.get("name").text().into()
}

/// A comment as Jira gives it.
pub struct RawComment {
    id: String,
    author: String,
    author_id: String,
    created: String,
    body: String,
    /// Who may see it, or null.
    pub visibility: Json,
}

impl RawComment {
    fn read(v: &Json) -> Read<RawComment> {
        let author = v.read_object("author")?;
        Ok(RawComment {
            id: v.read_str("id")?,
            author: author.get("displayName").text().into(),
            author_id: author.get("accountId").text().into(),
            created: v.read_str("created")?,
            body: v.read_str("body")?,
            visibility: v.read_object("visibility")?.clone(),
        })
    }
}

impl Service {
    /// The fields for a read. The search leaves the description out, because it can be long.
    fn field_list(&self) -> Vec<&str> {
        let own = self.fields.iter().filter(|(n, _)| *n != "description").map(|(_, f)| f.id.as_str());
        ["status", "issuetype", "labels", "created", "updated", "reporter"].into_iter().chain(own).collect()
    }

    fn read_fields(&self, v: &Json) -> Read<Issue> {
        let (key, f) = (key_of(v)?, v.read_object("fields")?);
        let text = |k: &str| f.get(k).text().to_string();
        let mut out = Issue {
            link: self.browse(&key),
            key,
            title: text("summary"),
            kind: name(f.get("issuetype")),
            status: name(f.get("status")),
            created: text("created"),
            updated: text("updated"),
            description: text("description"),
            labels: f.get("labels").list().iter().map(|l| l.text().into()).collect(),
            ..Issue::default()
        };
        let p = f.get("reporter");
        if p.is_object() {
            out.reporter = Some(Person { id: p.get("accountId").text().into(), name: p.get("displayName").text().into(), email: p.get("emailAddress").text().into() });
        }
        for (n, known) in self.fields.iter().filter(|(n, _)| *n != "title" && *n != "description") {
            out.fields.insert(n.clone(), known.read(f.get(&known.id)));
        }
        for l in f.get("issuelinks").list() {
            for side in ["outward", "inward"] {
                let other = l.get(&format!("{side}Issue"));
                if other.is_object() {
                    let more = other.get("fields");
                    out.links.push(Link {
                        relation: l.get("type").get(side).text().into(),
                        key: other.get("key").text().into(),
                        title: more.get("summary").text().into(),
                        status: name(more.get("status")),
                    });
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn read_issue(&self, ctx: &Ctx, key: &str) -> Result<Issue> {
        let mut fields = self.field_list();
        fields.splice(6..6, ["description", "issuelinks"]);
        let c = get(format!("read the issue {key}"), issue_path(key, ""), values([("fields", &fields.join(","))])).about(key);
        self.call(ctx, &c, |v| self.read_fields(v))
    }

    fn comment_of(&self, key: &str, c: RawComment) -> Comment {
        let v = &c.visibility;
        let audience = if v.is_null() { String::new() } else { format!("the {} {}", v.get("type").text(), quote(v.get("value").text())) };
        Comment { link: format!("{}?focusedCommentId={}", self.browse(key), c.id), id: c.id, author: c.author, author_id: c.author_id, created: c.created, audience, body: c.body }
    }

    pub(crate) fn raw_comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<RawComment> {
        let tried = format!("read the comment {id} of {key}");
        if !is_number(id) {
            return Err(refused(Code::InvalidInput, tried, "this is not the id of a comment", "give a number; show the issue with its comments to see the ids").into());
        }
        let cause = format!("the comment {id} of {key} does not exist, or this account may not see it; Jira gives the same answer for both");
        let c = get(tried, issue_path(key, &format!("/comment/{id}")), values([])).gone(cause, "show the issue with its comments to see the ids");
        self.call(ctx, &c, RawComment::read)
    }
}

impl Searcher for Service {
    /// Takes JQL, the query language of Jira.
    fn search(&self, ctx: &Ctx, jql: &str, limit: usize) -> Result<Issues> {
        // An anonymous call gives an empty result and no error, so the account is checked first.
        self.account(ctx)?;
        let mut out = Issues::default();
        let mut next = String::new();
        loop {
            let fields: Json = self.field_list().into_iter().map(Json::from).collect();
            let mut body = map([("jql", jql.into()), ("maxResults", (limit - out.issues.len()).min(100).into()), ("fields", fields)]);
            if !next.is_empty() {
                body.set("nextPageToken", next.into());
            }
            let (page, token) = self.call(ctx, &ask(format!("search with {jql}"), SEARCH_PATH, body), |v| {
                Ok((v.need_list("issues")?.iter().map(|i| self.read_fields(i)).collect::<Read<Vec<_>>>()?, v.read_str("nextPageToken")?))
            })?;
            out.issues.extend(page);
            next = token;
            out.more = !next.is_empty();
            if next.is_empty() || out.issues.len() >= limit {
                break;
            }
        }
        if out.issues.is_empty() {
            out.notes.push("Jira leaves out issues that this account may not see, and it does not say so".into());
        }
        Ok(out)
    }
}

impl CommentReader for Service {
    /// Reads the newest comments first, so the limit leaves out the oldest ones.
    fn list(&self, ctx: &Ctx, key: &str) -> Result<(Vec<Comment>, bool)> {
        let (mut out, mut seen, mut start) = (vec![], HashSet::new(), 0);
        loop {
            let query = values([("startAt", &start.to_string()), ("maxResults", "100"), ("orderBy", "-created")]);
            let c = get(format!("read the comments of {key}"), issue_path(key, "/comment"), query).about(key);
            let (total, page) = self.call(ctx, &c, |v| Ok((v.read_int("total")?, v.need_list("comments")?.iter().map(RawComment::read).collect::<Read<Vec<_>>>()?)))?;
            let n = page.len();
            // A new comment moves the others to the next page, so one of them can come twice.
            for x in page {
                if seen.insert(x.id.clone()) {
                    out.push(self.comment_of(key, x));
                }
            }
            start += n;
            let left = (start as i64) < total;
            if !left || n == 0 || out.len() >= MAX_COMMENTS {
                let more = left || out.len() > MAX_COMMENTS;
                out.truncate(MAX_COMMENTS);
                out.reverse();
                return Ok((out, more));
            }
        }
    }

    fn comment(&self, ctx: &Ctx, key: &str, id: &str) -> Result<Comment> {
        Ok(self.comment_of(key, self.raw_comment(ctx, key, id)?))
    }
}

impl Historian for Service {
    fn history(&self, ctx: &Ctx, key: &str) -> Result<Changelog> {
        let names: HashMap<&str, &str> = self.fields.iter().map(|(n, f)| (f.id.as_str(), n.as_str())).collect();
        let mut out = Changelog { key: key.into(), ..Changelog::default() };
        let mut start = 0;
        loop {
            let c = get(format!("read the changelog of {key}"), issue_path(key, "/changelog"), values([("startAt", &start.to_string()), ("maxResults", "100")])).about(key);
            let (last, total, n) = self.call(ctx, &c, |v| {
                let all = v.need_list("values")?;
                for v in all {
                    let author = v.read_object("author")?;
                    for i in v.need_list("items")? {
                        let (service_field, field_id) = (i.read_str("field")?, i.read_str("fieldId")?);
                        out.entries.push(Entry {
                            id: v.read_str("id")?,
                            created: v.read_str("created")?,
                            author: author.get("displayName").text().into(),
                            author_id: author.get("accountId").text().into(),
                            field: names.get(field_id.as_str()).map_or_else(|| service_field.clone(), |n| n.to_string()),
                            service_field,
                            field_id,
                            from: i.read_str("fromString")?,
                            to: i.read_str("toString")?,
                        });
                    }
                }
                Ok((v.read_bool("isLast")?, v.read_int("total")?, all.len()))
            })?;
            start += n;
            if last || n == 0 || total > 0 && start as i64 >= total {
                return Ok(out);
            }
            if start >= MAX_CHANGES {
                out.more = true;
                return Ok(out);
            }
        }
    }
}

impl Finder for Service {
    /// Jira searches the start of a name or of an e-mail. Accounts of apps and of customers are left out.
    fn find(&self, ctx: &Ctx, name: &str) -> Result<People> {
        // An anonymous call gives an empty result and no error, so the account is checked first.
        self.account(ctx)?;
        let mut out = People::default();
        for start in (0..MAX_PEOPLE).step_by(PEOPLE_PAGE) {
            let query = values([("query", name), ("startAt", &start.to_string()), ("maxResults", &PEOPLE_PAGE.to_string())]);
            let c = Call { scope: "read:jira-user", ..get(format!("find the person {}", quote(name)), "/rest/api/3/user/search", query) };
            let n = self.call(ctx, &c, |v| {
                let all = entries(v)?;
                for p in all {
                    let active = p.object()?.get("active").is_null() || p.read_bool("active")?;
                    let kind = p.read_str("accountType")?;
                    let person = Person { id: p.read_str("accountId")?, name: p.read_str("displayName")?, email: p.read_str("emailAddress")? };
                    if active && (kind.is_empty() || kind == "atlassian") {
                        out.people.push(person);
                    }
                }
                Ok(all.len())
            })?;
            if n < PEOPLE_PAGE {
                break;
            }
        }
        if out.people.is_empty() {
            out.notes.push("Jira gave no active person for this name; it gives the same empty answer when the account lacks the global permission to browse users and groups".into());
        }
        Ok(out)
    }

    fn person(&self, ctx: &Ctx, id: &str) -> Result<Person> {
        let cause = format!("the account {id} does not exist, or this account may not see it; Jira gives the same answer for both");
        let c = Call { scope: "read:jira-user", ..get(format!("read the person {id}"), "/rest/api/3/user", values([("accountId", id)])) };
        let c = c.gone(cause, "give the account id of the person, or the name after @");
        self.call(ctx, &c, |v| Ok(Person { id: v.read_str("accountId")?, name: v.read_str("displayName")?, email: String::new() }))
    }
}
