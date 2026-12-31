//! The Chocolatey community feed (NuGet's OData version 2). Chocolatey itself is not needed:
//! packages are downloaded as they are, and the installers their scripts name are fetched
//! beside them. No script is ever run.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use applib_types::relpath::plain_name_problem;
use applib_types::{Hit, Info, Part, Role, Section, SourceKind, Variant, version};
use base64::Engine;
use sha2::{Digest, Sha256, Sha512};

use crate::script::{self, Download};
use crate::{
    Error, Fetched, FetchedFile, Needed, Offer, Order, Pace, Result, Source, date, in_order, io,
    name_in_url, net,
};

const FEED: &str = "https://community.chocolatey.org/api/v2/";
/// The feed blocks a network for an hour beyond about 20 packages a minute.
const BETWEEN_PACKAGES: Duration = Duration::from_secs(4);
const MOST_DEPENDENCIES: usize = 40;
/// How many versions the feed gives at a time, and how many times it is asked for older ones.
const PAGE: usize = 40;
const MOST_PAGES: usize = 25;
/// The largest script read, far beyond any real one.
const MOST_SCRIPT: u64 = 4 << 20;
const INSTALLERS: &[&str] = &[
    "exe",
    "msi",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "msu",
    "msp",
    "zip",
    "7z",
    "iso",
    "vsix",
    "rar",
];

/// The two things asked of the network; tests answer in its place.
pub trait Web: Send + Sync {
    fn text(&self, url: &str) -> Result<String>;
    fn file(&self, url: &str, to: &Path, heard: &dyn Fn(Part)) -> Result<()>;
}

pub struct Net;

impl Net {
    fn get(url: &str, patient: bool) -> Result<ureq::Body> {
        match net::agent(url, patient).get(url).call() {
            Ok(r) => Ok(r.into_body()),
            Err(ureq::Error::StatusCode(404)) => Err(Error::NotFound(url.into())),
            Err(ureq::Error::StatusCode(429)) if url.starts_with(FEED) => Err(Error::RateLimited),
            Err(e) => Err(Error::Other(format!("{url}: {e}"))),
        }
    }
}

impl Web for Net {
    fn text(&self, url: &str) -> Result<String> {
        Net::get(url, false)?
            .read_to_string()
            .map_err(|e| Error::Other(format!("{url}: {e}")))
    }

    fn file(&self, url: &str, to: &Path, heard: &dyn Fn(Part)) -> Result<()> {
        let body = Net::get(url, true)?;
        let total = body.content_length();
        let mut body = body.into_reader();
        let mut out = std::fs::File::create_new(to).map_err(io(to))?;
        let (mut done, mut pace) = (0, Pace::new());
        let mut buffer = vec![0; 128 << 10];
        loop {
            let n = body
                .read(&mut buffer)
                .map_err(|e| Error::Other(format!("{url} broke off: {e}")))?;
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buffer[..n]).map_err(io(to))?;
            done += n as u64;
            if pace.now() {
                heard(Part { done, total });
            }
        }
    }
}

pub struct Choco<W = Net> {
    web: W,
    pause: Duration,
    last: Arc<Mutex<Option<Instant>>>,
}

impl Choco {
    pub fn community() -> Choco {
        // However many are made, the feed sees one program.
        static LAST: LazyLock<Arc<Mutex<Option<Instant>>>> = LazyLock::new(Arc::default);
        Choco {
            last: LAST.clone(),
            ..Choco::with(Net, BETWEEN_PACKAGES)
        }
    }
}

/// A version of a package, as the feed describes it.
#[derive(Debug, Clone)]
struct Entry {
    id: String,
    version: String,
    title: String,
    authors: String,
    dependencies: Vec<(String, String)>,
    hash: String,
    algorithm: String,
    /// A pre-release, or one its maintainer took off the list.
    hidden: bool,
    published: Option<String>,
    icon: Option<String>,
}

impl<W: Web> Choco<W> {
    fn with(web: W, pause: Duration) -> Choco<W> {
        Choco {
            web,
            pause,
            last: Arc::default(),
        }
    }

    fn entries(&self, path: &str) -> Result<Vec<Entry>> {
        parse(&self.web.text(&format!("{FEED}{path}"))?)
    }

    /// The versions people get, newest first: the feed's first page, which holds 40.
    fn listed(&self, id: &str) -> Result<Vec<Entry>> {
        let id = check_id(id)?;
        let mut all = self.entries(&format!(
            "FindPackagesById()?id='{id}'&$orderby=Version%20desc"
        ))?;
        all.retain(|e| !e.hidden);
        if all.is_empty() {
            return Err(Error::NotFound(id.into()));
        }
        all.sort_by(|a, b| version::compare(&b.version, &a.version));
        Ok(all)
    }

    fn exact(&self, id: &str, version: &str) -> Result<Entry> {
        let (id, version) = (check_id(id)?, check_version(version)?);
        let missing = || Error::NotFound(format!("{id} {version}"));
        match self.entries(&format!("Packages(Id='{id}',Version='{version}')")) {
            Ok(e) => e.into_iter().next().ok_or_else(missing),
            Err(Error::NotFound(_)) => Err(missing()),
            Err(e) => Err(e),
        }
    }

    /// The newest version a dependency's range allows.
    fn within(&self, id: &str, range: &str) -> Result<Entry> {
        if let Some(v) = range.strip_prefix('[').and_then(|r| r.strip_suffix(']'))
            && !v.contains(',')
        {
            return self.exact(id, v);
        }
        let id = check_id(id)?;
        for page in 0..MOST_PAGES {
            let mut path = format!("FindPackagesById()?id='{id}'&$orderby=Version%20desc");
            if page > 0 {
                path += &format!("&$skip={}", page * PAGE);
            }
            let mut all = self.entries(&path)?;
            let last = all.len() < PAGE;
            all.retain(|e| !e.hidden && allows(range, &e.version));
            all.sort_by(|a, b| version::compare(&b.version, &a.version));
            if !all.is_empty() {
                return Ok(all.remove(0));
            }
            if last {
                break;
            }
        }
        Err(Error::NotFound(format!("{id} {range}")))
    }

    /// Downloads a package into `folder` of the order and the installers its script names
    /// beside it.
    fn package(
        &self,
        order: &Order<'_>,
        e: &Entry,
        folder: &str,
        into: &mut Fetched,
    ) -> Result<()> {
        let dir = order.dir.join(folder);
        std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        let place = |name: &str| {
            if folder.is_empty() {
                name.to_string()
            } else {
                format!("{folder}/{name}")
            }
        };
        let doing = format!("Downloading {} {}", e.id, e.version);
        (order.say)(doing.as_str().into());
        self.wait();
        let (id, version) = (check_id(&e.id)?, check_version(&e.version)?);
        let name = format!("{id}.{version}.nupkg");
        let url = format!("{FEED}package/{id}/{version}");
        let path = dir.join(&name);
        self.web.file(&url, &path, &order.part(&doing))?;
        check_package(&path, e)?;
        into.files.push(FetchedFile {
            path: place(&name),
            role: if folder.is_empty() {
                Role::Package
            } else {
                Role::Dependency
            },
            url: Some(url),
        });

        let inside = open(&path)
            .map_err(|why| Error::Other(format!("{name} does not read as a package: {why}")))?;
        if !inside.installers.is_empty() {
            into.notes
                .push(format!("{name} holds {}", inside.installers.join(", ")));
        }
        let Some(install) = &inside.install else {
            return Ok(());
        };
        let reading = script::read(install, &inside.others, version);
        for why in reading.missing {
            into.needs_internet.push(format!("{id}: {why}"));
        }
        let mut sums = Vec::new();
        for d in reading.downloads {
            // The same file for both architectures.
            if sums.contains(&d.checksum) {
                continue;
            }
            let mut file = file_name(&d, id);
            if dir.join(&file).exists() {
                // Two files of one name, from different folders of the publisher's.
                let (stem, ext) = file.rsplit_once('.').unwrap_or((&file, "bin"));
                let arch = d.arch.map_or("other".into(), |a| a.to_string());
                file = format!("{stem}-{arch}.{ext}");
            }
            let path = dir.join(&file);
            let doing = format!("Downloading {file}");
            (order.say)(doing.as_str().into());
            let got = self
                .web
                .file(&d.url, &path, &order.part(&doing))
                .and_then(|()| check_sum(&path, &d.checksum));
            if let Err(why) = got {
                // The package itself is whole, and says so when it is used.
                let _ = std::fs::remove_file(&path);
                into.needs_internet
                    .push(format!("{id}: {file} was not kept: {why}"));
                continue;
            }
            // `7zip` is only a name for `7zip.install`: what that installs is the application.
            let own = folder.is_empty()
                || id
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}.", order.id.to_ascii_lowercase()));
            into.files.push(FetchedFile {
                path: place(&file),
                role: if own {
                    Role::Installer
                } else {
                    Role::Dependency
                },
                url: Some(d.url),
            });
            sums.push(d.checksum);
        }
        Ok(())
    }

    fn wait(&self) {
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(t) = *last {
            std::thread::sleep(self.pause.saturating_sub(t.elapsed()));
        }
        *last = Some(Instant::now());
    }
}

impl<W: Web> Source for Choco<W> {
    fn kind(&self) -> SourceKind {
        SourceKind::Choco
    }

    fn at_once(&self) -> usize {
        1
    }

    fn search(&self, query: &str) -> Result<Vec<Hit>> {
        let all = self.entries(&format!(
            "Search()?$filter=IsLatestVersion&$top=30&searchTerm='{}'&targetFramework=''&includePrerelease=false",
            encode(query)
        ))?;
        Ok(all
            .into_iter()
            .map(|e| Hit {
                source: SourceKind::Choco,
                id: e.id,
                name: e.title,
                version: e.version,
                icon: e.icon,
            })
            .collect())
    }

    fn versions(&self, id: &str) -> Result<Vec<String>> {
        Ok(self.listed(id)?.into_iter().map(|e| e.version).collect())
    }

    /// A package has one form only. That its date cannot be read is no reason to hide it.
    fn offers(&self, id: &str, version: &str, _: &Variant) -> Result<Option<Offer>> {
        let released = self.exact(id, version).ok().and_then(|e| e.published);
        Ok(Some(Offer { released }))
    }

    fn icon(&self, dir: &Path) -> Option<Vec<u8>> {
        net::small(&encrypted(&described(&nuspec(dir)?, "iconUrl")?)?)
    }

    fn hit_icon(&self, hit: &Hit) -> Option<Vec<u8>> {
        net::small(&encrypted(hit.icon.as_deref()?)?)
    }

    fn info(&self, dir: &Path) -> Option<Info> {
        let xml = nuspec(dir)?;
        let of = |name: &str| described(&xml, name);
        let about = Section::of(
            "About",
            vec![
                ("Homepage", of("projectUrl")),
                ("Documentation", of("docsUrl")),
                ("Support", of("bugTrackerUrl")),
                ("License text", of("licenseUrl")),
                ("Copyright", of("copyright")),
                ("Package by", of("owners")),
                ("Package source", of("packageSourceUrl")),
                (
                    "Tags",
                    of("tags").map(|t| t.split_whitespace().collect::<Vec<_>>().join(", ")),
                ),
            ],
        );
        let notes = of("releaseNotes");
        Some(Info {
            description: of("description").or_else(|| of("summary")),
            release_notes: notes,
            sections: about.into_iter().collect(),
        })
    }

    fn download(&self, order: &Order<'_>) -> Result<Fetched> {
        let main = match &order.wish.version {
            Some(v) => self.exact(order.id, v)?,
            None => self.listed(order.id)?.remove(0),
        };
        let mut f = Fetched {
            name: main.title.clone(),
            publisher: main.authors.clone(),
            version: main.version.clone(),
            variant: Variant::choco(),
            files: Vec::new(),
            needs_internet: Vec::new(),
            notes: Vec::new(),
        };
        self.package(order, &main, "", &mut f)?;
        if !order.wish.dependencies {
            if !main.dependencies.is_empty() {
                let ids: Vec<_> = main.dependencies.iter().map(|(i, _)| i.as_str()).collect();
                f.needs_internet.push(format!(
                    "needs {}, which was not downloaded",
                    ids.join(", ")
                ));
            }
            return Ok(f);
        }
        let mut seen = vec![main.id.to_ascii_lowercase()];
        let first: Vec<_> = main.dependencies.iter().map(|(i, _)| i.clone()).collect();
        let mut got = Vec::new();
        let mut left: VecDeque<_> = main.dependencies.into();
        while let Some((id, range)) = left.pop_front() {
            let lower = id.to_ascii_lowercase();
            if seen.contains(&lower) {
                continue;
            }
            if seen.len() > MOST_DEPENDENCIES {
                return Err(Error::Other(format!(
                    "{} needs more than {MOST_DEPENDENCIES} other packages",
                    order.id
                )));
            }
            seen.push(lower.clone());
            if lower == "chocolatey" {
                f.notes
                    .push(format!("Needs Chocolatey {range} or later itself").replace("  ", " "));
                continue;
            }
            let e = self.within(&id, &range).map_err(|e| match e {
                Error::RateLimited => e,
                e => Error::Other(format!("{id}, which {} needs, failed: {e}", order.id)),
            })?;
            let before = f.files.len();
            self.package(order, &e, &format!("Dependencies/{}", e.id), &mut f)?;
            got.push(Needed {
                files: f.files.split_off(before),
                needs: e.dependencies.iter().map(|(i, _)| i.clone()).collect(),
                id: e.id,
            });
            left.extend(e.dependencies);
        }
        f.files.extend(in_order(&first, got));
        Ok(f)
    }
}

fn check_id(id: &str) -> Result<&str> {
    let id = id.trim();
    let ok = !id.is_empty()
        && id.len() <= 100
        && plain_name_problem(id).is_none()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    ok.then_some(id)
        .ok_or_else(|| Error::Other(format!("{id} is not a Chocolatey package, such as 7zip")))
}

fn check_version(v: &str) -> Result<&str> {
    let v = v.trim();
    let ok = v.starts_with(|c: char| c.is_ascii_digit())
        && v.len() <= 64
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    ok.then_some(v)
        .ok_or_else(|| Error::Other(format!("{v} is not a Chocolatey version, such as 1.2.3")))
}

/// A search text inside quotes in a URL.
fn encode(s: &str) -> String {
    s.replace('\'', "''")
        .bytes()
        .map(|b| match b {
            b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn parse(xml: &str) -> Result<Vec<Entry>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| Error::Other(format!("the Chocolatey feed gave no readable answer: {e}")))?;
    let mut all = Vec::new();
    for e in doc.descendants().filter(|n| n.has_tag_name_local("entry")) {
        let text = |name: &str| {
            e.descendants()
                .find(|n| n.has_tag_name_local(name))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        // Atom's own title is the id, and comes before the package's title.
        let id = text("title");
        let title = e
            .descendants()
            .find(|n| n.has_tag_name_local("Title"))
            .and_then(|n| n.text())
            .unwrap_or_default()
            .trim();
        all.push(Entry {
            title: if title.is_empty() { &id } else { title }.to_string(),
            authors: Some(text("name"))
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "Unknown publisher".into()),
            version: text("Version"),
            dependencies: dependencies(&text("Dependencies")),
            hash: text("PackageHash"),
            algorithm: text("PackageHashAlgorithm"),
            hidden: text("IsPrerelease") == "true" || text("Published").starts_with("1900"),
            published: date(&text("Published")),
            icon: encrypted(&text("IconUrl")),
            id,
        });
    }
    Ok(all)
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for roxmltree::Node<'_, '_> {
    /// Whatever its namespace.
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

/// `id:range:framework|id:range:framework`
fn dependencies(s: &str) -> Vec<(String, String)> {
    s.split('|')
        .filter_map(|d| {
            let mut p = d.split(':');
            let id = p.next()?.trim();
            (!id.is_empty()).then(|| (id.into(), p.next().unwrap_or_default().trim().into()))
        })
        .collect()
}

/// Whether a NuGet range allows a version: `1.0` is at least that, `[1,2)` between them.
fn allows(range: &str, v: &str) -> bool {
    use std::cmp::Ordering::{Greater, Less};
    let range = range.trim();
    let Some(inner) = range
        .strip_prefix(['[', '('])
        .and_then(|r| r.strip_suffix([']', ')']))
    else {
        return range.is_empty() || version::compare(v, range) != Less;
    };
    let (low, high) = inner.split_once(',').unwrap_or((inner, inner));
    let (low, high) = (low.trim(), high.trim());
    let above = low.is_empty()
        || match version::compare(v, low) {
            Greater => true,
            Less => false,
            _ => range.starts_with('['),
        };
    let below = high.is_empty()
        || match version::compare(v, high) {
            Less => true,
            Greater => false,
            _ => range.ends_with(']'),
        };
    above && below
}

/// What the library reads in a package.
#[derive(Default)]
struct Contents {
    install: Option<String>,
    /// The other scripts installing may run.
    others: Vec<(String, String)>,
    installers: Vec<String>,
}

fn open(path: &Path) -> std::result::Result<Contents, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut c = Contents::default();
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|e| e.to_string())?;
        let full = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
        let name = full.rsplit('/').next().unwrap_or_default().to_string();
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
        if INSTALLERS.contains(&ext) {
            c.installers.push(name);
        } else if ext == "ps1" && full.to_ascii_lowercase().starts_with("tools/") {
            let mut bytes = Vec::new();
            f.take(MOST_SCRIPT)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            match lower.as_str() {
                "chocolateyinstall.ps1" => c.install = Some(text),
                "chocolateyuninstall.ps1" | "chocolateybeforemodify.ps1" => {}
                _ => c.others.push((name, text)),
            }
        }
    }
    Ok(c)
}

/// The description inside the package in `dir`.
fn nuspec(dir: &Path) -> Option<String> {
    let package = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .find(|p| p.extension().is_some_and(|x| x == "nupkg"))?;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(package).ok()?).ok()?;
    let at = (0..zip.len()).find(|i| {
        zip.by_index(*i)
            .is_ok_and(|f| f.name().is_ok_and(|n| n.ends_with(".nuspec")))
    })?;
    let mut xml = Vec::new();
    let f = zip.by_index(at).ok()?;
    f.take(MOST_SCRIPT).read_to_end(&mut xml).ok()?;
    let xml = String::from_utf8_lossy(&xml);
    Some(xml.trim_start_matches('\u{feff}').to_string())
}

/// The address as an `https` one. Old packages name `http` ones, whose servers mostly answer
/// to both by now.
fn encrypted(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    Some(format!("https://{rest}"))
}

fn described(nuspec: &str, name: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(nuspec).ok()?;
    let text = doc
        .descendants()
        .find(|n| n.has_tag_name_local(name))?
        .text()?
        .trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The installer's own name, or one made of the package's.
fn file_name(d: &Download, id: &str) -> String {
    name_in_url(&d.url, INSTALLERS).unwrap_or_else(|| {
        let arch = d.arch.map(|a| format!("-{a}")).unwrap_or_default();
        format!("{id}{arch}.bin")
    })
}

fn digest<D: Digest>(path: &Path) -> Result<Vec<u8>> {
    let mut h = D::new();
    let mut f = std::fs::File::open(path).map_err(io(path))?;
    let mut buf = vec![0; 1 << 20];
    loop {
        match f.read(&mut buf).map_err(io(path))? {
            0 => return Ok(h.finalize().to_vec()),
            n => h.update(&buf[..n]),
        }
    }
}

fn check_package(path: &Path, e: &Entry) -> Result<()> {
    let want = base64::engine::general_purpose::STANDARD
        .decode(&e.hash)
        .unwrap_or_default();
    let got = match e.algorithm.to_ascii_uppercase().as_str() {
        "SHA512" => digest::<Sha512>(path)?,
        "SHA256" => digest::<Sha256>(path)?,
        other => {
            return Err(Error::Other(format!(
                "{} {} has no checksum the library trusts ({other})",
                e.id, e.version
            )));
        }
    };
    if want == got {
        Ok(())
    } else {
        Err(Error::Other(format!(
            "{} {} is not what the feed describes (checksum mismatch); it was not kept",
            e.id, e.version
        )))
    }
}

fn check_sum(path: &Path, want: &str) -> Result<()> {
    let got = if want.len() == 128 {
        digest::<Sha512>(path)?
    } else {
        digest::<Sha256>(path)?
    };
    let got: String = got.iter().map(|b| format!("{b:02x}")).collect();
    if got == want {
        Ok(())
    } else {
        Err(Error::Other(
            "its checksum is not the one the package states".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use applib_types::Wish;
    use std::collections::HashMap;
    use std::io::Write;

    /// A feed with the packages a test puts in it.
    #[derive(Default)]
    struct Fake {
        texts: HashMap<String, String>,
        files: HashMap<String, Vec<u8>>,
        limited: bool,
    }

    impl Web for Fake {
        fn text(&self, url: &str) -> Result<String> {
            let path = url.strip_prefix(FEED).unwrap();
            self.texts
                .get(path)
                .cloned()
                .ok_or_else(|| Error::NotFound(url.into()))
        }
        fn file(&self, url: &str, to: &Path, _: &dyn Fn(Part)) -> Result<()> {
            if self.limited {
                return Err(Error::RateLimited);
            }
            let bytes = self
                .files
                .get(url)
                .ok_or_else(|| Error::NotFound(url.into()))?;
            std::fs::write(to, bytes).unwrap();
            Ok(())
        }
    }

    fn nupkg(script: Option<&str>, holds: &[&str]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        for h in holds {
            z.start_file(format!("tools/{h}"), o).unwrap();
        }
        if let Some(s) = script {
            z.start_file("tools/chocolateyInstall.ps1", o).unwrap();
            z.write_all(s.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn hex(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    impl Fake {
        /// Puts versions of a package in the feed, the newest first.
        fn put(&mut self, id: &str, versions: &[&str], deps: &str, package: Vec<u8>) {
            let hash = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(&package));
            let entry = |v: &str| {
                format!(
                    "<entry><title>{id}</title><author><name>Maker</name></author><p><Version>{v}</Version><Title>The {id}</Title><Dependencies>{deps}</Dependencies><IsPrerelease>{}</IsPrerelease><Published>2026-01-01</Published><PackageHash>{hash}</PackageHash><PackageHashAlgorithm>SHA512</PackageHashAlgorithm></p></entry>",
                    v.contains('-')
                )
            };
            let all: String = versions.iter().map(|v| entry(v)).collect();
            self.texts.insert(
                format!("FindPackagesById()?id='{id}'&$orderby=Version%20desc"),
                format!("<feed>{all}</feed>"),
            );
            for v in versions {
                self.texts
                    .insert(format!("Packages(Id='{id}',Version='{v}')"), entry(v));
                self.files
                    .insert(format!("{FEED}package/{id}/{v}"), package.clone());
            }
        }
    }

    fn get(web: Fake, id: &str, dependencies: bool) -> (tempfile::TempDir, Result<Fetched>) {
        let dir = tempfile::tempdir().unwrap();
        let wish = Wish {
            dependencies,
            ..Wish::default()
        };
        let got = Choco::with(web, Duration::ZERO).download(&Order {
            id,
            wish: &wish,
            pinned: None,
            dir: dir.path(),
            say: &|_| {},
        });
        (dir, got)
    }

    fn app(sum: &str) -> Fake {
        let mut f = Fake::default();
        f.put(
            "app",
            &["2.0", "1.0"],
            "app.install:[2.0]:",
            nupkg(None, &[]),
        );
        let script = format!(
            "$a = @{{ url64bit = 'https://maker.example/app-x64.msi'; checksum64 = '{sum}' }}\nInstall-ChocolateyPackage @a"
        );
        f.put(
            "app.install",
            &["2.0"],
            "lib.extension:1.3|chocolatey:0.10",
            nupkg(Some(&script), &[]),
        );
        f.put(
            "lib.extension",
            &["3.0-beta", "1.4", "1.2"],
            "app:",
            nupkg(None, &["lib.exe"]),
        );
        f.files
            .insert("https://maker.example/app-x64.msi".into(), b"msi".to_vec());
        f
    }

    #[test]
    fn a_package_comes_with_its_dependencies_and_installer() {
        let (dir, got) = get(app(&hex(b"msi")), "app", true);
        let got = got.unwrap();
        let files: Vec<_> = got
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.role))
            .collect();
        assert_eq!(
            files,
            [
                ("app.2.0.nupkg", Role::Package),
                (
                    "Dependencies/lib.extension/lib.extension.1.4.nupkg",
                    Role::Dependency
                ),
                (
                    "Dependencies/app.install/app.install.2.0.nupkg",
                    Role::Dependency
                ),
                ("Dependencies/app.install/app-x64.msi", Role::Installer),
            ]
        );
        assert!(files.iter().all(|(p, _)| dir.path().join(p).is_file()));
        assert!(got.needs_internet.is_empty(), "{:?}", got.needs_internet);
        assert!(
            got.notes
                .iter()
                .any(|n| n.contains("Needs Chocolatey 0.10"))
        );
        assert!(got.notes.iter().any(|n| n.contains("holds lib.exe")));
        assert_eq!(
            (got.name.as_str(), got.publisher.as_str()),
            ("The app", "Maker")
        );
    }

    #[test]
    fn installers_of_the_same_name_are_both_kept() {
        let files = |x86: &[u8]| {
            let mut f = Fake::default();
            let script = format!(
                "$a = @{{ url='https://m.example/x86/setup.msi'; checksum='{}'; url64bit='https://m.example/x64/setup.msi'; checksum64='{}' }}\nInstall-ChocolateyPackage @a",
                hex(x86),
                hex(b"64")
            );
            f.put("app", &["1.0"], "", nupkg(Some(&script), &[]));
            f.files
                .insert("https://m.example/x86/setup.msi".into(), x86.to_vec());
            f.files
                .insert("https://m.example/x64/setup.msi".into(), b"64".to_vec());
            let got = get(f, "app", true).1.unwrap();
            assert!(got.needs_internet.is_empty(), "{got:?}");
            got.files.into_iter().map(|f| f.path).collect::<Vec<_>>()
        };
        assert_eq!(
            files(b"32"),
            ["app.1.0.nupkg", "setup.msi", "setup-x86.msi"]
        );
        assert_eq!(files(b"64"), ["app.1.0.nupkg", "setup.msi"]);
    }

    #[test]
    fn an_old_version_a_package_needs_is_found_on_a_later_page() {
        let mut f = Fake::default();
        let new: Vec<_> = (0..PAGE).rev().map(|n| format!("3.{n}")).collect();
        let new: Vec<_> = new.iter().map(String::as_str).collect();
        let first = "FindPackagesById()?id='lib'&$orderby=Version%20desc";
        f.put("lib", &["2.1", "2.0", "1.0"], "", nupkg(None, &[]));
        let old = f.texts.remove(first).unwrap();
        f.put("lib", &new, "", nupkg(None, &[]));
        f.texts.insert(format!("{first}&$skip=40"), old);
        f.put("app", &["1"], "lib:[2.0,3.0)", nupkg(None, &[]));
        f.put("bad", &["1"], "lib:[0.1,0.2)", nupkg(None, &[]));
        let c = Choco::with(f, Duration::ZERO);
        assert_eq!(c.within("lib", "[2.0,3.0)").unwrap().version, "2.1");
        assert_eq!(c.within("lib", "3.1").unwrap().version, "3.39");
        assert!(matches!(
            c.within("lib", "[0.1,0.2)"),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn an_installer_with_the_wrong_checksum_is_not_kept() {
        let (dir, got) = get(app(&hex(b"other")), "app", true);
        let got = got.unwrap();
        assert!(got.needs_internet[0].contains("checksum"), "{got:?}");
        assert!(
            !dir.path()
                .join("Dependencies/app.install/app-x64.msi")
                .exists()
        );
        assert!(got.files.iter().all(|f| f.role != Role::Installer));
    }

    #[test]
    fn a_package_that_is_not_what_the_feed_says_is_refused() {
        let mut f = app(&hex(b"msi"));
        f.files
            .insert(format!("{FEED}package/app/2.0"), nupkg(None, &["evil.exe"]));
        let e = get(f, "app", true).1.unwrap_err();
        assert!(e.to_string().contains("checksum mismatch"), "{e}");
    }

    #[test]
    fn a_limited_feed_stops_the_download() {
        let mut f = app(&hex(b"msi"));
        f.limited = true;
        assert!(matches!(get(f, "app", true).1, Err(Error::RateLimited)));
    }

    #[test]
    fn dependencies_left_out_mean_the_internet_is_needed() {
        let got = get(app(&hex(b"msi")), "app", false).1.unwrap();
        assert_eq!(got.files.len(), 1);
        assert!(got.needs_internet[0].contains("app.install"));
    }

    #[test]
    fn versions_are_newest_first_without_prereleases() {
        let c = Choco::with(app("x"), Duration::ZERO);
        assert_eq!(c.versions("lib.extension").unwrap(), ["1.4", "1.2"]);
        assert!(matches!(c.versions("nosuch"), Err(Error::NotFound(_))));
    }

    #[test]
    fn ranges() {
        for (range, yes, no) in [
            ("1.3", "1.4", "1.2"),
            ("", "1", ""),
            ("[1.0,2.0)", "1.0", "2.0"),
            ("(1.0,2.0]", "2.0", "1.0"),
            ("(,2.0)", "1.9", "2.0"),
            ("[1.0]", "1.0", "1.0.1"),
        ] {
            assert!(allows(range, yes), "{range} {yes}");
            assert!(no.is_empty() || !allows(range, no), "{range} {no}");
        }
    }

    #[test]
    fn nothing_typed_reaches_the_address_unchecked() {
        assert_eq!(encode("a'b &x"), "a%27%27b%20%26x");
        for bad in ["", "a/b", "a'b", "..", "con", "a?b"] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
        assert!(check_version("1.2.3-beta1").is_ok());
        assert!(check_version("../1").is_err());
    }

    #[test]
    fn pauses_between_packages() {
        let c = Choco::with(Fake::default(), Duration::from_millis(60));
        let t = Instant::now();
        c.wait();
        c.wait();
        assert!(t.elapsed() >= Duration::from_millis(55));
    }
}
