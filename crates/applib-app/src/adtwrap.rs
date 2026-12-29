//! The optional connection to adtwrap, a separate program that wraps installers in
//! PSAppDeployToolkit packages. It is off unless the user turns it on, and nothing else here
//! depends on it.

use std::path::Path;
use std::process::Command;

use applib_types::{Adtwrap, Arch, Media};

use crate::{Error, Result};

/// Has adtwrap make a package of a version in `folder`, in the company chosen in adtwrap;
/// what it answered.
pub fn create_package(set: &Adtwrap, folder: &Path, media: &Media) -> Result<String> {
    let exe = ready(set)?;
    let installer = media.installer().ok_or_else(|| {
        Error::Other(format!(
            "{} {} has no installer file of its own to wrap",
            media.name, media.version
        ))
    })?;
    let mut cmd = Command::new(exe);
    cmd.args(args(
        media,
        &folder.join(&installer.path).display().to_string(),
    ))
    .stdin(std::process::Stdio::null());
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
