//! The library on disk: a folder, usually on a share, that several packagers add to at the
//! same time.
//!
//! ```text
//! <library>\.applib\library.json
//!                  \apps\<source>.<id>.json
//!                  \scan.json
//!                  \icons\                a picture of each application
//!                  \incoming\             downloads on their way in
//! <library>\<vendor>\<name>\<version>\<variant>\media.json and the files
//! ```
//!
//! The version folders are the truth: which versions there are is read from their
//! `media.json`, and no index has to agree with it. A version folder appears whole or not at
//! all, by a rename.

mod hash;
mod inside;
mod library;
mod write;

pub use hash::{Sha256, sha256_file};
pub use inside::Inside;
pub use library::{Library, MEDIA, Problem, Put, Version};
pub use write::{busy_retry, write_atomic};

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}", path = path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Names the file in an error about it.
pub fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + use<> {
    let path = path.to_path_buf();
    move |source| Error::Io { path, source }
}
