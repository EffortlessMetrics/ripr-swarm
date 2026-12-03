//! Closed, bounded reads of retained source-package bytes (ripr#1649).
//! This is byte custody for the selected writer, not a new source attestation.

use crate::blind_journey::sha256_hex;
use std::collections::BTreeMap;
use std::io::Read;

const ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const UNPACKED_BYTES: usize = 256 * 1024 * 1024;
const ENTRY_BYTES: usize = 16 * 1024 * 1024;
const ENTRIES: usize = 30_000;

pub(crate) struct ClosedCrate {
    pub(crate) members: BTreeMap<String, Vec<u8>>,
    pub(crate) inventory_sha256: String,
}

pub(crate) fn read_closed_crate(bytes: &[u8], top: &str) -> Result<ClosedCrate, String> {
    read_with_limits(
        bytes,
        top,
        [ARCHIVE_BYTES, UNPACKED_BYTES, ENTRY_BYTES, ENTRIES],
    )
}

fn read_with_limits(bytes: &[u8], top: &str, limits: [usize; 4]) -> Result<ClosedCrate, String> {
    let [archive_limit, unpacked_limit, entry_limit, entry_count] = limits;
    if bytes.is_empty() || bytes.len() > archive_limit || !safe_path(top) || top.contains('/') {
        return Err("retained crate exceeds the archive bound or has an invalid root".into());
    }
    let mut decoder = flate2::bufread::GzDecoder::new(bytes);
    let mut unpacked = Vec::new();
    (&mut decoder)
        .take(unpacked_limit as u64 + 1)
        .read_to_end(&mut unpacked)
        .map_err(|error| format!("retained crate gzip: {error}"))?;
    if unpacked.len() > unpacked_limit || !decoder.into_inner().is_empty() {
        return Err("retained crate exceeds the unpacked bound or has trailing gzip bytes".into());
    }
    let mut archive = tar::Archive::new(unpacked.as_slice());
    let mut members = BTreeMap::new();
    let mut identities = BTreeMap::new();
    let prefix = format!("{top}/");
    let mut end = 0_usize;
    for item in archive
        .entries()
        .map_err(|error| format!("retained tar: {error}"))?
    {
        let mut entry = item.map_err(|error| format!("retained tar member: {error}"))?;
        if members.len() >= entry_count
            || !matches!(entry.header().entry_type().as_byte(), 0 | b'0')
            || entry.link_name_bytes().is_some()
            || entry
                .pax_extensions()
                .map_err(|error| error.to_string())?
                .is_some()
        {
            return Err(
                "retained crate has too many entries or a non-regular/extended member".into(),
            );
        }
        // Check the stored header too: a path API's separator normalization
        // must never turn a literal backslash into an admitted path alias.
        if entry.header().as_old().name.contains(&b'\\')
            || entry
                .header()
                .as_ustar()
                .is_some_and(|header| header.prefix.contains(&b'\\'))
        {
            return Err("retained crate member has an unsafe path".into());
        }
        let path = std::str::from_utf8(&entry.path_bytes())
            .map_err(|_error| "retained crate member path is not UTF-8")?
            .to_string();
        let name = path
            .strip_prefix(&prefix)
            .filter(|name| safe_path(name))
            .ok_or("retained crate member is outside its exact root or has an unsafe path")?;
        let mode = entry.header().mode().map_err(|error| error.to_string())?;
        let length = usize::try_from(entry.size()).map_err(|error| error.to_string())?;
        if length > entry_limit || !matches!(mode, 0o644 | 0o755) {
            return Err(
                "retained crate member exceeds its bound or has unsupported permissions".into(),
            );
        }
        let position =
            usize::try_from(entry.raw_file_position()).map_err(|error| error.to_string())?;
        end = position
            .checked_add(length.div_ceil(512) * 512)
            .ok_or("retained crate member range overflows")?;
        let mut content = Vec::new();
        entry
            .take(length as u64 + 1)
            .read_to_end(&mut content)
            .map_err(|error| format!("retained crate member read: {error}"))?;
        let digest = sha256_hex(&content);
        if content.len() != length || members.insert(name.to_string(), content).is_some() {
            return Err("retained crate has a short or duplicated member".into());
        }
        identities.insert(
            name.to_string(),
            format!("{name}\t{mode:o}\t{length}\t{digest}\n"),
        );
    }
    let tail = unpacked
        .get(end..)
        .ok_or("retained crate has an invalid tar range")?;
    if members.is_empty() || tail.len() < 1024 || tail.iter().any(|byte| *byte != 0) {
        return Err("retained crate is empty or has an incomplete/nonzero tar trailer".into());
    }
    // A file cannot also be an ancestor of another member, even on hosts
    // where an extraction tool would choose one interpretation over another.
    for name in members.keys() {
        let mut parent = name.as_str();
        while let Some((prefix, _)) = parent.rsplit_once('/') {
            if members.contains_key(prefix) {
                return Err("retained crate has a file/directory collision".into());
            }
            parent = prefix;
        }
    }
    let inventory = identities.into_values().collect::<String>();
    Ok(ClosedCrate {
        members,
        inventory_sha256: sha256_hex(inventory.as_bytes()),
    })
}

pub(super) fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(bytes)
            .map_err(|error| error.to_string())?;
        encoder.finish().map_err(|error| error.to_string())
    }

    fn tar(files: &[(&str, &[u8], u8)]) -> Result<Vec<u8>, String> {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, bytes, kind) in files {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::new(*kind));
            header.set_size(bytes.len() as u64);
            header.set_cksum();
            tar.append_data(&mut header, path, *bytes)
                .map_err(|error| error.to_string())?;
        }
        tar.into_inner().map_err(|error| error.to_string())
    }

    #[test]
    fn retained_crate_closes_members_and_gzip_tar_boundaries() -> Result<(), String> {
        let raw = tar(&[
            ("toy-1.0.0/Cargo.toml", b"manifest", b'0'),
            ("toy-1.0.0/src/lib.rs", b"source", b'0'),
        ])?;
        let archive = gzip(&raw)?;
        let captured = read_closed_crate(&archive, "toy-1.0.0")?;
        assert_eq!(captured.members.len(), 2);
        assert_eq!(
            captured.members.get("src/lib.rs").map(Vec::as_slice),
            Some(b"source".as_slice())
        );
        for (files, expected) in [
            (
                vec![
                    ("toy-1.0.0/Cargo.toml", b"one".as_slice(), b'0'),
                    ("toy-1.0.0/Cargo.toml", b"two".as_slice(), b'0'),
                ],
                "duplicated member",
            ),
            (
                vec![("other-1.0.0/Cargo.toml", b"outside".as_slice(), b'0')],
                "outside its exact root",
            ),
            (
                vec![("toy-1.0.0/link", b"".as_slice(), b'2')],
                "non-regular",
            ),
            (
                vec![
                    ("toy-1.0.0/src", b"file".as_slice(), b'0'),
                    ("toy-1.0.0/src/lib.rs", b"child".as_slice(), b'0'),
                ],
                "file/directory collision",
            ),
        ] {
            let error = read_closed_crate(&gzip(&tar(&files)?)?, "toy-1.0.0")
                .err()
                .unwrap_or_default();
            assert!(error.contains(expected), "{error}");
        }
        let mut appended = archive.clone();
        appended.extend_from_slice(&archive);
        let error = read_closed_crate(&appended, "toy-1.0.0")
            .err()
            .unwrap_or_default();
        assert!(error.contains("trailing gzip bytes"), "{error}");
        let mut hidden = raw.clone();
        hidden.extend_from_slice(&raw);
        let error = read_closed_crate(&gzip(&hidden)?, "toy-1.0.0")
            .err()
            .unwrap_or_default();
        assert!(error.contains("nonzero tar trailer"), "{error}");
        let error = read_closed_crate(&gzip(&raw[..raw.len() - 512])?, "toy-1.0.0")
            .err()
            .unwrap_or_default();
        assert!(error.contains("incomplete/nonzero tar trailer"), "{error}");
        assert_eq!(
            read_closed_crate(&archive, "toy-1.0.0")?.inventory_sha256,
            captured.inventory_sha256
        );
        Ok(())
    }

    #[test]
    fn retained_crate_limits_and_native_path_aliases_refuse() -> Result<(), String> {
        let raw = tar(&[("toy-1.0.0/src/lib.rs", b"payload", b'0')])?;
        let archive = gzip(&raw)?;
        for (bounds, expected) in [
            ([archive.len() - 1, 4096, 4096, 2], "archive bound"),
            ([4096, raw.len() - 1, 4096, 2], "unpacked bound"),
            ([4096, 4096, 6, 2], "member exceeds its bound"),
            ([4096, 4096, 4096, 0], "too many entries"),
        ] {
            let error = read_with_limits(&archive, "toy-1.0.0", bounds)
                .err()
                .unwrap_or_default();
            assert!(error.contains(expected), "{error}");
        }
        for name in [
            "../escape",
            "/absolute",
            "src/./lib.rs",
            "src//lib.rs",
            "src\\lib.rs",
            "C:/path/to/file",
            "src/line\n.rs",
        ] {
            assert!(!safe_path(name), "{name:?}");
            // Write the header bytes directly so the builder cannot first
            // normalize or reject the path being tested.
            let path = format!("toy-1.0.0/{name}");
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o644);
            header.set_size(7);
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_cksum();
            let mut encoded = tar::Builder::new(Vec::new());
            encoded
                .append(&header, b"payload".as_slice())
                .map_err(|error| error.to_string())?;
            let raw = encoded.into_inner().map_err(|error| error.to_string())?;
            let error = read_closed_crate(&gzip(&raw)?, "toy-1.0.0")
                .err()
                .unwrap_or_default();
            assert!(error.contains("unsafe path"), "{name:?}: {error}");
        }
        assert!(safe_path("src/lib.rs"));
        assert_eq!(
            read_closed_crate(&archive, "toy-1.0.0")?.members["src/lib.rs"],
            b"payload"
        );
        Ok(())
    }
}
