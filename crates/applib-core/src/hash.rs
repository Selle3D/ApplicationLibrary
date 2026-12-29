use std::io::{Read, Result, Write};
use std::path::Path;

use sha2::Digest;

/// A SHA-256 being worked out from what is written to it.
#[derive(Default)]
pub struct Sha256(sha2::Sha256);

impl Sha256 {
    pub fn hex(self) -> String {
        self.0
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl Write for Sha256 {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

/// The SHA-256 of what `r` gives, in lower case, and how long it was.
pub fn sha256_read(r: &mut dyn Read) -> Result<(String, u64)> {
    let mut h = Sha256::default();
    let mut buf = vec![0; 1 << 20];
    let mut size = 0;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok((h.hex(), size));
        }
        h.write_all(&buf[..n])?;
        size += n as u64;
    }
}

pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    sha256_read(&mut std::fs::File::open(path)?)
}
