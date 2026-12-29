//! The icon among an EXE's resources.

use std::io::Read;
use std::path::Path;

use object::LittleEndian as LE;
use object::pe;
use object::read::pe::{ImageNtHeaders, PeFile, ResourceDirectory, ResourceDirectoryEntryData};

use crate::ico;

/// How much of the start of the file to read. An installer's stub and its resources are at
/// the front; the payload behind them can be gigabytes.
const HEAD: u64 = 32 << 20;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

pub fn read(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(HEAD).read_to_end(&mut head).ok()?;
    icon_png(&head)
}

/// The icon of a PE file held in memory.
pub fn icon_png(data: &[u8]) -> Option<Vec<u8>> {
    match object::FileKind::parse(data).ok()? {
        object::FileKind::Pe32 => icon_as::<pe::ImageNtHeaders32>(data),
        object::FileKind::Pe64 => icon_as::<pe::ImageNtHeaders64>(data),
        _ => None,
    }
}

fn icon_as<Pe: ImageNtHeaders>(data: &[u8]) -> Option<Vec<u8>> {
    let file = PeFile::<Pe>::parse(data).ok()?;
    let sections = file.section_table();
    let dir = file
        .data_directories()
        .resource_directory(data, &sections)
        .ok()??;
    largest_icon(dir, &|rva, len| {
        sections
            .pe_data_at(data, rva)
            .and_then(|d| d.get(..len as usize))
    })
}

/// The data (RVA, size) of the first resource of `kind`, optionally with a given id.
fn first_resource(dir: ResourceDirectory<'_>, kind: u16, id: Option<u16>) -> Option<(u32, u32)> {
    let root = dir.root().ok()?;
    let type_entry = root
        .entries
        .iter()
        .find(|e| e.name_or_id().id() == Some(kind))?;
    let names = type_entry.data(dir).ok()?.table()?;
    let name_entry = names
        .entries
        .iter()
        .find(|e| id.is_none() || e.name_or_id().id() == id)?;
    let langs = name_entry.data(dir).ok()?.table()?;
    let lang = langs.entries.first()?;
    match lang.data(dir).ok()? {
        ResourceDirectoryEntryData::Data(d) => Some((d.offset_to_data.get(LE), d.size.get(LE))),
        ResourceDirectoryEntryData::Table(_) => None,
    }
}

/// The largest image of the first icon group, as PNG.
fn largest_icon<'a>(
    dir: ResourceDirectory<'_>,
    lookup: &impl Fn(u32, u32) -> Option<&'a [u8]>,
) -> Option<Vec<u8>> {
    let (rva, len) = first_resource(dir, RT_GROUP_ICON, None)?;
    let group = lookup(rva, len)?;
    let count = u16::from_le_bytes(group.get(4..6)?.try_into().ok()?) as usize;
    let best = (0..count)
        .filter_map(|i| group.get(6 + i * 14..6 + (i + 1) * 14))
        .max_by_key(|e| {
            let w = if e[0] == 0 { 256 } else { e[0] as u32 };
            let bits = u16::from_le_bytes([e[6], e[7]]);
            (w, bits)
        })?;
    let bit_count = u16::from_le_bytes([best[6], best[7]]);
    let id = u16::from_le_bytes([best[12], best[13]]);
    let (rva, len) = first_resource(dir, RT_ICON, Some(id))?;
    ico::from_icon_resource(best[0], best[1], bit_count, lookup(rva, len)?)
}
