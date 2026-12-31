//! The security flaws publicly reported for what is kept: `.applib\vulnerabilities.json`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{App, SourceKind, version};

names!(Reporter { Nvd = "NVD", Osv = "OSV" });

/// One reported flaw, as it concerns one version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flaw {
    /// Such as `CVE-2025-0411`.
    pub id: String,
    /// Its CVSS score in tenths, 78 for 7.8, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<u8>,
    pub summary: String,
    /// As `2026-11-07`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    /// CISA lists it as used in real attacks.
    #[serde(default)]
    pub exploited: bool,
    /// The report says that this version has it. Else it may, and someone has to look.
    pub sure: bool,
    pub from: Vec<Reporter>,
}

impl Flaw {
    pub fn severity(&self) -> &'static str {
        match self.score {
            None => "not scored",
            Some(90..) => "critical",
            Some(70..) => "high",
            Some(40..) => "medium",
            Some(1..) => "low",
            Some(0) => "none",
        }
    }

    /// `7.8 high`.
    pub fn rating(&self) -> String {
        match self.score {
            Some(s) => format!("{}.{} {}", s / 10, s % 10, self.severity()),
            None => self.severity().into(),
        }
    }

    /// Where it can be read about.
    pub fn url(&self) -> String {
        if self.id.starts_with("CVE-") {
            format!("https://nvd.nist.gov/vuln/detail/{}", self.id)
        } else {
            format!("https://osv.dev/vulnerability/{}", self.id)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionFlaws {
    pub version: String,
    /// The worst first.
    pub flaws: Vec<Flaw>,
}

fn yes() -> bool {
    true
}

/// What was found for one application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFlaws {
    pub source: SourceKind,
    pub id: String,
    /// When it was last checked; empty when it has not been.
    #[serde(default)]
    pub at: String,
    /// What NVD calls it, as `vendor:product`; more than one when NVD does.
    #[serde(default)]
    pub products: Vec<String>,
    /// Somebody chose `products`, and nothing is guessed. None chosen: NVD does not have it.
    #[serde(default)]
    pub by_hand: bool,
    /// What it may be called, for somebody to choose from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
    /// Why the answer is not whole; empty when it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// NVD or OSV did not answer, so it is worth asking again soon. A record from before this
    /// was kept does not tell.
    #[serde(default = "yes")]
    pub unanswered: bool,
    /// The versions kept, and the newest one the last scan found.
    #[serde(default)]
    pub versions: Vec<VersionFlaws>,
}

/// What can be said of one version. Never that it is safe.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Verdict {
    NotChecked,
    Flawed {
        sure: usize,
        /// Those that may concern it.
        maybe: usize,
        exploited: bool,
        /// The rating of the worst.
        worst: String,
    },
    NoneKnown,
    /// Nothing was found, but not every place could be asked.
    Unclear,
}

impl Verdict {
    pub fn label(&self) -> String {
        match self {
            Verdict::NotChecked => "Not checked".into(),
            Verdict::NoneKnown => "None known".into(),
            Verdict::Unclear => "Could not be checked".into(),
            Verdict::Flawed {
                sure, maybe, worst, ..
            } => match (sure, maybe) {
                (0, n) => format!("{n} may apply"),
                (n, 0) => format!("{n} known, worst {worst}"),
                (n, m) => format!("{n} known, worst {worst}; {m} may apply"),
            },
        }
    }

    /// What there is most to do about comes first.
    pub fn rank(&self) -> u8 {
        match self {
            Verdict::Flawed {
                exploited: true, ..
            } => 0,
            Verdict::Flawed { sure: 1.., .. } => 1,
            Verdict::Flawed { .. } => 2,
            Verdict::Unclear => 3,
            Verdict::NotChecked => 4,
            Verdict::NoneKnown => 5,
        }
    }
}

impl AppFlaws {
    pub fn new(app: &App) -> AppFlaws {
        AppFlaws {
            source: app.source,
            id: app.id.clone(),
            at: String::new(),
            products: Vec::new(),
            by_hand: false,
            candidates: Vec::new(),
            problems: Vec::new(),
            unanswered: false,
            versions: Vec::new(),
        }
    }

    pub fn of(&self, version: &str) -> &[Flaw] {
        self.versions
            .iter()
            .find(|v| v.version == version)
            .map_or(&[], |v| &v.flaws)
    }

    pub fn verdict(&self, version: &str) -> Verdict {
        if !self.versions.iter().any(|v| v.version == version) {
            return Verdict::NotChecked;
        }
        let flaws = self.of(version);
        if flaws.is_empty() {
            return if self.problems.is_empty() {
                Verdict::NoneKnown
            } else {
                Verdict::Unclear
            };
        }
        let sure = flaws.iter().filter(|f| f.sure).count();
        let worst = flaws.iter().filter(|f| f.sure).max_by_key(|f| f.score);
        Verdict::Flawed {
            sure,
            maybe: flaws.len() - sure,
            exploited: flaws.iter().any(|f| f.sure && f.exploited),
            worst: worst.map(Flaw::rating).unwrap_or_default(),
        }
    }

    /// Puts the versions newest first: as in `held`, where they are in that order, with each
    /// that is not kept before the first it is not below. One above `latest`, the newest the
    /// source has, comes last: it was withdrawn, or is from before numbers began anew.
    pub fn put_in_order(&mut self, held: &[&str], latest: Option<&str>) {
        let at = |v: &str| held.iter().position(|h| *h == v);
        let next = |v: &str| held.iter().position(|h| !version::newer(h, v));
        self.versions
            .sort_by(|a, b| version::compare(&b.version, &a.version));
        self.versions.sort_by_key(|v| match at(&v.version) {
            Some(i) => 2 * i + 1,
            None if latest.is_some_and(|l| version::newer(&v.version, l)) => usize::MAX,
            None => 2 * next(&v.version).unwrap_or(held.len()),
        });
    }

    /// The newest checked version after `version` that no flaw is known to concern. Goes by
    /// the order of the versions, not by their numbers; see [`AppFlaws::put_in_order`].
    pub fn better(&self, version: &str) -> Option<&str> {
        let at = self.versions.iter().position(|v| v.version == version)?;
        self.versions[..at]
            .iter()
            .find(|v| v.flaws.is_empty())
            .map(|v| v.version.as_str())
            .filter(|_| self.problems.is_empty())
    }
}

/// The last check of the library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Security {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub by: String,
    pub apps: Vec<AppFlaws>,
}

impl Security {
    pub fn app(&self, app: &App) -> Option<&AppFlaws> {
        self.apps.iter().find(|a| app.is(a.source, &a.id))
    }

    /// Puts it in the place of what was known of the same application.
    pub fn put(&mut self, new: AppFlaws) {
        self.apps
            .retain(|a| a.source != new.source || !a.id.eq_ignore_ascii_case(&new.id));
        self.apps.push(new);
    }
}

/// Whether a text is a name as NVD writes it: `vendor:product`.
pub fn product_problem(s: &str) -> Option<&'static str> {
    let part = |p: &str| {
        !p.is_empty()
            && p != "*"
            && p.chars()
                .all(|c| c.is_ascii_graphic() && !matches!(c, ':' | '*' | '?'))
    };
    match s.split_once(':') {
        Some((v, p)) if part(v) && part(p) => None,
        _ => Some("is not written as vendor:product, such as 7-zip:7-zip"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flaw(id: &str, score: u8, sure: bool) -> Flaw {
        Flaw {
            id: id.into(),
            score: Some(score),
            summary: String::new(),
            published: None,
            exploited: false,
            sure,
            from: vec![Reporter::Nvd],
        }
    }

    fn found(versions: Vec<(&str, Vec<Flaw>)>) -> AppFlaws {
        AppFlaws {
            source: SourceKind::Winget,
            id: "a".into(),
            at: "x".into(),
            products: vec!["a:a".into()],
            by_hand: false,
            candidates: vec![],
            problems: vec![],
            unanswered: false,
            versions: versions
                .into_iter()
                .map(|(v, flaws)| VersionFlaws {
                    version: v.into(),
                    flaws,
                })
                .collect(),
        }
    }

    #[test]
    fn nothing_found_is_only_said_when_everything_was_asked() {
        let mut a = found(vec![("1", vec![])]);
        assert_eq!(a.verdict("1"), Verdict::NoneKnown);
        assert_eq!(a.verdict("2"), Verdict::NotChecked);
        a.problems.push("NVD did not answer".into());
        assert_eq!(a.verdict("1"), Verdict::Unclear);
    }

    #[test]
    fn a_verdict_tells_known_from_possible() {
        let a = found(vec![
            ("3", vec![]),
            ("2", vec![flaw("B", 98, false)]),
            ("1", vec![flaw("A", 78, true), flaw("B", 98, false)]),
        ]);
        assert_eq!(
            a.verdict("1").label(),
            "1 known, worst 7.8 high; 1 may apply"
        );
        assert_eq!(a.verdict("2").label(), "1 may apply");
        assert_eq!(a.better("1"), Some("3"));
        assert_eq!(a.better("3"), None);
    }

    #[test]
    fn a_version_from_before_numbers_began_anew_is_not_better() {
        let bad = || vec![flaw("A", 78, true)];
        let mut a = found(vec![
            ("2019.1", vec![]),
            ("5.0", bad()),
            ("4.9", bad()),
            ("4.8", vec![]),
            ("5.1", vec![]),
        ]);
        let held = ["5.0", "4.9", "2019.1"];
        a.put_in_order(&held, Some("5.1"));
        let order: Vec<_> = a.versions.iter().map(|v| v.version.as_str()).collect();
        assert_eq!(order, ["5.1", "5.0", "4.9", "2019.1", "4.8"]);
        assert_eq!(a.better("4.9"), Some("5.1"));
        // Without a clean newer one, the old numbers are no answer.
        a.versions[0].flaws = bad();
        assert_eq!(a.better("4.9"), None);
        // What the source has now is not newer than one it withdrew.
        let mut a = found(vec![("2.0", bad()), ("1.8", bad()), ("1.9", vec![])]);
        a.put_in_order(&["2.0", "1.8"], Some("1.9"));
        assert_eq!((a.better("2.0"), a.better("1.8")), (None, Some("1.9")));
    }

    #[test]
    fn a_better_version_is_told_also_after_another_scan() {
        let bad = || vec![flaw("A", 78, true)];
        let checked = || found(vec![("26.05", bad()), ("26.06", vec![]), ("26.07", vec![])]);
        for latest in [Some("26.07"), Some("26.08"), None] {
            let mut a = checked();
            a.put_in_order(&["26.05"], latest);
            assert_eq!(a.better("26.05"), Some("26.07"), "{latest:?}");
        }
        // Not one that was withdrawn.
        let mut a = checked();
        a.put_in_order(&["26.05"], Some("26.06"));
        assert_eq!(a.better("26.05"), Some("26.06"));
    }

    #[test]
    fn a_product_has_a_vendor_and_a_name() {
        assert_eq!(product_problem(r"notepad-plus-plus:notepad\+\+"), None);
        for bad in ["7-zip", "a:*", "*:b", "a:b:c", "a: b", ":"] {
            assert!(product_problem(bad).is_some(), "{bad}");
        }
    }
}
