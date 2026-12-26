use super::*;
use std::io::Write;
use zip::{System, ZipWriter, write::SimpleFileOptions};

fn fixture(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    // Match the descriptor-bearing shape emitted by Actions artifact upload,
    // without using a registry, network or local extraction directory.
    let mut writer = ZipWriter::new_stream(Vec::new());
    for (name, body) in files {
        writer
            .start_file(
                *name,
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .system(System::Unix)
                    .unix_permissions(0o644),
            )
            .map_err(|error| error.to_string())?;
        writer.write_all(body).map_err(|error| error.to_string())?;
    }
    writer
        .finish()
        .map(|stream| stream.into_inner())
        .map_err(|error| error.to_string())
}

fn rename(bytes: &[u8], old: &[u8], new: &[u8], count: usize) -> Result<Vec<u8>, String> {
    if old.len() != new.len() {
        return Err("fixture replacement must retain encoded lengths".into());
    }
    let positions = bytes
        .windows(old.len())
        .enumerate()
        .filter_map(|(at, value)| (value == old).then_some(at))
        .collect::<Vec<_>>();
    assert_eq!(positions.len(), count, "fixture replacement premise");
    let mut changed = bytes.to_vec();
    for at in positions {
        changed[at..at + new.len()].copy_from_slice(new);
    }
    assert_ne!(changed, bytes);
    Ok(changed)
}

#[test]
fn retained_artifact_captures_public_and_control_bytes_without_filtering() -> Result<(), String> {
    let bytes = fixture(&[
        ("a.bin", b"public\0\xff"),
        ("checks/receipt.json", b"{\"result\":\"fixture\"}"),
        ("manifest.json", b"{}"),
    ])?;
    assert_eq!(u16_at(&bytes, 6)? & 8, 8, "streaming descriptor premise");
    let captured = read(&bytes)?;
    assert_eq!(captured.len(), 3);
    assert_eq!(captured["a.bin"], b"public\0\xff");
    assert_eq!(captured["checks/receipt.json"], b"{\"result\":\"fixture\"}");
    assert_eq!(captured["manifest.json"], b"{}");
    // No role is assigned by this parser: the complete authenticated catalog
    // must subsequently distinguish public subjects from retained controls.
    Ok(())
}

#[test]
fn retained_artifact_rejects_hidden_duplicate_and_disagreeing_entries() -> Result<(), String> {
    let original = fixture(&[("a.bin", b"one"), ("b.bin", b"two")])?;
    assert_eq!(read(&original)?.len(), 2);
    let duplicate = rename(&original, b"b.bin", b"a.bin", 2)?;
    let error = read(&duplicate).err().unwrap_or_default();
    assert!(error.contains("duplicate"), "{error}");

    let mut disagreement = original.clone();
    let local_name = disagreement
        .windows(5)
        .position(|value| value == b"b.bin")
        .ok_or("fixture has no second local name")?;
    disagreement[local_name..local_name + 5].copy_from_slice(b"c.bin");
    let error = read(&disagreement).err().unwrap_or_default();
    assert!(error.contains("header disagreement"), "{error}");

    // Remove only the second central entry. Its local header/data/descriptor
    // still exist. An indexed-only reader now sees a coherent one-file ZIP.
    let (central, _) = footer(&original, MEMBERS)?;
    let first_length = 46
        + usize::from(u16_at(&original, central + 28)?)
        + usize::from(u16_at(&original, central + 30)?)
        + usize::from(u16_at(&original, central + 32)?);
    let footer_at = original.len() - 22;
    let mut hidden = original[..central + first_length].to_vec();
    hidden.extend_from_slice(&original[footer_at..]);
    let end = hidden.len() - 22;
    hidden[end + 8..end + 10].copy_from_slice(&1_u16.to_le_bytes());
    hidden[end + 10..end + 12].copy_from_slice(&1_u16.to_le_bytes());
    hidden[end + 12..end + 16].copy_from_slice(&(first_length as u32).to_le_bytes());
    let indexed = ZipArchive::new(Cursor::new(&hidden)).map_err(|e| e.to_string())?;
    assert_eq!(
        indexed.len(),
        1,
        "hidden-entry fixture must evade indexed inventory"
    );
    // The library's header check scans for unlisted local headers in the
    // locked zip release, so `read` stops there. The parser's own byte
    // coverage requirement is exercised directly below, independent of it.
    let error = read(&hidden)
        .err()
        .ok_or("the library must refuse the unlisted local header")?;
    assert_eq!(
        error,
        "retained artifact header disagreement: invalid Zip archive: header inconsistency detected: local file header missing from central directory"
    );
    // Listed ranges: the first entry is its local header, data and descriptor;
    // the second ends where the inventory starts.
    let second_local = local_name - 30;
    let first = (0, second_local);
    let second = (second_local, central);
    assert_eq!(
        refuse_unlisted_local_bytes(&mut [first, second], central),
        Ok::<(), String>(())
    );
    assert_eq!(
        refuse_unlisted_local_bytes(&mut [second, first], central),
        Ok::<(), String>(()),
        "inventory order need not be byte order"
    );
    assert_eq!(
        refuse_unlisted_local_bytes(&mut [first], central),
        Err("retained artifact contains unlisted local bytes before its inventory".into())
    );
    for mut ranges in [
        [(0, second_local - 1), second],
        [(1, second_local), second],
        [first, (second_local + 1, central)],
        [(second_local, second_local), second],
    ] {
        assert_eq!(
            refuse_unlisted_local_bytes(&mut ranges, central),
            Err("retained artifact contains unlisted or overlapping local bytes".into()),
            "{ranges:?}"
        );
    }
    assert_eq!(read(&original)?.len(), 2);
    Ok(())
}

#[test]
fn retained_artifact_refuses_surplus_central_records_omitted_from_the_count() -> Result<(), String>
{
    let original = fixture(&[("a.bin", b"retained")])?;
    assert_eq!(read(&original)?["a.bin"], b"retained");
    let (central, count) = footer(&original, MEMBERS)?;
    assert_eq!(count, 1);
    let footer_at = original.len() - 22;
    let extra = rename(&original[central..footer_at], b"a.bin", b"b.bin", 1)?;
    let mut surplus = original[..footer_at].to_vec();
    surplus.extend_from_slice(&extra);
    surplus.extend_from_slice(&original[footer_at..]);
    let new_footer = surplus.len() - 22;
    let central_length = u32_at(&original, footer_at + 12)?
        .checked_add(u32::try_from(extra.len()).map_err(|_error| "fixture central length")?)
        .ok_or("fixture central length overflow")?;
    surplus[new_footer + 12..new_footer + 16].copy_from_slice(&central_length.to_le_bytes());
    assert_eq!(&surplus[..central], &original[..central]);
    assert_eq!(u16_at(&surplus, new_footer + 10)?, 1);

    // The complete region has two headers, while the indexed reader stops
    // at the unchanged count and validates only the first ordinary entry.
    let mut indexed = ZipArchive::new(Cursor::new(&surplus)).map_err(|e| e.to_string())?;
    assert_eq!(indexed.len(), 1, "surplus-central fixture premise");
    indexed
        .validate_header_consistency()
        .map_err(|e| e.to_string())?;
    assert!(read(&surplus).is_err_and(|error| {
        error == "retained artifact central inventory contains unlisted bytes"
    }));
    assert_eq!(read(&original)?["a.bin"], b"retained");
    Ok(())
}

#[test]
fn retained_artifact_refuses_aliases_nonregular_members_and_bounds() -> Result<(), String> {
    let original = fixture(&[("safe.bin", b"payload")])?;
    assert_eq!(read(&original)?["safe.bin"], b"payload");
    let unsafe_path = rename(&original, b"safe.bin", b"../x.bin", 2)?;
    assert!(
        read(&unsafe_path)
            .err()
            .unwrap_or_default()
            .contains("unsafe")
    );
    let alias = fixture(&[("a.bin", b"one"), ("A.bin", b"two")])?;
    assert!(read(&alias).err().unwrap_or_default().contains("aliased"));
    let collision = fixture(&[("dir", b"file"), ("dir/a.bin", b"child")])?;
    assert!(
        read(&collision)
            .err()
            .unwrap_or_default()
            .contains("collision")
    );

    let (central, _) = footer(&original, MEMBERS)?;
    let mut symlink = original.clone();
    symlink[central + 38..central + 42].copy_from_slice(&(0o120_777_u32 << 16).to_le_bytes());
    assert!(
        read(&symlink)
            .err()
            .unwrap_or_default()
            .contains("non-regular")
    );
    let mut changed_descriptor = original.clone();
    changed_descriptor[central - 12] ^= 1;
    assert!(
        read(&changed_descriptor)
            .err()
            .unwrap_or_default()
            .contains("descriptor")
    );

    for (limits, expected) in [
        ([original.len() - 1, 4096, 4096, 2], "compressed byte bound"),
        ([4096, 6, 4096, 2], "complete unpacked byte bound"),
        ([4096, 4096, 6, 2], "member byte bound"),
        ([4096, 4096, 4096, 0], "ZIP inventory"),
    ] {
        let error = read_with_limits(&original, limits)
            .err()
            .unwrap_or_default();
        assert!(error.contains(expected), "{error}");
    }
    let mut trailing = original.clone();
    trailing.push(0);
    assert!(read(&trailing).is_err_and(|error| {
        error == "retained artifact has an unsupported, oversized or incomplete ZIP inventory"
    }));
    assert_eq!(read(&original)?["safe.bin"], b"payload");
    Ok(())
}

fn fixed_zip(local_zip64: bool) -> Result<Vec<u8>, String> {
    // Deterministic Python ZipInfo("a.bin", 1980-01-01), Unix 0100644,
    // Stored "payload"; only force_zip64 differs. The negative has a normal
    // EOCD and no central ZIP64 extra, so footer-only rejection is insufficient.
    let hex = if local_zip64 {
        "504b03042d000000000000002100156a2c42ffffffffffffffff05001400612e62696e01001000070000000000000007000000000000007061796c6f6164504b01022d032d000000000000002100156a2c420700000007000000050000000000000000000000a48100000000612e62696e504b05060000000001000100330000003e0000000000"
    } else {
        "504b030414000000000000002100156a2c42070000000700000005000000612e62696e7061796c6f6164504b0102140314000000000000002100156a2c420700000007000000050000000000000000000000a48100000000612e62696e504b05060000000001000100330000002a0000000000"
    };
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return Err("odd-length hex fixture".to_string());
    }
    pairs
        .iter()
        .map(|pair| {
            let pair = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
            u8::from_str_radix(pair, 16).map_err(|error| error.to_string())
        })
        .collect()
}

#[test]
fn retained_artifact_rejects_local_zip64_with_an_ordinary_footer() -> Result<(), String> {
    let ordinary = fixed_zip(false)?;
    assert_eq!(ordinary.len(), 115);
    assert_eq!(read(&ordinary)?["a.bin"], b"payload");
    let zip64 = fixed_zip(true)?;
    assert_eq!(zip64.len(), 135);
    assert_eq!(
        crate::blind_journey::sha256_hex(&zip64),
        "908cc6cf32227c85d7d4e8d949d902327bfedc77f7b110639d33caec68c01bce"
    );
    let (central, count) = footer(&zip64, MEMBERS)?;
    assert_eq!((central, count), (62, 1));
    assert_eq!(u32_at(&zip64, 18)?, u32::MAX);
    assert_eq!(u32_at(&zip64, 22)?, u32::MAX);
    assert_eq!(u16_at(&zip64, 28)?, 20);
    assert_eq!(u16_at(&zip64, 35)?, 0x0001);
    assert_eq!(u16_at(&zip64, central + 30)?, 0);
    let mut indexed = ZipArchive::new(Cursor::new(&zip64)).map_err(|error| error.to_string())?;
    assert_eq!(indexed.len(), 1);
    indexed
        .validate_header_consistency()
        .map_err(|error| error.to_string())?;
    let error = read(&zip64)
        .err()
        .ok_or("normalized ZIP64 local metadata bypassed the closed format")?;
    assert_eq!(error, "retained artifact ZIP64 entries are unsupported");
    assert_eq!(read(&ordinary)?["a.bin"], b"payload");
    Ok(())
}

#[test]
fn retained_artifact_rejects_zip64_sentinels_and_extra_tags_on_both_headers() -> Result<(), String>
{
    let ordinary = fixed_zip(false)?;
    let (central_at, _) = footer(&ordinary, MEMBERS)?;
    let local = ordinary[..35].to_vec();
    let central = ordinary[central_at..ordinary.len() - 22].to_vec();
    reject_zip64_entry(&local, &central)?;
    for (in_local, at, width) in [
        (true, 18, 4),
        (true, 22, 4),
        (false, 20, 4),
        (false, 24, 4),
        (false, 42, 4),
        (false, 34, 2),
    ] {
        let mut left = local.clone();
        let mut right = central.clone();
        let header = if in_local { &mut left } else { &mut right };
        header[at..at + width].fill(0xff);
        assert_eq!(
            reject_zip64_entry(&left, &right),
            Err("retained artifact ZIP64 entries are unsupported".into())
        );
    }
    for in_local in [true, false] {
        let mut left = local.clone();
        let mut right = central.clone();
        let (header, extra_at) = if in_local {
            (&mut left, 28)
        } else {
            (&mut right, 30)
        };
        header[extra_at..extra_at + 2].copy_from_slice(&20_u16.to_le_bytes());
        // No sentinel is present: the raw extra tag independently identifies ZIP64.
        header.extend_from_slice(&[1, 0, 16, 0]);
        header.extend_from_slice(&7_u64.to_le_bytes());
        header.extend_from_slice(&7_u64.to_le_bytes());
        assert_eq!(
            reject_zip64_entry(&left, &right),
            Err("retained artifact ZIP64 entries are unsupported".into())
        );
    }
    reject_zip64_extra(&[2, 0, 0, 0])?;
    assert_eq!(
        reject_zip64_extra(&[2, 0, 5, 0, 0]),
        Err("retained artifact extra-field length is truncated".into())
    );
    reject_zip64_entry(&local, &central)?;
    Ok(())
}

#[test]
fn retained_artifact_rejects_nonzero_member_disk_with_an_ordinary_footer() -> Result<(), String> {
    let ordinary = fixed_zip(false)?;
    assert_eq!(read(&ordinary)?["a.bin"], b"payload");
    let (central, count) = footer(&ordinary, MEMBERS)?;
    assert_eq!((central, count), (42, 1));
    let mut other_disk = ordinary.clone();
    other_disk[central + 34..central + 36].copy_from_slice(&1_u16.to_le_bytes());
    assert_ne!(other_disk, ordinary);
    assert_eq!(footer(&other_disk, MEMBERS)?, (central, count));
    let mut indexed =
        ZipArchive::new(Cursor::new(&other_disk)).map_err(|error| error.to_string())?;
    assert_eq!(indexed.len(), 1);
    indexed
        .validate_header_consistency()
        .map_err(|error| error.to_string())?;
    let error = read(&other_disk)
        .err()
        .ok_or("foreign member disk bypassed the closed single-disk format")?;
    assert_eq!(
        error,
        "retained artifact multi-disk entries are unsupported"
    );
    assert_eq!(read(&ordinary)?["a.bin"], b"payload");
    Ok(())
}
