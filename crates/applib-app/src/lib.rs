//! What the command line and the window do, on the library of [`applib_core`] with the
//! sources of [`applib_sources`]: add an application, download a version, scan for newer
//! ones and check the files.

pub mod adtwrap;
mod icons;
mod scan;
pub mod security;
pub mod settings;
mod when;

pub use icons::hit_icon;

use std::path::{Path, PathBuf};

use applib_core::{Library, Put, sha256_file};
use applib_sources::flaws::{Internet, Web};
use applib_sources::{Fetched, Order, Source, choco::Choco, winget::Winget};
use applib_types::{
    App, AppView, FileEntry, Found, Held, Hit, Info, LibraryView, Media, SourceKind, Status, Step,
    Variant, VariantView, Wish,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Library(#[from] applib_core::Error),
    #[error(transparent)]
    Source(#[from] applib_sources::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Told what is being done, in a few words.
pub type Say<'a> = &'a (dyn Fn(Step) + Sync);

pub struct Program {
    pub library: Library,
    sources: Vec<Box<dyn Source>>,
    /// Where reported flaws are read.
    web: Box<dyn Web>,
    /// Where downloads are made before they go to the library.
    staging: PathBuf,
}

/// A version that is in the library now.
#[derive(Debug)]
pub struct Kept {
    pub folder: PathBuf,
    pub media: Media,
    /// It was there before.
    pub already: bool,
}

/// The sources there are, for a search that needs no library.
pub fn sources() -> Vec<Box<dyn Source>> {
    vec![
        Box::new(Winget(applib_sources::winget::Exe)),
        Box::new(Choco::community()),
    ]
}

fn pick(sources: &[Box<dyn Source>], kind: SourceKind) -> Result<&dyn Source> {
    sources
        .iter()
        .map(|s| &**s)
        .find(|s| s.kind() == kind)
        .ok_or_else(|| Error::Other(format!("{} is not available", kind.label())))
}

pub fn search(kind: SourceKind, query: &str) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    Ok(pick(&sources(), kind)?.search(query)?)
}

pub fn versions(kind: SourceKind, id: &str) -> Result<Vec<String>> {
    Ok(pick(&sources(), kind)?.versions(id)?)
}

impl Program {
    pub fn open(library: &Path) -> Result<Program> {
        let local = std::env::var_os("LOCALAPPDATA")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join("ApplicationLibrary")
            .join("Downloads");
        Ok(Program::with(Library::open(library)?, sources(), local))
    }

    fn with(library: Library, sources: Vec<Box<dyn Source>>, staging: PathBuf) -> Program {
        Program {
            library,
            sources,
            web: Box::new(Internet),
            staging,
        }
    }

    fn source(&self, kind: SourceKind) -> Result<&dyn Source> {
        pick(&self.sources, kind)
    }

    /// The application, which must be kept already.
    pub fn app(&self, source: SourceKind, id: &str) -> Result<App> {
        self.library
            .app(source, id)?
            .ok_or_else(|| Error::Other(format!("{id} is not in the library")))
    }

    /// Downloads an application the wish describes and keeps it up to date from then on.
    pub fn add(&self, kind: SourceKind, id: &str, wish: &Wish, say: Say<'_>) -> Result<Kept> {
        let id = id.trim();
        let dir = self.staging_dir()?;
        let got = self.source(kind)?.download(&Order {
            id,
            wish,
            pinned: None,
            dir: dir.path(),
            say,
        })?;
        // Added only once there is something to keep.
        let app = self.library.track(App {
            source: kind,
            id: id.into(),
            vendor: got.publisher.clone(),
            name: got.name.clone(),
            variants: vec![got.variant.clone()],
            dependencies: wish.dependencies,
            added_by: when::who(),
            added_at: when::now(),
        })?;
        self.keep(&app, got, dir.path(), say)
    }

    /// Downloads `version`, or the newest, of a variant that is kept.
    pub fn download(
        &self,
        app: &App,
        variant: &Variant,
        version: Option<&str>,
        say: Say<'_>,
    ) -> Result<Kept> {
        let source = self.source(app.source)?;
        let version = match version {
            Some(v) => v.trim().to_string(),
            None => source
                .versions(&app.id)?
                .into_iter()
                .next()
                .ok_or_else(|| applib_sources::Error::NotFound(app.id.clone()))?,
        };
        let there = self.library.media(app)?.0.into_iter();
        for (folder, media) in there {
            if media.version == version && media.variant == *variant {
                return Ok(Kept {
                    folder,
                    media,
                    already: true,
                });
            }
        }
        let dir = self.staging_dir()?;
        let got = source.download(&Order {
            id: &app.id,
            wish: &Wish {
                version: Some(version),
                dependencies: app.dependencies,
                ..Wish::default()
            },
            pinned: Some(variant),
            dir: dir.path(),
            say,
        })?;
        self.keep(app, got, dir.path(), say)
    }

    fn staging_dir(&self) -> Result<tempfile::TempDir> {
        std::fs::create_dir_all(&self.staging).map_err(applib_core::io(&self.staging))?;
        Ok(tempfile::Builder::new()
            .prefix("get-")
            .tempdir_in(&self.staging)
            .map_err(applib_core::io(&self.staging))?)
    }

    fn keep(&self, app: &App, got: Fetched, dir: &Path, say: Say<'_>) -> Result<Kept> {
        say("Copying to the library".into());
        let mut files = Vec::new();
        for f in got.files {
            let path = dir.join(&f.path);
            let (sha256, size) = sha256_file(&path).map_err(applib_core::io(&path))?;
            files.push(FileEntry {
                path: f.path,
                role: f.role,
                size,
                sha256,
                url: f.url,
            });
        }
        let media = Media {
            source: app.source,
            id: app.id.clone(),
            version: got.version,
            variant: got.variant,
            name: got.name,
            publisher: got.publisher,
            files,
            needs_internet: got.needs_internet,
            notes: got.notes,
            downloaded_by: when::who(),
            downloaded_at: when::now(),
        };
        let (folder, already) = match self.library.put(app, &media, dir)? {
            Put::Added(f) => (f, false),
            Put::AlreadyThere(f) => (f, true),
        };
        if self.library.icon(app).is_none_or(|i| i.is_empty()) {
            say("Finding its icon".into());
            self.find_icon(app, &media, dir);
        }
        Ok(Kept {
            folder,
            media,
            already,
        })
    }

    /// What the source tells of the version in `folder`.
    pub fn info(&self, source: SourceKind, folder: &Path) -> Option<Info> {
        self.source(source).ok()?.info(folder)
    }

    /// Everything in the library, with what the last scan said, brought up to what has been
    /// downloaded since.
    pub fn view(&self) -> Result<LibraryView> {
        let (apps, problems) = self.library.apps()?;
        let mut problems: Vec<_> = problems.into_iter().map(|p| p.what).collect();
        let scan = self.library.scan().unwrap_or_else(|e| {
            problems.push(e.to_string());
            None
        });
        let security = self.library.security().unwrap_or_else(|e| {
            problems.push(e.to_string());
            None
        });
        let results = scan.as_ref().map_or(&[][..], |s| &s.results);
        let mut views = Vec::new();
        for app in apps {
            let (media, bad) = self.library.media(&app)?;
            problems.extend(bad.into_iter().map(|p| p.what));
            // What was downloaded for a variant since removed is still shown.
            let mut variants = app.variants.clone();
            for (_, m) in &media {
                if !variants.contains(&m.variant) {
                    variants.push(m.variant.clone());
                }
            }
            let variants = variants
                .into_iter()
                .map(|variant| {
                    let held: Vec<Held> = media
                        .iter()
                        .filter(|(_, m)| m.variant == variant)
                        .map(|(folder, m)| Held {
                            media: m.clone(),
                            folder: folder
                                .strip_prefix(self.library.root())
                                .unwrap_or(folder)
                                .display()
                                .to_string(),
                        })
                        .collect();
                    let found = results
                        .iter()
                        .find(|f| app.is(f.source, &f.id) && f.variant == variant);
                    let (status, reason) = now(found, &held);
                    VariantView {
                        latest: found.and_then(|f| f.latest.clone()),
                        released: found.and_then(|f| f.released.clone()),
                        status,
                        reason,
                        variant,
                        held,
                    }
                })
                .collect();
            let flaws = security.as_ref().and_then(|s| s.app(&app).cloned());
            views.push(AppView {
                app,
                variants,
                flaws,
            });
        }
        Ok(LibraryView {
            root: self.library.root().display().to_string(),
            scanned_at: scan.as_ref().map(|s| s.at.clone()),
            scanned_by: scan.map(|s| s.by),
            checked_at: security.map(|s| s.at).filter(|at| !at.is_empty()),
            apps: views,
            problems,
        })
    }

    /// The variants a newer version was found for and not downloaded yet.
    pub fn updates(&self) -> Result<Vec<(App, Variant, String)>> {
        let mut all = Vec::new();
        for a in self.view()?.apps {
            for v in a.variants {
                if let (Status::Update, Some(latest)) = (v.status, v.latest) {
                    all.push((a.app.clone(), v.variant, latest));
                }
            }
        }
        Ok(all)
    }

    /// Reads every file kept and tells which are not as they were downloaded, and how many
    /// versions were read.
    pub fn verify(&self, say: Say<'_>) -> Result<(usize, Vec<String>)> {
        let (apps, problems) = self.library.apps()?;
        let mut problems: Vec<_> = problems.into_iter().map(|p| p.what).collect();
        let mut count = 0;
        for app in apps {
            let (media, bad) = self.library.media(&app)?;
            problems.extend(bad.into_iter().map(|p| p.what));
            for (folder, m) in media {
                say(format!("Checking {} {}", app.name, m.version).into());
                count += 1;
                problems.extend(
                    self.library
                        .verify(&folder, &m)
                        .into_iter()
                        .map(|p| format!("{} {}", p.path.display(), p.what)),
                );
            }
        }
        Ok((count, problems))
    }
}

/// What a scan found, in the light of what is kept by now.
fn now(found: Option<&Found>, held: &[Held]) -> (Status, Option<String>) {
    let Some(f) = found else {
        return (Status::Unknown, None);
    };
    match &f.latest {
        Some(l) if held.iter().any(|h| h.media.version == *l) => (Status::UpToDate, None),
        // It was here at the scan and has been taken away since.
        Some(l)
            if f.status == Status::UpToDate
                && held
                    .iter()
                    .all(|h| applib_types::version::compare(&h.media.version, l).is_lt()) =>
        {
            (Status::Update, None)
        }
        _ => (f.status, f.reason.clone()),
    }
}

#[cfg(test)]
mod tests;
