use super::*;
use applib_types::flaws::Reporter;
use serde_json::{Value, json};

/// Answers by what the address or the question holds.
struct Fake(Vec<(&'static str, Value)>, Mutex<Vec<String>>);

impl Fake {
    fn new(answers: Vec<(&'static str, Value)>) -> Fake {
        Fake(answers, Mutex::default())
    }
    fn answer(&self, asked: &str) -> Result<Vec<u8>> {
        self.1.lock().unwrap().push(asked.into());
        match self.0.iter().find(|(part, _)| asked.contains(part)) {
            Some((_, Value::Null)) => Err(Error::Other("no answer".into())),
            Some((_, v)) => Ok(v.to_string().into_bytes()),
            None if asked.starts_with(NVD) => Ok(nvd(vec![]).to_string().into_bytes()),
            None => Ok(b"{}".to_vec()),
        }
    }
}

impl Web for Fake {
    fn get(&self, url: &str) -> Result<Vec<u8>> {
        self.answer(url)
    }
    fn post(&self, _: &str, json: &str) -> Result<Vec<u8>> {
        self.answer(json)
    }
}

fn nvd(cves: Vec<Value>) -> Value {
    let all: Vec<_> = cves.into_iter().map(|c| json!({ "cve": c })).collect();
    json!({ "totalResults": all.len(), "vulnerabilities": all })
}

fn cve(id: &str, text: &str, matches: Value) -> Value {
    let mut c = json!({
        "id": id, "published": "2026-11-10T12:17:18.893", "vulnStatus": "Analyzed",
        "descriptions": [{ "lang": "es", "value": "no" }, { "lang": "en", "value": text }],
        "metrics": {
            "ssvcV203": [{ "source": "x" }],
            "cvssMetricV31": [
                { "type": "Secondary", "cvssData": { "baseScore": 5.0 } },
                { "type": "Primary", "cvssData": { "baseScore": 7.8 } },
            ],
        },
    });
    if !matches.is_null() {
        c["configurations"] = json!([{ "nodes": [{ "cpeMatch": matches }] }]);
    }
    c
}

fn below(product: &str, end: &str) -> Value {
    json!([{ "vulnerable": true, "criteria": format!("cpe:2.3:a:{product}:*:*:*:*:*:*:*:*"), "versionEndExcluding": end }])
}

fn run(
    web: &Fake,
    name: &str,
    publisher: &str,
    products: Option<&[String]>,
    versions: &[&str],
) -> Reports {
    let versions: Vec<String> = versions.iter().map(|v| v.to_string()).collect();
    let asked = Asked {
        name,
        publisher,
        products,
        repos: &["https://github.com/x/y".into()],
        versions: &versions,
        recent: "2026-01-01",
    };
    look(web, &asked, &HashSet::from(["CVE-1".to_string()]))
}

fn ids(r: &Reports, i: usize) -> Vec<(&str, bool)> {
    let flaws = &r.versions[i].flaws;
    flaws.iter().map(|f| (f.id.as_str(), f.sure)).collect()
}

#[test]
fn a_range_of_versions_is_compared_here() {
    let web = Fake::new(vec![(
        "virtualMatchString=cpe%3A2.3%3Aa%3A%2A%3A7-zip&",
        nvd(vec![
            cve("CVE-1", "x", below("7-zip:7-zip", "24.09")),
            cve("CVE-2", "x", below("igor_pavlov:7-zip", "26.06")),
            cve("CVE-3", "x", below("somebody:7-zip", "99")),
        ]),
    )]);
    let r = run(
        &web,
        "7-Zip",
        "Igor Pavlov",
        None,
        &["24.07", "26.05", "26.06"],
    );
    assert_eq!(ids(&r, 0), [("CVE-1", true), ("CVE-2", true)]);
    assert!(r.versions[0].flaws[0].exploited);
    assert_eq!(r.versions[0].flaws[0].score, Some(78));
    assert_eq!(ids(&r, 1), [("CVE-2", true)]);
    assert_eq!(ids(&r, 2), []);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    // Another vendor's is offered and never taken.
    assert_eq!(r.products, ["7-zip:7-zip", "igor_pavlov:7-zip"]);
    assert_eq!(r.candidates.len(), 3);
}

#[test]
fn a_name_loses_its_publisher_and_its_installer() {
    let web = Fake::new(vec![(
        "%3Afirefox&",
        nvd(vec![cve("CVE-1", "x", below("mozilla:firefox", "150"))]),
    )]);
    let r = run(
        &web,
        "Mozilla Firefox (x64 sv-SE)",
        "Mozilla",
        None,
        &["149.0"],
    );
    assert_eq!(r.products, ["mozilla:firefox"]);
    assert_eq!(ids(&r, 0), [("CVE-1", true)]);
}

#[test]
fn a_program_nvd_gave_a_new_name_is_followed() {
    let both = |id: &str, other: &str| {
        let mut all = below("adobe:acrobat_reader", "20");
        let new = below(other, "20");
        all.as_array_mut().unwrap().push(new[0].clone());
        cve(id, "x", all)
    };
    let mut old: Vec<Value> = (0..8)
        .map(|i| {
            cve(
                &format!("CVE-{i}"),
                "x",
                below("adobe:acrobat_reader", "20"),
            )
        })
        .collect();
    old.push(both("CVE-20", "adobe:acrobat_reader_mobile"));
    for i in 21..25 {
        old.push(both(&format!("CVE-{i}"), "adobe:acrobat_reader_dc"));
    }
    let web = Fake::new(vec![
        ("%3Aacrobat_reader&", nvd(old)),
        (
            "%3Aacrobat_reader_dc&",
            nvd(vec![cve(
                "CVE-99",
                "x",
                below("adobe:acrobat_reader_dc", "26"),
            )]),
        ),
    ]);
    let r = run(
        &web,
        "Adobe Acrobat Reader (32-bit)",
        "Adobe Inc.",
        None,
        &["25"],
    );
    assert_eq!(ids(&r, 0), [("CVE-99", true)]);
    assert_eq!(
        r.products,
        ["adobe:acrobat_reader", "adobe:acrobat_reader_dc"]
    );
    assert!(
        r.candidates
            .contains(&"adobe:acrobat_reader_mobile".to_string())
    );
}

#[test]
fn a_name_cut_short_offers_nobody_elses() {
    let web = Fake::new(vec![(
        "%3A%2A%3Astudio&",
        nvd(vec![cve("CVE-1", "x", below("nvidia:studio", "9"))]),
    )]);
    let r = run(&web, "OBS Studio", "OBS Project", None, &["1"]);
    assert!(r.candidates.is_empty(), "{:?}", r.candidates);
    assert_eq!(r.problems, ["NVD has no product of this name"]);
    assert_eq!(ids(&r, 0), []);
}

#[test]
fn a_name_cut_short_is_only_its_publishers() {
    let web = Fake::new(vec![(
        "%3A%2A%3Astudio&",
        nvd(vec![cve("CVE-1", "x", below("studio:studio", "99"))]),
    )]);
    let r = run(&web, "OBS Studio", "OBS Project", None, &["31.0"]);
    assert!(r.products.is_empty(), "{:?}", r.products);
    assert_eq!(ids(&r, 0), []);

    // By its whole name it is the program's own project.
    let web = Fake::new(vec![(
        "%3Aputty&",
        nvd(vec![cve("CVE-1", "x", below("putty:putty", "0.80"))]),
    )]);
    let r = run(&web, "PuTTY", "Simon Tatham", None, &["0.70"]);
    assert_eq!(r.products, ["putty:putty"]);
}

/// Answers once on this computer, a part at a time with a pause before each.
fn slow(parts: usize, pause: Duration) -> String {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut s, _) = server.accept().unwrap();
        let _ = s.read(&mut [0; 4096]);
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {parts}\r\n\r\n");
        for _ in 0..parts {
            std::thread::sleep(pause);
            let _ = s.write_all(b"x");
        }
    });
    url
}

#[test]
fn a_slow_answer_is_waited_for_and_a_stopped_one_is_not() {
    let ms = Duration::from_millis;
    // As the program's own, which gives a whole answer a set time.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_recv_body(Some(ms(300)))
        .build()
        .into();
    let get = |url: &str| agent.get(url);
    assert!(body(get(&slow(10, ms(100))).call()).is_err());
    let long = Duration::from_secs(30);
    let r = body(unhurried(get(&slow(10, ms(100))), long, long).call());
    assert_eq!(r.unwrap().len(), 10);
    let stopped = slow(1, ms(3000));
    assert!(body(unhurried(get(&stopped), long, ms(300)).call()).is_err());
    // Thirty megabytes at two megabits a second.
    assert!(WHOLE > Duration::from_secs(120));
}

#[test]
fn an_unclear_name_is_left_to_choose() {
    let answers = || {
        vec![
            (
                "%3Aplanner&",
                nvd(vec![cve("CVE-1", "x", below("stranger:planner", "9"))]),
            ),
            (
                "stranger%3Aplanner&",
                nvd(vec![cve("CVE-1", "x", below("stranger:planner", "9"))]),
            ),
        ]
    };
    let r = run(&Fake::new(answers()), "Planner", "Maker", None, &["1.0"]);
    assert_eq!((r.products.len(), ids(&r, 0).len()), (0, 0));
    assert_eq!(r.candidates, ["stranger:planner"]);
    assert!(r.problems[0].contains("not clear"), "{:?}", r.problems);

    let chosen = ["stranger:planner".to_string()];
    let r = run(
        &Fake::new(answers()),
        "Planner",
        "Maker",
        Some(&chosen),
        &["1.0"],
    );
    assert_eq!(ids(&r, 0), [("CVE-1", true)]);
    assert!(r.problems.is_empty());
}

#[test]
fn what_is_for_another_system_or_edition_does_not_count() {
    let one = |id: &str, tail: &str| {
        cve(
            id,
            "x",
            json!([{ "vulnerable": true, "criteria": format!("cpe:2.3:a:a:app:{tail}") }]),
        )
    };
    let mut mac = cve("CVE-6", "x", Value::Null);
    mac["configurations"] = json!([{ "operator": "AND", "nodes": [
        { "cpeMatch": below("a:app", "9") },
        { "cpeMatch": [{ "vulnerable": false, "criteria": "cpe:2.3:o:apple:macos:-:*:*:*:*:*:*:*" }] },
    ]}]);
    let web = Fake::new(vec![(
        "virtualMatch",
        nvd(vec![
            one("CVE-1", "*:*:*:*:*:android:*:*"),
            one("CVE-2", "*:*:*:*:*:windows:*:*"),
            one("CVE-3", "1.0:rc1:*:*:*:*:*:*"),
            one("CVE-4", "*:*:*:*:enterprise:*:*:*"),
            one("CVE-5", "*:*:*:*:esr:*:*:*"),
            mac,
            one("CVE-7", "-:*:*:*:*:*:*:*"),
        ]),
    )]);
    let r = run(&web, "App", "A", Some(&["a:app".into()]), &["1.0"]);
    assert_eq!(ids(&r, 0), [("CVE-2", true), ("CVE-4", false)]);
    let r = run(&web, "App ESR", "A", Some(&["a:app".into()]), &["1.0"]);
    assert!(ids(&r, 0).contains(&("CVE-5", true)));
}

#[test]
fn a_report_nobody_has_looked_into_counts_by_its_words() {
    let mut old = cve("CVE-4", "7-Zip crashes on a crafted file", Value::Null);
    old["published"] = json!("2019-01-01T00:00:00");
    let web = Fake::new(vec![
        (
            "virtualMatch",
            nvd(vec![cve("CVE-1", "x", below("7-zip:7-zip", "1"))]),
        ),
        (
            "keywordSearch=7-Zip&keywordExactMatch",
            nvd(vec![
                cve("CVE-2", "7-Zip before 26.03 leaks memory", Value::Null),
                cve("CVE-3", "7-Zip crashes on a crafted file", Value::Null),
                old,
                cve("CVE-5", "Backup that calls 7-Zip unsafely", Value::Null),
            ]),
        ),
    ]);
    let r = run(&web, "7-Zip", "Igor Pavlov", None, &["24.07", "26.06"]);
    assert_eq!(ids(&r, 0), [("CVE-2", true), ("CVE-3", false)]);
    assert_eq!(ids(&r, 1), [("CVE-3", false)]);
}

#[test]
fn osv_adds_what_nvd_lacks_and_is_not_told_twice() {
    let web = Fake::new(vec![
        (
            "virtualMatch",
            nvd(vec![cve("CVE-1", "x", below("y:y", "9"))]),
        ),
        (
            "\"GIT\"",
            json!({ "vulns": [
                { "id": "GHSA-a", "aliases": ["CVE-1"], "details": "Prior to 2, y is bad" },
                { "id": "CVE-2", "details": "Prior to 2, y is bad",
                  "severity": [{ "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H" }] },
                { "id": "CVE-3", "details": "From 5 until 6, y is bad" },
                { "id": "CVE-4", "details": "It is bad" },
                { "id": "CVE-5", "details": "It is bad", "withdrawn": "2026-01-01" },
            ]}),
        ),
    ]);
    let r = run(&web, "y", "y", None, &["1.0"]);
    assert_eq!(
        ids(&r, 0),
        [("CVE-1", true), ("CVE-2", true), ("CVE-4", false)]
    );
    let flaws = &r.versions[0].flaws;
    assert_eq!(flaws[0].from, [Reporter::Nvd, Reporter::Osv]);
    assert_eq!(flaws[1].score, Some(98));
}

#[test]
fn no_answer_is_never_none_known() {
    let web = Fake::new(vec![("nist.gov", Value::Null), ("\"GIT\"", json!({}))]);
    let r = run(&web, "7-Zip", "Igor Pavlov", None, &["24.07"]);
    assert!(
        r.problems.iter().any(|p| p.starts_with("NVD:")),
        "{:?}",
        r.problems
    );
}

#[test]
fn a_chosen_product_nvd_does_not_know_is_told() {
    let typo = ["7zip:7-zip".to_string()];
    let web = Fake::new(vec![]);
    let r = run(&web, "7-Zip", "Igor Pavlov", Some(&typo), &["24.07"]);
    assert_eq!(r.problems, ["NVD has no reports of 7zip:7-zip"]);
    // It did answer, so nothing from before is kept.
    assert!(r.silent.is_empty());
}

/// `cargo test -p applib-sources -- --ignored reported`
#[test]
#[ignore = "asks NVD, OSV and CISA"]
fn reported_flaws_from_the_internet() {
    let web = Internet;
    let kev = exploited(&web).unwrap();
    assert!(kev.contains("CVE-2025-0411"), "{}", kev.len());
    let versions = ["24.07".to_string(), "26.05".into(), "26.06".into()];
    let r = look(
        &web,
        &Asked {
            name: "7-Zip",
            publisher: "Igor Pavlov",
            products: None,
            repos: &["https://github.com/ip7z/7zip".into()],
            versions: &versions,
            recent: "2026-01-01",
        },
        &kev,
    );
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    let first = &r.versions[0].flaws;
    assert!(
        first
            .iter()
            .any(|f| f.id == "CVE-2025-0411" && f.exploited && f.sure)
    );
    assert!(
        r.versions[1]
            .flaws
            .iter()
            .any(|f| f.id == "CVE-2026-125742")
    );
    assert!(
        !r.versions[2].flaws.iter().any(|f| f.sure),
        "{:?}",
        r.versions[2]
    );
}
