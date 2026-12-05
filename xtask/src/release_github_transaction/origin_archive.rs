//! Complete bounded capture of an Actions artifact ZIP, without extraction.
//!
//! This parser grants no origin or upload authority. Its caller must first
//! bind the exact archive digest to the verified ship catalog, and afterward
//! compare every returned member with that complete catalog, including its
//! non-uploadable retained controls. No member is filtered here.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use zip::{CompressionMethod, ZipArchive};

const ARCHIVE_BYTES: usize = 512 * 1024 * 1024;
const TOTAL_BYTES: usize = 512 * 1024 * 1024;
const MEMBER_BYTES: usize = 512 * 1024 * 1024;
const MEMBERS: usize = 256;

#[cfg(test)]
#[path = "origin_archive_tests.rs"]
mod tests;

pub(super) fn read(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    read_with_limits(bytes, [ARCHIVE_BYTES, TOTAL_BYTES, MEMBER_BYTES, MEMBERS])
}

pub(super) fn read_with_limits(
    bytes: &[u8],
    limits: [usize; 4],
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let [archive_limit, total_limit, member_limit, member_count] = limits;
    if bytes.len() > archive_limit {
        return Err("retained artifact exceeds the compressed byte bound".into());
    }
    // Reject unsupported containers before the library allocates its central
    // directory. The selected transport bounds need no ZIP64 or multi-disk
    // archive. Prefixes, trailing bytes and archive comments are not admitted.
    let (central, count) = footer(bytes, member_count)?;
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| format!("retained artifact ZIP: {error}"))?;
    if archive.offset() != 0
        || archive.central_directory_start() != central as u64
        || archive.len() != count
        || archive.has_duplicate_names()
    {
        return Err("retained artifact has a prefix, duplicate or inconsistent inventory".into());
    }
    archive
        .validate_header_consistency()
        .map_err(|error| format!("retained artifact header disagreement: {error}"))?;
    let mut captured = BTreeMap::new();
    let mut folded = BTreeSet::new();
    let mut ranges = Vec::new();
    let mut total = 0_usize;
    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .map_err(|error| format!("retained artifact member: {error}"))?;
        let name = file
            .name()
            .map_err(|error| format!("retained artifact member name: {error}"))?
            .into_owned();
        if !safe_name(&name)
            || file.name_raw() != name.as_bytes()
            || !folded.insert(name.to_ascii_lowercase())
        {
            return Err("retained artifact has an unsafe or aliased member name".into());
        }
        if !file.is_file()
            || file.encrypted()
            || file
                .unix_mode()
                .is_none_or(|mode| mode & 0o170_000 != 0o100_000 || mode & 0o7_000 != 0)
            || !matches!(
                file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err("retained artifact has a non-regular or unsupported member".into());
        }
        let size = usize::try_from(file.size())
            .map_err(|_error| "retained artifact member size does not fit")?;
        total = total
            .checked_add(size)
            .filter(|total| *total <= total_limit)
            .ok_or("retained artifact exceeds the complete unpacked byte bound")?;
        if size > member_limit {
            return Err("retained artifact exceeds the member byte bound".into());
        }
        let header = usize::try_from(file.header_start())
            .map_err(|_error| "retained artifact header offset does not fit")?;
        let start = usize::try_from(file.data_start().ok_or("artifact has no data offset")?)
            .map_err(|_error| "retained artifact data offset does not fit")?;
        let central_header = usize::try_from(file.central_header_start())
            .map_err(|_error| "retained artifact central header offset does not fit")?;
        let local = bytes
            .get(header..start)
            .ok_or("retained artifact local header range is invalid")?;
        let inventory = bytes
            .get(central_header..bytes.len() - 22)
            .filter(|_| central_header >= central)
            .ok_or("retained artifact central header range is invalid")?;
        reject_zip64_entry(local, inventory)?;
        let compressed = usize::try_from(file.compressed_size())
            .map_err(|_error| "retained artifact compressed size does not fit")?;
        let mut end = start
            .checked_add(compressed)
            .filter(|end| *end <= central && start > header)
            .ok_or("retained artifact has an invalid member byte range")?;
        if u16_at(bytes, header + 6)? & 8 != 0 {
            // Actions streaming ZIPs use the signed, 32-bit descriptor. A
            // different descriptor shape holds rather than guessing its end.
            if u32_at(bytes, end)? != 0x0807_4b50
                || u32_at(bytes, end + 4)? != file.crc32()
                || u64::from(u32_at(bytes, end + 8)?) != file.compressed_size()
                || u64::from(u32_at(bytes, end + 12)?) != file.size()
            {
                return Err("retained artifact has an unsupported or mismatched descriptor".into());
            }
            end = end
                .checked_add(16)
                .filter(|end| *end <= central)
                .ok_or("retained artifact descriptor crosses its inventory")?;
        }
        ranges.push((header, end));
        let mut content = Vec::new();
        file.take(size as u64 + 1)
            .read_to_end(&mut content)
            .map_err(|error| format!("retained artifact member read: {error}"))?;
        if content.len() != size || captured.insert(name, content).is_some() {
            return Err("retained artifact has a short, oversized or duplicated member".into());
        }
    }
    // The library's strict header check compares the indexed entries and, in
    // the locked zip release, also refuses a local header the inventory does
    // not list (zip 9.1.2 did not). Requiring every byte before the central
    // directory to belong to one indexed local entry is kept as an independent
    // refusal for an unlisted local entry, prefix, gap or overlapping entry.
    refuse_unlisted_local_bytes(&mut ranges, central)?;
    for name in captured.keys() {
        let mut parent = name.as_str();
        while let Some((prefix, _)) = parent.rsplit_once('/') {
            if folded.contains(&prefix.to_ascii_lowercase()) {
                return Err("retained artifact has a file/directory member collision".into());
            }
            parent = prefix;
        }
    }
    Ok(captured)
}

// Every byte before the central directory must belong to exactly one indexed
// local entry: no prefix, gap, overlap or unlisted trailing entry. The ranges
// may arrive in inventory order.
fn refuse_unlisted_local_bytes(
    ranges: &mut [(usize, usize)],
    central: usize,
) -> Result<(), String> {
    ranges.sort_unstable();
    let mut next = 0;
    for (start, end) in ranges.iter().copied() {
        if start != next || end <= start {
            return Err("retained artifact contains unlisted or overlapping local bytes".into());
        }
        next = end;
    }
    if next != central {
        return Err("retained artifact contains unlisted local bytes before its inventory".into());
    }
    Ok(())
}

// The library normalizes ZIP64 local and central metadata before comparing
// headers. The closed transport format also refuses its raw representation.
fn reject_zip64_entry(local: &[u8], central: &[u8]) -> Result<(), String> {
    if u32_at(local, 18)? == u32::MAX
        || u32_at(local, 22)? == u32::MAX
        || u32_at(central, 20)? == u32::MAX
        || u32_at(central, 24)? == u32::MAX
        || u32_at(central, 42)? == u32::MAX
        || u16_at(central, 34)? == u16::MAX
    {
        return Err("retained artifact ZIP64 entries are unsupported".into());
    }
    if u16_at(central, 34)? != 0 {
        return Err("retained artifact multi-disk entries are unsupported".into());
    }
    for (header, fixed, name_at, extra_at) in [(local, 30_usize, 26, 28), (central, 46, 28, 30)] {
        let start = fixed
            .checked_add(usize::from(u16_at(header, name_at)?))
            .ok_or("retained artifact extra-field range overflow")?;
        let end = start
            .checked_add(usize::from(u16_at(header, extra_at)?))
            .ok_or("retained artifact extra-field range overflow")?;
        let extra = header
            .get(start..end)
            .ok_or("retained artifact extra-field range is truncated")?;
        reject_zip64_extra(extra)?;
    }
    Ok(())
}

fn reject_zip64_extra(mut extra: &[u8]) -> Result<(), String> {
    while !extra.is_empty() {
        let kind = u16_at(extra, 0)?;
        let end = 4_usize
            .checked_add(usize::from(u16_at(extra, 2)?))
            .ok_or("retained artifact extra-field range overflow")?;
        let remaining = extra
            .get(end..)
            .ok_or("retained artifact extra-field length is truncated")?;
        if kind == 0x0001 {
            return Err("retained artifact ZIP64 entries are unsupported".into());
        }
        extra = remaining;
    }
    Ok(())
}

fn footer(bytes: &[u8], limit: usize) -> Result<(usize, usize), String> {
    let at = bytes
        .len()
        .checked_sub(22)
        .ok_or("retained artifact has no ZIP footer")?;
    let count = usize::from(u16_at(bytes, at + 10)?);
    let length = usize::try_from(u32_at(bytes, at + 12)?)
        .map_err(|_error| "retained artifact inventory length does not fit")?;
    let central = usize::try_from(u32_at(bytes, at + 16)?)
        .map_err(|_error| "retained artifact inventory offset does not fit")?;
    if u32_at(bytes, at)? != 0x0605_4b50
        || u16_at(bytes, at + 4)? != 0
        || u16_at(bytes, at + 6)? != 0
        || usize::from(u16_at(bytes, at + 8)?) != count
        || count == 0
        || count > limit
        || u16_at(bytes, at + 20)? != 0
        || central.checked_add(length) != Some(at)
    {
        return Err(
            "retained artifact has an unsupported, oversized or incomplete ZIP inventory".into(),
        );
    }
    complete_central_region(bytes, central, at, count)?;
    Ok((central, count))
}

fn complete_central_region(
    bytes: &[u8],
    mut cursor: usize,
    end: usize,
    count: usize,
) -> Result<(), String> {
    // zip 9.1.2 stops after the declared count. It does not require those
    // entries to consume the complete declared central-directory region.
    for _ in 0..count {
        let fixed_end = cursor
            .checked_add(46)
            .filter(|next| *next <= end)
            .ok_or("retained artifact central header is truncated")?;
        if u32_at(bytes, cursor)? != 0x0201_4b50 {
            return Err("retained artifact has an unsupported central header".into());
        }
        let variable = usize::from(u16_at(bytes, cursor + 28)?)
            + usize::from(u16_at(bytes, cursor + 30)?)
            + usize::from(u16_at(bytes, cursor + 32)?);
        cursor = fixed_end
            .checked_add(variable)
            .filter(|next| *next <= end)
            .ok_or("retained artifact central entry crosses its inventory")?;
    }
    if cursor != end {
        return Err("retained artifact central inventory contains unlisted bytes".into());
    }
    Ok(())
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(word(bytes, at)?))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(word(bytes, at)?))
}

fn word<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], String> {
    let end = at
        .checked_add(N)
        .ok_or("retained artifact range overflow")?;
    bytes
        .get(at..end)
        .ok_or_else(|| "retained artifact metadata is truncated".to_string())?
        .try_into()
        .map_err(|_error| "retained artifact metadata width differs".to_string())
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-' | b'+')
        })
        && name
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.ends_with('.'))
}
