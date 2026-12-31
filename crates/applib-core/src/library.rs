use std::path::{Path, PathBuf};
use std::time::Duration;

use applib_types::flaws::Security;
use applib_types::relpath::{folder_part, plain_name_problem, relative_path_problem};
use applib_types::{App, FileEntry, Media, Role, Scan, SourceKind, Variant, version};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::hash::sha256_read;
use crate::{Error, Inside, Result, busy_retry, io};

/// The record beside a version's files.
pub const MEDIA: &str = "media.json";
const DIR: &str = ".applib";
/// The layout this program writes; a library with a higher one was made by a newer program.
const FORMAT: u32 = 1;
/// Most read of an icon, which others may have put there.
const MAX_ICON: u64 = 2 << 20;
/// How old a download on its way in must be to have been given up.
const ABANDONED: Duration = Duration::from_secs(2 * 24 * 3600);

#[derive(Serialize, Deserialize)]
struct Header {
    format: u32,
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    inside: Inside,
}

/// A record that could not be read, or a file that is not what its record says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    pub what: String,
}

/// A version kept: its folder and its record.
pub type Version = (PathBuf, Media);

/// How a download got into the library.
#[derive(Debug, PartialEq, Eq)]
pub enum Put {
    Added(PathBuf),
    /// The same version was there first and is kept; this is its record.
    AlreadyThere(PathBuf, Box<Media>),
    /// The same version was there without its dependencies, and has them now.
    Completed(PathBuf, Box<Media>),
}

/// Held while a shared file is read, changed and written back, or a version is moved into
/// place. One program at a time gets it, for moments, never during a download.
struct Turn {
    _file: std::fs::File,
}

impl Library {
    /// Makes a library of `root`, or opens the one there.
    pub fn init(root: &Path) -> Result<Library> {
        if !root.is_absolute() {
            return Err(Error::Other(format!(
                "{} is not a full path",
                root.display()
            )));
        }
        let header = root.join(DIR).join("library.json");
        if !header.exists() {
            std::fs::create_dir_all(root).map_err(io(root))?;
            let inside = Inside::new(root);
            inside
                .create_dir_all(&root.join(DIR).join("apps"))
                .map_err(io(root))?;
            let json = serde_json::to_vec_pretty(&Header { format: FORMAT }).expect("serialises");
            inside.write(&header, &json).map_err(io(&header))?;
        }
        Library::open(root)
    }

    pub fn open(root: &Path) -> Result<Library> {
        let header = root.join(DIR).join("library.json");
        let text = std::fs::read(&header).map_err(|e| {
            if !root.is_dir() {
                // Windows says "not found" of a server that does not answer, too.
                Error::Other(format!("{} cannot be reached", root.display()))
            } else if e.kind() == std::io::ErrorKind::NotFound {
                Error::Other(format!("{} is not a library", root.display()))
            } else {
                io(&header)(e)
            }
        })?;
        let h: Header = serde_json::from_slice(&text)
            .map_err(|e| Error::Other(format!("{}: {e}", header.display())))?;
        if h.format > FORMAT {
            return Err(Error::Other(format!(
                "{} was made by a newer version of Application Library; update this program",
                root.display()
            )));
        }
        Ok(Library {
            root: root.to_path_buf(),
            inside: Inside::new(root),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn turn(&self) -> Result<Turn> {
        let p = self.root.join(DIR).join(".write.lock");
        self.inside.check(&p).map_err(io(&p))?;
        // Up to about ten seconds.
        let file = busy_retry(400, || {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(false);
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 0);
            o.open(&p)
        })
        .map_err(io(&p))?;
        Ok(Turn { _file: file })
    }

    fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
        use std::io::Read;
        let mut text = String::new();
        let read = busy_retry(40, || {
            text.clear();
            self.inside.open(path)?.read_to_string(&mut text)
        });
        match read {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            // Not text: the file was read, and is damaged.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(Error::Other(format!("{}: {e}", path.display())));
            }
            Err(e) => return Err(io(path)(e)),
            Ok(_) => {}
        }
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| Error::Other(format!("{}: {e}", path.display())))
    }

    fn write<T: Serialize>(&self, path: &Path, value: &T) -> Result<()> {
        let json = serde_json::to_vec_pretty(value).expect("serialises");
        self.inside.write(path, &json).map_err(io(path))
    }

    fn app_file(&self, source: SourceKind, id: &str) -> PathBuf {
        let name = folder_part(&format!("{source}.{}", id.to_ascii_lowercase()));
        self.root
            .join(DIR)
            .join("apps")
            .join(format!("{name}.json"))
    }

    /// The applications kept, by vendor and name, and the records that do not read.
    pub fn apps(&self) -> Result<(Vec<App>, Vec<Problem>)> {
        let dir = self.root.join(DIR).join("apps");
        let mut apps = Vec::new();
        let mut problems = Vec::new();
        for e in std::fs::read_dir(&dir).map_err(io(&dir))? {
            let path = e.map_err(io(&dir))?.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            match self.read::<App>(&path).and_then(|a| match a {
                Some(a) => sound(&a).map(|()| Some(a)),
                None => Ok(None),
            }) {
                Ok(a) => apps.extend(a),
                Err(e) => problems.push(Problem {
                    path,
                    what: e.to_string(),
                }),
            }
        }
        apps.sort_by_key(|a| (a.vendor.to_lowercase(), a.name.to_lowercase(), a.source));
        Ok((apps, problems))
    }

    pub fn app(&self, source: SourceKind, id: &str) -> Result<Option<App>> {
        let app = self.read::<App>(&self.app_file(source, id))?;
        if let Some(a) = &app {
            sound(a)?;
        }
        Ok(app)
    }

    /// Keeps `new`, or adds its variants to the application when it is kept already.
    pub fn track(&self, new: App) -> Result<App> {
        let _turn = self.turn()?;
        let app = self.place(new)?;
        self.write(&self.app_file(app.source, &app.id), &app)?;
        Ok(app)
    }

    /// What [`Library::track`] would keep, without keeping it. The folders of an application
    /// kept already stay as they are; a new one whose folders belong to another from the
    /// same source gets its id in its folder's name.
    pub fn place(&self, mut new: App) -> Result<App> {
        let app = if let Some(mut old) = self.app(new.source, &new.id)? {
            for v in new.variants {
                if !old.variants.contains(&v) {
                    old.variants.push(v);
                }
            }
            old.dependencies = new.dependencies;
            old
        } else {
            new.vendor = folder_part(&new.vendor);
            new.name = folder_part(&new.name);
            if new.vendor.eq_ignore_ascii_case(DIR) {
                new.vendor = format!("_{}", new.vendor);
            }
            let taken = self.apps()?.0.iter().any(|a| {
                a.source == new.source
                    && a.vendor.eq_ignore_ascii_case(&new.vendor)
                    && a.name.eq_ignore_ascii_case(&new.name)
            }) || self.left_by_another(&new);
            if taken {
                new.name = folder_part(&format!("{} ({})", new.name, new.id));
            }
            new
        };
        sound(&app)?;
        Ok(app)
    }

    /// Whether the folder of `new` holds versions of another application from its source,
    /// which was removed from the library, and none of its own.
    fn left_by_another(&self, new: &App) -> bool {
        let dir = self.root.join(&new.vendor).join(&new.name);
        let mut others = false;
        for version in folders(&dir).unwrap_or_default() {
            for variant in folders(&version).unwrap_or_default() {
                match self.read::<Media>(&variant.join(MEDIA)) {
                    Ok(Some(m)) if new.is(m.source, &m.id) => return false,
                    Ok(Some(m)) => others |= m.source == new.source,
                    _ => {}
                }
            }
        }
        others
    }

    /// Stops keeping an application up to date. Its files stay.
    pub fn untrack(&self, source: SourceKind, id: &str) -> Result<()> {
        let _turn = self.turn()?;
        let p = self.app_file(source, id);
        self.inside.check(&p).map_err(io(&p))?;
        std::fs::remove_file(&p).map_err(io(&p))?;
        let _ = std::fs::remove_file(self.icon_file(source, id));
        Ok(())
    }

    /// Without an extension: what it is shows in its first bytes.
    fn icon_file(&self, source: SourceKind, id: &str) -> PathBuf {
        let name = folder_part(&format!("{source}.{}", id.to_ascii_lowercase()));
        self.root.join(DIR).join("icons").join(name)
    }

    /// The application's picture; empty when it was looked for and there is none, and
    /// nothing when it has not been looked for.
    pub fn icon(&self, app: &App) -> Option<Vec<u8>> {
        use std::io::Read;
        let file = self
            .inside
            .open(&self.icon_file(app.source, &app.id))
            .ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_ICON).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    pub fn put_icon(&self, app: &App, bytes: &[u8]) -> Result<()> {
        let p = self.icon_file(app.source, &app.id);
        let dir = p.parent().unwrap_or(&self.root);
        self.inside.create_dir_all(dir).map_err(io(dir))?;
        self.inside.write(&p, bytes).map_err(io(&p))
    }

    pub fn scan(&self) -> Result<Option<Scan>> {
        self.read(&self.root.join(DIR).join("scan.json"))
    }

    /// Changes the last scan's results: what others wrote in the meantime is what `f` gets.
    pub fn update_scan(&self, f: impl FnOnce(&mut Scan)) -> Result<Scan> {
        let _turn = self.turn()?;
        // One that does not read is made anew by the next scan.
        let mut scan = self.scan().unwrap_or_default().unwrap_or_default();
        f(&mut scan);
        self.write(&self.root.join(DIR).join("scan.json"), &scan)?;
        Ok(scan)
    }

    /// What is known of security flaws.
    pub fn security(&self) -> Result<Option<Security>> {
        self.read(&self.root.join(DIR).join("vulnerabilities.json"))
    }

    /// As [`Library::update_scan`], but one that does not read is left alone: it holds what
    /// people chose.
    pub fn update_security(&self, f: impl FnOnce(&mut Security)) -> Result<Security> {
        let _turn = self.turn()?;
        let mut all = self.security()?.unwrap_or_default();
        f(&mut all);
        self.write(&self.root.join(DIR).join("vulnerabilities.json"), &all)?;
        Ok(all)
    }

    /// The folder of one version of a variant.
    pub fn folder(&self, app: &App, version: &str, variant: &Variant) -> PathBuf {
        self.root
            .join(&app.vendor)
            .join(&app.name)
            .join(folder_part(version))
            .join(variant.folder())
    }

    /// The versions kept of an application, each with its folder, newest first.
    pub fn media(&self, app: &App) -> Result<(Vec<Version>, Vec<Problem>)> {
        let dir = self.root.join(&app.vendor).join(&app.name);
        let mut found = Vec::new();
        let mut problems = Vec::new();
        for version in folders(&dir)? {
            let variants = match folders(&version) {
                Ok(v) => v,
                Err(e) => {
                    problems.push(Problem {
                        path: version,
                        what: e.to_string(),
                    });
                    continue;
                }
            };
            for variant in variants {
                let file = variant.join(MEDIA);
                match self.read::<Media>(&file) {
                    // The folder may hold the same application from another source.
                    Ok(Some(m)) if app.is(m.source, &m.id) => found.push((variant, m)),
                    Ok(_) => {}
                    Err(e) => problems.push(Problem {
                        path: file,
                        what: e.to_string(),
                    }),
                }
            }
        }
        found.sort_by(|a, b| version::compare(&b.1.version, &a.1.version));
        Ok((found, problems))
    }

    /// Whether this version is kept already.
    pub fn has(&self, app: &App, version: &str, variant: &Variant) -> bool {
        self.folder(app, version, variant).join(MEDIA).is_file()
    }

    /// The record in the folder of a version, if it is there. One that does not read, or is
    /// another application's, is an error: nothing can be put there. Only a damaged one is
    /// said to be moved away: one that may not be read can be whole.
    pub fn there(&self, app: &App, version: &str, variant: &Variant) -> Result<Option<Media>> {
        let at = self.folder(app, version, variant);
        match self.read::<Media>(&at.join(MEDIA)) {
            Ok(Some(m)) if !app.is(m.source, &m.id) => Err(Error::Other(format!(
                "{} holds {}, which is another application; move it away first",
                at.display(),
                m.id
            ))),
            Ok(m) => Ok(m),
            Err(e @ Error::Io { .. }) => Err(e),
            Err(e) => Err(Error::Other(format!(
                "this version is there already, but its record is damaged; move {} away and download it again ({e})",
                at.display()
            ))),
        }
    }

    /// Puts the files in `from`, which `media` lists with their SHA-256, into the library.
    /// They are copied beside the other versions first and read back from there, and only
    /// then renamed into place, so nobody ever sees half a version. A version that is there
    /// stays as it is, but gets its dependencies when it was kept without them.
    pub fn put(&self, app: &App, media: &Media, from: &Path) -> Result<Put> {
        let to = self.folder(app, &media.version, &media.variant);
        self.inside.check(&to).map_err(io(&to))?;
        let mut sent = media.clone();
        let there = self.there(app, &media.version, &media.variant)?;
        let whole = there.is_none();
        if let Some(old) = there {
            match lacking(&old, media) {
                Some(files) => sent.files = files,
                None => return Ok(Put::AlreadyThere(to, Box::new(old))),
            }
        }
        let incoming = self.root.join(DIR).join("incoming");
        self.inside
            .create_dir_all(&incoming)
            .map_err(io(&incoming))?;
        self.sweep(&incoming);
        let staged = incoming.join(token());
        let result = self
            .stage(&sent, from, &staged)
            .and_then(|()| self.settle(app, media, whole, &staged, &to));
        if !matches!(result, Ok(Put::Added(_))) {
            let _ = self.inside.remove_dir_all(&staged);
        }
        result
    }

    fn stage(&self, media: &Media, from: &Path, staged: &Path) -> Result<()> {
        self.inside.create_dir_all(staged).map_err(io(staged))?;
        for f in &media.files {
            if let Some(why) = relative_path_problem(&f.path) {
                return Err(Error::Other(format!("{} {why}", f.path)));
            }
            let to = staged.join(&f.path);
            let dir = to.parent().unwrap_or(staged);
            self.inside.create_dir_all(dir).map_err(io(dir))?;
            self.inside
                .copy_in(&from.join(&f.path), &to)
                .map_err(io(&to))?;
            if let Some(what) = self.differs(&to, &f.sha256) {
                return Err(Error::Other(format!(
                    "{} {what} after it was copied to the library",
                    f.path
                )));
            }
        }
        self.write(&staged.join(MEDIA), media)
    }

    /// `whole` is whether `staged` holds every file of `media`.
    fn settle(
        &self,
        app: &App,
        media: &Media,
        whole: bool,
        staged: &Path,
        to: &Path,
    ) -> Result<Put> {
        let _turn = self.turn()?;
        if let Some(old) = self.there(app, &media.version, &media.variant)? {
            return match lacking(&old, media) {
                Some(files) => self.complete(old, media, files, staged, to),
                None => Ok(Put::AlreadyThere(to.to_path_buf(), Box::new(old))),
            };
        }
        if !whole {
            return Err(Error::Other(format!(
                "{} was taken away in the meantime; try again",
                to.display()
            )));
        }
        if to.exists() {
            return Err(Error::Other(format!(
                "{} is there already but was not made by Application Library; move it away first",
                to.display()
            )));
        }
        let parent = to.parent().unwrap_or(&self.root);
        self.inside.create_dir_all(parent).map_err(io(parent))?;
        rename(staged, to)?;
        Ok(Put::Added(to.to_path_buf()))
    }

    /// Moves `files` from `staged` to the version in `to`, whose record is `old`. The record
    /// is written last: until then the version is what it was.
    fn complete(
        &self,
        mut old: Media,
        media: &Media,
        files: Vec<FileEntry>,
        staged: &Path,
        to: &Path,
    ) -> Result<Put> {
        for f in &files {
            let at = to.join(&f.path);
            let dir = at.parent().unwrap_or(to);
            self.inside.create_dir_all(dir).map_err(io(dir))?;
            self.inside.check(&at).map_err(io(&at))?;
            if !at.exists() {
                rename(&staged.join(&f.path), &at)?;
            } else if self.differs(&at, &f.sha256).is_some() {
                return Err(Error::Other(format!(
                    "{} is there already but was not made by Application Library; move it away first",
                    at.display()
                )));
            }
        }
        old.files.extend(files);
        old.needs_internet.clone_from(&media.needs_internet);
        old.notes.clone_from(&media.notes);
        self.write(&to.join(MEDIA), &old)?;
        Ok(Put::Completed(to.to_path_buf(), Box::new(old)))
    }

    /// Removes downloads that were stopped on their way in.
    fn sweep(&self, incoming: &Path) {
        for dir in folders(incoming).unwrap_or_default() {
            let old = std::fs::metadata(&dir)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > ABANDONED);
            if old {
                let _ = self.inside.remove_dir_all(&dir);
            }
        }
    }

    /// What is wrong with a file that should have this SHA-256.
    fn differs(&self, path: &Path, sha256: &str) -> Option<String> {
        let read = self.inside.open(path).and_then(|mut f| sha256_read(&mut f));
        match read {
            Ok((got, _)) if got.eq_ignore_ascii_case(sha256) => None,
            Ok(_) => Some("has changed: its SHA-256 is not the one recorded".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some("is missing".into()),
            Err(e) => Some(format!("cannot be read: {e}")),
        }
    }

    /// Reads every file of a version and tells which are not as they were downloaded.
    pub fn verify(&self, folder: &Path, media: &Media) -> Vec<Problem> {
        media
            .files
            .iter()
            .filter_map(|f| {
                let path = folder.join(&f.path);
                let what = match relative_path_problem(&f.path) {
                    Some(why) => Some(why.to_string()),
                    None => self.differs(&path, &f.sha256),
                }?;
                Some(Problem { path, what })
            })
            .collect()
    }
}

/// The files of `new` that the same version in the library was kept without; nothing when it
/// has dependencies already or its own files are not the same.
fn lacking(old: &Media, new: &Media) -> Option<Vec<FileEntry>> {
    let same = |f: &FileEntry| {
        f.role == Role::Manifest
            || new
                .files
                .iter()
                .any(|n| n.path == f.path && n.sha256.eq_ignore_ascii_case(&f.sha256))
    };
    if old
        .files
        .iter()
        .any(|f| f.path.starts_with("Dependencies/"))
        || !old.files.iter().all(same)
    {
        return None;
    }
    let mut more = new.files.clone();
    more.retain(|n| old.files.iter().all(|f| f.path != n.path));
    (!more.is_empty()).then_some(more)
}

/// Moves a file or folder within the library.
fn rename(from: &Path, to: &Path) -> Result<()> {
    // A virus scanner may still be reading the new files.
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if tries < 40 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            other => return other.map_err(io(to)),
        }
    }
}

/// A record others can write must not name folders elsewhere.
fn sound(a: &App) -> Result<()> {
    for name in [&a.vendor, &a.name] {
        if let Some(why) = plain_name_problem(name) {
            return Err(Error::Other(format!(
                "the folder of {}: {name} {why}",
                a.id
            )));
        }
    }
    Ok(())
}

/// The folders in `dir`, links left out; none when it is not there.
fn folders(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(dir)(e)),
    };
    let mut all = Vec::new();
    for e in entries {
        let e = e.map_err(io(dir))?;
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            all.push(e.path());
        }
    }
    Ok(all)
}

/// A name no other download has, on this computer or another.
fn token() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let machine = folder_part(&std::env::var("COMPUTERNAME").unwrap_or_default());
    format!(
        "{machine}-{}-{nanos:x}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256_file;
    use applib_types::{Arch, Kind};

    fn app(id: &str, name: &str) -> App {
        App {
            source: SourceKind::Winget,
            id: id.into(),
            vendor: "Igor Pavlov".into(),
            name: name.into(),
            variants: vec![variant()],
            dependencies: true,
            added_by: "me".into(),
            added_at: "now".into(),
        }
    }

    fn variant() -> Variant {
        Variant {
            source: SourceKind::Winget,
            arch: Some(Arch::X64),
            kind: Some(Kind::Msi),
            scope: None,
            locale: None,
        }
    }

    /// A download in a folder of its own, with its record.
    fn download(dir: &Path, version: &str, text: &str) -> Media {
        std::fs::create_dir_all(dir.join("Dependencies")).unwrap();
        let files = [
            ("a.msi", Role::Installer),
            ("Dependencies/b.msi", Role::Dependency),
        ]
        .map(|(p, role)| {
            std::fs::write(dir.join(p), text).unwrap();
            let (sha256, size) = sha256_file(&dir.join(p)).unwrap();
            FileEntry {
                path: p.into(),
                role,
                size,
                sha256,
                url: None,
            }
        })
        .to_vec();
        Media {
            source: SourceKind::Winget,
            id: "7zip.7zip".into(),
            version: version.into(),
            variant: variant(),
            name: "7-Zip".into(),
            publisher: "Igor Pavlov".into(),
            files,
            needs_internet: vec![],
            notes: vec![],
            downloaded_by: "me".into(),
            downloaded_at: "now".into(),
        }
    }

    fn library() -> (tempfile::TempDir, Library) {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::init(&tmp.path().join("Library")).unwrap();
        (tmp, lib)
    }

    fn incoming(lib: &Library) -> usize {
        std::fs::read_dir(lib.root().join(".applib/incoming")).map_or(0, Iterator::count)
    }

    #[test]
    fn versions_are_kept_side_by_side_newest_first() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        for v in ["9.20", "26.05"] {
            let dir = tmp.path().join(v);
            let m = download(&dir, v, v);
            assert!(matches!(lib.put(&app, &m, &dir), Ok(Put::Added(_))));
        }
        let (media, problems) = lib.media(&app).unwrap();
        assert!(problems.is_empty());
        let versions: Vec<_> = media.iter().map(|(_, m)| m.version.as_str()).collect();
        assert_eq!(versions, ["26.05", "9.20"]);
        assert!(
            media[0]
                .0
                .ends_with(r"Igor Pavlov\7-Zip\26.05\winget-x64-msi")
        );
        assert!(lib.verify(&media[0].0, &media[0].1).is_empty());
        assert_eq!(incoming(&lib), 0);
    }

    #[test]
    fn two_packagers_downloading_the_same_version_leave_one_whole() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let added = std::thread::scope(|s| {
            let all: Vec<_> = (0..6)
                .map(|n| {
                    let (lib, app, dir) = (&lib, &app, tmp.path().join(n.to_string()));
                    s.spawn(move || {
                        let m = download(&dir, "26.05", &"x".repeat(100_000 + n));
                        lib.put(app, &m, &dir).unwrap()
                    })
                })
                .collect();
            all.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|p| matches!(p, Put::Added(_)))
                .count()
        });
        assert_eq!(added, 1);
        let (media, _) = lib.media(&app).unwrap();
        assert_eq!(media.len(), 1);
        assert!(lib.verify(&media[0].0, &media[0].1).is_empty());
        assert_eq!(incoming(&lib), 0);
    }

    #[test]
    fn a_file_that_is_not_what_was_downloaded_never_gets_in() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let dir = tmp.path().join("d");
        let m = download(&dir, "26.05", "good");
        // One file is wrong, and in another try one is gone: a copy that broke off.
        std::fs::write(dir.join("Dependencies/b.msi"), "bad").unwrap();
        assert!(
            lib.put(&app, &m, &dir)
                .unwrap_err()
                .to_string()
                .contains("has changed")
        );
        std::fs::remove_file(dir.join("Dependencies/b.msi")).unwrap();
        assert!(lib.put(&app, &m, &dir).is_err());
        assert!(lib.media(&app).unwrap().0.is_empty());
        assert!(!lib.has(&app, "26.05", &variant()));
        assert_eq!(incoming(&lib), 0);
    }

    #[test]
    fn verify_tells_changed_and_missing_files() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let dir = tmp.path().join("d");
        let m = download(&dir, "26.05", "good");
        let Put::Added(at) = lib.put(&app, &m, &dir).unwrap() else {
            panic!()
        };
        std::fs::write(at.join("a.msi"), "evil").unwrap();
        std::fs::remove_file(at.join("Dependencies/b.msi")).unwrap();
        let p = lib.verify(&at, &m);
        assert!(p[0].what.contains("changed"));
        assert!(p[1].what.contains("missing"));
    }

    #[test]
    fn an_application_keeps_its_folders_and_gains_variants() {
        let (_tmp, lib) = library();
        lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let mut again = app("7ZIP.7zip", "Renamed");
        again.variants[0].arch = Some(Arch::X86);
        let a = lib.track(again).unwrap();
        assert_eq!((a.name.as_str(), a.variants.len()), ("7-Zip", 2));
        // Another application with the same names does not share its folder.
        let b = lib.track(app("Other.7zip", "7-Zip")).unwrap();
        assert_eq!(b.name, "7-Zip (Other.7zip)");
        assert_eq!(lib.apps().unwrap().0.len(), 2);
        lib.untrack(SourceKind::Winget, "7zip.7zip").unwrap();
        assert_eq!(lib.apps().unwrap().0.len(), 1);
    }

    #[test]
    fn applications_added_at_the_same_time_are_all_kept() {
        let (_tmp, lib) = library();
        std::thread::scope(|s| {
            for n in 0..10 {
                let lib = &lib;
                s.spawn(move || lib.track(app(&format!("a.{n}"), "Same")).unwrap());
            }
        });
        let (apps, _) = lib.apps().unwrap();
        let mut names: Vec<_> = apps.iter().map(|a| &a.name).collect();
        names.dedup();
        assert_eq!(names.len(), 10);
    }

    #[test]
    fn a_damaged_or_hostile_record_is_told_and_does_not_hide_the_rest() {
        let (_tmp, lib) = library();
        lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let dir = lib.root().join(".applib/apps");
        std::fs::write(dir.join("winget.bad.json"), "{").unwrap();
        let mut evil = app("e.e", "x");
        evil.vendor = r"\\attacker\share".into();
        std::fs::write(
            dir.join("winget.e.e.json"),
            serde_json::to_vec(&evil).unwrap(),
        )
        .unwrap();
        let (apps, problems) = lib.apps().unwrap();
        assert_eq!((apps.len(), problems.len()), (1, 2));
    }

    #[test]
    fn folders_made_by_hand_are_left_alone() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let at = lib.folder(&app, "26.05", &variant());
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("mine.txt"), "mine").unwrap();
        let dir = tmp.path().join("d");
        let m = download(&dir, "26.05", "x");
        assert!(lib.put(&app, &m, &dir).is_err());
        assert_eq!(
            std::fs::read_to_string(at.join("mine.txt")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_version_kept_without_its_dependencies_gets_them() {
        let (tmp, lib) = library();
        let app = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let dir = tmp.path().join("d");
        let whole = download(&dir, "26.05", "x");
        let mut alone = whole.clone();
        alone.files.truncate(1);
        alone.needs_internet = vec!["needs b".into()];
        let Put::Added(at) = lib.put(&app, &alone, &dir).unwrap() else {
            panic!()
        };
        std::fs::write(at.join("mine.txt"), "mine").unwrap();
        let Put::Completed(_, m) = lib.put(&app, &whole, &dir).unwrap() else {
            panic!()
        };
        assert_eq!((m.files.len(), m.needs_internet.len()), (2, 0));
        let (kept, _) = lib.media(&app).unwrap();
        assert_eq!(kept[0].1, *m);
        assert!(lib.verify(&at, &m).is_empty());
        assert!(at.join("mine.txt").is_file());
        assert_eq!(incoming(&lib), 0);
        // Without them again: they stay, and the record that is there is the answer.
        let Put::AlreadyThere(_, m) = lib.put(&app, &alone, &dir).unwrap() else {
            panic!()
        };
        assert_eq!(m.files.len(), 2);
    }

    #[test]
    fn what_a_removed_application_left_is_not_taken_for_a_new_one() {
        let (tmp, lib) = library();
        let old = lib.track(app("7zip.7zip", "7-Zip")).unwrap();
        let dir = tmp.path().join("d");
        let m = download(&dir, "26.05", "x");
        lib.put(&old, &m, &dir).unwrap();
        lib.untrack(SourceKind::Winget, "7zip.7zip").unwrap();
        let new = lib.track(app("Other.7zip", "7-Zip")).unwrap();
        assert_eq!(new.name, "7-Zip (Other.7zip)");
        // One that shares the folder since before is told, not said to be there.
        let mut shares = new;
        shares.name = "7-Zip".into();
        let e = lib.put(&shares, &m, &dir).unwrap_err().to_string();
        assert!(e.contains("holds 7zip.7zip"), "{e}");
        // The removed one finds its own again.
        assert_eq!(lib.track(app("7zip.7zip", "7-Zip")).unwrap().name, "7-Zip");
        assert_eq!(lib.media(&old).unwrap().0.len(), 1);
    }

    #[test]
    fn a_folder_that_is_missing_is_not_called_the_wrong_folder() {
        let dir = tempfile::tempdir().unwrap();
        let says = |p: &Path| Library::open(p).err().unwrap().to_string();
        assert!(says(dir.path()).ends_with("is not a library"));
        assert!(says(&dir.path().join("gone")).ends_with("cannot be reached"));
    }

    #[test]
    fn a_library_from_a_newer_program_is_refused() {
        let (_tmp, lib) = library();
        std::fs::write(lib.root().join(".applib/library.json"), r#"{"format":2}"#).unwrap();
        assert!(Library::open(lib.root()).is_err());
        assert!(Library::init(lib.root()).is_err());
        assert!(Library::init(Path::new("relative")).is_err());
    }
}
