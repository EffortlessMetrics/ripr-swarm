#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use crate::analysis::language::typescript::bun_bridge::shadow::{
    ResolvedBunBridgeInput, configured_preview_project, registered_edge_evidence_line,
    registered_edge_for_resolved_hint,
};
use crate::analysis::language::typescript::bun_bridge::{
    BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE, BUN_MARKDOWN_RESIZABLE_BRIDGE_PROFILE,
    TypeScriptBunBridgeConfidence, TypeScriptBunBridgeProfile, bun_bridge_hint_for_profile,
    collect_profile_bun_array_buffer_facts, extract_tests,
};
use crate::provider_contract::{EdgeCurrentnessV1, EdgeProducerBasisV1};
use std::path::Path;

const BLOB: &str = r#"
test("shared and resizable inputs", async () => {
  const shared = new SharedArrayBuffer(4);
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  const view = new Uint8Array(growable);
  const blob = new Blob([view, new Uint8Array(shared)]);
  const copied = new Uint8Array(await blob.arrayBuffer());
  expect([...copied]).toEqual([0, 0, 0, 0]);
});
"#;
const MARKDOWN: &str = r#"
test("resizable input", () => {
  const growable = new ArrayBuffer(16, { maxByteLength: 32 });
  const html = Bun.markdown(growable);
  expect(html).toBe("<p>hello</p>");
});
"#;
const MENTION: &str = r#"
test("mentions growth", () => {
  const growable = new ArrayBuffer(4, { maxByteLength: 8 });
  expect(growable.byteLength).toBe(4);
});
"#;

fn edge_line_for_text(
    profile: TypeScriptBunBridgeProfile,
    text: &str,
    line: usize,
    boundary_line: &str,
) -> Result<String, String> {
    let tests = extract_tests(Path::new(profile.ts_test_file), text);
    let facts = collect_profile_bun_array_buffer_facts(&tests, profile);
    let hint =
        bun_bridge_hint_for_profile(&facts, profile).ok_or_else(|| "missing hint".to_string())?;
    let edge = registered_edge_for_resolved_hint(ResolvedBunBridgeInput {
        hint,
        facts,
        line,
        rust_path: Path::new(profile.rust_file),
        rust_line_text: boundary_line,
        external_path: Path::new(profile.ts_test_file),
        external_source_text: text,
        project: &configured_preview_project(),
        currentness: EdgeCurrentnessV1::PartialFacts,
    })
    .map_err(|error| format!("{error:?}"))?;
    registered_edge_evidence_line(&edge).map_err(|error| format!("{error:?}"))
}

#[test]
fn known_good_blob_projects_ts_discriminated() -> Result<(), String> {
    let line = edge_line_for_text(
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        BLOB,
        42,
        "if array_buffer.shared || array_buffer.resizable {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_discriminated");
    Ok(())
}

#[test]
fn missing_resizable_and_shared_stay_separate_verdicts() -> Result<(), String> {
    let shared_only = BLOB.replace(
        "new ArrayBuffer(4, { maxByteLength: 8 })",
        "new ArrayBuffer(4)",
    );
    let line = edge_line_for_text(
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        &shared_only,
        42,
        "if array_buffer.shared || array_buffer.resizable {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_missing_resizable");
    let growable_only = BLOB.replace("new SharedArrayBuffer(4)", "new ArrayBuffer(4)");
    let line = edge_line_for_text(
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        &growable_only,
        42,
        "if array_buffer.shared || array_buffer.resizable {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_missing_shared");
    Ok(())
}

#[test]
fn markdown_mention_bridge_unknown_and_missing_oracle_controls() -> Result<(), String> {
    let line = edge_line_for_text(
        BUN_MARKDOWN_RESIZABLE_BRIDGE_PROFILE,
        MARKDOWN,
        12,
        "if self.0.resizable && !self.0.shared {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_discriminated");
    let line = edge_line_for_text(
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        MENTION,
        42,
        "if array_buffer.shared || array_buffer.resizable {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_mention_not_observer");
    let tests = extract_tests(
        Path::new(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE.ts_test_file),
        BLOB,
    );
    let facts =
        collect_profile_bun_array_buffer_facts(&tests, BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE);
    let mut hint = bun_bridge_hint_for_profile(&facts, BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE)
        .ok_or_else(|| "hint".to_string())?;
    hint.confidence = TypeScriptBunBridgeConfidence::Unknown;
    let edge = registered_edge_for_resolved_hint(ResolvedBunBridgeInput {
        hint,
        facts,
        line: 42,
        rust_path: Path::new(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE.rust_file),
        rust_line_text: "if array_buffer.shared || array_buffer.resizable {",
        external_path: Path::new(BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE.ts_test_file),
        external_source_text: BLOB,
        project: &configured_preview_project(),
        currentness: EdgeCurrentnessV1::PartialFacts,
    })
    .map_err(|error| format!("{error:?}"))?;
    assert_eq!(edge.limitations[0].category, "bridge_unknown");
    assert!(matches!(
        edge.producer_basis,
        EdgeProducerBasisV1::UnsupportedManual
    ));
    let weak = BLOB.replace(
        "expect([...copied]).toEqual([0, 0, 0, 0]);",
        "expect(copied).toBeDefined();",
    );
    let line = edge_line_for_text(
        BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
        &weak,
        42,
        "if array_buffer.shared || array_buffer.resizable {",
    )?;
    let edge = parse_registered_edge(
        line.strip_prefix(super::super::shadow::REGISTERED_EDGE_EVIDENCE_PREFIX)
            .ok_or_else(|| "prefix".to_string())?,
    )?;
    assert_eq!(edge.limitations[0].category, "ts_missing_external_oracle");
    Ok(())
}
