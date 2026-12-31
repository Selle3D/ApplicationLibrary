//! What the library is made of, shared by the program and the window's front end. Nothing
//! here touches the disk or the network.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Writes an enum whose names are the same in files, on the command line and on screen.
macro_rules! names {
    ($t:ident { $($v:ident = $s:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $t { $(#[serde(rename = $s)] $v),+ }
        impl $t {
            pub const ALL: &'static [$t] = &[$($t::$v),+];
            pub fn as_str(self) -> &'static str { match self { $($t::$v => $s),+ } }
            pub fn parse(s: &str) -> Option<$t> {
                Self::ALL.iter().copied().find(|v| v.as_str().eq_ignore_ascii_case(s.trim()))
            }
        }
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
        impl std::str::FromStr for $t {
            type Err = String;
            fn from_str(s: &str) -> Result<$t, String> {
                $t::parse(s).ok_or_else(|| {
                    let all: Vec<_> = Self::ALL.iter().map(|v| v.as_str()).collect();
                    format!("{s} is not one of {}", all.join(", "))
                })
            }
        }
    };
}

pub mod flaws;
pub mod relpath;
pub mod version;

names!(SourceKind { Winget = "winget", Choco = "choco" });
names!(Arch { X64 = "x64", X86 = "x86", Arm64 = "arm64", Arm = "arm", Neutral = "neutral" });
names!(Theme { System = "system", Light = "light", Dark = "dark" });
names!(Scope { Machine = "machine", User = "user" });
names!(Kind { Msi = "msi", Exe = "exe", Msix = "msix", Zip = "zip", Portable = "portable" });

impl Default for Theme {
    /// As Windows is set.
    fn default() -> Self {
        Theme::System
    }
}

impl SourceKind {
    /// The name people know it by.
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::Winget => "winget",
            SourceKind::Choco => "Chocolatey",
        }
    }
}

impl Kind {
    /// The installer types a WinGet manifest names that are this kind to a packager: a WiX
    /// MSI is an MSI, and it makes no difference which tool built an EXE.
    pub fn winget_types(self) -> &'static [&'static str] {
        match self {
            Kind::Msi => &["wix", "msi"],
            Kind::Exe => &["exe", "nullsoft", "inno", "burn"],
            Kind::Msix => &["msix", "appx"],
            Kind::Zip => &["zip"],
            Kind::Portable => &["portable"],
        }
    }

    pub fn from_winget(t: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| {
            k.winget_types()
                .iter()
                .any(|n| n.eq_ignore_ascii_case(t.trim()))
        })
    }
}

/// Which of an application's installers is kept. Updates are looked for and downloaded for
/// this one and never for another.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Variant {
    pub source: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    /// Missing when the source does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

impl Variant {
    pub fn choco() -> Self {
        Variant {
            source: SourceKind::Choco,
            arch: None,
            kind: None,
            scope: None,
            locale: None,
        }
    }

    /// The name of its folder, such as `winget-x64-msi-machine`.
    pub fn folder(&self) -> String {
        let mut parts = vec![self.source.as_str().to_string()];
        parts.extend(self.arch.map(|a| a.to_string()));
        parts.extend(self.kind.map(|k| k.to_string()));
        parts.extend(self.scope.map(|s| s.to_string()));
        parts.extend(self.locale.as_deref().map(relpath::folder_part));
        parts.join("-")
    }

    /// Without the source, for a screen that shows it elsewhere: `x64 msi machine`.
    pub fn label(&self) -> String {
        let folder = self.folder();
        match folder.split_once('-') {
            Some((_, rest)) if self.locale.is_none() => rest.replace('-', " "),
            Some((_, rest)) => rest.to_string(),
            None => "package".into(),
        }
    }
}

/// An application the library keeps: `.applib\apps\<source>.<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub source: SourceKind,
    pub id: String,
    /// The folders it lies in, decided when it was added. They stay when the publisher
    /// changes its name, so that an application is never split in two.
    pub vendor: String,
    pub name: String,
    pub variants: Vec<Variant>,
    #[serde(default = "yes")]
    pub dependencies: bool,
    pub added_by: String,
    pub added_at: String,
}

fn yes() -> bool {
    true
}

impl App {
    pub fn is(&self, source: SourceKind, id: &str) -> bool {
        self.source == source && self.id.eq_ignore_ascii_case(id)
    }

    /// Names it among all others.
    pub fn key(&self) -> String {
        format!("{}/{}", self.source, self.id.to_ascii_lowercase())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// What is run to install the application.
    Installer,
    /// The source's own description of it: a WinGet manifest.
    Manifest,
    /// A Chocolatey package.
    Package,
    /// Something the application needs to be installed first.
    Dependency,
}

/// A file of a downloaded version, with its path in the version's folder (`/` between
/// folders).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub role: Role,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One downloaded version: `media.json` beside its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    pub source: SourceKind,
    pub id: String,
    pub version: String,
    pub variant: Variant,
    pub name: String,
    pub publisher: String,
    pub files: Vec<FileEntry>,
    /// Why installing it needs the internet; empty when everything is here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_internet: Vec<String>,
    /// Anything else whoever uses the files should know.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub downloaded_by: String,
    pub downloaded_at: String,
}

impl Media {
    /// The installer to run or package, the 64-bit one first.
    pub fn installer(&self) -> Option<&FileEntry> {
        self.files.iter().find(|f| f.role == Role::Installer)
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// That it was kept, and whether something it needs was not.
    pub fn kept(&self, already: bool) -> String {
        let was = if already { "was already" } else { "is" };
        let missing = match (self.needs_internet.is_empty(), self.installer()) {
            (true, _) => "",
            (_, None) => ", but not its installer: it needs internet to install",
            (_, Some(_)) => ", but not all it needs: it needs internet to install",
        };
        let label = self.variant.label();
        format!(
            "{} {} ({label}) {was} in the library{missing}",
            self.name, self.version
        )
    }
}

/// A package adtwrap made of a version.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Packaged {
    /// What adtwrap answered: where the package is, and then where each value came from.
    pub said: String,
    /// What the application needs first and the package now installs.
    pub added: Vec<String>,
    /// What it needs that the package does not install, or not without more work.
    pub left: Vec<String>,
}

impl Packaged {
    /// Where the package is and what became of the dependencies, a line for each.
    pub fn summary(&self) -> String {
        let mut lines = vec![self.said.lines().next().unwrap_or("done").to_string()];
        lines.extend(self.dependencies());
        lines.join("\n")
    }

    pub fn dependencies(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.added.is_empty() {
            lines.push(format!("Installs first: {}", self.added.join(", ")));
        }
        if !self.left.is_empty() {
            lines.push("Left for you to handle in adtwrap:".into());
            lines.extend(self.left.iter().map(|l| format!("- {l}")));
        }
        lines
    }
}

/// An application a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub source: SourceKind,
    pub id: String,
    pub name: String,
    pub version: String,
    /// Where its picture is, when the search told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Hit {
    /// As [`App::key`].
    pub fn key(&self) -> String {
        format!("{}/{}", self.source, self.id.to_ascii_lowercase())
    }
}

/// What a source's own description of a version tells, ready to be shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub description: Option<String>,
    pub release_notes: Option<String>,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    /// A name and what it is; an `https:` address is a link.
    pub facts: Vec<(String, String)>,
}

impl Section {
    /// Of the facts there are; nothing without any.
    pub fn of(title: &str, facts: Vec<(&str, Option<String>)>) -> Option<Section> {
        let facts: Vec<_> = facts
            .into_iter()
            .filter_map(|(name, value)| {
                let value = value?.trim().to_string();
                (!value.is_empty()).then(|| (name.to_string(), value))
            })
            .collect();
        (!facts.is_empty()).then(|| Section {
            title: title.into(),
            facts,
        })
    }
}

/// What is being done, for whoever waits for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub text: String,
    /// How far a download has come.
    pub part: Option<Part>,
}

/// Bytes so far, and in all when that is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub done: u64,
    pub total: Option<u64>,
}

impl<T: Into<String>> From<T> for Step {
    fn from(text: T) -> Step {
        Step {
            text: text.into(),
            part: None,
        }
    }
}

impl Part {
    pub fn percent(self) -> Option<u64> {
        let total = self.total.filter(|t| *t > 0)?;
        Some((self.done.min(total) as u128 * 100 / total as u128) as u64)
    }
}

impl std::fmt::Display for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", size(self.done))?;
        if let (Some(total), Some(percent)) = (self.total, self.percent()) {
            write!(f, " of {} ({percent}%)", size(total))?;
        }
        Ok(())
    }
}

/// A file size as people read it.
pub fn size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} kB", bytes.div_ceil(1024))
    }
}

/// The newest version a source had, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub version: String,
    pub at: String,
}

/// What the last scan found for one variant: `.applib\scan.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub source: SourceKind,
    pub id: String,
    pub variant: Variant,
    /// The newest version, when the source gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// What an earlier scan found, when this one got no answer. Only tells which of the
    /// versions kept is the newest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<Known>,
    /// When the newest version came out, as `2026-11-07`, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Not looked for yet.
    Unknown,
    UpToDate,
    Update,
    NotFound,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Unknown => "Not scanned",
            Status::UpToDate => "Up to date",
            Status::Update => "Update available",
            Status::NotFound => "Not found in source",
            Status::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scan {
    pub at: String,
    pub by: String,
    pub results: Vec<Found>,
    /// The records that could not be read: of applications, which were not scanned, and of
    /// versions, unless a result gives it as its reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// An application with what is kept of it and what the last scan said, as shown on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppView {
    pub app: App,
    /// The newest version kept, of any variant.
    pub newest: Option<String>,
    pub variants: Vec<VariantView>,
    /// What the last check for security flaws found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flaws: Option<flaws::AppFlaws>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantView {
    pub variant: Variant,
    /// The versions kept, newest first.
    pub held: Vec<Held>,
    pub latest: Option<String>,
    pub released: Option<String>,
    pub status: Status,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub media: Media,
    /// Its folder, relative to the library.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryView {
    pub root: String,
    pub scanned_at: Option<String>,
    pub scanned_by: Option<String>,
    /// When security flaws were last looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    pub apps: Vec<AppView>,
    /// Records that could not be read, so that a damaged one does not hide the rest.
    pub problems: Vec<String>,
}

impl LibraryView {
    /// How many newer versions there are to download.
    pub fn updates(&self) -> usize {
        let all = self.apps.iter().flat_map(|a| &a.variants);
        all.filter(|v| v.status == Status::Update).count()
    }

    /// How the scan just made went, in a few words, and whether something went wrong.
    pub fn scanned(&self) -> (String, bool) {
        let bad = |v: &VariantView| matches!(v.status, Status::Failed | Status::NotFound);
        let failed = self
            .apps
            .iter()
            .filter(|a| a.variants.iter().any(bad))
            .count();
        let updates = self.updates();
        let mut text = "Scan finished.".to_string();
        if failed > 0 && failed == self.apps.len() && updates == 0 {
            text += " There was a problem with every application; Updates tells why.";
        } else {
            text += &match (updates, failed) {
                (0, 0) => " No newer versions.".to_string(),
                (0, _) => " No newer versions of the rest.".into(),
                (1, _) => " 1 update available.".into(),
                (n, _) => format!(" {n} updates available."),
            };
            text += &match failed {
                0 => String::new(),
                1 => " There was a problem with 1 application; Updates tells why.".into(),
                n => format!(" There was a problem with {n} applications; Updates tells why."),
            };
        }
        if !self.problems.is_empty() {
            text += " Some records could not be read; Library tells which.";
        }
        (text, failed > 0 || !self.problems.is_empty())
    }
}

/// What to keep, as it was asked for: what is left out is picked by the program.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
    pub version: Option<String>,
    pub arch: Option<Arch>,
    pub kind: Option<Kind>,
    pub scope: Option<Scope>,
    pub locale: Option<String>,
    pub dependencies: bool,
}

/// This user's settings; never on the share.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library: Option<String>,
    pub theme: Theme,
    /// The only source the window searches; every one without it.
    pub search_only: Option<SourceKind>,
    /// Look for reported security flaws, which tells others what is in the library. Off
    /// unless the user turns it on.
    pub vulnerabilities: bool,
    pub adtwrap: Adtwrap,
}

impl Settings {
    /// The sources the window searches.
    pub fn searched(&self) -> Vec<SourceKind> {
        self.search_only
            .map_or_else(|| SourceKind::ALL.to_vec(), |s| vec![s])
    }
}

/// The optional connection to adtwrap, off unless the user turns it on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adtwrap {
    pub enabled: bool,
    pub exe: Option<String>,
}

/// Whether a version newer than those kept is out. `versions` is the source's own list,
/// newest first, and its order counts. `held` is in the order they were downloaded. Of one
/// that is not on the list any more, such as one that was withdrawn, the number is compared,
/// so that an older version is never offered as an update; but not when one that is on the
/// list was downloaded after it, as the publisher may have begun to number anew.
pub fn status(versions: &[String], held: &[String]) -> Status {
    let Some(latest) = versions.first() else {
        return Status::NotFound;
    };
    if held.contains(latest) {
        return Status::UpToDate;
    }
    let listed = held.iter().rposition(|h| versions.contains(h));
    let gone = &held[listed.map_or(0, |i| i + 1)..];
    if gone.iter().all(|h| version::newer(latest, h)) {
        Status::Update
    } else {
        Status::UpToDate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_before_a_choice_search_everywhere() {
        let s: Settings = serde_json::from_str(r#"{"library":"C:/L"}"#).unwrap();
        assert_eq!(s.searched(), SourceKind::ALL);
        let s: Settings = serde_json::from_str(r#"{"search_only":"choco"}"#).unwrap();
        assert_eq!(s.searched(), [SourceKind::Choco]);
    }

    fn v(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn nothing_older_than_a_withdrawn_version_is_an_update() {
        let listed = v(&["1.9", "1.8"]);
        assert_eq!(status(&listed, &v(&["1.8", "2.0"])), Status::UpToDate);
        assert_eq!(status(&listed, &v(&["1.7", "1.8"])), Status::Update);
        assert_eq!(status(&listed, &[]), Status::Update);
    }

    #[test]
    fn numbers_begun_anew_do_not_hide_an_update() {
        let listed = v(&["5.1", "5.0"]);
        assert_eq!(status(&listed, &v(&["2019.1", "5.0"])), Status::Update);
        assert_eq!(status(&listed, &v(&["2019.1", "5.1"])), Status::UpToDate);
    }

    #[test]
    fn a_scan_with_problems_does_not_sound_as_if_all_went_well() {
        let view = |all: &[Status], problems: &[&str]| LibraryView {
            root: String::new(),
            scanned_at: None,
            scanned_by: None,
            checked_at: None,
            apps: all
                .iter()
                .map(|s| AppView {
                    app: App {
                        source: SourceKind::Choco,
                        id: "a".into(),
                        vendor: "V".into(),
                        name: "A".into(),
                        variants: vec![],
                        dependencies: true,
                        added_by: String::new(),
                        added_at: String::new(),
                    },
                    newest: None,
                    variants: vec![VariantView {
                        variant: Variant::choco(),
                        held: vec![],
                        latest: None,
                        released: None,
                        status: *s,
                        reason: None,
                    }],
                    flaws: None,
                })
                .collect(),
            problems: v(problems),
        };
        use Status::{Failed, NotFound, UpToDate, Update};
        let says = |all: &[Status], problems: &[&str]| view(all, problems).scanned();
        assert_eq!(
            says(&[UpToDate], &[]),
            ("Scan finished. No newer versions.".into(), false)
        );
        for (all, problems, part) in [
            (&[Failed, NotFound][..], &[][..], "every application"),
            (
                &[Failed, UpToDate],
                &[],
                "of the rest. There was a problem with 1",
            ),
            (&[Failed, Update], &[], "1 update available. There was"),
            (&[UpToDate], &["x"], "could not be read"),
        ] {
            let (text, bad) = says(all, problems);
            assert!(bad && text.contains(part), "{text}");
        }
    }

    #[test]
    fn a_folder_names_the_variant() {
        let mut x = Variant {
            source: SourceKind::Winget,
            arch: Some(Arch::X64),
            kind: Some(Kind::Msi),
            scope: Some(Scope::Machine),
            locale: None,
        };
        assert_eq!(x.folder(), "winget-x64-msi-machine");
        assert_eq!(x.label(), "x64 msi machine");
        x.scope = None;
        x.locale = Some(r"..\sv".into());
        assert_eq!(x.folder(), "winget-x64-msi-.._sv");
        assert_eq!(Variant::choco().folder(), "choco");
        assert_eq!(Variant::choco().label(), "package");
    }

    #[test]
    fn wix_is_an_msi_and_every_exe_builder_an_exe() {
        assert_eq!(Kind::from_winget("wix"), Some(Kind::Msi));
        assert_eq!(Kind::from_winget("Nullsoft"), Some(Kind::Exe));
        assert_eq!(Kind::from_winget("burn"), Some(Kind::Exe));
        assert_eq!(Kind::from_winget("font"), None);
    }

    #[test]
    fn an_update_is_what_the_source_lists_before_the_kept_ones() {
        let list = v(&["26.06", "26.05", "26.04"]);
        assert_eq!(status(&list, &v(&["26.05"])), Status::Update);
        assert_eq!(status(&list, &v(&["26.05", "26.06"])), Status::UpToDate);
        assert_eq!(status(&list, &[]), Status::Update);
        assert_eq!(status(&[], &v(&["1"])), Status::NotFound);
        // The source's order wins over the numbers.
        assert_eq!(
            status(&v(&["2.0", "2024.1"]), &v(&["2024.1"])),
            Status::Update
        );
    }

    #[test]
    fn a_withdrawn_newer_version_is_not_updated_to_an_older_one() {
        assert_eq!(status(&v(&["1.9"]), &v(&["2.0"])), Status::UpToDate);
        assert_eq!(status(&v(&["2.1"]), &v(&["2.0"])), Status::Update);
    }

    #[test]
    fn settings_from_an_older_program_still_read() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(!s.adtwrap.enabled);
        assert!(!s.vulnerabilities);
    }
}
