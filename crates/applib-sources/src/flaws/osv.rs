//! OSV, which knows open source by the address of its repository. It answers the same for a
//! repository it does not know as for one without flaws, so its silence tells nothing.

use std::collections::HashMap;

use applib_types::flaws::{Flaw, Reporter};
use serde::Deserialize;
use serde_json::json;

use super::{Asked, OSV, Reports, Web, add, cvss, nvd, parse, says, short};
use crate::Result;

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    vulns: Vec<Vuln>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Vuln {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    details: String,
    published: Option<String>,
    withdrawn: Option<String>,
    #[serde(default)]
    severity: Vec<Severity>,
}

#[derive(Deserialize)]
struct Severity {
    score: String,
}

fn ask(web: &dyn Web, repo: &str, version: &str) -> Result<Vec<Vuln>> {
    let mut all = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..10 {
        let mut q = json!({
            "package": { "name": repo, "ecosystem": "GIT" },
            "version": version,
        });
        if let Some(t) = &token {
            q["page_token"] = json!(t);
        }
        let a: Answer = parse("OSV", &web.post(OSV, &q.to_string())?)?;
        all.extend(a.vulns);
        token = a.next_page_token.filter(|t| !t.is_empty());
        if token.is_none() {
            break;
        }
    }
    Ok(all)
}

/// `scores` are those NVD gave, by CVE.
pub fn look(
    web: &dyn Web,
    asked: &Asked<'_>,
    scores: &HashMap<String, Option<u8>>,
    r: &mut Reports,
) {
    let name = nvd::clean(asked.name);
    for repo in asked.repos {
        for v in &mut r.versions {
            let found = match ask(web, repo, &v.version) {
                Ok(f) => f,
                Err(e) => {
                    r.failed(Reporter::Osv, &e);
                    return;
                }
            };
            for one in found.into_iter().filter(|o| o.withdrawn.is_none()) {
                let ids = || std::iter::once(&one.id).chain(&one.aliases);
                let id = ids().find(|i| i.starts_with("CVE-")).unwrap_or(&one.id);
                let known = v.flaws.iter().any(|f| f.id == *id);
                // It takes every version before the mend to have the flaw, which the
                // report itself may know better.
                let says = says::affected(&one.details, &name, &v.version);
                if says == Some(false) && !known {
                    continue;
                }
                let text = if one.summary.is_empty() {
                    &one.details
                } else {
                    &one.summary
                };
                let own = || one.severity.iter().find_map(|s| cvss::score(&s.score));
                add(
                    &mut v.flaws,
                    Flaw {
                        id: id.clone(),
                        score: scores.get(id).copied().flatten().or_else(own),
                        summary: short(text),
                        published: one
                            .published
                            .as_deref()
                            .and_then(|p| p.get(..10))
                            .map(String::from),
                        exploited: false,
                        // It is of the program's own repository.
                        sure: says == Some(true)
                            && says::surely(&one.details, &name, &v.version, true),
                        from: vec![Reporter::Osv],
                    },
                );
            }
        }
    }
}
