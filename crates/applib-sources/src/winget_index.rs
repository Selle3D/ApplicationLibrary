//! The manifest of a package that has not been downloaded. winget does not tell where a
//! package's icon is, but its manifest does, and winget's own index, which Windows keeps on
//! this computer, tells where that is published. Anything unexpected means no icon.

use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::net;

const CACHE: &str = "https://cdn.winget.microsoft.com/cache/";

/// The newest manifest of a package.
pub fn manifest(id: &str) -> Option<String> {
    let hash = package_hash(&index()?, id)?;
    let list = net::small(&format!(
        "{CACHE}packages/{id}/{}/versionData.mszyml",
        hash.get(..8)?
    ))?;
    let (path, sha256) = newest(&unpack(&list)?)?;
    let yaml = net::small(&format!("{CACHE}{path}"))?;
    (hex(&Sha256::digest(&yaml)) == sha256.to_ascii_lowercase())
        .then(|| String::from_utf8(yaml).ok())?
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn index() -> Option<PathBuf> {
    let path = imp::package_folder("Microsoft.Winget.Source_8wekyb3d8bbwe")?
        .join("Public")
        .join("index.db");
    path.is_file().then_some(path)
}

fn package_hash(index: &Path, id: &str) -> Option<String> {
    // Windows replaces the whole folder with a new index and never changes this one.
    let uri = format!(
        "file:///{}?mode=ro&immutable=1",
        index
            .to_str()?
            .replace('\\', "/")
            .replace('%', "%25")
            .replace('?', "%3f")
            .replace('#', "%23")
    );
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let db = Connection::open_with_flags(uri, flags).ok()?;
    let hash: Vec<u8> = db
        .query_row("SELECT hash FROM packages WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .ok()?;
    Some(hex(&hash))
}

/// The first block of a file the Windows Compression API packed with MSZIP: 32 kB of text,
/// and the newest version is first.
fn unpack(bytes: &[u8]) -> Option<String> {
    let start = bytes.windows(2).position(|w| w == b"CK")? + 2;
    let mut text = Vec::new();
    flate2::read::DeflateDecoder::new(&bytes[start..])
        .take(64 << 10)
        .read_to_end(&mut text)
        .ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// Where the first version's manifest is, below the cache, and its SHA-256.
fn newest(list: &str) -> Option<(String, String)> {
    let of = |key: &str| {
        list.lines()
            .find_map(|l| l.trim_start_matches([' ', '-']).strip_prefix(key))
            .map(|v| v.trim().to_string())
    };
    let path = of("rP:")?;
    let plain = path.starts_with("manifests/")
        && !path.contains("..")
        && !path.contains([':', '?', '#', '\\', ' ']);
    plain.then_some((path, of("s256H:")?))
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::path::PathBuf;

    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Storage::Packaging::Appx::{
        GetPackagePathByFullName, GetPackagesByPackageFamily,
    };
    use windows::core::{HSTRING, PWSTR};

    /// Where the package this user has of a family is installed.
    pub fn package_folder(family: &str) -> Option<PathBuf> {
        let family = HSTRING::from(family);
        let (mut count, mut len) = (0u32, 0u32);
        // SAFETY: without buffers it only tells how large they must be.
        let _ = unsafe { GetPackagesByPackageFamily(&family, &mut count, None, &mut len, None) };
        if count == 0 || len == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buffer = vec![0u16; len as usize];
        // SAFETY: both buffers are as large as the call was told.
        let r = unsafe {
            GetPackagesByPackageFamily(
                &family,
                &mut count,
                Some(names.as_mut_ptr()),
                &mut len,
                Some(PWSTR(buffer.as_mut_ptr())),
            )
        };
        if r != ERROR_SUCCESS {
            return None;
        }
        // The first name, up to its NUL.
        let name = HSTRING::from_wide(buffer.split(|c| *c == 0).next()?);
        let mut path = vec![0u16; 1024];
        let mut len = path.len() as u32;
        // SAFETY: `path` holds `len` characters.
        let r =
            unsafe { GetPackagePathByFullName(&name, &mut len, Some(PWSTR(path.as_mut_ptr()))) };
        (r == ERROR_SUCCESS).then_some(())?;
        let path = String::from_utf16(path.split(|c| *c == 0).next()?).ok()?;
        Some(PathBuf::from(path))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn package_folder(_: &str) -> Option<std::path::PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_manifest_of_a_version_list() {
        let list = "sV: 1.0\nvD:\n- v: 26.06\n  rP: manifests/7/7zip/7zip/26.06/67fd\n  s256H: f86f\n- v: 26.05\n  rP: manifests/x\n  s256H: 11\n";
        assert_eq!(
            newest(list),
            Some(("manifests/7/7zip/7zip/26.06/67fd".into(), "f86f".into()))
        );
        assert_eq!(newest("- v: 1\n  rP: ../x\n  s256H: 11\n"), None);
        let mut packed = b"header CK".to_vec();
        let mut z = flate2::write::DeflateEncoder::new(&mut packed, Default::default());
        std::io::Write::write_all(&mut z, list.as_bytes()).unwrap();
        z.finish().unwrap();
        assert_eq!(unpack(&packed).unwrap(), list);
    }

    /// `cargo test -p applib-sources -- --ignored --nocapture`
    #[test]
    #[ignore = "asks winget's own servers"]
    fn a_real_manifest() {
        let yaml = manifest("7zip.7zip").unwrap();
        assert!(yaml.contains("IconUrl"));
        assert!(crate::manifest::info(&yaml).is_some());
    }
}
