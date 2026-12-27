use crate::names::kind_of;
use crate::projects::{project_path, MAX_ENTRIES};
use crate::{ask, get, refused, Call, Read, Service, COUNT_PATH};
use docket_base::http::{Body, Request};
use docket_base::json::{map, Value as Json};
use docket_base::text::quote;
use docket_base::url::{escape_path, values, Values};
use docket_base::{Code, Ctx, Result};
use docket_core::{CustomField, CustomFields, Detail, FieldEditor, FieldReader, Kind, Loss, NewProject, ProjectCreator, ProjectEditor, ProjectOption, ProjectRemover, Service as _};

const TEMPLATE: &str = "com.pyxis.greenhopper.jira:gh-simplified-kanban-classic";

/// A request that changes the site and no issue.
fn administer(tried: impl Into<String>, method: &'static str, path: impl Into<String>, body: Body, about: impl Into<String>) -> Call {
    let http = Request { tried: tried.into(), method, path: path.into(), body, write: true, ..Request::default() };
    Call { http, scope: "manage:jira-configuration", about: about.into(), gone: None, look: "look at it in the browser; write again only if the change is not there".into() }
}

impl ProjectCreator for Service {
    fn options(&self) -> Vec<ProjectOption> {
        vec![
            ProjectOption { name: "type", help: "software, business or service_desk", default: "software" },
            ProjectOption { name: "template", help: "key of a template of Jira that fits the type", default: TEMPLATE },
            ProjectOption { name: "lead", help: "account id of the lead; without it the account of the token", default: "" },
        ]
    }

    fn create(&self, ctx: &Ctx, p: &NewProject) -> Result<String> {
        let option = |n: &str| p.options.get(n).cloned().unwrap_or_default();
        let lead = match option("lead") {
            l if l.is_empty() => self.account(ctx)?.id,
            l => l,
        };
        let mut body =
            map([("key", (&p.key).into()), ("name", (&p.title).into()), ("projectTypeKey", option("type").into()), ("projectTemplateKey", option("template").into()), ("leadAccountId", lead.into())]);
        if !p.description.is_empty() {
            body.set("description", (&p.description).into());
        }
        self.call(ctx, &administer(format!("create the project {}", p.key), "POST", "/rest/api/3/project", Body::Json(body), ""), |v| v.read_str("key"))
    }
}

impl ProjectEditor for Service {
    fn edit(&self, ctx: &Ctx, key: &str, title: Option<&str>, description: Option<&str>) -> Result<()> {
        let mut body = map([]);
        for (name, value) in [("name", title), ("description", description)] {
            if let Some(v) = value {
                body.set(name, v.into());
            }
        }
        let c = administer(format!("change the project {key}"), "PUT", project_path(key), Body::Json(body), format!("the project {key}"));
        self.tell(ctx, &Call { scope: "manage:jira-project", ..c })
    }
}

impl ProjectRemover for Service {
    fn loss(&self, ctx: &Ctx, key: &str) -> Result<Loss> {
        let c = ask(format!("count the issues of the project {key}"), COUNT_PATH, map([("jql", format!("project = \"{key}\"").into())]));
        let count = self.call(ctx, &c, |v| v.read_int("count"))?;
        Ok(Loss {
            items: vec![Detail::new("issues that this account sees, about", count.to_string())],
            restore: "Jira puts it into the recycle bin for 60 days, and an administrator can restore it until then".into(),
            notes: vec![],
        })
    }

    fn remove(&self, ctx: &Ctx, key: &str) -> Result<()> {
        let mut c = administer(format!("delete the project {key}"), "DELETE", project_path(key), Body::None, format!("the project {key}"));
        c.http.query = values([("enableUndo", "true")]);
        self.tell(ctx, &c)
    }
}

/// A custom field as Jira gives it.
struct SiteField {
    id: String,
    name: String,
    kind: String,
    items: String,
    screens: i64,
    contexts: i64,
    locked: bool,
}

impl SiteField {
    fn read(v: &Json) -> Read<SiteField> {
        let schema = v.read_object("schema")?;
        Ok(SiteField {
            id: v.read_str("id")?,
            name: v.read_str("name")?,
            kind: schema.read_str("type")?,
            items: schema.read_str("items")?,
            screens: v.read_int("screensCount")?,
            contexts: v.read_int("contextsCount")?,
            locked: v.read_bool("isLocked")?,
        })
    }
}

impl Service {
    fn search_fields(&self, ctx: &Ctx, tried: &str, mut query: Values) -> Result<(Vec<SiteField>, bool)> {
        // An anonymous call gives fewer fields and no error, so the account is checked first.
        self.account(ctx)?;
        let mut out = vec![];
        loop {
            query.extend(values([("type", "custom"), ("maxResults", "50"), ("startAt", &out.len().to_string())]));
            let (last, page) = self
                .call(ctx, &get(tried, "/rest/api/3/field/search", query.clone()), |v| Ok((v.read_bool("isLast")?, v.need_list("values")?.iter().map(SiteField::read).collect::<Read<Vec<_>>>()?)))?;
            let end = last || page.is_empty();
            out.extend(page);
            if end || out.len() >= MAX_ENTRIES {
                return Ok((out, !end));
            }
        }
    }

    /// Reads the number of a project, which some calls want in place of the key.
    fn project_id(&self, ctx: &Ctx, tried: &str, key: &str) -> Result<String> {
        let c = get(tried, project_path(key), values([])).about(format!("the project {key}"));
        let (id, simplified) = self.call(ctx, &c, |v| Ok((v.read_str("id")?, v.read_bool("simplified")?)))?;
        if simplified {
            let cause = format!("the project {key} is managed by the team, and its fields belong to it alone");
            return Err(refused(Code::ServiceRefused, tried, cause, "change its fields in the browser, in the settings of the project").into());
        }
        Ok(id)
    }

    fn associate(&self, ctx: &Ctx, tried: String, method: &'static str, project: &str, id: &str) -> Result<()> {
        let Ok(number) = self.project_id(ctx, &tried, project)?.parse::<i64>() else {
            return Err(refused(Code::ServiceUnavailable, tried, format!("Jira gave no number for the project {project}"), "try later").into());
        };
        let one = |kind: &str, id: Json| Json::Array(vec![map([("type", kind.into()), ("identifier", id)])]);
        let body = map([("associationContexts", one("PROJECT_ID", number.into())), ("fields", one("FIELD_ID", id.into()))]);
        self.tell(ctx, &administer(tried, method, "/rest/api/3/field/association", Body::Json(body), format!("the field {id} or the project {project}")))
    }
}

impl FieldReader for Service {
    fn read(&self, ctx: &Ctx, project: &str) -> Result<CustomFields> {
        let (mut tried, mut query) = ("read the custom fields".to_string(), Values::new());
        if !project.is_empty() {
            tried += &format!(" of the project {project}");
            query = values([("projectIds", &self.project_id(ctx, &tried, project)?)]);
        }
        let (list, more) = self.search_fields(ctx, &tried, query)?;
        let field = |f: SiteField| {
            let many = f.kind == "array";
            let kind = if many { f.items } else { f.kind };
            let name = self.cfg.fields.iter().find(|(_, x)| x.id == f.id).map_or(String::new(), |(n, _)| n.clone());
            CustomField { id: f.id, title: f.name, kind: kind_of(&kind).map_or(kind, |k| k.name().into()), many, name }
        };
        Ok(CustomFields { fields: list.into_iter().map(field).collect(), more })
    }
}

/// The type and the searcher of Jira.
fn new_type(kind: Kind, many: bool) -> Option<(&'static str, &'static str)> {
    Some(match (kind, many) {
        (Kind::Text, false) => ("textarea", "textsearcher"),
        (Kind::Number, false) => ("float", "exactnumber"),
        (Kind::Date, false) => ("datepicker", "daterange"),
        (Kind::Option, false) => ("select", "multiselectsearcher"),
        (Kind::Option, true) => ("multiselect", "multiselectsearcher"),
        (Kind::Person, false) => ("userpicker", "userpickergroupsearcher"),
        (Kind::Person, true) => ("multiuserpicker", "userpickergroupsearcher"),
        _ => return None,
    })
}

impl FieldEditor for Service {
    fn create(&self, ctx: &Ctx, title: &str, kind: Kind, many: bool) -> Result<String> {
        const PREFIX: &str = "com.atlassian.jira.plugin.system.customfieldtypes:";
        let tried = format!("create the custom field {}", quote(title));
        let Some((kind, searcher)) = new_type(kind, many) else {
            let cause = format!("Jira has no field for several values of the type {}", kind.name());
            return Err(refused(Code::InvalidInput, tried, cause, "use option or person, or leave --many out").into());
        };
        let body = map([("name", title.into()), ("type", format!("{PREFIX}{kind}").into()), ("searcherKey", format!("{PREFIX}{searcher}").into())]);
        let look = "docket field list shows if it is there; Jira allows two fields with one title, so do not send it again before that".into();
        self.call(ctx, &Call { look, ..administer(tried, "POST", "/rest/api/3/field", Body::Json(body), "") }, |v| v.read_str("id"))
    }

    fn attach(&self, ctx: &Ctx, project: &str, id: &str) -> Result<()> {
        self.associate(ctx, format!("add the field {id} to the project {project}"), "PUT", project, id)
    }

    fn detach(&self, ctx: &Ctx, project: &str, id: &str) -> Result<()> {
        self.associate(ctx, format!("take the field {id} from the project {project}"), "DELETE", project, id)
    }

    fn notes(&self, _: &Ctx, _: &str, _: &str) -> Result<Vec<String>> {
        Ok(vec!["other projects with the same field configuration in Jira change too".into()])
    }

    fn loss(&self, ctx: &Ctx, id: &str) -> Result<Loss> {
        let tried = format!("read the use of the field {id}");
        let (list, _) = self.search_fields(ctx, &tried, values([("id", id), ("expand", "screensCount,contextsCount,isLocked")]))?;
        let [f] = &list[..] else {
            let cause = format!("there is no custom field {id}, or this account may not see it");
            return Err(refused(Code::NotVisibleOrNotFound, tried, cause, "docket field list shows the ids").into());
        };
        if f.locked {
            return Err(refused(Code::ServiceRefused, tried, "Jira or an app locks this field", "leave it").into());
        }
        Ok(Loss {
            items: vec![Detail::new("screens with it", f.screens.to_string()), Detail::new("contexts", f.contexts.to_string())],
            restore: "Jira puts it into the trash for 60 days, and an administrator can restore it until then".into(),
            notes: vec!["every issue of every project loses its value while the field is in the trash".into()],
        })
    }

    fn remove(&self, ctx: &Ctx, id: &str) -> Result<()> {
        self.tell(ctx, &administer(format!("delete the field {id}"), "POST", format!("/rest/api/3/field/{}/trash", escape_path(id)), Body::None, format!("the field {id}")))
    }
}
