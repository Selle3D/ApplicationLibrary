//! Security flaws that have been reported: from NVD, which has them for all kinds of programs
//! under names of its own, from OSV, which has them for open source by its repository, and
//! from CISA, which lists those used in real attacks.

mod cvss;
mod nvd;
mod osv;
mod says;

use std::collections::{HashSet, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use applib_types::flaws::{Flaw, VersionFlaws};
use serde::Deserialize;

use crate::{Error, Result, net};

const NVD: &str = "https://services.nvd.nist.gov/rest/json/cves/2.0";
const OSV: &str = "https://api.osv.dev/v1/query";
const KEV: &str =
    "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json";
/// Two thousand reports are some tens of megabytes.
const MOST: u64 = 256 << 20;

/// How the reports are fetched.
pub trait Web: Send + Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>>;
    fn post(&self, url: &str, json: &str) -> Result<Vec<u8>>;
}

/// The internet, no faster than NVD allows: five questions in thirty seconds, or fifty with
/// the key in `NVD_API_KEY`.
pub struct Internet;

/// When NVD was asked last, by the whole program.
static ASKED: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());

impl Internet {
    fn turn(most: usize) {
        const SPAN: Duration = Duration::from_secs(31);
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.len() >= most
            && let Some(first) = asked.pop_front()
        {
            std::thread::sleep(SPAN.saturating_sub(first.elapsed()));
        }
        asked.push_back(Instant::now());
    }
}

fn body(
    answer: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Vec<u8>> {
    answer
        .and_then(|a| a.into_body().with_config().limit(MOST).read_to_vec())
        .map_err(|e| Error::Other(e.to_string()))
}

impl Web for Internet {
    fn get(&self, url: &str) -> Result<Vec<u8>> {
        if !url.starts_with(NVD) {
            return body(net::agent(url, false).get(url).call());
        }
        let key = std::env::var("NVD_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty());
        let mut again = 0;
        loop {
            Self::turn(if key.is_some() { 50 } else { 5 });
            let mut ask = net::agent(url, false).get(url);
            if let Some(key) = &key {
                ask = ask.header("apiKey", key.trim());
            }
            match ask.call() {
                // Too many questions from this network, or too much to do.
                Err(ureq::Error::StatusCode(403 | 429 | 503)) if again < 2 => {
                    again += 1;
                    std::thread::sleep(Duration::from_secs(15 * again));
                }
                answer => return body(answer),
            }
        }
    }

    fn post(&self, url: &str, json: &str) -> Result<Vec<u8>> {
        body(
            net::agent(url, false)
                .post(url)
                .header("Content-Type", "application/json")
                .send(json),
        )
    }
}

/// The application to look for.
pub struct Asked<'a> {
    pub name: &'a str,
    pub publisher: &'a str,
    /// What NVD calls it, when somebody chose that.
    pub products: Option<&'a [String]>,
    /// The addresses of its source code.
    pub repos: &'a [String],
    pub versions: &'a [String],
    /// A report nobody has looked into, and that names no version, counts from this day on.
    pub recent: &'a str,
}

#[derive(Debug, Default)]
pub struct Reports {
    pub products: Vec<String>,
    pub candidates: Vec<String>,
    pub problems: Vec<String>,
    pub versions: Vec<VersionFlaws>,
}

/// The ids of the flaws CISA knows to be used in attacks.
pub fn exploited(web: &dyn Web) -> Result<HashSet<String>> {
    #[derive(Deserialize)]
    struct List {
        vulnerabilities: Vec<One>,
    }
    #[derive(Deserialize)]
    struct One {
        #[serde(rename = "cveID")]
        id: String,
    }
    let list: List = parse("CISA", &web.get(KEV)?)?;
    Ok(list.vulnerabilities.into_iter().map(|v| v.id).collect())
}

fn parse<T: serde::de::DeserializeOwned>(who: &str, json: &[u8]) -> Result<T> {
    serde_json::from_slice(json)
        .map_err(|e| Error::Other(format!("the answer from {who} cannot be read: {e}")))
}

/// Everything reported of an application, for each of its versions.
pub fn look(web: &dyn Web, asked: &Asked<'_>, exploited: &HashSet<String>) -> Reports {
    let mut r = Reports {
        versions: asked
            .versions
            .iter()
            .map(|v| VersionFlaws {
                version: v.clone(),
                flaws: Vec::new(),
            })
            .collect(),
        ..Reports::default()
    };
    let known = nvd::look(web, asked, &mut r);
    osv::look(web, asked, &known, &mut r);
    for v in &mut r.versions {
        for f in &mut v.flaws {
            f.exploited = exploited.contains(&f.id);
        }
        v.flaws.sort_by(|a, b| {
            (b.sure, b.exploited, b.score, &b.id).cmp(&(a.sure, a.exploited, a.score, &a.id))
        });
    }
    r
}

/// Adds a flaw, or what this report knows more of one that is there.
fn add(flaws: &mut Vec<Flaw>, new: Flaw) {
    match flaws.iter_mut().find(|f| f.id == new.id) {
        Some(f) => {
            f.sure |= new.sure;
            f.score = f.score.or(new.score);
            for from in new.from {
                if !f.from.contains(&from) {
                    f.from.push(from);
                }
            }
        }
        None => flaws.push(new),
    }
}

/// The start of a text, on one line.
fn short(text: &str) -> String {
    const MOST: usize = 300;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MOST {
        return line;
    }
    let cut: String = line.chars().take(MOST).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests;
