//! This user's settings: `%APPDATA%\ApplicationLibrary\settings.json`, or the file
//! `APPLIB_SETTINGS` names.

use std::path::PathBuf;

use applib_core::{io, write_atomic};
pub use applib_types::Settings;

use crate::{Error, Result};

fn file() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("APPLIB_SETTINGS") {
        return Ok(p.into());
    }
    std::env::var_os("APPDATA")
        .map(|a| {
            PathBuf::from(a)
                .join("ApplicationLibrary")
                .join("settings.json")
        })
        .ok_or_else(|| Error::Other("APPDATA is not set".into()))
}

pub fn load() -> Result<Settings> {
    let p = file()?;
    match std::fs::read(&p) {
        Ok(text) => {
            serde_json::from_slice(&text).map_err(|e| Error::Other(format!("{}: {e}", p.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(io(&p)(e).into()),
    }
}

pub fn save(s: &Settings) -> Result<()> {
    let p = file()?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
    }
    let json = serde_json::to_vec_pretty(s).expect("serialises");
    Ok(write_atomic(&p, &json).map_err(io(&p))?)
}
