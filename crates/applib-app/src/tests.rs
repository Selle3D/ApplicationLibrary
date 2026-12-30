use super::*;
use applib_sources::{Error as SourceError, FetchedFile, Offer};
use applib_types::{Arch, Kind, Role, Scope};
use std::sync::Mutex;

type Listed = Vec<(&'static str, Vec<&'static str>)>;
type Answer = applib_sources::Result<Vec<String>>;

/// A source whose applications and versions the test decides.
#[derive(Clone)]
struct Fake {
    kind: SourceKind,
    versions: std::sync::Arc<Mutex<Listed>>,
    /// The kind of installer there is.
    offers: std::sync::Arc<Mutex<Kind>>,
    asked: std::sync::Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn new(kind: SourceKind, versions: &[(&'static str, &[&'static str])]) -> Fake {
        let versions = versions.iter().map(|(i, v)| (*i, v.to_vec())).collect();
        Fake {
            kind,
            versions: std::sync::Arc::new(Mutex::new(versions)),
            offers: std::sync::Arc::new(Mutex::new(Kind::Msi)),
            asked: std::sync::Arc::default(),
        }
    }
    fn set(&self, id: &'static str, v: &[&'static str]) {
        let mut all = self.versions.lock().unwrap();
        all.retain(|(i, _)| *i != id);
        all.push((id, v.to_vec()));
    }
}

impl Source for Fake {
    fn kind(&self) -> SourceKind {
        self.kind
    }
    fn at_once(&self) -> usize {
        1
    }
    fn search(&self, _: &str) -> applib_sources::Result<Vec<Hit>> {
        Ok(vec![])
    }
    fn versions(&self, id: &str) -> Answer {
        self.asked.lock().unwrap().push(id.into());
        let all = self.versions.lock().unwrap();
        let (_, v) = all
            .iter()
            .find(|(i, _)| *i == id)
            .ok_or_else(|| SourceError::NotFound(id.into()))?;
        match v.first() {
            Some(&"LIMIT") => Err(SourceError::RateLimited),
            Some(&"BROKEN") => Err(SourceError::Other("broken".into())),
            _ => Ok(v.iter().map(|s| s.to_string()).collect()),
        }
    }
    fn offers(&self, _: &str, _: &str, v: &Variant) -> applib_sources::Result<Option<Offer>> {
        Ok(
            (v.kind == Some(*self.offers.lock().unwrap())).then(|| Offer {
                released: Some("2026-11-07".into()),
            }),
        )
    }
    fn icon(&self, _: &Path) -> Option<Vec<u8>> {
        Some(b"<svg/>".to_vec())
    }
    fn download(&self, o: &Order<'_>) -> applib_sources::Result<Fetched> {
        let version = match &o.wish.version {
            Some(v) => v.clone(),
            None => self.versions(o.id)?[0].clone(),
        };
        std::fs::write(o.dir.join("a.msi"), &version).unwrap();
        Ok(Fetched {
            name: format!("App {}", o.id),
            publisher: "Vendor".into(),
            version,
            variant: o.pinned.cloned().unwrap_or(Variant {
                source: self.kind,
                arch: Some(Arch::X64),
                kind: Some(Kind::Msi),
                scope: Some(Scope::Machine),
                locale: None,
            }),
            files: vec![FetchedFile {
                path: "a.msi".into(),
                role: Role::Installer,
                url: None,
            }],
            needs_internet: vec![],
            notes: vec![],
        })
    }
}

fn program(sources: Vec<Fake>) -> (tempfile::TempDir, Program) {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::init(&tmp.path().join("Library")).unwrap();
    let sources = sources
        .into_iter()
        .map(|s| Box::new(s) as Box<dyn Source>)
        .collect();
    let p = Program::with(library, sources, tmp.path().join("Staging"));
    (tmp, p)
}

const QUIET: Say<'static> = &|_| {};

fn wish(version: &str) -> Wish {
    Wish {
        version: Some(version.into()),
        ..Wish::default()
    }
}

#[test]
fn a_newer_version_is_found_downloaded_and_the_old_one_kept() {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["2", "1"])]);
    let (_t, p) = program(vec![s]);
    p.add(SourceKind::Winget, "a.a", &wish("1"), QUIET).unwrap();
    assert_eq!(
        p.view().unwrap().apps[0].variants[0].status,
        Status::Unknown
    );
    p.scan(QUIET).unwrap();
    let seen = p.view().unwrap().apps[0].variants[0].released.clone();
    assert_eq!(seen.as_deref(), Some("2026-11-07"));
    let updates = p.updates().unwrap();
    assert_eq!(updates.len(), 1);
    let (app, variant, latest) = &updates[0];
    let kept = p.download(app, variant, Some(latest), QUIET).unwrap();
    assert!(!kept.already);
    let mut m = kept.media.clone();
    assert_eq!(
        m.kept(false),
        "App a.a 2 (x64 msi machine) is in the library"
    );
    m.needs_internet = vec!["why".into()];
    assert!(m.kept(false).contains("not all it needs"));
    m.files.clear();
    assert!(m.kept(false).contains("not its installer"));
    // Without another scan.
    assert!(p.updates().unwrap().is_empty());
    let v = &p.view().unwrap().apps[0].variants[0];
    assert_eq!(v.status, Status::UpToDate);
    let held: Vec<_> = v.held.iter().map(|h| h.media.version.as_str()).collect();
    assert_eq!(held, ["2", "1"]);
    assert!(p.download(app, variant, None, QUIET).unwrap().already);
    assert_eq!(p.verify(QUIET).unwrap(), (2, vec![]));

    // Taken away again after a scan that found all up to date.
    p.scan(QUIET).unwrap();
    std::fs::remove_dir_all(p.library.root().join(&v.held[0].folder)).unwrap();
    assert_eq!(p.updates().unwrap().len(), 1);
}

#[test]
fn icons_are_kept_and_found_later_for_those_without() {
    let (_t, p) = program(vec![Fake::new(SourceKind::Winget, &[("A.a", &["1"])])]);
    p.add(SourceKind::Winget, "A.a", &Wish::default(), QUIET)
        .unwrap();
    let icons = p.icons(&[]).unwrap();
    assert_eq!(icons["winget/a.a"], "data:image/svg+xml;base64,PHN2Zy8+");
    assert!(p.icons(&["winget/a.a".into()]).unwrap().is_empty());
    std::fs::remove_dir_all(p.library.root().join(".applib/icons")).unwrap();
    assert!(p.icons(&[]).unwrap().is_empty());
    p.scan(QUIET).unwrap();
    assert_eq!(p.icons(&[]).unwrap(), icons);
    let v = &p.view().unwrap().apps[0].variants[0];
    assert_eq!(v.status, Status::UpToDate);
    assert_eq!(v.released.as_deref(), Some("2026-11-07"));
}

#[test]
fn one_that_fails_does_not_stop_the_others() {
    let s = Fake::new(
        SourceKind::Winget,
        &[("a.a", &["1"]), ("b.b", &["1"]), ("c.c", &["1"])],
    );
    let (_t, p) = program(vec![s.clone()]);
    for id in ["a.a", "b.b", "c.c"] {
        p.add(SourceKind::Winget, id, &Wish::default(), QUIET)
            .unwrap();
    }
    s.set("a.a", &["BROKEN"]);
    s.versions.lock().unwrap().retain(|(i, _)| *i != "b.b");
    s.set("c.c", &["2", "1"]);
    p.scan(QUIET).unwrap();
    let of = |n: usize| p.view().unwrap().apps[n].variants[0].clone();
    assert_eq!(of(0).status, Status::Failed);
    assert_eq!(of(0).reason.as_deref(), Some("broken"));
    assert_eq!(of(1).status, Status::NotFound);
    assert_eq!(of(2).status, Status::Update);
}

#[test]
fn an_update_without_the_kept_variant_is_told_not_offered() {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["1"])]);
    let (_t, p) = program(vec![s.clone()]);
    p.add(SourceKind::Winget, "a.a", &Wish::default(), QUIET)
        .unwrap();
    s.set("a.a", &["2", "1"]);
    *s.offers.lock().unwrap() = Kind::Exe;
    p.scan(QUIET).unwrap();
    assert!(p.updates().unwrap().is_empty());
    let v = p.view().unwrap().apps[0].variants[0].clone();
    assert_eq!(v.status, Status::Failed);
    assert_eq!(
        v.reason.as_deref(),
        Some("2 is out, but not as x64 msi machine")
    );
}

#[test]
fn a_limited_feed_is_not_asked_again_and_the_other_source_goes_on() {
    let w = Fake::new(SourceKind::Winget, &[("w.w", &["1"])]);
    let c = Fake::new(SourceKind::Choco, &[("a", &["1"]), ("b", &["1"])]);
    let (_t, p) = program(vec![w, c.clone()]);
    p.add(SourceKind::Winget, "w.w", &Wish::default(), QUIET)
        .unwrap();
    for id in ["a", "b"] {
        p.add(SourceKind::Choco, id, &Wish::default(), QUIET)
            .unwrap();
        c.set(id, &["LIMIT"]);
    }
    c.asked.lock().unwrap().clear();
    let scan = p.scan(QUIET).unwrap();
    assert_eq!(c.asked.lock().unwrap().len(), 1);
    let failed = scan.results.iter().filter(|f| f.status == Status::Failed);
    assert_eq!(failed.count(), 2);
    let ok = scan.results.iter().find(|f| f.id == "w.w").unwrap();
    assert_eq!(ok.status, Status::UpToDate);
}

#[test]
fn nothing_is_added_when_the_download_fails() {
    let (_t, p) = program(vec![Fake::new(SourceKind::Winget, &[])]);
    assert!(
        p.add(SourceKind::Winget, "a.a", &Wish::default(), QUIET)
            .is_err()
    );
    assert!(p.view().unwrap().apps.is_empty());
}

/// NVD with one report of `vendor:tool`, and nothing anywhere else.
struct Reported {
    asked: std::sync::Arc<Mutex<usize>>,
}

impl applib_sources::flaws::Web for Reported {
    fn get(&self, url: &str) -> applib_sources::Result<Vec<u8>> {
        if url.contains("cisa.gov") {
            return Ok(br#"{"vulnerabilities":[{"cveID":"CVE-1"}]}"#.to_vec());
        }
        *self.asked.lock().unwrap() += 1;
        let text = if url.contains("Match") && url.contains("tool&") {
            r#"{"totalResults":1,"vulnerabilities":[{"cve":{"id":"CVE-1","configurations":[{"nodes":[{"cpeMatch":[
                {"vulnerable":true,"criteria":"cpe:2.3:a:other:tool:*:*:*:*:*:*:*:*","versionEndExcluding":"2"}]}]}]}}]}"#
        } else {
            r#"{"totalResults":0,"vulnerabilities":[]}"#
        };
        Ok(text.into())
    }
    fn post(&self, _: &str, _: &str) -> applib_sources::Result<Vec<u8>> {
        Ok(b"{}".to_vec())
    }
}

#[test]
fn flaws_are_looked_for_in_every_version_kept() {
    use applib_types::flaws::Verdict;
    let source = Fake::new(SourceKind::Winget, &[("tool", &["2", "1"])]);
    let (_tmp, mut p) = program(vec![source]);
    let asked = std::sync::Arc::<Mutex<usize>>::default();
    p.web = Box::new(Reported {
        asked: asked.clone(),
    });
    p.add(SourceKind::Winget, "tool", &wish("1"), QUIET)
        .unwrap();
    p.scan(QUIET).unwrap();
    let app = p.app(SourceKind::Winget, "tool").unwrap();

    // "App tool" by Vendor is nothing NVD knows, so nothing is said to be fine.
    let s = p.check(None, QUIET).unwrap();
    assert_eq!(s.app(&app).unwrap().verdict("1"), Verdict::Unclear);

    p.name_products(&app, Some(vec!["Other:Tool ".into()]))
        .unwrap();
    let s = p.check(None, QUIET).unwrap();
    let found = s.app(&app).unwrap();
    assert_eq!(found.products, ["other:tool"]);
    assert!(matches!(
        found.verdict("1"),
        Verdict::Flawed {
            sure: 1,
            exploited: true,
            ..
        }
    ));
    // The newest one, which is not here yet, is known to be better.
    assert_eq!(found.better("1"), Some("2"));
    assert!(p.view().unwrap().apps[0].flaws.is_some());

    // A day has not gone by; one application asked for by itself is always asked for.
    let before = *asked.lock().unwrap();
    p.check(None, QUIET).unwrap();
    assert_eq!(*asked.lock().unwrap(), before);
    p.check(Some(&app), QUIET).unwrap();
    assert!(*asked.lock().unwrap() > before);

    assert!(p.name_products(&app, Some(vec!["tool".into()])).is_err());
    p.name_products(&app, Some(vec![])).unwrap();
    let s = p.check(Some(&app), QUIET).unwrap();
    assert_eq!(s.app(&app).unwrap().verdict("1"), Verdict::Unclear);

    p.library.untrack(SourceKind::Winget, "tool").unwrap();
    assert!(p.check(None, QUIET).unwrap().apps.is_empty());
}

type Once = Box<dyn FnOnce() + Send>;

/// As [`Reported`], but it can be cut off, and something can happen while it is asked.
#[derive(Clone, Default)]
struct Shaky {
    down: std::sync::Arc<Mutex<bool>>,
    cisa_down: std::sync::Arc<Mutex<bool>>,
    asked: std::sync::Arc<Mutex<usize>>,
    meanwhile: std::sync::Arc<Mutex<Option<Once>>>,
}

impl applib_sources::flaws::Web for Shaky {
    fn get(&self, url: &str) -> applib_sources::Result<Vec<u8>> {
        if let Some(f) = self.meanwhile.lock().unwrap().take() {
            f();
        }
        let cisa = url.contains("cisa.gov") && *self.cisa_down.lock().unwrap();
        if cisa || *self.down.lock().unwrap() {
            return Err(SourceError::Other("no answer".into()));
        }
        let asked = self.asked.clone();
        Reported { asked }.get(url)
    }
    fn post(&self, _: &str, _: &str) -> applib_sources::Result<Vec<u8>> {
        Ok(b"{}".to_vec())
    }
}

/// A library with `tool`, set to a product with a flaw, and `other`.
fn checked() -> (tempfile::TempDir, Program, Shaky, App) {
    let source = Fake::new(SourceKind::Winget, &[("tool", &["1"]), ("other", &["1"])]);
    let (tmp, mut p) = program(vec![source]);
    let web = Shaky::default();
    p.web = Box::new(web.clone());
    for id in ["tool", "other"] {
        p.add(SourceKind::Winget, id, &wish("1"), QUIET).unwrap();
    }
    let app = p.app(SourceKind::Winget, "tool").unwrap();
    p.name_products(&app, Some(vec!["other:tool".into()]))
        .unwrap();
    p.check(None, QUIET).unwrap();
    (tmp, p, web, app)
}

#[test]
fn a_check_without_an_answer_keeps_what_was_found() {
    use applib_types::flaws::Verdict;
    let (_tmp, p, web, app) = checked();
    let before = p.library.security().unwrap().unwrap();
    let before = before.app(&app).unwrap();
    assert!(matches!(
        before.verdict("1"),
        Verdict::Flawed {
            sure: 1,
            exploited: true,
            ..
        }
    ));
    *web.down.lock().unwrap() = true;
    let s = p.check(Some(&app), QUIET).unwrap();
    let now = s.app(&app).unwrap();
    assert_eq!(now.versions, before.versions);
    assert!(!now.problems.is_empty());
}

#[test]
fn a_product_changed_during_a_check_is_not_changed_back() {
    let (_tmp, p, web, app) = checked();
    let library = Library::open(p.library.root()).unwrap();
    let theirs = app.clone();
    *web.meanwhile.lock().unwrap() = Some(Box::new(move || {
        library
            .update_security(|all| {
                let mut a = all.app(&theirs).cloned().unwrap();
                a.products = vec!["right:tool".into()];
                a.versions.clear();
                all.put(a);
            })
            .unwrap();
    }));
    let s = p.check(Some(&app), QUIET).unwrap();
    assert_eq!(s.app(&app).unwrap().products, ["right:tool"]);
}

#[test]
fn a_record_that_does_not_read_does_not_lose_its_product() {
    let (_tmp, p, _, app) = checked();
    let record = p.library.root().join(".applib/apps/winget.tool.json");
    let whole = std::fs::read(&record).unwrap();
    std::fs::write(&record, "{").unwrap();
    let other = p.app(SourceKind::Winget, "other").unwrap();
    p.check(Some(&other), QUIET).unwrap();
    std::fs::write(&record, whole).unwrap();
    let s = p.library.security().unwrap().unwrap();
    assert_eq!(s.app(&app).unwrap().products, ["other:tool"]);
}

#[test]
fn only_who_did_not_answer_is_asked_again() {
    use applib_types::flaws::Verdict;
    let (_tmp, p, web, app) = checked();
    let other = p.app(SourceKind::Winget, "other").unwrap();
    let asked = || *web.asked.lock().unwrap();
    // NVD has no "App other", and will not have it in an hour either.
    let s = p.library.security().unwrap().unwrap();
    assert_eq!(s.app(&other).unwrap().verdict("1"), Verdict::Unclear);
    let before = asked();
    p.check(None, QUIET).unwrap();
    assert_eq!(asked(), before);

    // Without CISA nothing is known of attacks, but NVD has answered.
    p.name_products(&app, Some(vec!["other:tool".into()]))
        .unwrap();
    *web.cisa_down.lock().unwrap() = true;
    let attacked = |s: &applib_types::flaws::Security| s.app(&app).unwrap().of("1")[0].exploited;
    let s = p.check(None, QUIET).unwrap();
    assert!(!attacked(&s));
    let before = asked();
    p.check(None, QUIET).unwrap();
    assert_eq!(asked(), before);
    *web.cisa_down.lock().unwrap() = false;
    let s = p.check(None, QUIET).unwrap();
    assert_eq!(asked(), before);
    assert!(attacked(&s));
    assert!(s.app(&app).unwrap().problems.is_empty());

    // NVD itself is asked again when it did not answer.
    *web.down.lock().unwrap() = true;
    p.check(Some(&app), QUIET).unwrap();
    *web.down.lock().unwrap() = false;
    let s = p.check(None, QUIET).unwrap();
    assert!(asked() > before);
    assert!(s.app(&app).unwrap().problems.is_empty());
}
