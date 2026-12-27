use super::Fixture;
use crate::*;
use docket_base::{Answer, Can, Code, Ctx, Error, Plan, Refusal, Result};
use std::sync::Arc;

const TEXT: &str = "A text with ünicode, \"quotes\", <tags>, *stars* & a\nsecond line";

/// A client that says yes to every plan.
pub fn client(service: SharedService, rules: Option<Arc<dyn Rules>>) -> Client {
    let yes = |_: &Ctx, _: &Plan| -> Result<Answer> { Ok(Answer::yes()) };
    Client::new(service, Config { confirm: Some(Arc::new(yes)), rules, ..Config::default() }).unwrap()
}

struct Run {
    f: Fixture,
    c: Client,
    ctx: Ctx,
    /// The name of the test, for a message.
    name: String,
}

/// A plan for one ability.
struct Case {
    name: &'static str,
    make: fn(&Run, &Client) -> Result<Plan>,
    /// Says if the write is there.
    there: fn(&Run, &Written) -> bool,
}

impl Run {
    fn new(name: &str, f: Fixture) -> Run {
        Run { c: client(f.service.clone(), None), f, ctx: Ctx::background(), name: name.into() }
    }

    fn ok<T>(&self, r: Result<T>) -> T {
        r.unwrap_or_else(|e| panic!("{}: {e}", self.name))
    }

    fn refused<T>(&self, r: Result<T>, codes: &[Code]) -> Refusal {
        let e: Error = match r {
            Ok(_) => panic!("{}: no refusal, want {codes:?}", self.name),
            Err(e) => e,
        };
        let x = e.refusal().filter(|x| codes.contains(&x.code)).unwrap_or_else(|| panic!("{}: got {e}, want {codes:?}", self.name)).clone();
        let whole = !x.tried.is_empty() && !x.cause.is_empty() && !x.next.is_empty() && x.service == self.f.service.info().name;
        assert!(whole, "{}: a part of the refusal is empty or wrong: {x:?}", self.name);
        assert!(self.f.secret.is_empty() || !x.text().contains(&self.f.secret), "{}: the refusal shows the token", self.name);
        x
    }

    fn issue(&self, key: &str) -> Issue {
        self.ok(self.c.show(&self.ctx, key, false))
    }

    fn comment_is_there(&self, w: &Written) -> bool {
        self.ok(self.c.show(&self.ctx, self.f.issue, true)).comments.iter().any(|c| c.id == w.comment_id && c.body == TEXT)
    }

    fn label(&self) -> String {
        self.f.service.info().label.1.split(',').next().unwrap_or("").into()
    }

    /// One plan for each ability that the service has.
    fn cases(&self) -> Vec<Case> {
        let (f, mut out) = (&self.f, vec![]);
        let mut add = |has: bool, c: Case| {
            if has {
                out.push(c);
            }
        };
        let comments = f.service.commenter().is_some();
        let edits = f.service.editor().is_some();
        add(comments, Case { name: "comment", make: |r, c| c.plan_comment(&r.ctx, r.f.issue, TEXT), there: Run::comment_is_there });
        add(comments && !f.own_comment.is_empty(), Case { name: "edit-comment", make: |r, c| c.plan_edit_comment(&r.ctx, r.f.issue, r.f.own_comment, TEXT), there: Run::comment_is_there });
        add(
            edits,
            Case {
                name: "set",
                make: |r, c| c.plan_edit(&r.ctx, r.f.other, &Set::from([("title".into(), vec!["New title".into()]), ("description".into(), vec![TEXT.into()])]), &[r.label()], &[]),
                there: |r, _| {
                    let i = r.issue(r.f.other);
                    i.title == "New title" && i.description == TEXT && i.labels.contains(&r.label())
                },
            },
        );
        add(
            edits && !f.person.is_empty(),
            Case { name: "assign", make: |r, c| c.plan_assign(&r.ctx, r.f.issue, r.f.person), there: |r, _| r.issue(r.f.issue).value("assignee").0.iter().map(|i| i.id.as_str()).eq([r.f.person]) },
        );
        add(
            !f.to.is_empty(),
            Case {
                name: "move",
                make: |r, c| c.plan_move(&r.ctx, r.f.issue, r.f.to, &r.f.move_set),
                there: |r, w| w.status.to_lowercase() == r.f.to.to_lowercase() && r.issue(r.f.issue).status == w.status,
            },
        );
        add(
            !f.relation.is_empty(),
            Case {
                name: "link",
                make: |r, c| c.plan_link(&r.ctx, r.f.issue, r.f.relation, r.f.other),
                there: |r, _| {
                    let has = |key: &str, relation: &str, other: &str| r.issue(key).links.iter().any(|l| l.key == other && l.relation == relation);
                    has(r.f.issue, r.f.relation, r.f.other) && has(r.f.other, r.f.back, r.f.issue)
                },
            },
        );
        add(
            !f.kind.is_empty() || f.creates,
            Case {
                name: "create",
                make: |r, c| {
                    let set = Set::from([("title".into(), vec!["A new one".into()]), ("description".into(), vec![TEXT.into()])]);
                    c.plan_create(&r.ctx, &NewIssue { project: r.f.project.into(), kind: r.f.kind.into(), set, labels: vec![r.label()] })
                },
                there: |r, w| {
                    let i = r.issue(&w.key);
                    i.title == "A new one" && i.description == TEXT && i.labels == [r.label()] && !w.link.is_empty()
                },
            },
        );
        add(
            f.service.attacher().is_some(),
            Case {
                name: "attach",
                make: |r, c| {
                    let folder = std::env::temp_dir().join(format!("docket-test-{}", docket_base::hash::random_text()));
                    docket_base::files::make_folder(&folder)?;
                    let file = folder.join("a.txt");
                    std::fs::write(&file, "one").unwrap();
                    c.plan_attach(&r.ctx, r.f.issue, &file.to_string_lossy())
                },
                there: |_, w| !w.attachment_id.is_empty(),
            },
        );
        out
    }

    /// Makes a project and changes it with every ability that the service has.
    fn manage(&self) {
        let (ctx, key, f) = (&self.ctx, self.f.new_project, &self.f);
        let rules = self.ok(RulesFile::parse(format!("projects: {{\"{key}\": {{delete: true}}}}").as_bytes()));
        let c = client(f.service.clone(), Some(Arc::new(rules)));
        let apply = |p: Result<Plan>| {
            let n = (f.writes)();
            let w = self.ok(c.apply(ctx, &self.ok(p)));
            assert!(w.different.is_empty() && w.note.is_empty() && (f.writes)() > n, "{}: {w:?}", self.name);
        };
        let read = || self.ok(c.project(ctx, key));
        let n = NewProject { key: key.into(), title: "A new project".into(), description: "What it is for.".into(), ..NewProject::default() };
        self.refused(client(f.reader.clone(), None).plan_edit_project(ctx, f.project, Some(&n.title), None), &[Code::MissingPermission]);
        let before = (f.writes)();
        let p = c.plan_create_project(ctx, &n);
        assert_eq!((f.writes)(), before, "{}: the plan sent a write", self.name);
        apply(p);
        assert_eq!((read().title, read().description), (n.title.clone(), n.description.clone()));
        self.refused(c.plan_create_project(ctx, &n), &[Code::Conflict]);
        apply(c.plan_edit_project(ctx, key, Some("Another title"), None));
        assert_eq!((read().title.as_str(), read().description), ("Another title", n.description));
        if f.service.status_editor().is_some() {
            apply(c.plan_add_status(ctx, key, "Wait"));
            apply(c.plan_rename_status(ctx, key, "Wait", "Wait for parts"));
            let now = read().statuses;
            assert!(now.iter().any(|s| s == "Wait for parts") && !now.iter().any(|s| s == "Wait"), "{now:?}");
            self.refused(c.plan_add_status(ctx, key, "Wait for parts"), &[Code::Conflict]);
        }
        if f.service.project_remover().is_some() {
            self.refused(self.c.plan_delete_project(ctx, key), &[Code::RuleViolation]); // without rules
            apply(c.plan_delete_project(ctx, key));
            self.refused(c.project(ctx, key), &[Code::NotFound, Code::NotVisibleOrNotFound]);
        }
    }
}

/// A service that fails for each call.
struct NoCall(SharedService);

impl Service for NoCall {
    fn info(&self) -> Info {
        self.0.info()
    }
    fn account(&self, _: &Ctx) -> Result<docket_base::Account> {
        panic!("a request with a wrong key")
    }
    fn rights(&self, _: &Ctx, _: &str, _: &str) -> Result<Rights> {
        panic!("a request with a wrong key")
    }
    fn issue(&self, _: &Ctx, _: &str) -> Result<Issue> {
        panic!("a request with a wrong key")
    }
}

/// Runs the tests that every module must pass. `open` gives a new service each time. Call it from one `#[test]`. A failure names the part.
pub fn contract(open: &dyn Fn() -> Fixture) {
    reads(open);
    let test = |name: &str| Run::new(name, open());
    if !open().new_project.is_empty() {
        test("a project is made, changed and deleted").manage();
        let r = test("a lost answer for a project is not sent again");
        let made = r.ok(r.c.plan_create_project(&r.ctx, &NewProject { key: r.f.new_project.into(), title: "New".into(), ..NewProject::default() }));
        (r.f.lose)();
        for _ in 0..2 {
            r.refused(r.c.apply(&r.ctx, &made), &[Code::OutcomeUnknown]);
        }
    }
    let each = |name: &str, skip: &[&str], f: &dyn Fn(&Run, &Case)| {
        for c in test(name).cases().iter().filter(|c| !skip.contains(&c.name)) {
            f(&test(&format!("{name}: {}", c.name)), c);
        }
    };
    let writes = |r: &Run, want: usize| assert_eq!((r.f.writes)(), want, "{}: the number of writes", r.name);

    each("a plan writes nothing, and apply does what it shows", &[], &|r, p| {
        let made = r.ok((p.make)(r, &r.c));
        writes(r, 0);
        let w = r.ok(r.c.apply(&r.ctx, &made));
        assert!(w.different.is_empty() && w.note.is_empty() && (p.there)(r, &w), "{}: {w:?}", r.name);
        writes(r, 1 + r.f.more.iter().find(|(n, _)| *n == p.name).map_or(0, |(_, n)| *n));
        r.refused(r.c.apply(&r.ctx, &made), &[Code::AlreadyApplied]);
    });
    each("a missing right is named before the write", &[], &|r, p| {
        // The reader can also be another person than the author of the comment.
        let codes: &[Code] = if p.name == "edit-comment" { &[Code::MissingPermission, Code::NoAccess] } else { &[Code::MissingPermission] };
        let x = r.refused((p.make)(r, &client(r.f.reader.clone(), None)), codes);
        assert!(x.code != Code::MissingPermission || !x.missing.is_empty(), "{}: the refusal names no right", r.name);
    });
    each("a lost answer is not sent again", &[], &|r, p| {
        let made = r.ok((p.make)(r, &r.c));
        (r.f.lose)();
        for _ in 0..2 {
            r.refused(r.c.apply(&r.ctx, &made), &[Code::OutcomeUnknown]);
        }
        writes(r, 1);
    });
    // An attachment is not read again.
    each("a write that did not happen is seen", &["attach"], &|r, p| {
        let made = r.ok((p.make)(r, &r.c));
        (r.f.drop)();
        let out = r.c.apply(&r.ctx, &made);
        match out {
            Ok(w) if p.name == "create" => assert!(!w.different.is_empty() || !w.note.is_empty(), "{}: {w:?}", r.name), // the service gave a key
            Err(_) if p.name == "create" => {}
            out => {
                r.refused(out, &[Code::OutcomeUnknown]);
            }
        }
    });
    // A second one of these is a new one.
    each("the same change again is a conflict", &["create", "comment", "attach"], &|r, p| {
        r.ok(r.c.apply(&r.ctx, &r.ok((p.make)(r, &r.c))));
        r.refused((p.make)(r, &r.c), &[Code::Conflict]);
        writes(r, 1);
    });
    // A new issue has no status before.
    each("another status makes the plan old", &["create"], &|r, p| {
        let made = r.ok((p.make)(r, &r.c));
        for k in [r.f.issue, r.f.other] {
            (r.f.change)(k, "status", "Another status");
        }
        r.refused(r.c.apply(&r.ctx, &made), &[Code::TargetChanged]);
        writes(r, 0);
    });
}

fn reads(open: &dyn Fn() -> Fixture) {
    let test = |name: &str| Run::new(name, open());

    let r = test("info");
    let i = r.f.service.info();
    assert!(!i.name.is_empty() && !i.title.is_empty() && (i.project.0)(r.f.project));
    assert_eq!((i.key.0)(r.f.issue), Some(r.f.project), "the project of a key");
    for n in ["title", "description"] {
        assert!(i.fields.iter().any(|f| f.name == n && f.kind == Kind::Text), "there is no field {n}");
    }

    let r = test("read");
    let i = r.issue(r.f.issue);
    assert!(i.key == r.f.issue && !i.title.is_empty() && !i.status.is_empty() && !i.link.is_empty(), "{i:?}");
    for f in r.f.service.info().fields {
        assert!(i.fields.contains_key(&f.name) || f.name == "title" || f.name == "description", "the issue does not have the field {}", f.name);
    }

    let r = test("a wrong key makes no request");
    let wrong = format!("../{}", r.f.issue);
    r.refused(client(Arc::new(NoCall(r.f.service.clone())), None).show(&r.ctx, &wrong, false), &[Code::InvalidInput]);

    let r = test("hidden and missing issues look the same");
    r.refused(r.c.show(&r.ctx, r.f.missing, false), &[Code::NotVisibleOrNotFound]);
    r.refused(client(r.f.guest.clone(), None).show(&r.ctx, r.f.issue, false), &[Code::NotVisibleOrNotFound]);

    let r = test("rights");
    r.ok(r.c.check(&r.ctx, r.f.project));
    for a in r.ok(r.f.service.rights(&r.ctx, r.f.project, "")).abilities {
        assert!(ABILITIES.contains(&a.name.as_str()), "unknown ability {}", a.name);
        assert!(a.can != Can::No, "the account of the service lacks {}", a.name);
    }
    for a in r.ok(r.f.reader.rights(&r.ctx, r.f.project, "")).abilities {
        assert!(a.can != Can::No || !a.missing.is_empty(), "no name for the missing right: {}", a.name);
    }

    let r = test("search");
    if r.f.service.searcher().is_some() {
        let got = r.ok(r.c.search(&r.ctx, r.f.query, 0, &[]));
        assert!(got.issues.iter().any(|i| i.key == r.f.issue && !i.title.is_empty() && !i.status.is_empty()), "{got:?}");
    }

    let r = test("projects");
    if r.f.service.projects().is_some() {
        let mine = |c: &Client| r.ok(c.projects(&r.ctx)).projects.into_iter().find(|p| p.key == r.f.project);
        assert!(mine(&r.c).is_some_and(|p| !p.title.is_empty() && matches!(p.access, Access::Write | Access::Admin)));
        assert!(mine(&client(r.f.reader.clone(), None)).is_none_or(|p| p.access == Access::Read));
        let p = r.ok(r.c.project(&r.ctx, r.f.project));
        assert!(p.key == r.f.project && !p.title.is_empty() && !p.link.is_empty(), "{p:?}");
        r.refused(client(r.f.guest.clone(), None).project(&r.ctx, r.f.project), &[Code::NotVisibleOrNotFound]);
    }

    let r = test("comments");
    if let Some(s) = r.f.service.comments().filter(|_| !r.f.other_comment.is_empty()) {
        let i = r.ok(r.c.show(&r.ctx, r.f.issue, true));
        for id in [r.f.own_comment, r.f.other_comment] {
            let c = i.comments.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("the comment {id}: {:?}", i.comments));
            assert!(!c.body.is_empty() && !c.author.is_empty() && !c.author_id.is_empty(), "{c:?}");
            assert_eq!(r.ok(s.comment(&r.ctx, r.f.issue, id)).body, c.body, "one comment has another text");
            r.refused(s.comment(&r.ctx, r.f.other, id), &[Code::NotFound, Code::NotVisibleOrNotFound]);
        }
        if r.f.service.commenter().is_some() {
            r.refused(r.c.plan_edit_comment(&r.ctx, r.f.issue, r.f.other_comment, "x"), &[Code::NoAccess]);
        }
    }

    let r = test("one person and never a guess");
    if r.f.service.finder().is_some() {
        r.refused(r.c.one_person(&r.ctx, r.f.several), &[Code::InvalidInput]);
        r.refused(r.c.one_person(&r.ctx, "nobody has this name"), &[Code::NotVisibleOrNotFound]);
    }
}
