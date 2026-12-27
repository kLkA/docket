use crate::{ask, entries, get, key_of, Read, Service, ADMIN_PROJECT, PERMITTED_PATH};
use docket_base::json::{map, Value as Json};
use docket_base::url::{escape_path, values};
use docket_base::{Ctx, Result};
use docket_core::{Access, Detail, Person, Project, ProjectReader, Projects, Service as _};
use std::collections::BTreeSet;

/// The largest number of projects or fields that a call reads.
pub const MAX_ENTRIES: usize = 1000;

pub fn project_path(key: &str) -> String {
    format!("/rest/api/3/project/{}", escape_path(key))
}

fn join(all: BTreeSet<String>) -> String {
    all.into_iter().collect::<Vec<_>>().join(", ")
}

impl Service {
    fn read_project(&self, v: &Json) -> Read<Project> {
        let key = key_of(v)?;
        Ok(Project { link: self.browse(&key), key, title: v.read_str("name")?, access: Access::Read, archived: v.read_bool("archived")?, ..Project::default() })
    }

    /// The keys of the projects where the account has all these permissions.
    fn permitted(&self, ctx: &Ctx, names: &[&str]) -> Result<BTreeSet<String>> {
        let names: Json = names.iter().map(|n| Json::from(*n)).collect();
        let c = ask("read the permissions of this account in the projects", PERMITTED_PATH, map([("permissions", names)]));
        self.call(ctx, &c, |v| v.need_list("projects")?.iter().map(|p| p.read_str("key")).collect())
    }
}

impl ProjectReader for Service {
    /// "write" means that the account may create and edit issues.
    fn list(&self, ctx: &Ctx) -> Result<Projects> {
        // An anonymous call gives an empty result and no error, so the account is checked first.
        self.account(ctx)?;
        let write = self.permitted(ctx, &["CREATE_ISSUES", "EDIT_ISSUES"])?;
        let admin = self.permitted(ctx, &[ADMIN_PROJECT])?;
        let mut out = Projects::default();
        loop {
            let c = get("read the projects", "/rest/api/3/project/search", values([("startAt", &out.projects.len().to_string()), ("maxResults", "100"), ("orderBy", "key")]));
            let (last, page) = self.call(ctx, &c, |v| Ok((v.read_bool("isLast")?, v.need_list("values")?.iter().map(|p| self.read_project(p)).collect::<Read<Vec<_>>>()?)))?;
            let empty = page.is_empty();
            for mut p in page {
                if admin.contains(&p.key) {
                    p.access = Access::Admin;
                } else if write.contains(&p.key) {
                    p.access = Access::Write;
                }
                out.projects.push(p);
            }
            if last || empty {
                return Ok(out);
            }
            if out.projects.len() >= MAX_ENTRIES {
                out.more = true;
                return Ok(out);
            }
        }
    }

    fn project(&self, ctx: &Ctx, key: &str) -> Result<Project> {
        let (tried, about) = (format!("read the project {key}"), format!("the project {key}"));
        let (mut out, kind) = self.call(ctx, &get(&tried, project_path(key), values([])).about(&about), |v| {
            let mut out = self.read_project(v)?;
            out.description = v.read_str("description")?;
            let lead = v.read_object("lead")?;
            if lead.is_object() {
                out.owner = Some(Person { id: lead.get("accountId").text().into(), name: lead.get("displayName").text().into(), email: String::new() });
            }
            let managed = if v.read_bool("simplified")? { "managed by the team" } else { "managed by the company" };
            Ok((out, format!("{}, {managed}", v.read_str("projectTypeKey")?)))
        })?;
        let names = [ADMIN_PROJECT, "CREATE_ISSUES", "EDIT_ISSUES"];
        let have = self.permissions(ctx, &get(&tried, "/rest/api/3/mypermissions", values([("projectKey", key), ("permissions", &names.join(","))])), &names)?;
        if have.contains(&names[0]) {
            out.access = Access::Admin;
        } else if have.len() == 2 {
            out.access = Access::Write;
        }
        let (kinds, statuses) = self.call(ctx, &get(&tried, project_path(key) + "/statuses", values([])).about(&about), |v| {
            let (mut kinds, mut statuses) = (BTreeSet::new(), BTreeSet::new());
            for t in entries(v)? {
                kinds.insert(t.read_str("name")?);
                for s in t.need_list("statuses")? {
                    statuses.insert(s.read_str("name")?);
                }
            }
            Ok((kinds, statuses))
        })?;
        out.details = vec![Detail::new("type", kind), Detail::new("issue types", join(kinds))];
        out.statuses = statuses.into_iter().collect();
        Ok(out)
    }
}
