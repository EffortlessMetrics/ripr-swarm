use super::*;
use crate::analysis::scip::generated::scip::{Metadata, Occurrence, ProtocolVersion, ToolInfo};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-scip-{label}-{stamp}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn write_minimal_fixture_with_project_root(
    root: &Path,
    project_root_relative: &str,
    create_sources: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let source = "pub fn hello() -> &'static str { \"héllo\" }\n";
    let source_digest = hex_sha256(source.as_bytes());
    if create_sources {
        let project_dir = root.join(project_root_relative).join("src");
        std::fs::create_dir_all(&project_dir).map_err(|error| error.to_string())?;
        std::fs::write(project_dir.join("lib.rs"), source).map_err(|error| error.to_string())?;
    }
    let index = Index {
        metadata: Some(Metadata {
            version: ProtocolVersion::UnspecifiedProtocolVersion as i32,
            tool_info: Some(ToolInfo {
                name: "fixture-scip".to_string(),
                version: "0.0.1".to_string(),
                arguments: Vec::new(),
            }),
            project_root: "file:///fixture/".to_string(),
            text_document_encoding: TextEncoding::Utf8 as i32,
        }),
        documents: vec![Document {
            relative_path: "src/lib.rs".to_string(),
            occurrences: vec![Occurrence {
                symbol: "scip-test hello#".to_string(),
                range: vec![0, 3, 0, 8],
                ..Occurrence::default()
            }],
            ..Document::default()
        }],
        ..Index::default()
    };
    let index_bytes = index.encode_to_vec();
    let index_path = root.join("index.scip");
    std::fs::write(&index_path, &index_bytes).map_err(|error| error.to_string())?;
    let manifest = serde_json::json!({
        "schema_version": "ripr-scip-admission-manifest-v1",
        "index_sha256": hex_sha256(&index_bytes),
        "producer": { "name": "fixture-scip", "version": "0.0.1" },
        "project_root_relative": project_root_relative,
        "toolchain_fingerprint": "stable-fixture",
        "source_files": [
            { "relative_path": "src/lib.rs", "source_sha256": source_digest }
        ]
    });
    let manifest_path = root.join("manifest.json");
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|error| error.to_string())?;
    Ok((index_path, manifest_path))
}

fn write_minimal_fixture(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    write_minimal_fixture_with_project_root(root, "crate", true)
}

#[test]
fn admits_matching_index_with_stable_portable_identity() -> Result<(), String> {
    let temp = temp_dir("admit")?;
    let (index, manifest) = write_minimal_fixture(&temp)?;
    let first = admit_scip_index(&temp, &index, &manifest).map_err(|error| error.reason())?;
    let second = admit_scip_index(&temp, &index, &manifest).map_err(|error| error.reason())?;
    if first.portable_identity != second.portable_identity {
        return Err("portable identity changed across identical admission".to_string());
    }
    if first.symbol_count != 1 {
        return Err(format!("expected one symbol, got {}", first.symbol_count));
    }
    Ok(())
}

#[test]
fn rejects_source_swapped_manifest() -> Result<(), String> {
    let temp = temp_dir("reject-src")?;
    let (index, manifest) = write_minimal_fixture(&temp)?;
    std::fs::write(
        temp.join("crate/src/lib.rs"),
        "pub fn hello() -> i32 { 1 }\n",
    )
    .map_err(|error| error.to_string())?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected source digest mismatch".to_string())?;
    if !matches!(error, ScipAdmissionError::SourceDigestMismatch { .. }) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[test]
fn admits_repeated_symbol_references_and_three_element_ranges() -> Result<(), String> {
    let temp = temp_dir("repeat-ref")?;
    let src_dir = temp.join("crate/src");
    std::fs::create_dir_all(&src_dir).map_err(|error| error.to_string())?;
    let source = "pub fn hello() -> i32 { hello() + 1 }\n";
    std::fs::write(src_dir.join("lib.rs"), source).map_err(|error| error.to_string())?;
    let source_digest = hex_sha256(source.as_bytes());
    let symbol = "scip-test hello#".to_string();
    let index = Index {
        metadata: Some(Metadata {
            version: ProtocolVersion::UnspecifiedProtocolVersion as i32,
            tool_info: Some(ToolInfo {
                name: "fixture-scip".to_string(),
                version: "0.0.1".to_string(),
                arguments: Vec::new(),
            }),
            project_root: "file:///fixture/".to_string(),
            text_document_encoding: TextEncoding::Utf8 as i32,
        }),
        documents: vec![Document {
            relative_path: "src/lib.rs".to_string(),
            occurrences: vec![
                Occurrence {
                    symbol: symbol.clone(),
                    range: vec![0, 3, 8],
                    ..Occurrence::default()
                },
                Occurrence {
                    symbol,
                    range: vec![0, 20, 25],
                    ..Occurrence::default()
                },
            ],
            ..Document::default()
        }],
        ..Index::default()
    };
    let index_bytes = index.encode_to_vec();
    let index_path = temp.join("index.scip");
    std::fs::write(&index_path, &index_bytes).map_err(|error| error.to_string())?;
    let manifest = serde_json::json!({
        "schema_version": "ripr-scip-admission-manifest-v1",
        "index_sha256": hex_sha256(&index_bytes),
        "producer": { "name": "fixture-scip", "version": "0.0.1" },
        "project_root_relative": "crate",
        "toolchain_fingerprint": "stable-fixture",
        "source_files": [
            { "relative_path": "src/lib.rs", "source_sha256": source_digest }
        ]
    });
    let manifest_path = temp.join("manifest.json");
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|error| error.to_string())?;
    let admitted =
        admit_scip_index(&temp, &index_path, &manifest_path).map_err(|error| error.reason())?;
    if admitted.symbol_count != 1 {
        return Err(format!(
            "expected one unique symbol, got {}",
            admitted.symbol_count
        ));
    }
    Ok(())
}

#[test]
fn rejects_modified_index_bytes() -> Result<(), String> {
    let temp = temp_dir("reject-idx")?;
    let (index, manifest) = write_minimal_fixture(&temp)?;
    std::fs::write(&index, b"tampered").map_err(|error| error.to_string())?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected index digest mismatch".to_string())?;
    if !matches!(error, ScipAdmissionError::IndexDigestMismatch) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[test]
fn rejects_unbound_index_document_without_manifest_source() -> Result<(), String> {
    let temp = temp_dir("unbound-doc")?;
    let (index, manifest) = write_minimal_fixture(&temp)?;
    let mut manifest_value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    manifest_value["source_files"] = serde_json::json!([]);
    std::fs::write(&manifest, manifest_value.to_string()).map_err(|e| e.to_string())?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected unbound index document".to_string())?;
    if !matches!(error, ScipAdmissionError::UnboundIndexDocument { .. }) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[test]
fn rejects_absolute_project_root_relative() -> Result<(), String> {
    let temp = temp_dir("abs-root")?;
    let (index, manifest) = write_minimal_fixture_with_project_root(&temp, "/etc", false)?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected project root escape".to_string())?;
    if !matches!(error, ScipAdmissionError::ProjectRootEscape) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[test]
fn rejects_parent_traversal_in_project_root_relative() -> Result<(), String> {
    let temp = temp_dir("dotdot-root")?;
    let (index, manifest) = write_minimal_fixture_with_project_root(&temp, "../outside", false)?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected project root escape".to_string())?;
    if !matches!(error, ScipAdmissionError::ProjectRootEscape) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_symlink_project_root_that_escapes_workspace() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let temp = temp_dir("symlink-root")?;
    let outside = temp_dir("outside")?;
    std::fs::create_dir_all(outside.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(outside.join("src/lib.rs"), "pub fn hello() {}\n")
        .map_err(|error| error.to_string())?;
    symlink(&outside, temp.join("escape_link")).map_err(|error| error.to_string())?;
    let (index, manifest) = write_minimal_fixture_with_project_root(&temp, "escape_link", true)?;
    let error = admit_scip_index(&temp, &index, &manifest)
        .err()
        .ok_or_else(|| "expected project root escape via symlink".to_string())?;
    if !matches!(error, ScipAdmissionError::ProjectRootEscape) {
        return Err(format!("unexpected error: {}", error.reason()));
    }
    Ok(())
}

#[test]
fn portable_identity_binds_source_digests_and_producer() -> Result<(), String> {
    let manifest = |digest: &str, producer: &str| ScipAdmissionManifest {
        schema_version: "ripr-scip-admission-manifest-v1".to_string(),
        index_sha256: "i".to_string(),
        toolchain_fingerprint: "t".to_string(),
        project_root_relative: ".".to_string(),
        producer: ScipProducerManifest {
            name: producer.to_string(),
            version: "1".to_string(),
        },
        source_files: vec![ScipSourceFileManifest {
            relative_path: "src/lib.rs".to_string(),
            source_sha256: digest.to_string(),
        }],
    };
    let symbols = BTreeSet::from(["s".to_string()]);
    let id = |m: &ScipAdmissionManifest| portable_fact_identity(m, &symbols, 1, 1);
    let base = id(&manifest("a", "p"));
    if base != id(&manifest("a", "p")) {
        return Err("identity must be deterministic".to_string());
    }
    if base == id(&manifest("b", "p")) {
        return Err("different source digests shared an identity".to_string());
    }
    if base == id(&manifest("a", "q")) {
        return Err("different producers shared an identity".to_string());
    }
    Ok(())
}
