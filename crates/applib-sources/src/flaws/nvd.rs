//! NVD, the American national vulnerability database. A report that has been looked into
//! names products as `cpe:2.3:a:vendor:product:version:…`, often with a range of versions.
//! The versions are compared here: asked for one version, NVD leaves out reports.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use applib_types::flaws::{Flaw, Reporter};
use applib_types::version::compare;
use serde::Deserialize;

use super::{Asked, NVD, Reports, Web, add, parse, says, short};
use crate::Result;

/// Most reports in one answer; NVD gives no more.
const PAGE: usize = 2000;
/// Most answers read for one question. Chrome, with the most reports of all, has five.
const PAGES: usize = 15;
/// Most names offered to choose from.
const OFFERED: usize = 12;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    total_results: usize,
    vulnerabilities: Vec<Holder>,
}

#[derive(Deserialize)]
struct Holder {
    cve: Cve,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cve {
    id: String,
    published: Option<String>,
    #[serde(default)]
    vuln_status: String,
    #[serde(default)]
    descriptions: Vec<Text>,
    /// By the version of CVSS. Not everything here is a score.
    #[serde(default)]
    metrics: HashMap<String, Vec<Metric>>,
    #[serde(default)]
    configurations: Vec<Configuration>,
}

#[derive(Deserialize)]
struct Text {
    lang: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metric {
    #[serde(rename = "type", default)]
    kind: String,
    cvss_data: Option<Cvss>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cvss {
    base_score: Option<f64>,
}

#[derive(Deserialize)]
struct Configuration {
    #[serde(default)]
    operator: Option<String>,
    #[serde(default)]
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    #[serde(default)]
    cpe_match: Vec<Match>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Match {
    vulnerable: bool,
    criteria: String,
    version_start_including: Option<String>,
    version_start_excluding: Option<String>,
    version_end_including: Option<String>,
    version_end_excluding: Option<String>,
}

/// The parts of a `cpe:2.3:` name; a `:` in one is written `\:`.
fn parts(cpe: &str) -> Vec<&str> {
    let mut all = Vec::new();
    let (mut start, mut skip) = (0, false);
    for (i, c) in cpe.char_indices() {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            ':' => {
                all.push(&cpe[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    all.push(&cpe[start..]);
    all
}

fn plain(part: &str) -> String {
    part.replace('\\', "")
}

/// Letters and digits alone, to compare names that are written differently.
fn bare(s: &str) -> String {
    s.replace('+', "plus")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Cve {
    fn text(&self) -> &str {
        let of = |d: &&Text| d.lang == "en";
        self.descriptions
            .iter()
            .find(of)
            .map_or("", |d| d.value.as_str())
    }

    pub fn score(&self) -> Option<u8> {
        [
            "cvssMetricV31",
            "cvssMetricV30",
            "cvssMetricV40",
            "cvssMetricV2",
        ]
        .iter()
        .filter_map(|v| self.metrics.get(*v))
        .find_map(|all| {
            let score = |m: &Metric| m.cvss_data.as_ref()?.base_score;
            // NVD's own, before that of whoever sent the report.
            let own = all.iter().filter(|m| m.kind == "Primary").find_map(score);
            own.or_else(|| all.iter().find_map(score))
        })
        .map(|s| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let tenths = (s * 10.0).round().clamp(0.0, 100.0) as u8;
            tenths
        })
    }

    fn day(&self) -> &str {
        self.published
            .as_deref()
            .and_then(|p| p.get(..10))
            .unwrap_or("")
    }

    fn flaw(&self, sure: bool) -> Flaw {
        Flaw {
            id: self.id.clone(),
            score: self.score(),
            summary: short(self.text()),
            published: Some(self.day().to_string()).filter(|d| !d.is_empty()),
            exploited: false,
            sure,
            from: vec![Reporter::Nvd],
        }
    }

    fn matches(&self) -> impl Iterator<Item = &Match> {
        self.configurations
            .iter()
            .flat_map(|c| &c.nodes)
            .flat_map(|n| &n.cpe_match)
    }

    /// Whether `version` of one of the products has it: surely, perhaps, or not.
    fn affects(&self, products: &[String], version: &str, extended: bool) -> Option<bool> {
        let mut worst = None;
        for c in &self.configurations {
            let mine = |m: &&Match| {
                let p = parts(&m.criteria);
                p.len() > 5 && products.contains(&format!("{}:{}", p[3], p[4]))
            };
            // "On macOS" and the like is a node of its own that must hold as well.
            let elsewhere = c.operator.as_deref() == Some("AND")
                && c.nodes.iter().any(|n| {
                    !n.cpe_match.is_empty()
                        && n.cpe_match.iter().all(|m| {
                            m.criteria.starts_with("cpe:2.3:o:")
                                && !m.criteria.starts_with("cpe:2.3:o:microsoft:")
                        })
                });
            if elsewhere {
                continue;
            }
            for m in c.nodes.iter().flat_map(|n| &n.cpe_match).filter(mine) {
                worst = worst.max(m.has(version, extended));
            }
        }
        worst
    }
}

impl Match {
    /// `Some(false)` when it may be another edition than the one kept.
    fn has(&self, version: &str, extended: bool) -> Option<bool> {
        if !self.vulnerable {
            return None;
        }
        let p = parts(&self.criteria);
        let part = |i: usize| p.get(i).copied().filter(|v| !matches!(*v, "*" | "-" | ""));
        // Made for something else than Windows: Android, WordPress.
        if part(10).is_some_and(|sw| !sw.starts_with("windows")) {
            return None;
        }
        let edition = part(9).or(part(7));
        if (edition == Some("esr")) != extended
            && (edition == Some("esr") || p.get(9) == Some(&"-"))
        {
            return None;
        }
        let end = |to: &Option<String>, ok: fn(Ordering) -> bool| {
            to.as_ref().is_none_or(|to| ok(compare(version, to)))
        };
        let hit = match p.get(5).copied()? {
            "-" => false,
            "*" => {
                end(&self.version_start_including, Ordering::is_ge)
                    && end(&self.version_start_excluding, Ordering::is_gt)
                    && end(&self.version_end_including, Ordering::is_le)
                    && end(&self.version_end_excluding, Ordering::is_lt)
            }
            one => {
                compare(version, &plain(one)) == Ordering::Equal
                    // `3.0:rc1` is that candidate and not 3.0.
                    && part(6).is_none_or(|u| version.to_lowercase().contains(&plain(u)))
            }
        };
        // Acrobat's "continuous" is the one everybody has.
        hit.then_some(edition.is_none_or(|e| matches!(e, "esr" | "continuous")))
    }
}

fn encoded(s: &str) -> String {
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b.into());
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

fn page(web: &dyn Web, question: &str, start: usize) -> Result<Answer> {
    let url = format!("{NVD}?{question}&noRejected&resultsPerPage={PAGE}&startIndex={start}");
    parse("NVD", &web.get(&url)?)
}

/// Every report of products whose name matches, such as `*:7-zip`.
fn named(web: &dyn Web, product: &str) -> Result<Vec<Cve>> {
    let question = format!(
        "virtualMatchString={}",
        encoded(&format!("cpe:2.3:a:{product}"))
    );
    let mut all: Vec<Cve> = Vec::new();
    for _ in 0..PAGES {
        let a = page(web, &question, all.len())?;
        let done = a.vulnerabilities.is_empty();
        all.extend(a.vulnerabilities.into_iter().map(|h| h.cve));
        if done || all.len() >= a.total_results {
            return Ok(all);
        }
    }
    Err(crate::Error::Other(format!(
        "NVD has more reports of {product} than can be read"
    )))
}

/// The newest reports that mention `name`.
fn mentioned(web: &dyn Web, name: &str) -> Result<Vec<Cve>> {
    let question = format!("keywordSearch={}&keywordExactMatch", encoded(name));
    let mut a = page(web, &question, 0)?;
    // The oldest come first.
    if a.total_results > PAGE {
        a = page(web, &question, a.total_results - PAGE)?;
    }
    Ok(a.vulnerabilities.into_iter().map(|h| h.cve).collect())
}

/// The name without what tells one installer from another: `Mozilla Firefox (x64 sv-SE)`.
pub fn clean(name: &str) -> String {
    let start = name.split(['(', '[']).next().unwrap_or(name);
    let start = if start.trim().is_empty() { name } else { start };
    let mut words: Vec<_> = start.split_whitespace().collect();
    while words.len() > 1
        && words.last().is_some_and(|w| {
            let w = w.to_lowercase();
            let version = w.strip_prefix('v').unwrap_or(&w);
            matches!(
                w.as_str(),
                "x64" | "x86" | "64-bit" | "32-bit" | "arm64" | "-"
            ) || (version.contains('.') && version.chars().all(|c| c.is_ascii_digit() || c == '.'))
        })
    {
        words.pop();
    }
    words.join(" ")
}

/// What NVD would call a program: `VLC media player` is `vlc_media_player`.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            ' ' => out.push('_'),
            c if c.is_ascii_punctuation() && !"-._".contains(c) => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// The names to look for, the likeliest first: also without the publisher, as NVD has
/// `mozilla:firefox` for Mozilla Firefox.
fn slugs(name: &str, publisher: &str) -> Vec<String> {
    let mut all = vec![slug(name)];
    if let (Some(first), Some((start, rest))) =
        (publisher.split_whitespace().next(), name.split_once(' '))
        && first.eq_ignore_ascii_case(start)
    {
        all.insert(0, slug(rest));
    }
    all
}

/// Whether a vendor in NVD is who publishes the program.
fn vendor_is(vendor: &str, publisher: &str) -> bool {
    let (v, by) = (bare(vendor), bare(publisher));
    (v.len() >= 3 && by.starts_with(&v)) || (by.len() >= 3 && v.starts_with(&by))
}

/// The products of the reports that `keep` takes, the most often named first.
fn products(all: &[Cve], keep: impl Fn(&str, &str) -> bool) -> Vec<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    for m in all.iter().flat_map(Cve::matches) {
        let p = parts(&m.criteria);
        if p.len() > 5 && p[2] == "a" && keep(p[3], p[4]) {
            *count.entry(format!("{}:{}", p[3], p[4])).or_default() += 1;
        }
    }
    let mut list: Vec<_> = count.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.into_iter().map(|(p, _)| p).collect()
}

/// The vendor's other names for the same program: in at least every fourth of its reports,
/// as `acrobat_reader_dc` is in those of `acrobat_reader`, which it took over from. One that
/// is there now and then, such as `firefox_esr`, is a program of its own.
fn also_called(all: &[Cve], products: &[String]) -> Vec<String> {
    let names = |c: &Cve| -> HashSet<String> {
        c.matches()
            .map(|m| parts(&m.criteria))
            .filter(|p| p.len() > 5 && p[2] == "a")
            .map(|p| format!("{}:{}", p[3], p[4]))
            .collect()
    };
    let mut count: HashMap<String, usize> = HashMap::new();
    for name in all.iter().flat_map(names) {
        *count.entry(name).or_default() += 1;
    }
    let mut more: Vec<_> = products
        .iter()
        .flat_map(|p| {
            let own = count.get(p).copied().unwrap_or(0);
            let longer = format!("{p}_");
            count
                .iter()
                .filter(move |(n, times)| n.starts_with(&longer) && **times * 4 >= own)
                .map(|(n, _)| n.clone())
        })
        .collect();
    more.sort();
    more
}

/// Finds the reports and tells the scores of all that were read, for others that lack them.
pub fn look(web: &dyn Web, asked: &Asked<'_>, r: &mut Reports) -> HashMap<String, Option<u8>> {
    let name = clean(asked.name);
    let mut all = Vec::new();
    if let Some(chosen) = asked.products {
        r.products = chosen.to_vec();
        for p in chosen {
            match named(web, p) {
                // Also what a name that is not written as in NVD gives.
                Ok(found) if found.is_empty() => {
                    r.problems.push(format!("NVD has no reports of {p}"));
                }
                Ok(found) => all.extend(found),
                Err(e) => r.failed(Reporter::Nvd, &e),
            }
        }
    } else {
        for slug in slugs(&name, asked.publisher) {
            match named(web, &format!("*:{slug}")) {
                Ok(found) => {
                    // What is left of a name without its first word may be anything: Studio.
                    let whole = slug == self::slug(&name);
                    r.products = products(&found, |v, p| {
                        // The program's own project, such as `putty:putty`, by its whole name.
                        let own = whole && bare(v) == bare(p);
                        p == slug && (own || vendor_is(v, asked.publisher))
                    });
                    if !r.products.is_empty() || whole {
                        r.candidates.extend(products(&found, |_, p| p == slug));
                    }
                    all = found;
                    if !r.products.is_empty() {
                        break;
                    }
                }
                Err(e) => {
                    r.failed(Reporter::Nvd, &e);
                    break;
                }
            }
        }
    }
    if asked.products.is_none() {
        for name in also_called(&all, &r.products) {
            match named(web, &name) {
                Ok(found) => all.extend(found),
                Err(e) => r.failed(Reporter::Nvd, &e),
            }
            r.candidates.push(name.clone());
            r.products.push(name);
        }
    }
    let extended = says::words(asked.name).iter().any(|w| w == "esr");
    for v in &mut r.versions {
        for cve in &all {
            if let Some(sure) = cve.affects(&r.products, &v.version, extended) {
                add(&mut v.flaws, cve.flaw(sure));
            }
        }
    }

    // A name such as Git is in reports of everything.
    let telling = bare(&name).len() >= 4;
    let written = if telling {
        mentioned(web, &name).unwrap_or_else(|e| {
            r.failed(Reporter::Nvd, &e);
            Vec::new()
        })
    } else {
        Vec::new()
    };
    let wanted = bare(&name);
    r.candidates.extend(products(&all, |v, p| {
        let start = format!("{v}:{p}");
        r.products
            .iter()
            .any(|own| start.starts_with(&format!("{own}_")))
    }));
    r.candidates.extend(products(&written, |v, p| {
        let p = bare(p);
        p.contains(&wanted) || (vendor_is(v, asked.publisher) && wanted.contains(&p))
    }));
    let mut seen = Vec::new();
    r.candidates.retain(|c| {
        let new = !seen.contains(c);
        seen.push(c.clone());
        new
    });
    r.candidates.truncate(OFFERED);
    for cve in &written {
        // One with products is above, when it is this one's.
        if !cve.configurations.is_empty()
            || cve.vuln_status == "Rejected"
            || !says::about(cve.text(), &name)
        {
            continue;
        }
        let subject = says::subject(cve.text(), &name, asked.publisher);
        for v in &mut r.versions {
            match says::affected(cve.text(), &name, &v.version) {
                Some(true) => {
                    let sure = says::surely(cve.text(), &name, &v.version, subject);
                    add(&mut v.flaws, cve.flaw(sure));
                }
                None if cve.day() >= asked.recent => add(&mut v.flaws, cve.flaw(false)),
                _ => {}
            }
        }
    }
    if r.products.is_empty() && r.problems.is_empty() {
        r.problems
            .push(match (asked.products, r.candidates.is_empty()) {
                (Some(_), _) => "Somebody chose that NVD does not have it".into(),
                (None, true) => "NVD has no product of this name".into(),
                (None, false) => "It is not clear which product in NVD it is".into(),
            });
    }
    all.iter()
        .chain(&written)
        .map(|c| (c.id.clone(), c.score()))
        .collect()
}
