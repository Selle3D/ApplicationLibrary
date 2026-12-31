//! The `winget` source: search it, list versions, and download with `winget download`.
//!
//! winget checks an installer's SHA-256 against the manifest before it keeps it, and
//! `--ignore-security-hash` is never passed. Ids, versions and queries reach it as separate
//! arguments, never through a shell. Dependencies are asked for one by one: winget applies
//! `--installer-type` to them too, and then finds none for an MSI that needs an EXE.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use applib_types::{Arch, Hit, Info, Kind, Part, Role, Scope, SourceKind, Variant};

use crate::{
    Error, Fetched, FetchedFile, Needed, Offer, Order, Pace, Result, Source, date, in_order, io,
    name_in_url, net, winget_index,
};
use sha2::{Digest, Sha256};

#[cfg(windows)]
use crate::console;

/// Runs winget; tests answer in its place.
pub trait Runner: Send + Sync {
    fn run(&self, args: &[&str]) -> Result<Output>;
    /// As `run`, for a download: `heard` is told how far it has come.
    fn watched(&self, args: &[&str], heard: &(dyn Fn(Part) + Sync)) -> Result<Output> {
        let _ = heard;
        self.run(args)
    }
}

pub struct Output {
    pub code: u32,
    pub text: String,
}

/// `APPINSTALLER_CLI_ERROR_NO_APPLICABLE_INSTALLER`
const NO_INSTALLER: u32 = 0x8A15_0010;
/// `APPINSTALLER_CLI_ERROR_INSTALLER_HASH_MISMATCH`
const HASH_MISMATCH: u32 = 0x8A15_0011;
/// `APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND`
const NOTHING_FOUND: u32 = 0x8A15_0014;

/// `APPINSTALLER_CLI_ERROR_INTERNAL_ERROR`: also what winget ends with, at once and without
/// a word, when several of them start at the same moment.
const INTERNAL: u32 = 0x8A15_0001;
const TRIES: u32 = 4;

/// The most dependencies followed for one application.
const MOST_DEPENDENCIES: usize = 30;

pub struct Exe;

/// `winget.exe` as App Installer puts it in the user's own `WindowsApps` folder (`local` is
/// `%LOCALAPPDATA%`). It is never looked up by name: that would run a `winget.exe` beside
/// this program, or one earlier on the PATH, before the real one.
fn winget_in(local: &Path) -> Option<PathBuf> {
    let exe = local.join(r"Microsoft\WindowsApps\winget.exe");
    // An app execution alias: a link only Windows can follow, so it is not followed here.
    (local.is_absolute() && exe.symlink_metadata().is_ok()).then_some(exe)
}

impl Runner for Exe {
    fn run(&self, args: &[&str]) -> Result<Output> {
        let mut cmd = Command::new(winget_exe()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let out = cmd
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| Error::Other(format!("could not start winget: {e}")))?;
        let text = [out.stdout, out.stderr]
            .map(|b| lines(&String::from_utf8_lossy(&b)))
            .join("\n");
        Ok(Output {
            code: out.status.code().map_or(1, i32::cast_unsigned),
            text: text.trim_end().to_string(),
        })
    }

    fn watched(&self, args: &[&str], heard: &(dyn Fn(Part) + Sync)) -> Result<Output> {
        // Held until winget is done.
        let _turn = download_turn()?;
        #[cfg(windows)]
        {
            let (mut tail, mut last, mut pace) = (Vec::new(), None, Pace::new());
            let ran = console::run(&winget_exe()?, args, |piece| {
                tail.extend_from_slice(piece);
                // The newest is all that counts, and it is far shorter than this.
                tail.drain(..tail.len().saturating_sub(4096));
                let part = shown_part(&console::plain(&String::from_utf8_lossy(&tail)));
                if part.is_some() && part != last && pace.now() {
                    last = part;
                    part.into_iter().for_each(heard);
                }
            });
            if let Ok((code, shown)) = ran {
                let text = lines(&console::plain(&String::from_utf8_lossy(&shown)));
                return Ok(Output { code, text });
            }
        }
        // It did not start in a console of its own: then without telling how far it is.
        let _ = heard;
        self.run(args)
    }
}

fn winget_exe() -> Result<PathBuf> {
    let missing = "winget is not installed for this Windows account; install App Installer from the Microsoft Store";
    std::env::var_os("LOCALAPPDATA")
        .and_then(|local| winget_in(Path::new(&local)))
        .ok_or_else(|| Error::Other(missing.into()))
}

/// The last "12.3 MB / 60.5 MB" in what winget has shown.
fn shown_part(text: &str) -> Option<Part> {
    let bytes = |number: &str, unit: &str| {
        let by = match unit {
            "B" => 1.0,
            "KB" => 1024.0,
            "MB" => 1_048_576.0,
            "GB" => 1_073_741_824.0,
            _ => return None,
        };
        let n: f64 = number.replace(',', ".").parse().ok()?;
        (n >= 0.0).then_some((n * by) as u64)
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    words.windows(5).rev().find_map(|w| {
        let total = bytes(w[3], w[4]).filter(|t| *t > 0)?;
        (w[2] == "/").then_some(Part {
            done: bytes(w[0], w[1])?.min(total),
            total: Some(total),
        })
    })
}

/// Waits until no other download by winget runs for this user, in this program or another
/// of its processes. winget keeps what it downloads in one folder for all its processes:
/// two that fetch the same version take each other's file, or wait a minute for it.
/// Windows lets go of the lock when a process ends, however it ends.
fn download_turn() -> Result<std::fs::File> {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("ApplicationLibrary");
    std::fs::create_dir_all(&dir).map_err(io(&dir))?;
    lock(&dir.join("winget.lock"))
}

fn lock(path: &Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io(path))?;
    file.lock().map_err(io(path))?;
    Ok(file)
}

/// The text as a console shows it: each line as it stood after its last carriage return,
/// so winget's progress spinners and bars drop out.
fn lines(text: &str) -> String {
    text.lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(l))
        .filter(|l| !l.trim().is_empty() && !l.contains(['█', '▒']))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A WinGet package id: letters, digits and `.-_+`, as the repository allows.
fn check_id(id: &str) -> Result<&str> {
    let id = id.trim();
    let ok = id.len() <= 128
        && id.contains('.')
        && !id.starts_with('-')
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    ok.then_some(id).ok_or_else(|| {
        Error::Other(format!(
            "{id} is not a WinGet package id, such as 7zip.7zip"
        ))
    })
}

/// A version may hold spaces and brackets, but no control characters, and does not look
/// like an option.
fn check_version(v: &str) -> Result<&str> {
    let v = v.trim();
    let ok = !v.is_empty()
        && v.len() <= 128
        && !v.starts_with('-')
        && !v
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c));
    ok.then_some(v)
        .ok_or_else(|| Error::Other(format!("{v} is not a version winget knows")))
}

fn check_locale(l: &str) -> Result<&str> {
    let ok = !l.is_empty()
        && l.len() <= 20
        && !l.starts_with('-')
        && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    ok.then_some(l)
        .ok_or_else(|| Error::Other(format!("{l} is not a language, such as sv-SE")))
}

const AGREED: [&str; 2] = ["--accept-source-agreements", "--disable-interactivity"];

pub struct Winget<R = Exe>(pub R);

/// One way to ask for an installer.
#[derive(Clone, Copy, Default)]
struct Ask<'a> {
    arch: Option<Arch>,
    installer_type: Option<&'a str>,
    scope: Option<Scope>,
    locale: Option<&'a str>,
}

impl<'a> Ask<'a> {
    fn args(&self) -> Vec<&'a str> {
        let mut a = Vec::new();
        for (name, value) in [
            ("--architecture", self.arch.map(Arch::as_str)),
            ("--installer-type", self.installer_type),
            ("--scope", self.scope.map(Scope::as_str)),
            ("--locale", self.locale),
        ] {
            if let Some(v) = value {
                a.extend([name, v]);
            }
        }
        a
    }

    /// The ways to ask for exactly this variant.
    fn pinned(v: &'a Variant) -> Vec<Ask<'a>> {
        let types: Vec<Option<&str>> = match v.kind {
            Some(k) => k.winget_types().iter().copied().map(Some).collect(),
            None => vec![None],
        };
        types
            .into_iter()
            .map(|installer_type| Ask {
                arch: v.arch,
                installer_type,
                scope: v.scope,
                locale: v.locale.as_deref(),
            })
            .collect()
    }
}

impl<R: Runner> Winget<R> {
    fn run(&self, args: &[&str]) -> Result<Output> {
        let all = [args, &AGREED].concat();
        self.patiently(|| self.0.run(&all))
    }

    /// Runs winget again when it failed to start properly.
    fn patiently(&self, run: impl Fn() -> Result<Output>) -> Result<Output> {
        let mut tries = 1;
        loop {
            let out = run()?;
            if out.code != INTERNAL || tries == TRIES {
                return Ok(out);
            }
            // Uneven, so that those that met do not meet again.
            let uneven = std::process::id() % 7 * 40;
            std::thread::sleep(Duration::from_millis(u64::from(150 * tries + uneven)));
            tries += 1;
        }
    }

    /// Downloads one package into `dir`, asked for in each way of `asks` until one fits.
    /// Dependencies are left to the caller.
    fn fetch(
        &self,
        id: &str,
        version: Option<&str>,
        asks: &[Ask<'_>],
        dir: &Path,
        heard: &(dyn Fn(Part) + Sync),
    ) -> Result<(PathBuf, PathBuf, Manifest)> {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let dir_text = dir.display().to_string();
        let mut got = false;
        for ask in asks {
            let mut args = vec!["download", "--id", id, "--exact", "--source", "winget"];
            args.extend(["--download-directory", dir_text.as_str()]);
            args.extend(["--accept-package-agreements", "--skip-dependencies"]);
            if let Some(v) = version {
                args.extend(["--version", v]);
            }
            args.extend(ask.args());
            args.extend(AGREED);
            let out = self.patiently(|| self.0.watched(&args, heard))?;
            match out.code {
                0 => {
                    got = true;
                    break;
                }
                NO_INSTALLER => {}
                _ => return Err(failed(id, &out)),
            }
        }
        if !got {
            return Err(Error::NoVariant(format!(
                "{id} {}has no such installer",
                version.map(|v| format!("{v} ")).unwrap_or_default()
            )));
        }
        let (mut yaml, mut installer) = (None, None);
        for e in std::fs::read_dir(dir).map_err(io(dir))? {
            let p = e.map_err(io(dir))?.path();
            if p.is_file() {
                let is_yaml = p
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("yaml"));
                *(if is_yaml { &mut yaml } else { &mut installer }) = Some(p);
            }
        }
        let (Some(yaml), Some(installer)) = (yaml, installer) else {
            return Err(Error::Other(format!(
                "winget did not leave both the installer and the manifest of {id}"
            )));
        };
        let m = Manifest::parse(&std::fs::read_to_string(&yaml).map_err(io(&yaml))?);
        // winget names the file after the package; the publisher's own name is the one people
        // know and the one logs mention.
        let installer = match original_name(&m, &installer) {
            Some(name) => rename(&installer, &dir.join(name))?,
            None => installer,
        };
        let yaml = rename(&yaml, &dir.join("manifest.yaml"))?;
        Ok((installer, yaml, m))
    }

    /// Everything `first` needs, and what that needs, each in `Dependencies/<id>`.
    fn dependencies(&self, order: &Order<'_>, first: &Manifest, into: &mut Fetched) -> Result<()> {
        let arch = into.variant.arch.filter(|a| *a != Arch::Neutral);
        let mut seen = vec![order.id.to_ascii_lowercase()];
        let mut got = Vec::new();
        let mut left: VecDeque<String> = first.dependencies.iter().cloned().collect();
        while let Some(id) = left.pop_front() {
            if seen.contains(&id.to_ascii_lowercase()) {
                continue;
            }
            if seen.len() > MOST_DEPENDENCIES {
                return Err(Error::Other(format!(
                    "{} needs more than {MOST_DEPENDENCIES} other packages",
                    order.id
                )));
            }
            seen.push(id.to_ascii_lowercase());
            let id = check_id(&id)?;
            let doing = format!("Downloading {id}, which it needs");
            (order.say)(doing.as_str().into());
            let folder = format!("Dependencies/{id}");
            let asks = [
                Ask {
                    arch,
                    ..Ask::default()
                },
                Ask::default(),
            ];
            let (installer, yaml, m) = self
                .fetch(
                    id,
                    None,
                    &asks,
                    &order.dir.join(&folder),
                    &order.part(&doing),
                )
                .map_err(|e| {
                    Error::Other(format!("{id}, which {} needs, failed: {e}", order.id))
                })?;
            left.extend(m.dependencies.iter().cloned());
            got.push(Needed {
                id: id.into(),
                needs: m.dependencies,
                files: vec![
                    FetchedFile {
                        path: format!("{folder}/{}", name(&installer)),
                        role: Role::Dependency,
                        url: m.url,
                    },
                    FetchedFile {
                        path: format!("{folder}/{}", name(&yaml)),
                        role: Role::Dependency,
                        url: None,
                    },
                ],
            });
        }
        into.files.extend(in_order(&first.dependencies, got));
        Ok(())
    }
}

impl<R: Runner> Source for Winget<R> {
    fn kind(&self) -> SourceKind {
        SourceKind::Winget
    }

    fn at_once(&self) -> usize {
        4
    }

    fn refresh(&self) -> Result<()> {
        let args = ["source", "update", "--name", "winget"];
        let out = self.patiently(|| {
            self.0
                .run(&[&args[..], &["--disable-interactivity"]].concat())
        })?;
        if out.code == 0 {
            Ok(())
        } else {
            Err(failed("the winget source", &out))
        }
    }

    fn search(&self, query: &str) -> Result<Vec<Hit>> {
        let out = self.run(&["search", "--source", "winget", "--query", query])?;
        match out.code {
            0 => Ok(parse_search(&out.text)),
            NOTHING_FOUND => Ok(Vec::new()),
            _ => Err(failed(query, &out)),
        }
    }

    fn versions(&self, id: &str) -> Result<Vec<String>> {
        let id = check_id(id)?;
        let out = self.run(&[
            "show",
            "--id",
            id,
            "--exact",
            "--versions",
            "--source",
            "winget",
        ])?;
        if out.code != 0 {
            return Err(failed(id, &out));
        }
        let mut rows = out.text.lines().skip_while(|l| !dashes(l));
        rows.next();
        Ok(rows
            .filter_map(|l| check_version(l).ok())
            .map(String::from)
            .collect())
    }

    fn offers(&self, id: &str, version: &str, variant: &Variant) -> Result<Option<Offer>> {
        let (id, version) = (check_id(id)?, check_version(version)?);
        for ask in Ask::pinned(variant) {
            let mut args = vec!["show", "--id", id, "--exact", "--source", "winget"];
            args.extend(["--version", version]);
            args.extend(ask.args());
            let out = self.run(&args)?;
            if out.code != 0 && out.code != NO_INSTALLER {
                return Err(failed(id, &out));
            }
            // winget ends well either way, and words it in the user's language; only an
            // installer that fits has a SHA-256.
            if let Some(offer) = offer(&out.text) {
                return Ok(Some(offer));
            }
        }
        Ok(None)
    }

    fn icon(&self, dir: &Path) -> Option<Vec<u8>> {
        picture(&std::fs::read_to_string(dir.join("manifest.yaml")).ok()?)
    }

    fn hit_icon(&self, hit: &Hit) -> Option<Vec<u8>> {
        picture(&winget_index::manifest(check_id(&hit.id).ok()?)?)
    }

    fn info(&self, dir: &Path) -> Option<Info> {
        crate::manifest::info(&std::fs::read_to_string(dir.join("manifest.yaml")).ok()?)
    }

    fn download(&self, order: &Order<'_>) -> Result<Fetched> {
        let id = check_id(order.id)?;
        let w = order.wish;
        let version = w.version.as_deref().map(check_version).transpose()?;
        let locale = w.locale.as_deref().map(check_locale).transpose()?;
        let asks = match order.pinned {
            Some(v) => Ask::pinned(v),
            None => {
                // An MSI is taken over anything else, and one for the whole machine first.
                let types: Vec<Option<&str>> = match w.kind {
                    Some(k) => k.winget_types().iter().copied().map(Some).collect(),
                    None => vec![Some("wix"), Some("msi"), None],
                };
                let scopes = match w.scope {
                    Some(s) => vec![Some(s)],
                    None => vec![Some(Scope::Machine), None],
                };
                types
                    .into_iter()
                    .flat_map(|installer_type| {
                        scopes.iter().map(move |scope| Ask {
                            arch: w.arch,
                            installer_type,
                            scope: *scope,
                            locale,
                        })
                    })
                    .collect()
            }
        };
        let doing = format!("Downloading {id}");
        (order.say)(doing.as_str().into());
        let (installer, yaml, m) =
            self.fetch(id, version, &asks, order.dir, &order.part(&doing))?;
        if m.name.is_empty() || m.publisher.is_empty() || m.version.is_empty() {
            return Err(Error::Other(format!(
                "the manifest of {id} does not name its publisher, name and version"
            )));
        }
        let got = Variant {
            source: SourceKind::Winget,
            arch: m.arch.as_deref().and_then(Arch::parse),
            kind: Some(m.kind().ok_or_else(|| {
                Error::Other(format!(
                    "{id} is a {}, which the library does not keep",
                    m.installer_type
                ))
            })?),
            scope: m.scope.as_deref().and_then(Scope::parse),
            locale: locale.map(String::from),
        };
        let variant = match order.pinned {
            Some(p) => {
                let other_scope = matches!((p.scope, got.scope), (Some(a), Some(b)) if a != b);
                if p.arch != got.arch || p.kind != got.kind || other_scope {
                    return Err(Error::NoVariant(format!(
                        "winget gave {} instead of {}",
                        got.label(),
                        p.label()
                    )));
                }
                p.clone()
            }
            None => got,
        };
        let mut fetched = Fetched {
            name: m.name.clone(),
            publisher: m.publisher.clone(),
            version: m.version.clone(),
            variant,
            files: vec![
                FetchedFile {
                    path: name(&installer),
                    role: Role::Installer,
                    url: m.url.clone(),
                },
                FetchedFile {
                    path: name(&yaml),
                    role: Role::Manifest,
                    url: None,
                },
            ],
            needs_internet: Vec::new(),
            notes: Vec::new(),
        };
        if !m.windows_features.is_empty() {
            fetched.notes.push(format!(
                "Needs the Windows features {}",
                m.windows_features.join(", ")
            ));
        }
        if w.dependencies {
            self.dependencies(order, &m, &mut fetched)?;
        } else if !m.dependencies.is_empty() {
            fetched.notes.push(format!(
                "Needs {}, which was not downloaded",
                m.dependencies.join(", ")
            ));
        }
        Ok(fetched)
    }
}

fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn rename(from: &Path, to: &Path) -> Result<PathBuf> {
    std::fs::rename(from, to).map_err(io(to))?;
    Ok(to.to_path_buf())
}

/// What winget said when it failed, with its code, which is what a search finds its
/// explanation by.
fn failed(what: &str, out: &Output) -> Error {
    match out.code {
        // `--exact` minds the letter case.
        NOTHING_FOUND => Error::NotFound(format!("{what} (upper and lower case matter)")),
        HASH_MISMATCH => Error::Other(format!(
            "the file the publisher offers for {what} is not the one its WinGet manifest describes (SHA-256 mismatch); it was not kept. This often passes once the manifest is updated"
        )),
        code => {
            let said = out
                .text
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| l.len() > 3)
                .unwrap_or("it gave no message");
            Error::Other(format!("winget failed for {what}: {said} (0x{code:08X})"))
        }
    }
}

fn dashes(l: &str) -> bool {
    let l = l.trim();
    l.len() > 2 && l.chars().all(|c| c == '-')
}

/// The icon a manifest names, when it is the one it says.
fn picture(yaml: &str) -> Option<Vec<u8>> {
    let (url, sha256) = published_icon(yaml)?;
    net::small(&url).filter(|b| winget_index::hex(&Sha256::digest(b)).eq_ignore_ascii_case(&sha256))
}

/// The first icon a manifest names, and its SHA-256.
fn published_icon(yaml: &str) -> Option<(String, String)> {
    let mut lines = yaml.lines().skip_while(|l| l.trim_end() != "Icons:");
    lines.next()?;
    let (mut url, mut sha256) = (None, None);
    for l in lines.take_while(|l| l.starts_with([' ', '-'])) {
        let Some((key, value)) = l.trim_start_matches([' ', '-']).split_once(':') else {
            continue;
        };
        match key.trim() {
            "IconUrl" if url.is_none() => url = Some(scalar(value.trim())),
            "IconSha256" if sha256.is_none() => sha256 = Some(scalar(value.trim())),
            _ => {}
        }
    }
    Some((url?, sha256?))
}

fn offer(text: &str) -> Option<Offer> {
    let sha256 = |l: &str| {
        l.split_whitespace()
            .any(|w| w.len() == 64 && w.chars().all(|c| c.is_ascii_hexdigit()))
    };
    let mut rest = text.lines().skip_while(|l| !sha256(l));
    rest.next()?;
    // The release date follows it. Its name is in the user's language; the date is not.
    let released = rest.find_map(|l| {
        let (_, value) = l.split_once(": ")?;
        (value.trim().len() == 10).then(|| date(value))?
    });
    Some(Offer { released })
}

/// The table `winget search` prints: the line before the dashes names the columns, which
/// start where its words start; Name, Id and Version are the first three.
fn parse_search(text: &str) -> Vec<Hit> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(at) = lines.iter().position(|l| dashes(l)).filter(|&i| i > 0) else {
        return Vec::new();
    };
    let header: Vec<char> = lines[at - 1].chars().collect();
    let starts: Vec<usize> = (0..header.len())
        .filter(|&i| header[i] != ' ' && (i == 0 || header[i - 1] == ' '))
        .collect();
    if starts.len() < 3 {
        return Vec::new();
    }
    let cell = |row: &[char], n: usize| -> String {
        let from = starts[n].min(row.len());
        let to = starts.get(n + 1).map_or(row.len(), |&t| t.min(row.len()));
        row[from..to].iter().collect::<String>().trim().to_string()
    };
    lines[at + 1..]
        .iter()
        .filter_map(|l| {
            let row: Vec<char> = l.chars().collect();
            let hit = Hit {
                source: SourceKind::Winget,
                name: cell(&row, 0),
                id: cell(&row, 1),
                version: cell(&row, 2),
                icon: None,
            };
            check_id(&hit.id).is_ok().then_some(hit)
        })
        .collect()
}

/// The file name in the installer's URL, when it is of the same sort as the file winget
/// kept. winget calls a bundle `.msix`; its own name says what it is.
fn original_name(m: &Manifest, kept: &Path) -> Option<String> {
    let ext = kept.extension()?.to_string_lossy().to_lowercase();
    let bundles = ["msix", "msixbundle", "appx", "appxbundle"];
    let same = [ext.as_str()];
    let exts: &[&str] = if bundles.contains(&ext.as_str()) {
        &bundles
    } else {
        &same
    };
    name_in_url(m.url.as_deref()?, exts)
}

/// What the library needs from the manifest winget leaves beside an installer, which holds
/// only the installer that was picked.
#[derive(Debug, Default)]
struct Manifest {
    version: String,
    name: String,
    publisher: String,
    installer_type: String,
    arch: Option<String>,
    scope: Option<String>,
    url: Option<String>,
    dependencies: Vec<String>,
    windows_features: Vec<String>,
}

impl Manifest {
    fn kind(&self) -> Option<Kind> {
        Kind::from_winget(&self.installer_type)
    }

    /// Reads the few flat fields needed, so no YAML library is.
    fn parse(text: &str) -> Manifest {
        let mut m = Manifest::default();
        let mut section = String::new();
        // Which item of Installers the line is in (1 is the first); 0 before the first.
        let mut installer = 0;
        // The key at the installer's own level the line is below, and the one below that.
        let (mut outer, mut inner) = (String::new(), String::new());
        for raw in text.lines() {
            let indent = raw.len() - raw.trim_start().len();
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // A list item counts as two deeper than its dash, where its keys line up.
            let (depth, body, item) = match line.strip_prefix("- ") {
                Some(rest) => (indent + 2, rest.trim(), true),
                None => (indent, line, false),
            };
            let (key, value) = body
                .split_once(':')
                .map_or((body, ""), |(k, v)| (k.trim(), v.trim()));
            if depth == 0 {
                section = key.to_string();
                match key {
                    "PackageVersion" => m.version = scalar(value),
                    "PackageName" => m.name = scalar(value),
                    "Publisher" => m.publisher = scalar(value),
                    "InstallerType" => m.installer_type = scalar(value),
                    "Scope" => m.scope = Some(scalar(value)),
                    _ => {}
                }
                continue;
            }
            if section != "Installers" {
                continue;
            }
            if item && indent == 0 {
                installer += 1;
            }
            if installer != 1 {
                continue;
            }
            if depth == 2 {
                outer = key.to_string();
                inner.clear();
                match key {
                    "Architecture" => m.arch = Some(scalar(value)),
                    "InstallerType" => m.installer_type = scalar(value),
                    "InstallerUrl" => m.url = Some(scalar(value)),
                    "Scope" => m.scope = Some(scalar(value)),
                    _ => {}
                }
            } else if outer == "Dependencies" {
                if depth == 4 && !item {
                    inner = key.to_string();
                } else if inner == "PackageDependencies" && key == "PackageIdentifier" {
                    m.dependencies.push(scalar(value));
                } else if inner == "WindowsFeatures" && item {
                    m.windows_features.push(scalar(body));
                }
            }
        }
        m
    }
}

/// A YAML scalar: plain, 'single' or "double" quoted.
fn scalar(v: &str) -> String {
    let v = v.trim();
    if let Some(inner) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return v.to_string();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let digits = match chars.next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            Some('t' | 'n' | '_') => {
                out.push(' ');
                continue;
            }
            Some(c) => {
                out.push(c);
                continue;
            }
            None => break,
        };
        let hex: String = chars.by_ref().take(digits).collect();
        out.push(
            u32::from_str_radix(&hex, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or('\u{FFFD}'),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use applib_types::Wish;
    use std::sync::Mutex;

    const MSI: &str = r#"PackageIdentifier: 7zip.7zip
PackageVersion: 26.06
Tags:
- archive
PackageName: 7-Zip
Publisher: Igor Pavlov
Localization:
- PackageLocale: zh-CN
  Publisher: "other"
Installers:
- Architecture: x64
  InstallerType: wix
  InstallerSha256: 6dc822569e777d9a3ecd5ffcbc22b55600af87e6c5d9810a64e8566cf5a4af9f
  InstallerUrl: https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.msi
  Scope: machine
  FileExtensions:
  - 7z
  Dependencies:
    WindowsFeatures:
    - NetFx3
    PackageDependencies:
    - PackageIdentifier: Microsoft.VCRedist.2015+.x64
      MinimumVersion: 14.0
  InstallerSwitches:
    Silent: /quiet /norestart
ManifestType: merged
"#;
    const REDIST: &str = "PackageVersion: 14.52\nPackageName: VC\nPublisher: Microsoft\nInstallers:\n- Architecture: x64\n  InstallerType: burn\n  InstallerUrl: https://aka.ms/VC_redist.x64.exe\n  Dependencies:\n    PackageDependencies:\n    - PackageIdentifier: 7zip.7zip\n";

    /// winget with one 7-Zip, whose only installer is an x64 machine-wide `type`.
    struct Fake {
        kind: &'static str,
        calls: Mutex<Vec<String>>,
    }

    fn fake(kind: &'static str) -> Winget<Fake> {
        Winget(Fake {
            kind,
            calls: Mutex::default(),
        })
    }

    impl Runner for Fake {
        fn run(&self, args: &[&str]) -> Result<Output> {
            self.calls.lock().unwrap().push(args.join(" "));
            let value = |n: &str| args.iter().position(|a| *a == n).map(|i| args[i + 1]);
            let ok = |text: &str| {
                Ok(Output {
                    code: 0,
                    text: text.into(),
                })
            };
            let code = |code| {
                Ok(Output {
                    code,
                    text: "No.".into(),
                })
            };
            let id = value("--id").unwrap_or_default();
            if id == "No.Such" {
                return code(NOTHING_FOUND);
            }
            if args.contains(&"--versions") {
                return ok("Found 7-Zip [7zip.7zip]\nVersion\n-------\n26.06\n26.05\n");
            }
            let redist = id.starts_with("Microsoft.VCRedist");
            let kind = if redist { "burn" } else { self.kind };
            let fits = value("--installer-type").is_none_or(|t| t == kind)
                && value("--architecture").is_none_or(|a| a == "x64")
                && value("--scope").is_none_or(|s| s == "machine");
            if args[0] == "show" {
                return ok(if fits {
                    "Installer:\n  Installer SHA256: 6dc822569e777d9a3ecd5ffcbc22b55600af87e6c5d9810a64e8566cf5a4af9f\n  Utgivningsdatum: 2026-11-07\n  Offline Distribution Supported: true"
                } else {
                    "Installer:\n  No applicable installer found; see logs for more details."
                });
            }
            if !fits {
                return code(NO_INSTALLER);
            }
            let dir = Path::new(value("--download-directory").unwrap());
            let (ext, yaml) = if redist {
                ("exe", REDIST.to_string())
            } else if self.kind == "wix" {
                ("msi", MSI.to_string())
            } else {
                (
                    "exe",
                    MSI.replace(": wix", &format!(": {}", self.kind))
                        .replace("x64.msi", "x64.exe"),
                )
            };
            std::fs::write(dir.join(format!("P_{id}.{ext}")), id).unwrap();
            std::fs::write(dir.join(format!("P_{id}.yaml")), yaml).unwrap();
            ok("done")
        }
    }

    fn get(
        w: &Winget<Fake>,
        wish: &Wish,
        pinned: Option<&Variant>,
    ) -> (tempfile::TempDir, Result<Fetched>) {
        let dir = tempfile::tempdir().unwrap();
        let got = w.download(&Order {
            id: "7zip.7zip",
            wish,
            pinned,
            dir: dir.path(),
            say: &|_| {},
        });
        (dir, got)
    }

    #[test]
    fn an_application_comes_with_what_it_needs() {
        let wish = Wish {
            dependencies: true,
            ..Wish::default()
        };
        let (dir, got) = get(&fake("wix"), &wish, None);
        let got = got.unwrap();
        assert_eq!(got.variant.folder(), "winget-x64-msi-machine");
        assert_eq!(
            (got.name.as_str(), got.version.as_str()),
            ("7-Zip", "26.06")
        );
        let paths: Vec<_> = got.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "7z2606-x64.msi",
                "manifest.yaml",
                "Dependencies/Microsoft.VCRedist.2015+.x64/VC_redist.x64.exe",
                "Dependencies/Microsoft.VCRedist.2015+.x64/manifest.yaml",
            ]
        );
        assert!(paths.iter().all(|p| dir.path().join(p).is_file()));
        assert_eq!(got.notes, ["Needs the Windows features NetFx3"]);
    }

    #[test]
    fn how_far_a_download_has_come() {
        let shown = "Downloading https://a/b\n  ███▒▒▒  1024 KB / 60.5 MB\r  ████▒▒  12,5 MB / 60,5 MB\r  █ 13 MB / 6";
        let part = shown_part(shown).unwrap();
        assert_eq!(part.done, 13_107_200);
        assert_eq!(part.percent(), Some(20));
        assert_eq!(part.to_string(), "12 MB of 60 MB (20%)");
        assert_eq!(shown_part("x64 / arm64 is 5 MB / of"), None);
    }

    /// `cargo test -p applib-sources -- --ignored --nocapture`
    #[test]
    #[ignore = "downloads VLC"]
    fn a_real_download_tells_how_far_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let steps = Mutex::new(Vec::new());
        let wish = Wish::default();
        let got = Winget(Exe).download(&Order {
            id: "VideoLAN.VLC",
            wish: &wish,
            pinned: None,
            dir: dir.path(),
            say: &|s| steps.lock().unwrap().push(s),
        });
        let steps = steps.into_inner().unwrap();
        for s in &steps {
            println!(
                "{} {}",
                s.text,
                s.part.map(|p| p.to_string()).unwrap_or_default()
            );
        }
        got.unwrap();
        assert!(steps.iter().filter(|s| s.part.is_some()).count() > 2);
        let e = Winget(Exe).fetch(
            "No.Such.Thing",
            None,
            &[Ask::default()],
            dir.path(),
            &|_| {},
        );
        println!("{}", e.err().unwrap());
    }

    #[test]
    fn dependencies_left_out_are_told() {
        let (_d, got) = get(&fake("wix"), &Wish::default(), None);
        let got = got.unwrap();
        assert_eq!(got.files.len(), 2);
        assert!(got.notes[1].contains("VCRedist"));
    }

    #[test]
    fn without_a_choice_an_msi_comes_first_then_what_there_is() {
        let w = fake("nullsoft");
        let (_d, got) = get(&w, &Wish::default(), None);
        assert_eq!(got.unwrap().variant.kind, Some(Kind::Exe));
        let calls = w.0.calls.lock().unwrap();
        assert!(calls[0].contains("--installer-type wix --scope machine"));
        assert!(calls.iter().all(|c| !c.contains("ignore-security-hash")));
    }

    #[test]
    fn a_kept_msi_never_becomes_an_exe() {
        let pinned = Variant {
            source: SourceKind::Winget,
            arch: Some(Arch::X64),
            kind: Some(Kind::Msi),
            scope: Some(Scope::Machine),
            locale: None,
        };
        let w = fake("nullsoft");
        let (_d, got) = get(&w, &Wish::default(), Some(&pinned));
        assert!(matches!(got, Err(Error::NoVariant(_))));
        assert_eq!(w.offers("7zip.7zip", "26.06", &pinned).unwrap(), None);
        let w = fake("wix");
        let offer = w.offers("7zip.7zip", "26.06", &pinned).unwrap().unwrap();
        assert_eq!(offer.released.as_deref(), Some("2026-11-07"));
        assert!(get(&w, &Wish::default(), Some(&pinned)).1.is_ok());
        // An EXE is an EXE whichever tool built it.
        let exe = Variant {
            kind: Some(Kind::Exe),
            ..pinned
        };
        assert!(get(&fake("inno"), &Wish::default(), Some(&exe)).1.is_ok());
    }

    #[test]
    fn the_icon_a_manifest_names() {
        let yaml = "PackageName: x\nIcons:\n- IconUrl: https://a/b.ico\n  IconFileType: ico\n  IconSha256: 649c\n- IconUrl: https://a/c.ico\n  IconSha256: 77\nTags:\n- IconUrl: no\n";
        let icon = published_icon(yaml).unwrap();
        assert_eq!(icon, ("https://a/b.ico".into(), "649c".into()));
        assert_eq!(published_icon("PackageName: x\nTags:\n- a\n"), None);
    }

    /// Fails to start the first times.
    struct Shaky(Mutex<u32>);

    impl Runner for Shaky {
        fn run(&self, _: &[&str]) -> Result<Output> {
            let mut left = self.0.lock().unwrap();
            let code = if *left > 0 { INTERNAL } else { 0 };
            *left = left.saturating_sub(1);
            Ok(Output {
                code,
                text: "Version\n-------\n1.0".into(),
            })
        }
    }

    #[test]
    fn winget_that_fails_to_start_is_started_again() {
        assert_eq!(
            Winget(Shaky(Mutex::new(2))).versions("a.b").unwrap(),
            ["1.0"]
        );
        assert!(Winget(Shaky(Mutex::new(99))).versions("a.b").is_err());
    }

    #[test]
    fn downloads_wait_their_turn() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("winget.lock");
        let running = Mutex::new(());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let _turn = lock(&path).unwrap();
                    let _alone = running.try_lock().expect("one at a time");
                    std::thread::sleep(Duration::from_millis(20));
                });
            }
        });
    }

    #[test]
    fn versions_and_what_is_not_there() {
        let w = fake("wix");
        assert_eq!(w.versions("7zip.7zip").unwrap(), ["26.06", "26.05"]);
        assert!(matches!(w.versions("No.Such"), Err(Error::NotFound(_))));
    }

    #[test]
    fn search_results_are_read_by_column() {
        let text = "Name                               Id                        Version         Match\n------------------------------------------------------------------------------------------\n7-Zip                              7zip.7zip                 26.06           Moniker: 7zip\nNanaZip                            M2Team.NanaZip            7.0.1882.0      Tag: 7zip\nnot a row\n";
        let hits = parse_search(text);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1].id, "M2Team.NanaZip");
        assert_eq!(hits[1].version, "7.0.1882.0");
    }

    #[test]
    fn progress_drawing_is_dropped() {
        assert_eq!(
            lines("  - \r  \\ \r  | \rFound 7-Zip\n  ████▒▒ 1 MB\nDone\n"),
            "Found 7-Zip\nDone"
        );
    }

    #[test]
    fn ids_and_versions_are_checked_before_winget_sees_them() {
        assert!(check_id("Notepad++.Notepad++").is_ok());
        for bad in ["--source=evil.x", "a b.c", "nodot", ""] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
        assert!(check_version("26.06").is_ok());
        assert!(check_version("1.0 (x64)").is_ok());
        for bad in ["--ignore-security-hash", r"..\x", "a\nb", ""] {
            assert!(check_version(bad).is_err(), "{bad}");
        }
        assert!(check_locale("sv-SE").is_ok());
        assert!(check_locale("--x").is_err());
    }

    #[test]
    fn quoted_names_are_unescaped() {
        assert_eq!(
            scalar(r#""Copyright \xA9 \u5E38 \"x\"""#),
            "Copyright © 常 \"x\""
        );
        assert_eq!(scalar("'it''s'"), "it's");
    }

    #[test]
    fn a_bundle_keeps_its_own_name() {
        let m = Manifest {
            url: Some("https://x/Terminal_1.0.msixbundle".into()),
            ..Manifest::default()
        };
        assert_eq!(
            original_name(&m, Path::new("T.msix")).as_deref(),
            Some("Terminal_1.0.msixbundle")
        );
        assert_eq!(original_name(&m, Path::new("T.exe")), None);
    }

    #[test]
    fn winget_is_started_only_from_the_users_windowsapps() {
        let local = tempfile::tempdir().unwrap();
        assert_eq!(winget_in(local.path()), None);
        let apps = local.path().join("Microsoft").join("WindowsApps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join("winget.exe"), "").unwrap();
        assert!(winget_in(local.path()).is_some());
        assert_eq!(winget_in(Path::new(".")), None);
    }
}
