//! The icon of an MSI: the one Windows shows for it in its list of programs, or that of the
//! program it installs.

use std::cell::Cell;
use std::path::Path;

use msi::{Package, Row, Rows, Select};

use crate::ico;

/// Most the rows read from an MSI's tables may hold together. A string is stored once however
/// many rows name it, so a small file can hold rows without end; the tables of the largest
/// suites are a tenth of this.
const MAX_ROWS: u64 = 256 << 20;
/// What is left of [`MAX_ROWS`] for one MSI; `None` once a table held more.
struct Budget(Cell<Option<u64>>);

impl Budget {
    fn new(max: u64) -> Self {
        Self(Cell::new(Some(max)))
    }

    /// `rows` until the budget is used up.
    fn rows<'a>(&'a self, rows: Rows<'a>) -> impl Iterator<Item = Row> + 'a {
        rows.take_while(|r| {
            let size: usize = (0..r.len())
                .map(|i| 32 + r[i].as_str().map_or(0, str::len))
                .sum();
            self.0
                .set(self.0.get().and_then(|left| left.checked_sub(size as u64)));
            self.0.get().is_some()
        })
    }
}

pub fn read(path: &Path, product: &str) -> Option<Vec<u8>> {
    let mut pkg = Package::open(std::fs::File::open(path).ok()?).ok()?;
    let budget = Budget::new(MAX_ROWS);
    // It names a row in the Icon table; its binary lives in stream `Icon.<name>`.
    let named = budget
        .rows(
            pkg.select_rows(Select::table("Property").columns(&["Property", "Value"]))
                .ok()?,
        )
        .find(|r| r[0].as_str() == Some("ARPPRODUCTICON"))
        .and_then(|r| r[1].as_str().map(str::to_string));
    if let Some(name) = named.or_else(|| first_icon(&mut pkg))
        && let Ok(reader) = pkg.read_stream(&format!("Icon.{name}"))
        && let Ok(bytes) = crate::read_limited(reader, crate::MAX_ICON)
        && let Some(png) = ico::from_ico_or_exe(&bytes)
    {
        return Some(png);
    }
    // No Icon table entry (7-Zip, for one).
    program_icon(&mut pkg, product, &budget)
}

/// The installed program most likely to be "the app": one with a shortcut, then one whose
/// name looks like the product, then the largest. Its icon is read from the copy inside the
/// MSI's embedded cabinet.
fn program_icon<F: std::io::Read + std::io::Seek>(
    pkg: &mut Package<F>,
    product: &str,
    budget: &Budget,
) -> Option<Vec<u8>> {
    if !pkg.has_table("File") {
        return None;
    }
    // (file key, long name, component, size)
    let files: Vec<(String, String, String, i64)> = budget
        .rows(
            pkg.select_rows(Select::table("File").columns(&[
                "File",
                "FileName",
                "Component_",
                "FileSize",
            ]))
            .ok()?,
        )
        .filter_map(|r| {
            let name = long_name(r[1].as_str()?);
            name.to_ascii_lowercase().ends_with(".exe").then(|| {
                (
                    r[0].as_str().unwrap_or_default().to_string(),
                    name,
                    r[2].as_str().unwrap_or_default().to_string(),
                    r[3].as_int().map_or(0, i64::from),
                )
            })
        })
        .collect();
    if files.is_empty() {
        return None;
    }
    let shortcuts: Vec<String> = if pkg.has_table("Shortcut") {
        pkg.select_rows(Select::table("Shortcut").columns(&["Component_"]))
            .ok()
            .map(|rows| {
                budget
                    .rows(rows)
                    .filter_map(|r| r[0].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let product = product.to_ascii_lowercase();
    let product_word: String = product
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let looks_like_product = |name: &str| {
        let n: String = name
            .to_ascii_lowercase()
            .trim_end_matches(".exe")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        !product_word.is_empty() && (n.contains(&product_word) || product_word.contains(&n))
    };
    let mut ranked = files;
    ranked.sort_by_key(|(_, name, comp, size)| {
        (
            std::cmp::Reverse(shortcuts.contains(comp)),
            std::cmp::Reverse(looks_like_product(name)),
            std::cmp::Reverse(*size),
        )
    });

    // Embedded cabinets are Media rows whose Cabinet starts with `#`.
    let cabinets: Vec<String> = budget
        .rows(
            pkg.select_rows(Select::table("Media").columns(&["Cabinet"]))
                .ok()?,
        )
        .filter_map(|r| {
            r[0].as_str()
                .and_then(|c| c.strip_prefix('#'))
                .map(str::to_string)
        })
        .collect();
    for cab_name in cabinets {
        let Ok(bytes) = crate::read_limited(pkg.read_stream(&cab_name).ok()?, crate::MAX_BLOB)
        else {
            continue;
        };
        let Ok(mut cab) = cab::Cabinet::new(std::io::Cursor::new(bytes)) else {
            continue;
        };
        for (key, ..) in &ranked {
            let Ok(reader) = cab.read_file(key) else {
                continue;
            };
            if let Ok(exe) = crate::read_limited(reader, crate::MAX_BLOB)
                && let Some(png) = crate::exe::icon_png(&exe)
            {
                return Some(png);
            }
        }
    }
    None
}

fn first_icon<F: std::io::Read + std::io::Seek>(pkg: &mut Package<F>) -> Option<String> {
    if !pkg.has_table("Icon") {
        return None;
    }
    let mut rows = pkg
        .select_rows(Select::table("Icon").columns(&["Name"]))
        .ok()?;
    rows.next()
        .and_then(|row| row[0].as_str().map(str::to_string))
}

/// File table names are `SHORT~1.EXE|Long Name.exe`; the long name is what runs.
fn long_name(name: &str) -> String {
    name.rsplit('|').next().unwrap_or(name).to_string()
}
