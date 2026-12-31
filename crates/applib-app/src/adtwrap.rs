//! The optional connection to adtwrap, a separate program that wraps installers in
//! PSAppDeployToolkit packages. It is off unless the user turns it on, and nothing else here
//! depends on it.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use applib_types::relpath::plain_name_problem;
use applib_types::{Adtwrap, Arch, FileEntry, Media, Packaged, Role, SourceKind};

use crate::{Error, Result};

/// Has adtwrap make a package of a version in `folder`, in the company chosen in adtwrap,
/// that installs what the application needs first. The package stands also when some of
/// that could not be added.
pub fn create_package(set: &Adtwrap, folder: &Path, media: &Media) -> Result<Packaged> {
    let exe = ready(set)?;
    let installer = media.installer().ok_or_else(|| {
        Error::Other(format!(
            "{} {} has no installer file of its own to wrap",
            media.name, media.version
        ))
    })?;
    let from = inside(folder, installer).display().to_string();
    let said = run(exe, args(media, &from))?;
    let (needed, mut left) = dependencies(media);
    let mut added = Vec::new();
    let project = project(&said);
    for f in needed {
        let name = shown(f);
        let Some(project) = &project else {
            left.push(format!(
                "{name} was not added: adtwrap did not say where the package is"
            ));
            continue;
        };
        let file = inside(folder, f);
        // Kept until adtwrap has copied what was unpacked.
        let (_unpacked, file) = if ends(f, &[".zip"]) {
            match unpacked(&file, media.variant.arch) {
                Ok((dir, package)) => (Some(dir), package),
                Err(why) => {
                    left.push(format!("{name} was not added: {why}"));
                    continue;
                }
            }
        } else {
            (None, file)
        };
        let words: [&OsStr; 4] = [
            "prerequisite".as_ref(),
            "add".as_ref(),
            file.as_os_str(),
            project.as_os_str(),
        ];
        match run(exe, words) {
            Ok(answer) => {
                let (what, todo) = added_as(&answer);
                let what = what.unwrap_or(name);
                left.extend(todo.into_iter().map(|t| format!("{what}: {t}")));
                added.push(what);
            }
            Err(why) => left.push(format!("{name} was not added: {why}")),
        }
    }
    Ok(Packaged { said, added, left })
}

/// The package for `arch` in a zip, which is how WinGet delivers some of the frameworks an
/// MSIX needs, in a folder of its own.
fn unpacked(
    zip: &Path,
    arch: Option<Arch>,
) -> std::result::Result<(tempfile::TempDir, PathBuf), String> {
    /// More than any framework: Windows App Runtime is under 100 MB.
    const MOST: u64 = 512 << 20;
    let text = |e: &dyn std::fmt::Display| format!("the zip could not be read: {e}");
    let file = std::fs::File::open(zip).map_err(|e| text(&e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| text(&e))?;
    // An application for any architecture is installed on 64-bit Windows most of the time.
    let arch = arch
        .filter(|a| *a != Arch::Neutral)
        .unwrap_or(Arch::X64)
        .to_string();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| text(&e))?;
        // Only the last part of the name is used, so nothing is written outside the folder.
        let name = entry.name().map_err(|e| text(&e))?.replace('\\', "/");
        let name = name.rsplit('/').next().unwrap_or_default().to_string();
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".appx") || lower.ends_with(".msix"))
            || plain_name_problem(&name).is_some()
        {
            continue;
        }
        let dir = tempfile::tempdir().map_err(|e| text(&e))?;
        let to = dir.path().join(&name);
        let mut out = std::fs::File::create_new(&to).map_err(|e| text(&e))?;
        let size =
            std::io::copy(&mut entry.by_ref().take(MOST + 1), &mut out).map_err(|e| text(&e))?;
        drop(out);
        if size > MOST {
            return Err(format!("{name} in the zip is larger than 512 MB"));
        }
        if architecture(&to).is_some_and(|a| a == arch || a == "neutral") {
            return Ok((dir, to));
        }
    }
    Err(format!("the zip holds no .appx or .msix for {arch}"))
}

/// The architecture an MSIX package's manifest names.
fn architecture(package: &Path) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(package).ok()?).ok()?;
    let mut xml = String::new();
    zip.by_name("AppxManifest.xml")
        .ok()?
        .take(4 << 20)
        .read_to_string(&mut xml)
        .ok()?;
    let id = xml.split_once("<Identity")?.1.split_once('>')?.0;
    let Some((_, value)) = id.split_once("ProcessorArchitecture=") else {
        return Some("neutral".into());
    };
    let quote = value.chars().next()?;
    Some(value[1..].split_once(quote)?.0.to_ascii_lowercase())
}

fn ends(f: &FileEntry, with: &[&str]) -> bool {
    let name = f.path.to_ascii_lowercase();
    with.iter().any(|w| name.ends_with(w))
}

fn inside(folder: &Path, f: &FileEntry) -> PathBuf {
    f.path
        .split('/')
        .fold(folder.to_path_buf(), |p, s| p.join(s))
}

/// The folder a dependency lies in, which is its id, and its file.
fn parts(f: &FileEntry) -> (&str, &str) {
    let (folder, file) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
    (folder.rsplit('/').next().unwrap_or_default(), file)
}

fn shown(f: &FileEntry) -> String {
    let (id, file) = parts(f);
    if id.is_empty() {
        file.to_string()
    } else {
        format!("{id} ({file})")
    }
}

/// What a package can install first, and what else the application needs.
fn dependencies(m: &Media) -> (Vec<&FileEntry>, Vec<String>) {
    let mut left = m.needs_internet.clone();
    // Chocolatey's notes are about its packages, which adtwrap does not use.
    if m.source == SourceKind::Winget {
        left.extend(m.notes.iter().cloned());
    }
    let runs = |f: &FileEntry| ends(f, &[".exe", ".msi", ".appx", ".msix", ".zip"]);
    let all = || m.files.iter().filter(|f| f.role == Role::Dependency);
    for f in all().filter(|f| !runs(f) && !ends(f, &["/manifest.yaml"])) {
        let (id, _) = parts(f);
        if ends(f, &[".nupkg"]) {
            // An extension only helps Chocolatey's own scripts, and a package that came
            // with an installer or a reason for having none is told by that.
            let told = id.to_ascii_lowercase().ends_with(".extension")
                || m.files
                    .iter()
                    .any(|o| parts(o).0 == id && (runs(o) || o.role == Role::Installer))
                || m.needs_internet
                    .iter()
                    .any(|n| n.starts_with(&format!("{id}: ")));
            if !told {
                left.push(format!(
                    "{id} was not added: it is a Chocolatey package without an installer file of its own"
                ));
            }
        } else {
            left.push(format!(
                "{} was not added: adtwrap takes an EXE, an MSI, an APPX or an MSIX",
                shown(f)
            ));
        }
    }
    (all().filter(|f| runs(f)).collect(), left)
}

/// Where adtwrap says it created the package.
fn project(said: &str) -> Option<PathBuf> {
    said.lines()
        .find_map(|l| l.trim().strip_prefix("created "))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

/// What adtwrap calls the prerequisite it added, and what it leaves to the packager: every
/// line that does not tell what it did.
fn added_as(answer: &str) -> (Option<String>, Vec<String>) {
    let mut name = None;
    let mut todo = Vec::new();
    for l in answer.lines() {
        let l = l.trim().trim_start_matches("- ");
        if let Some(rest) = l.strip_prefix("added the prerequisite ") {
            name = Some(
                rest.split(", installed ")
                    .next()
                    .unwrap_or(rest)
                    .to_string(),
            );
        } else if !(l.is_empty() || l.starts_with("copied ") || l.starts_with("rule: ")) {
            todo.push(l.to_string());
        }
    }
    (name, todo)
}

/// What adtwrap answered.
fn run(exe: &Path, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| Error::Other(format!("could not start adtwrap: {e}")))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        let said = [text(&out.stderr), text(&out.stdout)]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_else(|| "it gave no message".into());
        Err(Error::Other(format!("adtwrap failed: {said}")))
    }
}

/// adtwrap's program file, when the connection is on and it is there.
fn ready(set: &Adtwrap) -> Result<&Path> {
    if !set.enabled {
        return Err(Error::Other(
            "the connection to adtwrap is off; turn it on in Settings".into(),
        ));
    }
    let exe = Path::new(set.exe.as_deref().unwrap_or_default());
    if exe.is_absolute() && exe.is_file() {
        Ok(exe)
    } else {
        Err(Error::Other(format!(
            "adtwrap.exe was not found at {}; choose it in Settings",
            exe.display()
        )))
    }
}

/// Each value is joined to its option, so that a name starting with `-` stays a name.
fn args(m: &Media, installer: &str) -> Vec<String> {
    let mut a = vec![
        "new".to_string(),
        format!("--from={installer}"),
        format!("--vendor={}", m.publisher),
        format!("--name={}", m.name),
        format!("--app-version={}", m.version),
    ];
    if let Some(arch @ (Arch::X64 | Arch::X86 | Arch::Arm64)) = m.variant.arch {
        a.push(format!("--arch={arch}"));
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, role: Role) -> FileEntry {
        FileEntry {
            path: path.into(),
            role,
            size: 1,
            sha256: String::new(),
            url: None,
        }
    }

    fn media(source: SourceKind, files: Vec<FileEntry>) -> Media {
        Media {
            source,
            id: "a".into(),
            version: "1".into(),
            variant: applib_types::Variant::choco(),
            name: "A".into(),
            publisher: "P".into(),
            files,
            needs_internet: vec![],
            notes: vec![],
            downloaded_by: String::new(),
            downloaded_at: String::new(),
        }
    }

    #[test]
    fn what_cannot_be_added_is_told() {
        let mut m = media(
            SourceKind::Winget,
            vec![
                file("a.msi", Role::Installer),
                file("Dependencies/VC.x64/VC_redist.x64.EXE", Role::Dependency),
                file("Dependencies/VC.x64/manifest.yaml", Role::Dependency),
                file("Dependencies/Xaml/x.zip", Role::Dependency),
                file("Dependencies/Font/f.ttf", Role::Dependency),
            ],
        );
        m.notes.push("Needs the Windows features NetFx3".into());
        let (add, left) = dependencies(&m);
        assert_eq!(add.len(), 2);
        assert_eq!(shown(add[0]), "VC.x64 (VC_redist.x64.EXE)");
        assert_eq!(shown(add[1]), "Xaml (x.zip)");
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left[0].contains("NetFx3") && left[1].contains("Font (f.ttf)"));
    }

    #[test]
    fn a_chocolatey_dependency_is_told_once_and_its_helpers_never() {
        let mut m = media(
            SourceKind::Choco,
            vec![
                file("Dependencies/a.install/a.install.1.nupkg", Role::Dependency),
                file("Dependencies/a.install/a.msi", Role::Installer),
                file(
                    "Dependencies/x.extension/x.extension.1.nupkg",
                    Role::Dependency,
                ),
                file("Dependencies/vc/vc.1.nupkg", Role::Dependency),
                file("Dependencies/vc/vc.exe", Role::Dependency),
                file("Dependencies/kb/kb.1.nupkg", Role::Dependency),
                file("Dependencies/net/net.1.nupkg", Role::Dependency),
            ],
        );
        m.needs_internet.push("net: no checksum".into());
        m.notes.push("Needs Chocolatey 0.10".into());
        let (add, left) = dependencies(&m);
        assert_eq!(add.len(), 1);
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left[0].starts_with("net:") && left[1].starts_with("kb was not added"));
    }

    #[test]
    fn adtwraps_answer_gives_the_name_and_what_is_left() {
        let (name, todo) = added_as(
            "  - copied vc.exe into Files\\Prereqs\n  - added the prerequisite VC, installed on x64 Windows where its rules do not find it\n  - rule: File x\n  - add the arguments that install it",
        );
        assert_eq!(name.as_deref(), Some("VC"));
        assert_eq!(todo, ["add the arguments that install it"]);
        assert_eq!(project("nothing"), None);
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write as _;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn the_package_for_the_architecture_comes_out_of_a_zip() {
        let package = |arch: &str| {
            let xml =
                format!(r#"<Package><Identity Name="Ui" {arch} Version="1.0.0.0" /></Package>"#);
            zip_of(&[("AppxManifest.xml", xml.as_bytes())])
        };
        let (arm, x64) = (
            package(r#"ProcessorArchitecture="arm64""#),
            package("ProcessorArchitecture='x64'"),
        );
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("ui.zip");
        std::fs::write(
            &zip,
            zip_of(&[
                ("tools/arm64/Ui.appx", &arm),
                ("tools/readme.txt", b"x64"),
                ("../../x64/Ui.appx", &x64),
            ]),
        )
        .unwrap();
        let (kept, file) = unpacked(&zip, Some(Arch::X64)).unwrap();
        assert_eq!(file, kept.path().join("Ui.appx"));
        assert_eq!(std::fs::read(&file).unwrap(), x64);
        let (_kept, file) = unpacked(&zip, Some(Arch::Neutral)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), x64);
        let (_kept, file) = unpacked(&zip, Some(Arch::Arm64)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), arm);
        let why = unpacked(&zip, Some(Arch::X86)).unwrap_err();
        assert!(why.contains("for x86"), "{why}");
        std::fs::write(&zip, "no zip").unwrap();
        assert!(unpacked(&zip, None).is_err());
        assert_eq!(architecture(&dir.path().join("none")), None);
    }

    #[test]
    fn it_is_off_until_it_is_turned_on() {
        let mut set = Adtwrap::default();
        assert!(ready(&set).unwrap_err().to_string().contains("off"));
        set.enabled = true;
        assert!(ready(&set).unwrap_err().to_string().contains("not found"));
        set.exe = Some("adtwrap.exe".into());
        assert!(ready(&set).is_err());
    }
}
