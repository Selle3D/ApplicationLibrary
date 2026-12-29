//! Finds the picture people know an application by, in its installer or among what a source
//! publishes, as a PNG, GIF or SVG. Nothing is run, and a file that does not read as it should
//! has no icon.

mod exe;
mod ico;
mod msi_file;
mod msix;

use std::io::Read;
use std::path::Path;

/// Most a manifest may hold once unpacked.
pub(crate) const MAX_TEXT: u64 = 10 << 20;
/// Most an icon or logo may hold.
pub(crate) const MAX_ICON: u64 = 16 << 20;
/// Most an embedded cabinet or a file inside one may hold.
pub(crate) const MAX_BLOB: u64 = 256 << 20;
/// Most an icon that is kept may hold: it is shown a few millimetres wide.
pub const MAX_KEPT: usize = 1 << 20;

/// Reads at most `max` bytes. More than that is an error, so a compressed stream that
/// unpacks to gigabytes cannot fill memory.
pub(crate) fn read_limited(r: impl Read, max: u64) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::other(format!(
            "the stream is larger than {} MB",
            max >> 20
        )));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Gif,
    Svg,
}

impl Format {
    /// What the bytes are, whatever they are called.
    pub fn of(bytes: &[u8]) -> Option<Format> {
        if bytes.starts_with(ico::PNG_MAGIC) {
            return Some(Format::Png);
        }
        if bytes.starts_with(b"GIF8") {
            return Some(Format::Gif);
        }
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
        let start = start.trim_start_matches('\u{feff}').trim_start();
        (start.starts_with('<') && start.contains("<svg")).then_some(Format::Svg)
    }

    pub fn mime(self) -> &'static str {
        match self {
            Format::Png => "image/png",
            Format::Gif => "image/gif",
            Format::Svg => "image/svg+xml",
        }
    }
}

/// A published picture as one that is kept: a PNG, GIF or SVG as it is, an ICO as a PNG.
pub fn tidy(bytes: Vec<u8>) -> Option<Vec<u8>> {
    let kept = match Format::of(&bytes) {
        Some(_) => bytes,
        None => careful(|| ico::from_ico_or_exe(&bytes))?,
    };
    (kept.len() <= MAX_KEPT).then_some(kept)
}

/// The icon in an installer; `name` is the application's, to tell its program from others
/// in the same MSI.
pub fn read(installer: &Path, name: &str) -> Option<Vec<u8>> {
    let ext = installer.extension()?.to_string_lossy().to_lowercase();
    careful(|| match ext.as_str() {
        "exe" => exe::read(installer),
        "msi" => msi_file::read(installer, name),
        "msix" | "msixbundle" | "appx" | "appxbundle" => msix::read(installer),
        _ => None,
    })
    .and_then(tidy)
}

/// A damaged file may trip a parser, which must not stop a download over a picture.
fn careful<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_picture_is() {
        assert_eq!(Format::of(b"\x89PNG\r\n\x1a\nrest"), Some(Format::Png));
        let svg = b"\xef\xbb\xbf<?xml version='1.0'?>\n<svg xmlns='x'/>";
        assert_eq!(Format::of(svg), Some(Format::Svg));
        assert_eq!(Format::of(b"GIF89a.."), Some(Format::Gif));
        assert_eq!(Format::of(b"<html>404</html>"), None);
        assert_eq!(tidy(b"<html>404</html>".to_vec()), None);
        assert_eq!(tidy(svg.to_vec()), Some(svg.to_vec()));
        assert_eq!(tidy([&svg[..], &vec![b' '; MAX_KEPT]].concat()), None);
    }

    #[test]
    fn a_damaged_installer_has_no_icon() {
        let path = std::env::temp_dir().join(format!("applib-icon-{}.msi", std::process::id()));
        std::fs::write(&path, b"MZ not one").unwrap();
        assert_eq!(read(&path, "x"), None);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(careful(|| -> Option<()> { panic!("tripped") }), None);
    }

    /// With real installers: `APPLIB_INSTALLERS=<folder> cargo test -p applib-icons -- --ignored`
    #[test]
    #[ignore = "needs a folder of installers"]
    fn real_installers() {
        let dir = std::env::var("APPLIB_INSTALLERS").unwrap();
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let icon = read(&path, &name).map(|i| i.len());
            println!("{}: {icon:?}", path.display());
        }
    }
}
