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
        let kind = o.pinned.and_then(|v| v.kind);
        if kind.is_some_and(|k| k != *self.offers.lock().unwrap()) {
            return Err(SourceError::NoVariant("no such installer".into()));
        }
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

/// A library with version 1 of `a.a` and `b.b`.
fn two() -> (tempfile::TempDir, Program, Fake) {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["1"]), ("b.b", &["1"])]);
    let (t, p) = program(vec![s.clone()]);
    for id in ["a.a", "b.b"] {
        p.add(SourceKind::Winget, id, &wish("1"), QUIET).unwrap();
    }
    (t, p, s)
}

#[test]
fn a_folder_that_cannot_be_read_does_not_hide_the_rest() {
    let (_t, p, _) = two();
    p.scan(QUIET).unwrap();
    // A file in its place, which cannot be listed either.
    let dir = p.library.root().join("Vendor").join("App b.b");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "x").unwrap();
    let view = p.view().unwrap();
    assert_eq!((view.apps.len(), view.problems.len()), (2, 1));
    assert_eq!(view.apps[0].variants[0].status, Status::UpToDate);
    assert_eq!(view.apps[1].variants[0].status, Status::Failed);
    let (count, problems) = p.verify(QUIET).unwrap();
    assert_eq!((count, problems.len()), (1, 1));
}

#[test]
fn a_scan_tells_of_records_it_could_not_read() {
    let (_t, p, _) = two();
    let record = p.library.root().join(".applib/apps/winget.b.b.json");
    std::fs::write(record, "{").unwrap();
    let scan = p.scan(QUIET).unwrap();
    assert_eq!((scan.results.len(), scan.problems.len()), (1, 1));
}

#[test]
fn a_version_whose_record_is_damaged_is_told_and_not_offered_again() {
    let (_t, p, s) = two();
    s.set("a.a", &["2", "1"]);
    let kept = p.add(SourceKind::Winget, "a.a", &wish("2"), QUIET).unwrap();
    p.scan(QUIET).unwrap();
    std::fs::write(kept.folder.join("media.json"), "{").unwrap();
    // Both before another scan and after it.
    for _ in 0..2 {
        assert!(p.updates().unwrap().is_empty());
        let v = p.view().unwrap().apps[0].variants[0].clone();
        assert_eq!(v.status, Status::Failed);
        assert!(v.reason.unwrap().contains("media.json"));
        p.scan(QUIET).unwrap();
    }
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    let e = p
        .download(&app, &app.variants[0], Some("2"), QUIET)
        .unwrap_err();
    assert!(e.to_string().contains("record is damaged; move"), "{e}");
}

#[test]
fn a_record_that_is_not_even_text_is_said_to_be_damaged() {
    let (_t, p, _) = two();
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    let folder = p.library.media(&app).unwrap().0.remove(0).0;
    std::fs::write(folder.join("media.json"), b"\xff\xfe").unwrap();
    let e = p
        .download(&app, &app.variants[0], Some("1"), QUIET)
        .unwrap_err()
        .to_string();
    assert!(e.contains("record is damaged; move"), "{e}");
}

#[test]
fn a_record_that_may_not_be_read_is_not_said_to_be_moved_away() {
    let (_t, p, _) = two();
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    let record = p
        .library
        .media(&app)
        .unwrap()
        .0
        .remove(0)
        .0
        .join("media.json");
    // A folder in its place gives an error of the file system, as a locked file does.
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir(&record).unwrap();
    let e = p
        .download(&app, &app.variants[0], Some("1"), QUIET)
        .unwrap_err()
        .to_string();
    assert!(e.contains("media.json") && !e.contains("move"), "{e}");
}

#[test]
fn a_scan_tells_of_an_older_version_whose_record_is_damaged() {
    let (_t, p, s) = two();
    s.set("a.a", &["2", "1"]);
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    let old = p.library.media(&app).unwrap().0.remove(0).0;
    let new = p.add(SourceKind::Winget, "a.a", &wish("2"), QUIET).unwrap();
    std::fs::write(old.join("media.json"), "{").unwrap();
    let scan = p.scan(QUIET).unwrap();
    assert!(scan.results.iter().all(|f| f.status == Status::UpToDate));
    assert_eq!(scan.problems.len(), 1);
    // That of the newest is the reason of its result, and is not told twice.
    std::fs::write(new.folder.join("media.json"), "{").unwrap();
    let scan = p.scan(QUIET).unwrap();
    assert!(scan.results.iter().any(|f| f.status == Status::Failed));
    assert_eq!(scan.problems.len(), 1);
}

#[test]
fn an_update_is_offered_after_the_publisher_began_to_number_anew() {
    let (_t, p, s) = two();
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    s.set("a.a", &["5.1", "5.0"]);
    let get = |version: &str, at: &str| {
        let k = p
            .add(SourceKind::Winget, "a.a", &wish(version), QUIET)
            .unwrap();
        let m = Media {
            downloaded_at: at.into(),
            ..k.media
        };
        std::fs::write(k.folder.join("media.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    };
    let status = || {
        let scan = p.scan(QUIET).unwrap();
        let mut found = scan.results.into_iter();
        found.find(|f| f.id == app.id).unwrap().status
    };
    get("2019.1", "2026-01-01T00:00:00Z");
    get("5.0", "2026-02-01T00:00:00Z");
    assert_eq!(status(), Status::Update);
    // Withdrawn after it was downloaded last: the numbers count.
    get("2019.2", "2026-03-01T00:00:00Z");
    assert_eq!(status(), Status::UpToDate);
}

#[test]
fn the_newest_kept_is_not_the_highest_number_when_numbers_began_anew() {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["5.1", "5.0"])]);
    let (_t, p) = program(vec![s.clone()]);
    let get = |version: &str, at: &str| {
        let k = p
            .add(SourceKind::Winget, "a.a", &wish(version), QUIET)
            .unwrap();
        let m = Media {
            downloaded_at: at.into(),
            ..k.media
        };
        std::fs::write(k.folder.join("media.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    };
    let order = || {
        let a = p.view().unwrap().apps.remove(0);
        let held = &a.variants[0].held;
        let all: Vec<_> = held.iter().map(|h| h.media.version.clone()).collect();
        assert_eq!(a.newest.as_ref(), all.first());
        let first = p.newest_first(&a.app).unwrap().remove(0).1.version;
        assert_eq!(Some(first), a.newest);
        all.join(" ")
    };
    get("2019.1", "2026-01-01T00:00:00Z");
    get("2018.1", "2026-01-02T00:00:00Z");
    get("5.0", "2026-02-01T00:00:00Z");
    // Nothing tells before a scan.
    assert_eq!(order(), "2019.1 2018.1 5.0");
    p.scan(QUIET).unwrap();
    assert_eq!(order(), "5.0 2019.1 2018.1");
    // One the scan did not know of yet is newer than what it found.
    get("5.2", "2999-01-01T00:00:00Z");
    get("4.9", "2999-01-02T00:00:00Z");
    assert_eq!(order(), "5.2 5.0 4.9 2019.1 2018.1");
}

#[test]
fn a_scan_that_fails_does_not_change_which_is_the_newest_kept() {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["5.1", "5.0"])]);
    let (_t, p) = program(vec![s.clone()]);
    let get = |version: &str, at: String| {
        let k = p
            .add(SourceKind::Winget, "a.a", &wish(version), QUIET)
            .unwrap();
        let m = Media {
            downloaded_at: at,
            ..k.media
        };
        std::fs::write(k.folder.join("media.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    };
    let newest = || {
        let v = p.view().unwrap().apps.remove(0);
        (v.newest.unwrap(), v.variants[0].status)
    };
    get("2019.1", "2026-01-01T00:00:00Z".into());
    get("5.1", "2026-02-01T00:00:00Z".into());
    p.scan(QUIET).unwrap();
    assert_eq!(newest(), ("5.1".into(), Status::UpToDate));
    // However many fail, and also when the source has it no more.
    for answer in [&["BROKEN"][..], &["BROKEN"], &[]] {
        s.set("a.a", answer);
        p.scan(QUIET).unwrap();
        let (version, status) = newest();
        assert_eq!(version, "5.1");
        assert!(matches!(status, Status::Failed | Status::NotFound));
    }
    // One downloaded since the scan that had an answer is still newer than what that found.
    let mut scan = p.library.scan().unwrap().unwrap();
    scan.at = "2999-01-02T00:00:00Z".into();
    p.library.update_scan(|s| *s = scan).unwrap();
    get("5.2", "2999-01-01T00:00:00Z".into());
    assert_eq!(newest().0, "5.2");
}

#[test]
fn a_withdrawn_version_downloaded_last_is_still_the_newest_kept() {
    let s = Fake::new(SourceKind::Winget, &[("a.a", &["1.9", "1.8"])]);
    let (_t, p) = program(vec![s]);
    for (version, at) in [
        ("1.8", "2026-01-01T00:00:00Z"),
        ("2.0", "2026-02-01T00:00:00Z"),
    ] {
        let k = p
            .add(SourceKind::Winget, "a.a", &wish(version), QUIET)
            .unwrap();
        let m = Media {
            downloaded_at: at.into(),
            ..k.media
        };
        std::fs::write(k.folder.join("media.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    }
    p.scan(QUIET).unwrap();
    let newest = || p.view().unwrap().apps.remove(0).newest.unwrap();
    assert_eq!(newest(), "2.0");
    // With the source's newest here as well, that is the one.
    p.add(SourceKind::Winget, "a.a", &wish("1.9"), QUIET)
        .unwrap();
    assert_eq!(newest(), "1.9");
}

#[test]
fn a_folder_that_cannot_be_read_does_not_stop_the_security_check() {
    let (_t, p, web, app) = checked();
    let before = p.library.security().unwrap().unwrap();
    let dir = p.library.root().join(&app.vendor).join(&app.name);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "x").unwrap();
    let other = p.app(SourceKind::Winget, "other").unwrap();
    p.name_products(&other, None).unwrap();
    let asked = *web.asked.lock().unwrap();
    let s = p.check(None, QUIET).unwrap();
    assert!(*web.asked.lock().unwrap() > asked);
    assert!(!s.app(&other).unwrap().at.is_empty());
    assert_eq!(s.app(&app), before.app(&app));
    // Asked about that one alone, it tells why.
    assert!(p.check(Some(&app), QUIET).is_err());
}

#[test]
fn of_a_version_that_was_there_its_own_record_is_told() {
    let (_t, p, _) = two();
    let app = p.app(SourceKind::Winget, "a.a").unwrap();
    let (folder, mut m) = p.library.media(&app).unwrap().0.remove(0);
    m.needs_internet = vec!["needs lib".into()];
    std::fs::write(folder.join("media.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    let kept = p.add(SourceKind::Winget, "a.a", &wish("1"), QUIET).unwrap();
    assert!(kept.already);
    assert_eq!(kept.media, m);
}

#[test]
fn nothing_is_added_when_it_cannot_be_copied_to_the_library() {
    let (_t, p) = program(vec![Fake::new(SourceKind::Winget, &[("a.a", &["1"])])]);
    let incoming = p.library.root().join(".applib/incoming");
    std::fs::write(&incoming, "x").unwrap();
    let add = || p.add(SourceKind::Winget, "a.a", &wish("1"), QUIET);
    assert!(add().is_err());
    assert!(p.view().unwrap().apps.is_empty());
    std::fs::remove_file(&incoming).unwrap();
    add().unwrap();
    assert_eq!(p.view().unwrap().apps[0].variants[0].held.len(), 1);
}

#[test]
fn a_variant_that_fails_does_not_stop_the_others() {
    let (_t, p, s) = two();
    s.set("a.a", &["2", "1"]);
    let mut app = p.app(SourceKind::Winget, "a.a").unwrap();
    let mut exe = app.variants[0].clone();
    exe.kind = Some(Kind::Exe);
    app.variants.insert(0, exe);
    let got = p.download_each(&app, None, QUIET);
    let ok: Vec<_> = got.iter().map(|(_, r)| r.is_ok()).collect();
    assert_eq!(ok, [false, true]);
}
