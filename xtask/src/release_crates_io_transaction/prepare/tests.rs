use super::*;
use crate::publish_rehearsal::roster::test_fixture::Fixture;
use std::io::{Read, Write};

fn captured(fixture: &Fixture) -> Result<PreparationReceipt, String> {
    prepare(
        roster::capture(&fixture.source, &fixture.stage)?,
        &fixture.packages,
        b"ship bytes",
        b"stable decision bytes",
    )
}

fn framed_parts(payload: &[u8]) -> Result<(serde_json::Value, &[u8]), String> {
    let length: [u8; 4] = payload
        .get(..4)
        .ok_or("missing metadata length")?
        .try_into()
        .map_err(|error| format!("metadata length: {error}"))?;
    let end = 4 + u32::from_le_bytes(length) as usize;
    let metadata = serde_json::from_slice(payload.get(4..end).ok_or("short metadata")?)
        .map_err(|error| format!("wire metadata: {error}"))?;
    let length: [u8; 4] = payload
        .get(end..end + 4)
        .ok_or("missing archive length")?
        .try_into()
        .map_err(|error| format!("archive length: {error}"))?;
    let archive = payload.get(end + 4..).ok_or("short archive")?;
    if archive.len() != u32::from_le_bytes(length) as usize {
        return Err("wire archive length differs from its exact remaining bytes".into());
    }
    Ok((metadata, archive))
}

#[test]
fn actual_retained_packages_drive_roster_metadata_and_exact_wire_bytes() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let receipt = captured(&fixture)?;
    assert_eq!(
        receipt
            .request
            .packages
            .iter()
            .map(|node| node.name.as_str())
            .collect::<Vec<_>>(),
        ["protocol-wire", "release-demo"]
    );
    assert_eq!(
        receipt.request.ship_packet_sha256,
        sha256_hex(b"ship bytes")
    );
    assert_eq!(
        receipt.request.stable_decision_sha256,
        sha256_hex(b"stable decision bytes")
    );
    assert_eq!(receipt.request.packages[1].requires, ["protocol-wire"]);
    for node in &receipt.request.packages {
        let file = fixture
            .packages
            .join(format!("{}-{}.crate", node.name, node.version));
        let bytes = std::fs::read(&file).map_err(|error| error.to_string())?;
        let capture = super::super::custody::capture(&receipt.request, node, &bytes)?;
        let (metadata, archive) = framed_parts(capture.payload())?;
        assert_eq!(
            archive, bytes,
            "upload must retain the original compressed archive"
        );
        assert_eq!(metadata["name"], node.name);
        assert_eq!(metadata["vers"], node.version);
        assert_eq!(capture.custody.crate_sha256, sha256_hex(archive));
        assert_eq!(
            capture.custody.payload_sha256,
            sha256_hex(capture.payload())
        );
        if node.name == "release-demo" {
            assert_eq!(metadata["readme"], "Retained fixture public bytes.\n");
            let dependencies = metadata["deps"].as_array().ok_or("deps is not an array")?;
            assert_eq!(dependencies.len(), 2);
            for dependency in dependencies {
                assert_eq!(dependency["name"], "protocol-wire");
                assert_eq!(dependency["explicit_name_in_toml"], "wire_api");
                assert_eq!(dependency["version_req"], "=0.7.3");
            }
            assert_eq!(dependencies[0]["kind"], "normal");
            assert_eq!(dependencies[0]["features"], serde_json::json!([]));
            assert_eq!(dependencies[0]["default_features"], false);
            assert_eq!(dependencies[1]["kind"], "dev");
            assert_eq!(
                dependencies[1]["features"],
                serde_json::json!(["test-fixtures"])
            );
            assert_eq!(dependencies[1]["default_features"], true);
        }
        // A changed retained pathname cannot mutate an already captured payload.
        std::fs::write(&file, b"changed after capture").map_err(|error| error.to_string())?;
        assert_eq!(framed_parts(capture.payload())?.1, bytes);
        let error = captured(&fixture).err().unwrap_or_default();
        assert!(error.contains("retained crate gzip"), "{error}");
        std::fs::write(file, bytes).map_err(|error| error.to_string())?;
    }
    assert_eq!(captured(&fixture)?.request, receipt.request);
    Ok(())
}

#[test]
fn retained_directory_missing_extra_and_symlink_inputs_do_not_prepare() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let original = captured(&fixture)?.request;
    let file = fixture.packages.join("protocol-wire-0.7.3.crate");
    let bytes = std::fs::read(&file).map_err(|error| error.to_string())?;
    std::fs::remove_file(&file).map_err(|error| error.to_string())?;
    assert!(
        captured(&fixture)
            .err()
            .unwrap_or_default()
            .contains("missing")
    );
    std::fs::write(&file, &bytes).map_err(|error| error.to_string())?;
    let extra = fixture.packages.join("unselected-9.9.9.crate");
    std::fs::write(&extra, b"extra").map_err(|error| error.to_string())?;
    assert!(
        captured(&fixture)
            .err()
            .unwrap_or_default()
            .contains("extra")
    );
    std::fs::remove_file(extra).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        std::fs::remove_file(&file).map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(
            fixture
                .stage
                .join("target/package/protocol-wire-0.7.3.crate"),
            &file,
        )
        .map_err(|error| error.to_string())?;
        assert!(
            captured(&fixture)
                .err()
                .unwrap_or_default()
                .contains("non-regular")
        );
        std::fs::remove_file(&file).map_err(|error| error.to_string())?;
        std::fs::write(&file, &bytes).map_err(|error| error.to_string())?;
    }
    assert_eq!(captured(&fixture)?.request, original);
    Ok(())
}

fn rewrite_archive(bytes: &[u8], path: &str, replacement: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut original = tar::Archive::new(decoder);
    let mut output = tar::Builder::new(Vec::new());
    let mut replaced = false;
    for entry in original.entries().map_err(|error| error.to_string())? {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .path()
            .map_err(|error| error.to_string())?
            .into_owned();
        let mut body = Vec::new();
        entry
            .read_to_end(&mut body)
            .map_err(|error| error.to_string())?;
        if name.ends_with(path) {
            body = replacement.to_vec();
            replaced = true;
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        output
            .append_data(&mut header, name, body.as_slice())
            .map_err(|error| error.to_string())?;
    }
    if !replaced {
        return Err("archive control did not replace its intended member".into());
    }
    let tar = output.into_inner().map_err(|error| error.to_string())?;
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(&tar).map_err(|error| error.to_string())?;
    gzip.finish().map_err(|error| error.to_string())
}

#[test]
fn coherent_archive_edits_cannot_replace_manifest_version_edges_or_source() -> Result<(), String> {
    let fixture = Fixture::new()?;
    let original = captured(&fixture)?.request;
    let path = fixture.packages.join("release-demo-0.7.3.crate");
    let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
    let closed = crate::source_package_contents::read_closed_crate(&bytes, "release-demo-0.7.3")?;
    let normalized = std::str::from_utf8(
        closed
            .members
            .get("Cargo.toml")
            .ok_or("normalized manifest")?,
    )
    .map_err(|error| error.to_string())?;
    let wrong_version = normalized.replacen("version = \"0.7.3\"", "version = \"0.7.4\"", 1);
    assert_ne!(
        wrong_version, normalized,
        "version control must change the normalized manifest"
    );
    let wrong_edge = normalized.replace("=0.7.3", "^0.7.3");
    assert_ne!(
        wrong_edge, normalized,
        "dependency control must change both exact requirements"
    );
    let wrong_vcs = format!(
        "{{\"git\":{{\"sha1\":\"{}\"}},\"path_in_vcs\":\"apps/demo\"}}",
        "9".repeat(40)
    );
    for (member, changed, expected) in [
        (
            "Cargo.toml",
            wrong_version.as_bytes(),
            "another package name/version",
        ),
        ("Cargo.toml", wrong_edge.as_bytes(), "unconditional exact"),
        (
            "Cargo.toml.orig",
            b"[package]\nname='forged'\n".as_slice(),
            "original manifest",
        ),
        (
            ".cargo_vcs_info.json",
            wrong_vcs.as_bytes(),
            "another source commit",
        ),
    ] {
        std::fs::write(&path, rewrite_archive(&bytes, member, changed)?)
            .map_err(|error| error.to_string())?;
        let error = captured(&fixture).err().unwrap_or_default();
        assert!(error.contains(expected), "{member}: {error}");
    }
    std::fs::write(path, bytes).map_err(|error| error.to_string())?;
    assert_eq!(captured(&fixture)?.request, original);
    Ok(())
}
