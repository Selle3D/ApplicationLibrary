//! Where installers come from. Each source answers the same questions, so that the rest of
//! the program does not know one from another: what is there, which versions, and give me
//! the files of this one.

pub mod choco;
#[cfg(windows)]
mod console;
pub mod flaws;
mod manifest;
mod net;
mod script;
pub mod winget;
mod winget_index;

use std::path::{Path, PathBuf};

use applib_types::{Hit, Info, Part, Role, SourceKind, Step, Variant, Wish};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} was not found in the source")]
    NotFound(String),
    /// The version is there, but not the installer asked for.
    #[error("{0}")]
    NoVariant(String),
    #[error(
        "the Chocolatey community feed is limiting this network for now; wait an hour before trying again"
    )]
    RateLimited,
    #[error("{path}: {source}", path = path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + use<> {
    let path = path.to_path_buf();
    move |source| Error::Io { path, source }
}

/// What to download.
pub struct Order<'a> {
    pub id: &'a str,
    pub wish: &'a Wish,
    /// The variant kept so far: only that one will do, and the wish's own choices of
    /// architecture, kind, scope and language do not count.
    pub pinned: Option<&'a Variant>,
    /// An empty folder of its own.
    pub dir: &'a Path,
    /// Told what is being done, in a few words.
    pub say: &'a (dyn Fn(Step) + Sync),
}

impl Order<'_> {
    /// Tells how far the download called `text` has come.
    pub(crate) fn part<'b>(&'b self, text: &'b str) -> impl Fn(Part) + Sync + 'b {
        move |part| {
            (self.say)(Step {
                text: text.into(),
                part: Some(part),
            });
        }
    }
}

/// Lets a few messages a second through; more than that is only work for the window.
pub(crate) struct Pace(Option<std::time::Instant>);

impl Pace {
    pub(crate) fn new() -> Pace {
        Pace(None)
    }

    pub(crate) fn now(&mut self) -> bool {
        let due = self
            .0
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(200));
        if due {
            self.0 = Some(std::time::Instant::now());
        }
        due
    }
}

/// What was downloaded into the order's folder, every file checked by its source's checksum.
#[derive(Debug)]
pub struct Fetched {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub variant: Variant,
    pub files: Vec<FetchedFile>,
    pub needs_internet: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FetchedFile {
    /// In the order's folder, with `/` between folders.
    pub path: String,
    pub role: Role,
    pub url: Option<String>,
}

/// A package another needs, with the ids of what it needs itself.
pub(crate) struct Needed {
    pub id: String,
    pub needs: Vec<String>,
    pub files: Vec<FetchedFile>,
}

/// The files of everything in `all`, which `first` leads to, in the order they must be
/// installed in: what a package needs comes before it.
pub(crate) fn in_order(first: &[String], mut all: Vec<Needed>) -> Vec<FetchedFile> {
    fn visit(ids: &[String], all: &mut Vec<Needed>, out: &mut Vec<FetchedFile>) {
        for id in ids {
            // Taken out before what it needs is looked at, so that a circle ends.
            if let Some(at) = all.iter().position(|n| n.id.eq_ignore_ascii_case(id)) {
                let n = all.remove(at);
                visit(&n.needs, all, out);
                out.extend(n.files);
            }
        }
    }
    let mut out = Vec::new();
    visit(first, &mut all, &mut out);
    out.extend(all.into_iter().flat_map(|n| n.files));
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    /// The day it came out, as `2026-11-07`, when the source says.
    pub released: Option<String>,
}

/// The date a text starts with.
pub(crate) fn date(s: &str) -> Option<String> {
    let d = s.trim().get(..10)?;
    d.bytes()
        .enumerate()
        .all(|(i, b)| {
            if matches!(i, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
        .then(|| d.to_string())
}

pub trait Source: Send + Sync {
    fn kind(&self) -> SourceKind;
    /// How many questions it may be asked at once.
    fn at_once(&self) -> usize;
    /// Brings the source's own list up to date, before a scan.
    fn refresh(&self) -> Result<()> {
        Ok(())
    }
    fn search(&self, query: &str) -> Result<Vec<Hit>>;
    /// The versions of an application, newest first.
    fn versions(&self, id: &str) -> Result<Vec<String>>;
    /// What is known of `version` as `variant`; nothing when it does not come as that.
    fn offers(&self, id: &str, version: &str, variant: &Variant) -> Result<Option<Offer>>;
    fn download(&self, order: &Order<'_>) -> Result<Fetched>;
    /// The picture published for the application whose downloaded files are in `dir`.
    fn icon(&self, dir: &Path) -> Option<Vec<u8>> {
        let _ = dir;
        None
    }
    /// The picture published for something a search found.
    fn hit_icon(&self, hit: &Hit) -> Option<Vec<u8>> {
        let _ = hit;
        None
    }
    /// What the description among the downloaded files in `dir` tells.
    fn info(&self, dir: &Path) -> Option<Info> {
        let _ = dir;
        None
    }
}

/// The file name a URL ends in, when it is a plain one with an extension among `exts`.
pub(crate) fn name_in_url(url: &str, exts: &[&str]) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?.trim();
    let ext = Path::new(name)
        .extension()?
        .to_string_lossy()
        .to_lowercase();
    (exts.contains(&ext.as_str())
        && applib_types::relpath::plain_name_problem(name).is_none()
        && !name.contains('%'))
    .then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_package_needs_comes_before_it() {
        let ids = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        // Found in this order; `c` needs `b`, and `d` and `b` need each other.
        let all = [("C", "b"), ("b", "d"), ("a", ""), ("d", "b")]
            .map(|(id, needs)| Needed {
                id: id.into(),
                needs: ids(needs),
                files: vec![FetchedFile {
                    path: id.into(),
                    role: Role::Dependency,
                    url: None,
                }],
            })
            .into();
        let order: Vec<_> = in_order(&ids("c a"), all)
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(order, ["d", "b", "C", "a"]);
    }
}
