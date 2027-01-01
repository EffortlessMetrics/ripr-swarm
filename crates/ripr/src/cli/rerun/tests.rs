#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{
    RerunSelector, ResolvedRerunScope, TargetedRerunCache, TargetedRerunGraphProvenance,
    TargetedRerunInputFingerprint, TargetedRerunMissingDiscriminator, TargetedRerunMovement,
    TargetedRerunPathDependencyGraph, TargetedRerunPathDependencyNeighbors,
    TargetedRerunRelatedTest, TargetedRerunReport, TargetedRerunSeam, TargetedRerunSelector,
    add_cache_stats, apply_before, cache_from, compare_selector_scoped_seams,
    entry_matches_selected_gap, graph_provenance_unavailable_fields, input_fingerprint_changes,
    normalize_changed_test, parity_mismatch_fields, parse_options, render_human,
    rerun_changed_test, rerun_gap, resolve_gap_records, route_from_gap_records, same_root,
    scopes_from_gap_records, seam_from, seam_matches_resolved_scope, write_text_file,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::classify_seam;
use crate::analysis::repair_route::{
    NewTestKind, NewTestProposalProvenance, NewTestTargetProposal, REPAIR_ROUTE_AUTHORITY_BOUNDARY,
    RepairRouteReadiness, RepairRouteState, RepairTargetSelection,
};
use crate::analysis::seam_cache::FileFactCacheStats;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
#[cfg(feature = "lang-typescript")]
use crate::analysis::targeted_typescript_findings_for_scope;
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence, TestTargetEvidence,
};
use crate::config::RiprConfig;
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState,
};
use crate::output::gap_decision_ledger::{GapAnchor, GapRecord};
#[cfg(feature = "lang-typescript")]
use crate::output::typescript_packet_projection::typescript_canonical_gap_id;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn gap_record(
    canonical_gap_id: &str,
    file: Option<&str>,
    owner: Option<&str>,
    verification_commands: &[&str],
    receipt_command: Option<&str>,
) -> GapRecord {
    GapRecord {
        canonical_gap_id: canonical_gap_id.to_string(),
        anchor: file.map(|file| GapAnchor {
            file: Some(file.to_string()),
            owner: owner.map(str::to_string),
            ..GapAnchor::default()
        }),
        verification_commands: verification_commands
            .iter()
            .map(|command| (*command).to_string())
            .collect(),
        receipt_command: receipt_command.map(str::to_string),
        ..GapRecord::default()
    }
}

fn gap_record_with_specs(
    canonical_gap_id: &str,
    file: Option<&str>,
    owner: Option<&str>,
    verification_commands: &[&str],
    receipt_command: Option<&str>,
    verify_spec: Option<crate::domain::CommandSpec>,
    receipt_spec: Option<crate::domain::CommandSpec>,
) -> GapRecord {
    let mut record = gap_record(
        canonical_gap_id,
        file,
        owner,
        verification_commands,
        receipt_command,
    );
    let specs = record.command_specs.get_or_insert_with(Default::default);
    specs.verify = verify_spec.into_iter().collect();
    specs.receipt = receipt_spec.into_iter().collect();
    record
}

#[test]
fn published_store_failures_cap_rows_and_fold_excess_into_dropped() {
    use crate::analysis::seam_cache::{FileFactCacheStats, FileFactStoreFailure};
    let mut stats = FileFactCacheStats::zero_work();
    stats.store_errors = 43;
    stats.store_failures_dropped = 3;
    stats.store_failures = (0..40)
        .map(|index| FileFactStoreFailure {
            path: PathBuf::from(format!("src/f{index}.rs")),
            stage: "write",
            error: "boom".to_string(),
        })
        .collect();
    let cache = cache_from(&stats, std::iter::empty());
    assert_eq!(cache.store_failures.len(), 32);
    assert_eq!(cache.store_failures_dropped, 11);
    assert_eq!(cache.store_errors, 43);
    assert_eq!(
        cache.store_failures.len() + cache.store_failures_dropped,
        cache.store_errors
    );
    // Raw stats are unchanged.
    assert_eq!(stats.store_failures.len(), 40);
    assert_eq!(stats.store_failures_dropped, 3);
}

#[cfg(feature = "lang-typescript")]
#[test]
fn canonical_gap_rerun_recomputes_typescript_scope() -> Result<(), String> {
    let root = unique_temp_root("ts-rerun")?;
    write_file(
        &root.join("src/discount.ts"),
        "export function applyDiscount(amount: number, discount: number) {\n  return amount - discount;\n}\n",
    )?;
    write_file(
        &root.join("tests/discount.test.ts"),
        "import { applyDiscount } from '../src/discount';\n\ntest('applies discount', () => {\n  expect(applyDiscount(10000, 100)).toBe(9900);\n});\n",
    )?;

    let config = RiprConfig::default();
    let findings = targeted_typescript_findings_for_scope(
        &root,
        &config,
        Path::new("src/discount.ts"),
        Some(2),
    )?;
    let finding = findings
        .first()
        .ok_or_else(|| "expected TypeScript finding from rerun scope".to_string())?;
    let canonical_gap_id = typescript_canonical_gap_id(&finding.id);
    let ledger_path = root.join("target/ripr/gaps.json");
    write_gap_ledger(
        &ledger_path,
        &root,
        &[
            LedgerRecord::new(&canonical_gap_id, "src/discount.ts", 2, "applyDiscount")
                .evidence_id(&finding.id)
                .verification_command("npm test -- tests/discount.test.ts"),
        ],
    )?;

    let report = rerun_gap(&root, &config, &canonical_gap_id, &ledger_path)?;
    let _ = std::fs::remove_dir_all(&root);
    if report.state != "current_state_only"
        || report.seams.len() != 1
        || report.seams[0].canonical_gap_id.as_deref() != Some(canonical_gap_id.as_str())
        || report.seams[0].file != "src/discount.ts"
    {
        return Err(format!(
            "TypeScript rerun did not select the anchored current seam: state={} seams={}",
            report.state,
            report.seams.len()
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rerun_covers_every_accepted_extension() -> Result<(), String> {
    for extension in ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"] {
        let root = unique_temp_root(&format!("ts-rerun-ext-{extension}"))?;
        let source = format!("src/discount.{extension}");
        // Type annotations only in TypeScript-family fixtures (.ts/.tsx/
        // .mts/.cts); JavaScript-family fixtures must be plain
        // ECMAScript or the control is unfaithful.
        let body = if matches!(extension, "ts" | "tsx" | "mts" | "cts") {
            "export function applyDiscount(amount: number, discount: number) {\n  return amount - discount;\n}\n"
        } else {
            "export function applyDiscount(amount, discount) {\n  return amount - discount;\n}\n"
        };
        write_file(&root.join(&source), body)?;
        let config = RiprConfig::default();
        let findings = crate::analysis::targeted_typescript_findings_for_scope(
            &root,
            &config,
            Path::new(&source),
            Some(2),
        )?;
        let finding = findings
            .first()
            .ok_or_else(|| format!("expected TypeScript finding for .{extension} scope"))?;
        let canonical_gap_id = typescript_canonical_gap_id(&finding.id);
        let ledger_path = root.join("target/ripr/gaps.json");
        write_gap_ledger(
            &ledger_path,
            &root,
            &[
                LedgerRecord::new(&canonical_gap_id, &source, 2, "applyDiscount")
                    .evidence_id(&finding.id),
            ],
        )?;
        let report = rerun_gap(&root, &config, &canonical_gap_id, &ledger_path)?;
        let _ = std::fs::remove_dir_all(&root);
        if report.seams.len() != 1
            || report.seams[0].canonical_gap_id.as_deref() != Some(canonical_gap_id.as_str())
        {
            return Err(format!(
                "TypeScript rerun did not select the anchored seam for .{extension}: state={} seams={}",
                report.state,
                report.seams.len()
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rerun_resolves_shifted_anchor_by_owner_with_disclosure() -> Result<(), String> {
    let root = unique_temp_root("ts-rerun-shifted")?;
    // The function moved to line 3 (comment inserted above), but the ledger
    // anchor still says line 2 — the stale anchor must not silently
    // mis-select, and must resolve by owner identity with disclosure.
    write_file(
        &root.join("src/discount.ts"),
        "export function other(amount: number) {\n  return amount + 1;\n}\nexport function applyDiscount(amount: number, discount: number) {\n  return amount - discount;\n}\n",
    )?;
    let config = RiprConfig::default();
    let findings = crate::analysis::targeted_typescript_findings_for_scope(
        &root,
        &config,
        Path::new("src/discount.ts"),
        None,
    )?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.rsplit("::").next() == Some("applyDiscount"))
        })
        .ok_or_else(|| "expected applyDiscount finding in shifted file".to_string())?;
    let canonical_gap_id = typescript_canonical_gap_id(&finding.id);
    let ledger_path = root.join("target/ripr/gaps.json");
    write_gap_ledger(
        &ledger_path,
        &root,
        &[
            LedgerRecord::new(&canonical_gap_id, "src/discount.ts", 2, "applyDiscount")
                .evidence_id("stale-evidence"),
        ],
    )?;
    let report = rerun_gap(&root, &config, &canonical_gap_id, &ledger_path)?;
    let _ = std::fs::remove_dir_all(&root);
    if report.seams.len() != 1
        || report.seams[0].canonical_gap_id.as_deref() != Some(canonical_gap_id.as_str())
    {
        return Err(format!(
            "shifted anchor did not resolve by owner: state={} seams={}",
            report.state,
            report.seams.len()
        ));
    }
    if !report
        .scope_limitations
        .iter()
        .any(|limitation| limitation.kind == "gap_scope_anchor_adjusted")
    {
        return Err(format!(
            "anchor adjustment was not disclosed: {} scope limitations",
            report.scope_limitations.len()
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rerun_fallback_uses_scope_owner_not_first_record() -> Result<(), String> {
    let root = unique_temp_root("ts-rerun-multi-owner")?;
    write_file(
        &root.join("src/multi.ts"),
        "export function alpha(amount: number) {\n  return amount + 1;\n}\nexport function beta(amount: number) {\n  return amount - 1;\n}\n",
    )?;
    let config = RiprConfig::default();
    let findings = crate::analysis::targeted_typescript_findings_for_scope(
        &root,
        &config,
        Path::new("src/multi.ts"),
        None,
    )?;
    let beta_finding = findings
        .iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.rsplit("::").next() == Some("beta"))
        })
        .ok_or_else(|| "expected beta finding".to_string())?;
    let beta_gap_id = typescript_canonical_gap_id(&beta_finding.id);
    // Two records for the same file: alpha's record first, beta's second
    // with a stale line. The fallback must resolve beta, not alpha.
    let ledger_path = root.join("target/ripr/gaps.json");
    write_gap_ledger(
        &ledger_path,
        &root,
        &[
            LedgerRecord::new(
                "gap:typescript:typescript_preview:aaaaaaaa",
                "src/multi.ts",
                1,
                "alpha",
            )
            .evidence_id("a"),
            LedgerRecord::new(&beta_gap_id, "src/multi.ts", 1, "beta").evidence_id("b"),
        ],
    )?;
    let report = rerun_gap(&root, &config, &beta_gap_id, &ledger_path)?;
    let _ = std::fs::remove_dir_all(&root);
    if report.seams.len() != 1
        || report.seams[0].canonical_gap_id.as_deref() != Some(beta_gap_id.as_str())
    {
        return Err(format!(
            "multi-owner fallback did not resolve the scope owner: state={} seams={:?}",
            report.state,
            report.seams.len()
        ));
    }
    let expected_owner = beta_finding
        .probe
        .owner
        .as_ref()
        .map(|owner| owner.0.clone())
        .ok_or_else(|| "beta finding has no owner identity".to_string())?;
    let selected_owner = &report.seams[0].owner;
    if *selected_owner != expected_owner {
        return Err(format!(
            "fallback resolved a different owner: expected {expected_owner}, got {selected_owner}"
        ));
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rerun_scope_rejects_root_escaping_anchors() -> Result<(), String> {
    let root = unique_temp_root("ts-rerun-escape")?;
    let config = RiprConfig::default();
    for escaping in [
        Path::new("../outside.ts"),
        Path::new("src/../../outside.ts"),
        Path::new("/etc/hostname"),
    ] {
        match crate::analysis::targeted_typescript_findings_for_scope(
            &root,
            &config,
            escaping,
            Some(1),
        ) {
            Err(message) if message.contains("escapes the workspace root") => {}
            other => {
                let _ = std::fs::remove_dir_all(&root);
                return Err(format!(
                    "escaping anchor {} was not rejected: {other:?}",
                    escaping.display()
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// RIPR-SPEC-0123: an unknown test node, an unparsed test path, and an
/// ambiguous owner are named limitations with no seams, so a `--json`
/// caller gets a parseable report instead of exit 2 with empty stdout.
#[test]
fn unresolved_changed_test_selectors_are_named_limitations() -> Result<(), String> {
    let root = unique_temp_root("rerun-changed-test-unresolved")?;
    write_file(
        &root.join("src/first.rs"),
        "pub fn same_name(amount: i32) -> i32 { if amount > 0 { amount } else { 0 } }
",
    )?;
    write_file(
        &root.join("src/second.rs"),
        "pub fn same_name(amount: i32) -> i32 { if amount >= 0 { amount } else { 0 } }
",
    )?;
    write_file(
        &root.join("tests/pricing.rs"),
        "#[test]\nfn same_name_case() { assert_eq!(same_name(1), 1); }\n",
    )?;
    let config = RiprConfig::default();
    let cases = [
        (
            "tests/pricing.rs",
            Some("missing_case"),
            "changed_test_unresolved",
            0,
        ),
        ("tests/absent.rs", None, "changed_test_unresolved", 0),
        ("tests/pricing.rs", None, "changed_test_owner_ambiguous", 1),
    ];
    let mut failures = Vec::new();
    let mut warm_hits = Vec::new();
    for (file, node, expected_kind, expected_selected) in cases {
        let report = rerun_changed_test(&root, &config, Path::new(file), node)?;
        let kind = report.limitation.as_ref().map(|limitation| limitation.kind);
        // The index ran before the selector failed, so the cache block
        // must report that work, not `not_run` with zeroed counters.
        let cache = &report.cache;
        if report.state != "limited"
            || kind != Some(expected_kind)
            || !report.seams.is_empty()
            || report.selector.selected_test_count != expected_selected
            || cache.reuse_state == "not_run"
            || cache.hits + cache.misses == 0
            || cache.input_fingerprint.is_none()
        {
            failures.push(format!(
                "{file} {node:?}: state={} kind={kind:?} seams={} selected={} cache={}/{} hits={} misses={} fingerprint={:?}",
                report.state,
                report.seams.len(),
                report.selector.selected_test_count,
                cache.reuse_state,
                cache.file_fact_status,
                cache.hits,
                cache.misses,
                cache.input_fingerprint
            ));
        }
        warm_hits.push(cache.hits);
    }
    // Later selectors reuse the file facts the first run stored.
    if warm_hits.last().is_none_or(|hits| *hits == 0) {
        failures.push(format!(
            "warm selector runs reused no file facts: {warm_hits:?}"
        ));
    }
    let _ = std::fs::remove_dir_all(&root);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rerun_without_current_seam_fails_closed() -> Result<(), String> {
    let root = unique_temp_root("ts-rerun-no-match")?;
    write_file(
        &root.join("src/other.ts"),
        "export function other(amount: number) {\n  return amount + 1;\n}\n",
    )?;
    let config = RiprConfig::default();
    let ledger_path = root.join("target/ripr/gaps.json");
    write_gap_ledger(
        &ledger_path,
        &root,
        &[
            LedgerRecord::new("gap:typescript:missing", "src/other.ts", 1, "other")
                .evidence_id("missing"),
        ],
    )?;
    let report = rerun_gap(&root, &config, "gap:typescript:missing", &ledger_path)?;
    let _ = std::fs::remove_dir_all(&root);
    if !report
        .scope_limitations
        .iter()
        .any(|limitation| limitation.kind == "gap_scope_unresolved")
    {
        return Err(format!(
            "unmatched TypeScript rerun fabricated a current seam: state={} seams={}",
            report.state,
            report.seams.len()
        ));
    }
    if !report.seams.is_empty() {
        return Err("fabricated gap id produced a seam".to_string());
    }
    if report
        .scope_limitations
        .iter()
        .any(|limitation| limitation.kind == "gap_scope_anchor_adjusted")
    {
        return Err(
            "owner fallback rescued a fabricated gap id; it must stay fail-closed".to_string(),
        );
    }
    Ok(())
}

fn unique_temp_root(name: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
    Ok(root)
}

/// One gap-ledger record for a rerun fixture.
#[cfg(feature = "lang-typescript")]
struct LedgerRecord<'a> {
    canonical_gap_id: &'a str,
    file: &'a str,
    line: u64,
    owner: &'a str,
    evidence_id: &'a str,
    verification_command: &'a str,
}

#[cfg(feature = "lang-typescript")]
impl<'a> LedgerRecord<'a> {
    fn new(canonical_gap_id: &'a str, file: &'a str, line: u64, owner: &'a str) -> Self {
        Self {
            canonical_gap_id,
            file,
            line,
            owner,
            evidence_id: "fixture-evidence",
            verification_command: "npm test",
        }
    }

    fn evidence_id(mut self, evidence_id: &'a str) -> Self {
        self.evidence_id = evidence_id;
        self
    }

    fn verification_command(mut self, verification_command: &'a str) -> Self {
        self.verification_command = verification_command;
        self
    }
}

/// Write a gap-decision ledger for a rerun fixture.
///
/// The ledger is built with `serde_json`, never by interpolating values into
/// a raw JSON string literal. `root` is an absolute path, and on Windows it
/// contains backslashes: interpolated, those become invalid JSON escape
/// sequences (`\C`, `\r`, ...), the ledger fails to parse, and the fixture
/// silently degrades to zero records — so every assertion downstream fails
/// for a reason unrelated to what it tests.
#[cfg(feature = "lang-typescript")]
fn write_gap_ledger(path: &Path, root: &Path, records: &[LedgerRecord<'_>]) -> Result<(), String> {
    let records = records
        .iter()
        .map(|record| {
            serde_json::json!({
                "canonical_gap_id": record.canonical_gap_id,
                "language": "typescript",
                "anchor": {
                    "file": record.file,
                    "line": record.line,
                    "owner": record.owner,
                },
                "evidence_ids": [record.evidence_id],
                "verification_commands": [record.verification_command],
                "receipt_command": "ripr outcome --before b.json --after a.json --format json",
            })
        })
        .collect::<Vec<_>>();
    let ledger = serde_json::json!({
        "schema_version": "0.1",
        "root": root.to_string_lossy(),
        "records": records,
    });
    let rendered =
        serde_json::to_string(&ledger).map_err(|err| format!("render ledger failed: {err}"))?;
    write_file(path, &rendered)
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write {} failed: {err}", path.display()))
}

#[test]
fn rerun_requires_one_selector() {
    assert_eq!(
        parse_options(&[]),
        Err(
            "rerun requires --changed-test <path> or --gap <canonical-gap-id> --gap-ledger <path>; pass one selector, for example `--changed-test tests/a.rs`"
                .to_string()
        )
    );
}

#[test]
fn rerun_gap_requires_explicit_ledger() -> Result<(), String> {
    let Err(message) = parse_options(&args(&["--gap", "gap:example"])) else {
        return Err("a gap without a ledger must refuse".to_string());
    };
    assert!(message.starts_with("rerun --gap requires --gap-ledger <path>"));
    assert!(message.contains("--repo-exposure repo-exposure.json --out gap-ledger.json"));
    assert!(message.contains("--check-output check.json --out gap-ledger.json"));
    Ok(())
}

#[test]
fn rerun_cache_disclosure_names_reuse_and_fallbacks() -> Result<(), String> {
    let reused = cache_from(
        &FileFactCacheStats {
            hits: 2,
            ..FileFactCacheStats::default()
        },
        ["selected_test_scope_recomputed"],
    );
    if reused.reuse_state != "reused_file_facts"
        || reused.schema_version != crate::analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION
        || reused.recomputation_reasons != vec!["selected_test_scope_recomputed"]
    {
        return Err(format!("unexpected reused cache disclosure: {reused:?}"));
    }
    let fallback = cache_from(
        &FileFactCacheStats {
            corrupt_ignored: 1,
            store_errors: 1,
            ..FileFactCacheStats::default()
        },
        ["selected_gap_scopes_recomputed"],
    );
    if fallback.reuse_state != "recomputed_file_facts"
        || fallback.recomputation_reasons
            != vec![
                "selected_gap_scopes_recomputed",
                "corrupt_file_fact_ignored",
                "file_fact_store_error",
            ]
    {
        return Err(format!(
            "unexpected fallback cache disclosure: {fallback:?}"
        ));
    }
    let mut invalidated_stats = FileFactCacheStats::default();
    invalidated_stats
        .invalidated_files
        .insert(PathBuf::from("tests/pricing.rs"));
    let invalidated = cache_from(&invalidated_stats, ["selected_test_scope_recomputed"]);
    if invalidated.invalidation_status != "file_content_changed"
        || invalidated.recomputation_reasons
            != vec![
                "selected_test_scope_recomputed",
                "file_content_changed:tests/pricing.rs",
            ]
    {
        return Err(format!(
            "unexpected content invalidation disclosure: {invalidated:?}"
        ));
    }
    Ok(())
}

#[test]
fn canonical_gap_selection_retains_explicit_seam_after_gap_identity_closes() -> Result<(), String> {
    let selected = BTreeSet::from(["seam:price".to_string()]);
    if !entry_matches_selected_gap(None, "seam:price", "gap:price", &selected)
        || entry_matches_selected_gap(None, "seam:other", "gap:price", &selected)
    {
        return Err(
            "explicit ledger seam identity did not constrain closed-gap selection".to_string(),
        );
    }
    Ok(())
}

#[test]
fn add_cache_stats_merges_store_failure_rows_bounded() {
    use crate::analysis::seam_cache::{
        FileFactStoreFailure, FileFactStoreStage, MAX_STORE_FAILURE_ROWS,
    };
    let row = |name: &str| FileFactStoreFailure {
        path: PathBuf::from(name),
        stage: FileFactStoreStage::Write.as_str(),
        error: "write failure".to_string(),
    };
    let mut target = FileFactCacheStats {
        store_errors: 1,
        store_failures: vec![row("src/a.rs")],
        ..FileFactCacheStats::default()
    };
    let source = FileFactCacheStats {
        store_errors: 2,
        store_failures: vec![row("src/b.rs"), row("src/c.rs")],
        store_failures_dropped: 3,
        ..FileFactCacheStats::default()
    };
    add_cache_stats(&mut target, &source);
    assert_eq!(target.store_errors, 3);
    assert_eq!(
        target
            .store_failures
            .iter()
            .map(|failure| failure.path.clone())
            .collect::<Vec<_>>(),
        vec![
            PathBuf::from("src/a.rs"),
            PathBuf::from("src/b.rs"),
            PathBuf::from("src/c.rs"),
        ]
    );
    assert_eq!(target.store_failures_dropped, 3);
    assert!(
        target.store_failures.len() <= MAX_STORE_FAILURE_ROWS,
        "merged rows respect the bound"
    );
}

#[test]
fn canonical_gap_records_preserve_multiple_anchored_scopes() -> Result<(), String> {
    let canonical_gap_id = "gap:shared";
    let records = resolve_gap_records(
        vec![
            gap_record(
                canonical_gap_id,
                Some("src/lib.rs"),
                Some("crate::price"),
                &[],
                None,
            ),
            gap_record(
                canonical_gap_id,
                Some("src/lib.rs"),
                Some("crate::price"),
                &[],
                None,
            ),
            gap_record(
                canonical_gap_id,
                Some("src/lib.rs"),
                Some("crate::validate"),
                &[],
                None,
            ),
        ],
        canonical_gap_id,
    )
    .map_err(|limitation| limitation.message)?;
    let (scopes, limitations) = scopes_from_gap_records(&records);
    if records.len() != 3 || scopes.len() != 2 || !limitations.is_empty() {
        return Err(format!(
            "expected three grouped records and two scopes, got records={} scopes={} limitations={}",
            records.len(),
            scopes.len(),
            limitations.len()
        ));
    }
    Ok(())
}

#[test]
fn canonical_gap_duplicate_projection_deduplicates_scope_and_commands() -> Result<(), String> {
    let canonical_gap_id = "gap:shared";
    let record = gap_record(
        canonical_gap_id,
        Some("src/lib.rs"),
        Some("crate::price"),
        &["cargo test price", "cargo test price"],
        Some("ripr receipt write --gap gap:shared"),
    );
    let records = resolve_gap_records(vec![record.clone(), record], canonical_gap_id)
        .map_err(|limitation| limitation.message)?;
    let (scopes, limitations) = scopes_from_gap_records(&records);
    let route = route_from_gap_records(&records);
    if scopes.len() != 1
        || !limitations.is_empty()
        || route.verify_commands != vec!["cargo test price".to_string()]
        || route.receipt_command.as_deref() != Some("ripr receipt write --gap gap:shared")
        || route.receipt_command_conflict.is_some()
    {
        return Err("duplicate gap-record projection was not stably deduplicated".to_string());
    }
    Ok(())
}

#[test]
fn canonical_gap_conflicting_receipt_commands_remain_explicit() -> Result<(), String> {
    let records = resolve_gap_records(
        vec![
            gap_record(
                "gap:shared",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                Some("ripr receipt write --gap gap:shared --route one"),
            ),
            gap_record(
                "gap:shared",
                Some("src/lib.rs"),
                Some("crate::validate"),
                &["cargo test validate", "cargo test price"],
                Some("ripr receipt write --gap gap:shared --route two"),
            ),
        ],
        "gap:shared",
    )
    .map_err(|limitation| limitation.message)?;
    let route = route_from_gap_records(&records);
    if route.verify_commands
        != vec![
            "cargo test price".to_string(),
            "cargo test validate".to_string(),
        ]
        || route.receipt_command.is_some()
        || route
            .receipt_command_conflict
            .as_ref()
            .map(|limitation| limitation.kind)
            != Some("receipt_command_conflict")
    {
        return Err(format!(
            "conflicting receipt command route was not explicit: {:?}",
            route.receipt_command
        ));
    }
    Ok(())
}

/// FIX #1617 slice 3: producer-owned typed specs ride the targeted-rerun
/// route beside the legacy strings — specs dedupe by semantic digest
/// (same-id different-args invocations both survive), an unambiguous
/// receipt spec carries, and conflicting receipt specs drop the typed
/// receipt while the string conflict stays explicit.
/// Builds one verify CommandSpec with overridable id/display/args — the
/// shared fixture for the typed-route tests.
fn verify_spec_fixture(
    command_id: &str,
    display: &str,
    args: Vec<String>,
) -> crate::domain::CommandSpec {
    crate::domain::CommandSpec {
        schema_version: crate::domain::CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: crate::testing::fixture_command_id(command_id),
        role: crate::domain::CommandRole::Verify,
        execution_mode: crate::domain::CommandExecutionMode::Direct,
        program: "ripr".to_string(),
        args,
        cwd: ".".to_string(),
        env_set: Vec::new(),
        env_passthrough: Vec::new(),
        environment_policy: crate::domain::EnvironmentPolicy::Clean,
        stdin: crate::domain::StdinPolicy::Null,
        timeout_ms: 120_000,
        cancellation: crate::domain::CancellationPolicy::Allowed,
        network_policy: crate::domain::NetworkPolicy::Forbidden,
        expected_result_parser: crate::domain::ExpectedResultParser::DeclaredJson,
        expected_exit_codes: vec![0],
        expected_writes: Vec::new(),
        cost_class: crate::domain::CommandCostClass::Unknown,
        platforms: vec![
            crate::domain::CommandPlatform::Linux,
            crate::domain::CommandPlatform::Macos,
            crate::domain::CommandPlatform::Windows,
        ],
        display: display.to_string(),
        authority_boundary: crate::domain::CommandAuthorityBoundary::VerificationRouteOnly,
    }
}

#[test]
fn ledger_rerun_admits_only_schema_compatible_working_directories() -> Result<(), String> {
    for (cwd, admitted) in [
        ("a\n", false),
        ("a\rb", false),
        ("src:gen/x", false),
        ("src/gen:x", true),
    ] {
        let mut spec = verify_spec_fixture("verify", "ripr verify", vec!["verify".into()]);
        spec.cwd = cwd.into();
        let record = gap_record_with_specs(
            "gap:cwd",
            None,
            None,
            &["ripr verify"],
            None,
            Some(spec),
            None,
        );
        let json = serde_json::to_value(record).map_err(|e| e.to_string())?;
        match serde_json::from_value::<GapRecord>(json) {
            Ok(record) if admitted => {
                let route = route_from_gap_records(&[(0, record)]);
                if route.verify_command_specs.first().map(|s| s.cwd.as_str()) != Some(cwd) {
                    return Err(format!("lost working directory {cwd:?} in the rerun route"));
                }
            }
            Err(e) if !admitted && e.to_string().contains("cwd must be a root-relative path") => {}
            other => return Err(format!("unexpected ledger outcome for {cwd:?}: {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn targeted_rerun_route_carries_typed_specs() -> Result<(), String> {
    let verify_spec = verify_spec_fixture(
        "ripr:agent:verify",
        "ripr agent verify --json",
        vec![
            "agent".to_string(),
            "verify".to_string(),
            "--json".to_string(),
        ],
    );
    let receipt_spec = crate::domain::CommandSpec {
        schema_version: crate::domain::CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: crate::testing::fixture_command_id("ripr:agent:receipt"),
        role: crate::domain::CommandRole::Receipt,
        authority_boundary: crate::domain::CommandAuthorityBoundary::ReceiptRouteOnly,
        display: "ripr agent receipt --json".to_string(),
        ..verify_spec.clone()
    };
    let records = resolve_gap_records(
        vec![
            gap_record_with_specs(
                "gap:typed",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                Some("ripr agent receipt --json"),
                Some(verify_spec.clone()),
                Some(receipt_spec.clone()),
            ),
            gap_record_with_specs(
                "gap:typed",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                Some("ripr agent receipt --json"),
                Some(verify_spec.clone()),
                Some(receipt_spec.clone()),
            ),
        ],
        "gap:typed",
    )
    .map_err(|limitation| limitation.message)?;
    let route = route_from_gap_records(&records);
    if route.verify_command_specs.len() != 1
        || route.verify_command_specs[0].command_id != "ripr:agent:verify"
    {
        return Err(format!(
            "duplicate verify specs did not collapse to one typed route: {:?}",
            route.verify_command_specs
        ));
    }
    if route
        .receipt_command_spec
        .as_ref()
        .map(|spec| spec.command_id.as_str())
        != Some("ripr:agent:receipt")
    {
        return Err(format!(
            "the unambiguous receipt spec did not carry: {:?}",
            route
                .receipt_command_spec
                .map(|spec| spec.command_id.clone())
        ));
    }
    // The legacy strings stay beside the typed routes.
    if route.verify_commands != vec!["cargo test price".to_string()]
        || route.receipt_command.as_deref() != Some("ripr agent receipt --json")
    {
        return Err(format!(
            "legacy strings were dropped when typed specs carried: {:?}",
            (route.verify_commands, route.receipt_command)
        ));
    }

    let report = super::report(
        "current_state_only",
        TargetedRerunSelector {
            kind: "canonical_gap",
            changed_test: None,
            canonical_gap_id: Some("gap:typed".to_string()),
            gap_ledger: None,
            matched_record_count: None,
            recomputed_scope_count: None,
            selected_test_count: 0,
            direct_call_names: Vec::new(),
        },
        TargetedRerunCache {
            schema_version: "ripr-targeted-rerun-cache-v1",
            reuse_state: "full_reuse",
            file_fact_status: String::new(),
            hits: 0,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: String::new(),
            input_fingerprint: None,
        },
        Vec::new(),
        Some(route),
        None,
        Vec::new(),
    );
    let rendered = super::render_human(&report);
    for needle in [
        "Verify (typed, direct): `ripr agent verify --json`",
        "Receipt (typed, direct): `ripr agent receipt --json`",
    ] {
        if !rendered.contains(needle) {
            return Err(format!("missing {needle:?} in:\n{rendered}"));
        }
    }
    Ok(())
}

/// FIX (round-1 review): dedupe is by full semantic digest, not command
/// id — producers reuse ids across argument sets, so two specs with the
/// same id but different args must both survive in order, while
/// byte-identical specs collapse to one.
#[test]
fn targeted_rerun_specs_dedupe_by_digest_not_command_id() -> Result<(), String> {
    let verify_spec = verify_spec_fixture(
        "ripr:agent:verify",
        "ripr agent verify --json",
        vec![
            "agent".to_string(),
            "verify".to_string(),
            "--json".to_string(),
        ],
    );
    let mut different_args = verify_spec.clone();
    different_args.args = vec![
        "agent".to_string(),
        "verify".to_string(),
        "--root".to_string(),
        "target/other".to_string(),
        "--json".to_string(),
    ];
    different_args.display = "ripr agent verify --root target/other --json".to_string();
    let records = resolve_gap_records(
        vec![
            gap_record_with_specs(
                "gap:digest",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                None,
                Some(verify_spec.clone()),
                None,
            ),
            gap_record_with_specs(
                "gap:digest",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test validate"],
                None,
                Some(different_args),
                None,
            ),
            gap_record_with_specs(
                "gap:digest",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                None,
                Some(verify_spec.clone()),
                None,
            ),
        ],
        "gap:digest",
    )
    .map_err(|limitation| limitation.message)?;
    let route = route_from_gap_records(&records);
    let displays = route
        .verify_command_specs
        .iter()
        .map(|spec| spec.display.as_str())
        .collect::<Vec<_>>();
    if displays
        != [
            "ripr agent verify --json",
            "ripr agent verify --root target/other --json",
        ]
    {
        return Err(format!(
            "same-id different-arg specs collapsed or reordered: {displays:?}"
        ));
    }
    Ok(())
}

/// FIX (round-1 review): conflicting legacy receipt strings must drop
/// the typed receipt spec — a conflicting set must not keep a machine
/// route while the string side discloses the conflict.
#[test]
fn conflicted_legacy_receipts_drop_the_typed_receipt_spec() -> Result<(), String> {
    let verify_spec = verify_spec_fixture(
        "ripr:agent:verify",
        "ripr agent verify --json",
        vec![
            "agent".to_string(),
            "verify".to_string(),
            "--json".to_string(),
        ],
    );
    let receipt_spec = crate::domain::CommandSpec {
        schema_version: crate::domain::CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: crate::testing::fixture_command_id("ripr:agent:receipt"),
        role: crate::domain::CommandRole::Receipt,
        authority_boundary: crate::domain::CommandAuthorityBoundary::ReceiptRouteOnly,
        display: "ripr agent receipt --json".to_string(),
        ..verify_spec.clone()
    };
    let records = resolve_gap_records(
        vec![
            gap_record_with_specs(
                "gap:conflict",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                Some("ripr agent receipt --json"),
                Some(verify_spec.clone()),
                Some(receipt_spec.clone()),
            ),
            gap_record_with_specs(
                "gap:conflict",
                Some("src/lib.rs"),
                Some("crate::price"),
                &["cargo test price"],
                Some("ripr receipt write --gap gap:conflict"),
                Some(verify_spec),
                Some(receipt_spec),
            ),
        ],
        "gap:conflict",
    )
    .map_err(|limitation| limitation.message)?;
    let route = route_from_gap_records(&records);
    if route.receipt_command.is_some() {
        return Err("a conflicting receipt set must not select a legacy route".to_string());
    }
    if route.receipt_command_spec.is_some() {
        return Err("a conflicting receipt set must drop the typed receipt spec".to_string());
    }
    let conflict = route
        .receipt_command_conflict
        .as_ref()
        .ok_or("the receipt conflict was not disclosed")?;
    if conflict.kind != "receipt_command_conflict" {
        return Err(format!("unexpected conflict kind: {}", conflict.kind));
    }
    Ok(())
}

/// FIX (round-2 review): a typed spec whose argv/display differs from
/// the legacy strings is a legitimate producer divergence - both forms
/// are published (the typed form is the machine authority, the legacy
/// string the human display), and neither is rejected or rewritten.
#[test]
fn typed_spec_divergence_from_legacy_strings_is_published_as_is() -> Result<(), String> {
    let verify_spec = crate::domain::CommandSpec {
        schema_version: crate::domain::CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: crate::testing::fixture_command_id("ripr:agent:verify"),
        role: crate::domain::CommandRole::Verify,
        execution_mode: crate::domain::CommandExecutionMode::Direct,
        program: "ripr".to_string(),
        args: vec![
            "agent".to_string(),
            "verify".to_string(),
            "--json".to_string(),
        ],
        cwd: ".".to_string(),
        env_set: Vec::new(),
        env_passthrough: Vec::new(),
        environment_policy: crate::domain::EnvironmentPolicy::Clean,
        stdin: crate::domain::StdinPolicy::Null,
        timeout_ms: 120_000,
        cancellation: crate::domain::CancellationPolicy::Allowed,
        network_policy: crate::domain::NetworkPolicy::Forbidden,
        expected_result_parser: crate::domain::ExpectedResultParser::DeclaredJson,
        expected_exit_codes: vec![0],
        expected_writes: Vec::new(),
        cost_class: crate::domain::CommandCostClass::Unknown,
        platforms: vec![
            crate::domain::CommandPlatform::Linux,
            crate::domain::CommandPlatform::Macos,
            crate::domain::CommandPlatform::Windows,
        ],
        display: "ripr agent verify --json --typed".to_string(),
        authority_boundary: crate::domain::CommandAuthorityBoundary::VerificationRouteOnly,
    };
    let records = resolve_gap_records(
        vec![gap_record_with_specs(
            "gap:divergent",
            Some("src/lib.rs"),
            Some("crate::price"),
            &["cargo test price -- --exact"],
            Some("ripr agent receipt --json"),
            Some(verify_spec),
            None,
        )],
        "gap:divergent",
    )
    .map_err(|limitation| limitation.message)?;
    let route = route_from_gap_records(&records);
    if route.verify_commands != vec!["cargo test price -- --exact".to_string()]
        || route.verify_command_specs.len() != 1
        || route.verify_command_specs[0].display != "ripr agent verify --json --typed"
        || route.verify_command_specs[0].args
            != vec![
                "agent".to_string(),
                "verify".to_string(),
                "--json".to_string(),
            ]
    {
        return Err(format!(
            "divergent forms must both be published as-is: {:?}",
            route.verify_command_specs
        ));
    }
    Ok(())
}

#[test]
fn failed_root_canonicalizations_do_not_compare_equal() -> Result<(), String> {
    let missing = Path::new("target/ripr/missing-rerun-root");
    if same_root(missing, missing) {
        return Err("two failed root canonicalizations compared equal".to_string());
    }
    Ok(())
}

/// #4727: an explicitly named `--gap-ledger` that cannot be read or
/// parsed is an input failure (exit 2), not a `limited` report that
/// exits 0 the way an unresolved gap in a readable ledger does.
#[test]
fn rerun_gap_fails_when_named_ledger_is_unreadable_or_unparsable() -> Result<(), String> {
    let root = unique_temp_root("rerun-unreadable-ledger")?;
    let config = crate::config::RiprConfig::default();
    let missing = root.join("nope.json");
    let garbage = root.join("garbage.json");
    std::fs::write(&garbage, "not json").map_err(|err| format!("write garbage: {err}"))?;
    let missing_result = rerun_gap(&root, &config, "gap:example", &missing);
    let garbage_result = rerun_gap(&root, &config, "gap:example", &garbage);
    let _ = std::fs::remove_dir_all(&root);
    match missing_result {
        Err(err) if err.to_string().starts_with("read gap ledger") => {}
        Err(err) => return Err(format!("unexpected read error: {err}")),
        Ok(report) => {
            return Err(format!(
                "unreadable ledger produced a report: state={}",
                report.state
            ));
        }
    }
    match garbage_result {
        Err(err) if err.to_string().starts_with("parse gap ledger") => Ok(()),
        Err(err) => Err(format!("unexpected parse error: {err}")),
        Ok(report) => Err(format!(
            "unparsable ledger produced a report: state={}",
            report.state
        )),
    }
}

/// #13340: a failed evidence warm leaves opaque stand-in seams, so the
/// scoped gap rerun refuses with the shared `producer_failure` error
/// instead of selecting a gap from them. The unarmed control runs on a
/// separate root (a cached healthy walk could otherwise answer) and still
/// selects the seam.
#[test]
fn failed_evidence_warm_refuses_scoped_gap_rerun() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::WarmPanicGuard;
    let source = "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
    let config = crate::config::RiprConfig::default();
    let make_root = |name: &str| -> Result<PathBuf, String> {
        let root = unique_temp_root(name)?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"rerun_warm\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(&root.join("src/lib.rs"), source)?;
        Ok(root)
    };
    let ledger_for = |root: &Path, seam_id: &str| -> Result<PathBuf, String> {
        let ledger = serde_json::json!({
            "schema_version": "0.1",
            "root": root.to_string_lossy(),
            "records": [{
                "canonical_gap_id": "gap:discount",
                "language": "rust",
                "seam_id": seam_id,
                "anchor": { "file": "src/lib.rs", "line": 1 },
                "verification_commands": ["cargo test"],
                "receipt_command": "ripr outcome --before b.json --after a.json --format json",
            }],
        });
        let path = root.join("ledger.json");
        let rendered = serde_json::to_string(&ledger).map_err(|err| err.to_string())?;
        write_file(&path, &rendered)?;
        Ok(path)
    };

    let control = make_root("rerun-warm-control")?;
    let scoped = crate::analysis::inventory_diff_scoped_classified_seams_at_with_config(
        &control,
        &config,
        &[PathBuf::from("src/lib.rs")],
        &[],
    )?;
    let seam_id = scoped
        .classified
        .first()
        .map(|entry| entry.seam.id().as_str().to_string())
        .ok_or("fixture must classify a seam")?;
    assert!(scoped.evidence_limitations.is_empty());
    let healthy = rerun_gap(
        &control,
        &config,
        "gap:discount",
        &ledger_for(&control, &seam_id)?,
    )
    .map_err(|err| err.to_string())?;
    assert_eq!(healthy.state, "current_state_only", "{:?}", healthy.state);
    assert!(
        healthy.seams.iter().any(|seam| seam.seam_id == seam_id),
        "the control must select the fixture seam"
    );
    let _ = std::fs::remove_dir_all(&control);

    for point in [1u8, 2u8] {
        let root = make_root(&format!("rerun-warm-{point}"))?;
        let ledger = ledger_for(&root, &seam_id)?;
        let refused = {
            let _armed = WarmPanicGuard::arm(point);
            rerun_gap(&root, &config, "gap:discount", &ledger)
        };
        let _ = std::fs::remove_dir_all(&root);
        let Err(error) = refused else {
            return Err(format!("point {point}: a failed warm must refuse"));
        };
        let message = error.to_string();
        assert!(message.contains("scoped gap rerun refused"), "{message}");
        assert!(message.contains("producer_failure"), "{message}");
        assert!(message.contains("pass-wide"), "{message}");
    }
    Ok(())
}

#[test]
fn rerun_parses_gap_selector_with_explicit_ledger() -> Result<(), String> {
    let options = parse_options(&args(&[
        "--gap",
        "gap:example",
        "--gap-ledger",
        "target/ripr/gaps.json",
    ]))?;
    if options.selector
        != (RerunSelector::Gap {
            canonical_gap_id: "gap:example".to_string(),
            gap_ledger: PathBuf::from("target/ripr/gaps.json"),
        })
    {
        return Err(format!("unexpected rerun options: {options:?}"));
    }
    Ok(())
}

#[test]
fn rerun_rejects_multiple_changed_test_selectors() {
    assert_eq!(
        parse_options(&args(&[
            "--changed-test",
            "tests/first.rs",
            "--changed-test",
            "tests/second.rs",
        ])),
        Err("rerun accepts exactly one selector".to_string())
    );
}

#[test]
fn rerun_parses_changed_test_json_output() -> Result<(), String> {
    let options = parse_options(&args(&[
        "--root",
        "workspace",
        "--changed-test",
        "tests/pricing.rs",
        "--json",
        "--out",
        "target/rerun.json",
    ]))?;
    if options.root.as_path() != Path::new("workspace")
        || options.selector
            != (RerunSelector::ChangedTest {
                file: PathBuf::from("tests/pricing.rs"),
                node: None,
            })
        || !options.json
        || options.out != Some(PathBuf::from("target/rerun.json"))
        || options.before.is_some()
    {
        return Err(format!("unexpected rerun options: {options:?}"));
    }
    Ok(())
}

#[test]
fn rerun_parses_changed_test_node_selector() -> Result<(), String> {
    let options = parse_options(&args(&[
        "--changed-test",
        "tests/pricing.rs::discounted_total_case",
    ]))?;
    if options.selector
        != (RerunSelector::ChangedTest {
            file: PathBuf::from("tests/pricing.rs"),
            node: Some("discounted_total_case".to_string()),
        })
    {
        return Err(format!("unexpected node selector: {:?}", options.selector));
    }
    Ok(())
}

#[test]
fn rerun_rejects_empty_changed_test_node() -> Result<(), String> {
    parse_options(&args(&["--changed-test", "tests/pricing.rs::"]))
        .is_err()
        .then_some(())
        .ok_or_else(|| "empty changed-test node should be rejected".to_string())
}

#[test]
fn rerun_parses_explicit_before_artifact() -> Result<(), String> {
    let options = parse_options(&args(&[
        "--changed-test",
        "tests/pricing.rs",
        "--before",
        "target/ripr/before.json",
    ]))?;
    if options.before != Some(PathBuf::from("target/ripr/before.json")) {
        return Err(format!("expected explicit before path, got {options:?}"));
    }
    Ok(())
}

#[test]
fn rerun_parses_explicit_full_pipeline_parity_check() -> Result<(), String> {
    let options = parse_options(&args(&[
        "--changed-test",
        "tests/pricing.rs",
        "--check-parity",
    ]))?;
    if !options.check_parity {
        return Err("expected explicit parity check option".to_string());
    }
    Ok(())
}

#[test]
fn parity_names_related_test_and_missing_discriminator_drift() {
    let baseline = TargetedRerunSeam {
        canonical_gap_id: Some("gap:example".to_string()),
        seam_id: "seam:example".to_string(),
        file: "src/lib.rs".to_string(),
        line: 8,
        owner: "pricing::discounted_total".to_string(),
        static_class: "weakly_gripped".to_string(),
        repair_route_readiness: baseline_readiness(),
        related_tests: Vec::new(),
        missing_discriminators: Vec::new(),
    };
    let targeted = TargetedRerunSeam {
        related_tests: vec![TargetedRerunRelatedTest {
            test_name: "discounted_total_case".to_string(),
            file: "tests/pricing.rs".to_string(),
            line: 12,
            oracle_kind: "exact_value".to_string(),
            oracle_strength: "strong".to_string(),
            evidence_summary: "asserts exact total".to_string(),
            relation_reason: "direct_owner_call".to_string(),
            relation_confidence: "high".to_string(),
        }],
        missing_discriminators: vec![TargetedRerunMissingDiscriminator {
            value: "amount == threshold".to_string(),
            reason: "boundary value is not observed".to_string(),
        }],
        ..baseline_fields()
    };

    assert_eq!(
        parity_mismatch_fields(&targeted, &baseline),
        vec!["related_tests", "missing_discriminators"]
    );
}

#[test]
fn parity_detects_missing_expected_targeted_seam() {
    let first = baseline_fields();
    let second = TargetedRerunSeam {
        seam_id: "seam:second".to_string(),
        ..baseline_fields()
    };
    let expected = [(&first.seam_id, &first), (&second.seam_id, &second)]
        .into_iter()
        .map(|(id, seam)| (id.clone(), seam))
        .collect();
    let comparison = compare_selector_scoped_seams(std::slice::from_ref(&first), &expected);
    assert_eq!(comparison.missing_from_targeted, vec!["seam:second"]);
    assert!(comparison.unexpected_in_targeted.is_empty());
    assert_eq!(comparison.matched_seam_count, 1);
}

#[test]
fn parity_detects_unexpected_targeted_seam() {
    let expected_seam = baseline_fields();
    let unexpected = TargetedRerunSeam {
        seam_id: "seam:unexpected".to_string(),
        ..baseline_fields()
    };
    let expected = [(&expected_seam.seam_id, &expected_seam)]
        .into_iter()
        .map(|(id, seam)| (id.clone(), seam))
        .collect();
    let comparison = compare_selector_scoped_seams(&[expected_seam.clone(), unexpected], &expected);
    assert_eq!(comparison.unexpected_in_targeted, vec!["seam:unexpected"]);
    assert!(comparison.missing_from_targeted.is_empty());
}

#[test]
fn parity_reports_differing_static_class_owner_and_file() {
    let targeted = TargetedRerunSeam {
        file: "src/other.rs".to_string(),
        owner: "pricing::other_total".to_string(),
        static_class: "exposed".to_string(),
        ..baseline_fields()
    };
    let mut full = baseline_fields();
    full.seam_id = targeted.seam_id.clone();
    full.file = "src/lib.rs".to_string();
    full.owner = "pricing::discounted_total".to_string();
    full.static_class = "weakly_gripped".to_string();
    let expected = [(&full.seam_id, &full)]
        .into_iter()
        .map(|(id, seam)| (id.clone(), seam))
        .collect();
    let comparison = compare_selector_scoped_seams(&[targeted], &expected);
    assert_eq!(
        comparison.differing[0].fields,
        vec!["static_class", "file", "owner"]
    );
}

#[test]
fn parity_reports_repair_route_readiness_drift() {
    let targeted = baseline_fields();
    let mut full = baseline_fields();
    full.repair_route_readiness.state = RepairRouteState::StaticLimitation;
    let expected = [(&full.seam_id, &full)]
        .into_iter()
        .map(|(id, seam)| (id.clone(), seam))
        .collect();
    let comparison = compare_selector_scoped_seams(&[targeted], &expected);
    assert_eq!(
        comparison.differing[0].fields,
        vec!["repair_route_readiness"]
    );
}

#[test]
fn targeted_rerun_serializes_static_limitation_route_state() -> Result<(), String> {
    let mut seam = baseline_fields();
    seam.static_class = "activation_unknown".to_string();
    seam.repair_route_readiness.state = RepairRouteState::StaticLimitation;
    seam.repair_route_readiness.required_evidence = vec![
        "producer-owned missing discriminator fact".to_string(),
        "safe test target".to_string(),
        "incomplete evidence stage: activation".to_string(),
    ];
    seam.repair_route_readiness.present_evidence = vec![
        "producer-owned missing discriminator fact".to_string(),
        "safe test target".to_string(),
    ];
    seam.repair_route_readiness.missing_evidence =
        vec!["incomplete evidence stage: activation".to_string()];

    let value = serde_json::to_value(seam)
        .map_err(|error| format!("serialize targeted rerun seam: {error}"))?;
    if value["repair_route_readiness"]["state"] != "static_limitation" {
        return Err(format!(
            "targeted rerun must serialize static_limitation: {value}"
        ));
    }
    Ok(())
}

#[test]
fn resolved_scope_matches_canonical_gap_or_typed_seam_identity() {
    let seam = baseline_fields();
    let canonical = ResolvedRerunScope {
        canonical_gap_id: Some("gap:example".to_string()),
        ..ResolvedRerunScope::default()
    };
    assert!(seam_matches_resolved_scope(&seam, &canonical));
    let mut closed = seam.clone();
    closed.canonical_gap_id = None;
    let typed = ResolvedRerunScope {
        explicit_seam_ids: [closed.seam_id.clone()].into_iter().collect(),
        ..ResolvedRerunScope::default()
    };
    assert!(seam_matches_resolved_scope(&closed, &typed));

    let changed = ResolvedRerunScope {
        files: [PathBuf::from("src/lib.rs")].into_iter().collect(),
        owners: ["pricing::discounted_total".to_string()]
            .into_iter()
            .collect(),
        changed_test: Some(PathBuf::from("tests/pricing.rs")),
        direct_call_names: ["discounted_total".to_string()].into_iter().collect(),
        ..ResolvedRerunScope::default()
    };
    assert!(seam_matches_resolved_scope(&seam, &changed));
    let unrelated = TargetedRerunSeam {
        owner: "pricing::unrelated_total".to_string(),
        ..seam
    };
    assert!(!seam_matches_resolved_scope(&unrelated, &changed));
}

#[test]
fn input_fingerprint_changes_name_owned_workspace_inputs() {
    let before = sample_input_fingerprint();
    let mut current = before.clone();
    current.workspace_manifests_hash = "changed-manifest".to_string();
    current.lockfile_hash = "changed-lockfile".to_string();
    current.config_hash = "changed-config".to_string();

    assert_eq!(
        input_fingerprint_changes(&before, &current),
        vec!["config_hash", "workspace_manifests_hash", "lockfile_hash"]
    );
}

#[test]
fn input_fingerprint_changes_name_graph_provenance_inputs() {
    let before = sample_input_fingerprint();
    let mut current = before.clone();
    current.graph_provenance.package_graph_hash = Some("changed-package-graph".to_string());
    current.graph_provenance.feature_graph_status = "limited".to_string();
    assert_eq!(
        input_fingerprint_changes(&before, &current),
        vec!["package_graph_provenance", "feature_graph_provenance"]
    );
    current.graph_provenance.external_dependency_graph_detail =
        "metadata became available".to_string();
    assert_eq!(
        input_fingerprint_changes(&before, &current),
        vec![
            "package_graph_provenance",
            "feature_graph_provenance",
            "external_dependency_graph_provenance"
        ]
    );
}

#[test]
fn missing_graph_provenance_is_explicitly_unavailable() -> Result<(), String> {
    let mut value = serde_json::to_value(sample_input_fingerprint())
        .map_err(|err| format!("serialize fingerprint: {err}"))?;
    value
        .as_object_mut()
        .ok_or_else(|| "fingerprint should serialize as an object".to_string())?
        .remove("graph_provenance");
    let missing: TargetedRerunInputFingerprint = serde_json::from_value(value)
        .map_err(|err| format!("deserialize legacy fingerprint: {err}"))?;
    assert_eq!(
        graph_provenance_unavailable_fields(&missing),
        vec![
            "package_graph_provenance_unavailable",
            "feature_graph_provenance_unavailable"
        ]
    );
    Ok(())
}

/// #2969 slice B: the fingerprint discloses the path-dependency adjacency
/// (status, counts, per-manifest forward/reverse neighbors), and a before
/// artifact written before the section existed still deserializes via the
/// section default instead of failing artifact compatibility.
#[test]
fn path_dependency_graph_section_is_disclosed_in_the_fingerprint() -> Result<(), String> {
    let provenance = crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        external_dependency_graph_status: "unavailable".to_string(),
        external_dependency_graph_detail: "external dependency metadata is not resolved"
            .to_string(),
        path_dependency_edges: vec![crate::analysis::seam_cache::path_dependencies::PathDependencyEdge {
            from_manifest: "a/Cargo.toml".to_string(),
            section: crate::analysis::seam_cache::path_dependencies::PathDependencySection::Dependencies,
            target: None,
            dependency_name: "b".to_string(),
            declared_path: Some("../b".to_string()),
            resolved_path: Some("b".to_string()),
            resolution: crate::analysis::seam_cache::path_dependencies::PathDependencyResolution::Resolved,
            source: crate::analysis::seam_cache::path_dependencies::PathDependencySource::Package,
        }],
        ..crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance::default()
    };
    let mut fingerprint = sample_input_fingerprint();
    fingerprint.graph_provenance = (&provenance).into();
    let graph = &fingerprint.graph_provenance.path_dependency_graph;
    assert_eq!(graph.status, "complete");
    assert_eq!(graph.edge_count, 1);
    assert_eq!(graph.connected_edge_count, 1);
    let a = graph
        .adjacency
        .get("a/Cargo.toml")
        .ok_or_else(|| "a must appear in the disclosed adjacency".to_string())?;
    assert_eq!(a.forward, vec!["b/Cargo.toml".to_string()]);
    assert!(a.reverse.is_empty());
    let b = graph
        .adjacency
        .get("b/Cargo.toml")
        .ok_or_else(|| "b must appear in the disclosed adjacency".to_string())?;
    assert_eq!(b.reverse, vec!["a/Cargo.toml".to_string()]);
    assert!(b.forward.is_empty());

    let value = serde_json::to_value(&fingerprint)
        .map_err(|err| format!("serialize fingerprint: {err}"))?;
    let section = value
        .get("graph_provenance")
        .and_then(|graph| graph.get("path_dependency_graph"))
        .ok_or_else(|| "path_dependency_graph must serialize".to_string())?;
    assert_eq!(
        section.get("status").and_then(|status| status.as_str()),
        Some("complete")
    );
    assert_eq!(
        section
            .get("adjacency")
            .and_then(|adjacency| adjacency.get("a/Cargo.toml"))
            .and_then(|a| a.get("forward"))
            .and_then(|forward| forward.as_array())
            .map(|forward| forward.len()),
        Some(1)
    );

    // Legacy compatibility: a fingerprint JSON without the section still
    // deserializes; the default carries an empty (not fabricated) graph.
    let mut legacy = value.clone();
    legacy
        .get_mut("graph_provenance")
        .and_then(|graph| graph.as_object_mut())
        .ok_or_else(|| "graph_provenance should serialize as an object".to_string())?
        .remove("path_dependency_graph");
    let deserialized: TargetedRerunInputFingerprint = serde_json::from_value(legacy)
        .map_err(|err| format!("deserialize legacy fingerprint: {err}"))?;
    assert_eq!(
        deserialized.graph_provenance.path_dependency_graph.status, "",
        "a legacy artifact has no recorded path-dependency graph; the empty default must not invent a status"
    );
    Ok(())
}

/// Slice-B boundary: the disclosed adjacency is not yet an input-change
/// discriminator because workspace scope expansion does not consume the
/// graph yet (#2970). Pinning this keeps before/after receipts honest —
/// a path-dependency edit must not be named as an input change until the
/// analysis actually depends on it.
#[test]
fn path_dependency_graph_differences_are_not_named_as_input_changes() {
    let before = sample_input_fingerprint();
    let mut current = before.clone();
    current.graph_provenance.path_dependency_graph.status = "limited".to_string();
    current
        .graph_provenance
        .path_dependency_graph
        .adjacency
        .insert(
            "a/Cargo.toml".to_string(),
            TargetedRerunPathDependencyNeighbors {
                forward: vec!["b/Cargo.toml".to_string()],
                reverse: Vec::new(),
            },
        );
    assert!(
        input_fingerprint_changes(&before, &current).is_empty(),
        "path-dependency disclosure differences are not input changes in slice B"
    );
}

fn sample_input_fingerprint() -> TargetedRerunInputFingerprint {
    TargetedRerunInputFingerprint {
        schema_version: "0.3".to_string(),
        analyzer_version: "0.10.0".to_string(),
        workspace_root_hash: "root".to_string(),
        files_content_hash: "files".to_string(),
        cfg_features_hash: "features".to_string(),
        config_hash: "config".to_string(),
        test_intent_hash: "intent".to_string(),
        suppressions_hash: "suppressions".to_string(),
        workspace_manifests_hash: "manifests".to_string(),
        lockfile_hash: "lockfile".to_string(),
        toolchain_hash: "toolchain".to_string(),
        seam_limit_key: "unlimited".to_string(),
        selector_ledger_hash: "not_applicable".to_string(),
        graph_provenance: TargetedRerunGraphProvenance {
            package_graph_status: "complete".to_string(),
            package_graph_hash: Some("package-graph".to_string()),
            package_graph_detail: None,
            feature_graph_status: "complete".to_string(),
            feature_graph_hash: Some("feature-graph".to_string()),
            feature_graph_detail: None,
            external_dependency_graph_status: "unavailable".to_string(),
            external_dependency_graph_detail: "external dependency metadata is not resolved"
                .to_string(),
            path_dependency_graph: TargetedRerunPathDependencyGraph::default(),
        },
    }
}

fn baseline_fields() -> TargetedRerunSeam {
    TargetedRerunSeam {
        canonical_gap_id: Some("gap:example".to_string()),
        seam_id: "seam:example".to_string(),
        file: "src/lib.rs".to_string(),
        line: 8,
        owner: "pricing::discounted_total".to_string(),
        static_class: "weakly_gripped".to_string(),
        repair_route_readiness: baseline_readiness(),
        related_tests: Vec::new(),
        missing_discriminators: Vec::new(),
    }
}

fn baseline_readiness() -> RepairRouteReadiness {
    RepairRouteReadiness {
        state: RepairRouteState::Ready,
        seam_id: "seam:example".to_string(),
        canonical_gap_id: Some("gap:example".to_string()),
        required_evidence: vec!["producer-owned missing discriminator fact".to_string()],
        present_evidence: vec!["producer-owned missing discriminator fact".to_string()],
        missing_evidence: Vec::new(),
        target_selection: RepairTargetSelection::Proposed(NewTestTargetProposal {
            kind: NewTestKind::Integration,
            file: "tests/example.rs".into(),
            owner: "pricing::discounted_total".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        test_target: None,
        proposed_oracle: Some(OracleKind::ExactValue),
        current_oracle: None,
        authority_boundary: REPAIR_ROUTE_AUTHORITY_BOUNDARY,
    }
}

#[test]
fn targeted_rerun_seam_preserves_producer_route_readiness() -> Result<(), String> {
    let seam = seam_from(&error_variant_entry());

    let value = serde_json::to_value(&seam)
        .map_err(|error| format!("serialize targeted rerun seam: {error}"))?;
    if value["canonical_gap_id"] != value["repair_route_readiness"]["canonical_gap_id"]
        || value["seam_id"] != value["repair_route_readiness"]["seam_id"]
        || value["repair_route_readiness"]["state"] != "ready"
        || value["repair_route_readiness"]["proposed_oracle"] != "ExactErrorVariant"
        || value["repair_route_readiness"]["target_selection"]["existing"]["symbol_id"]
            .as_str()
            .is_none()
        || value["repair_route_readiness"]["test_target"]["file"] != "tests/pricing.rs"
        || value["repair_route_readiness"]["authority_boundary"] != REPAIR_ROUTE_AUTHORITY_BOUNDARY
        || value["missing_discriminators"][0]["value"] != "PricingError::Other"
    {
        return Err(format!(
            "targeted rerun lost producer-owned route readiness: {value}"
        ));
    }
    Ok(())
}

fn error_variant_entry() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::classify_boundary",
        SeamKind::ErrorVariant,
        9,
        88,
        "Err(PricingError::Other)",
        RequiredDiscriminator::ErrorVariant {
            variant: "PricingError::Other".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "rejects_boundary".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 4,
            test_target: Some(TestTargetEvidence::fixture(
                "rejects_boundary",
                Path::new("tests/pricing.rs"),
                4,
            )),
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            evidence_summary: "broad error assertion".to_string(),
            relation_reason: RelationReason::DirectOwnerCall,
            relation_confidence: RelationConfidence::High,
        })],
        reach: stage("owner is reached"),
        unresolved_reach_limit: None,
        activate: stage("exact error variant flows"),
        propagate: stage("error channel flow"),
        observe: stage("error is observed"),
        discriminate: StageEvidence::new(
            StageState::Weak,
            Confidence::Medium,
            "broad error assertion misses the exact variant",
        ),
        observed_values: Vec::new(),
        missing_discriminators: vec![MissingDiscriminatorFact {
            value: "PricingError::Other".to_string(),
            reason: "the changed error variant is not asserted exactly".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    let class = classify_seam(&seam, &evidence);
    ClassifiedSeam {
        seam,
        evidence,
        class,
    }
}

fn stage(summary: &str) -> StageEvidence {
    StageEvidence::new(StageState::Yes, Confidence::Medium, summary)
}

#[test]
fn human_rerun_report_names_current_state_only_boundary() -> Result<(), String> {
    let report = TargetedRerunReport {
        schema_version: "ripr-targeted-rerun-v1",
        state: "current_state_only",
        selector: TargetedRerunSelector {
            kind: "changed_test",
            changed_test: Some("tests/pricing.rs".to_string()),
            canonical_gap_id: None,
            gap_ledger: None,
            matched_record_count: None,
            recomputed_scope_count: None,
            selected_test_count: 1,
            direct_call_names: vec!["discounted_total".to_string()],
        },
        cache: TargetedRerunCache {
            schema_version: "0.2",
            reuse_state: "reused_file_facts",
            file_fact_status: "warm".to_string(),
            hits: 2,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: "not_available".to_string(),
            input_fingerprint: None,
        },
        seams: vec![TargetedRerunSeam {
            canonical_gap_id: Some("gap:example".to_string()),
            seam_id: "seam:example".to_string(),
            file: "src/lib.rs".to_string(),
            line: 8,
            owner: "pricing::discounted_total".to_string(),
            static_class: "weakly_gripped".to_string(),
            repair_route_readiness: baseline_readiness(),
            related_tests: Vec::new(),
            missing_discriminators: Vec::new(),
        }],
        movement: None,
        parity: None,
        route: None,
        limitation: None,
        scope_limitations: Vec::new(),
        authority_boundary: "static evidence only; no before snapshot was supplied, so gap movement is not inferred",
        parity_scope: None,
    };
    let rendered = render_human(&report);
    for expected in [
        "State: current_state_only",
        "File-fact cache: warm",
        "static evidence only",
    ] {
        if !rendered.contains(expected) {
            return Err(format!("missing {expected:?} from {rendered:?}"));
        }
    }
    Ok(())
}

#[test]
fn human_rerun_report_names_explicit_static_movement() -> Result<(), String> {
    let report = TargetedRerunReport {
        schema_version: "ripr-targeted-rerun-v1",
        state: "improved",
        selector: TargetedRerunSelector {
            kind: "changed_test",
            changed_test: Some("tests/pricing.rs".to_string()),
            canonical_gap_id: None,
            gap_ledger: None,
            matched_record_count: None,
            recomputed_scope_count: None,
            selected_test_count: 1,
            direct_call_names: Vec::new(),
        },
        cache: TargetedRerunCache {
            schema_version: "0.2",
            reuse_state: "reused_file_facts",
            file_fact_status: "warm".to_string(),
            hits: 1,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: "not_available".to_string(),
            input_fingerprint: None,
        },
        seams: Vec::new(),
        movement: Some(TargetedRerunMovement {
            state: "improved",
            before: "target/ripr/before.json".to_string(),
            before_seam_count: 1,
            matched_seam_count: 1,
        }),
        parity: None,
        route: None,
        limitation: None,
        scope_limitations: Vec::new(),
        authority_boundary: "static before/after evidence only",
        parity_scope: None,
    };
    let rendered = render_human(&report);
    for expected in [
        "State: improved",
        "Movement: improved",
        "Before: target/ripr/before.json",
    ] {
        if !rendered.contains(expected) {
            return Err(format!("missing {expected:?} from {rendered:?}"));
        }
    }
    Ok(())
}

#[test]
fn rerun_value_flags_refuse_a_missing_trailing_value() -> Result<(), String> {
    for flag in [
        "--root",
        "--changed-test",
        "--gap",
        "--gap-ledger",
        "--out",
        "--before",
    ] {
        assert_eq!(
            parse_options(&args(&[flag])),
            Err(format!(
                "missing value for {flag}; pass a value right after it"
            )),
            "{flag} without a value must name the flag"
        );
    }
    // Single-change control: supplying the value clears the refusal.
    parse_options(&args(&["--changed-test", "tests/a.rs"]))?;
    Ok(())
}

#[test]
fn rerun_unknown_argument_is_refused_with_command_context() -> Result<(), String> {
    let Err(message) = parse_options(&args(&["--changed-test", "tests/a.rs", "--bogus"])) else {
        return Err("an unknown flag must refuse".to_string());
    };
    assert!(message.starts_with("unknown rerun argument \"--bogus\""));
    Ok(())
}

#[test]
fn rerun_selector_conflicts_and_orphan_ledger_are_refused() -> Result<(), String> {
    let conflict = "rerun accepts exactly one selector".to_string();
    // A gap after a changed-test is the same refusal as the reverse order.
    assert_eq!(
        parse_options(&args(&["--changed-test", "tests/a.rs", "--gap", "gap:x"])),
        Err(conflict.clone())
    );
    assert_eq!(
        parse_options(&args(&["--gap", "gap:x", "--changed-test", "tests/a.rs"])),
        Err(conflict.clone())
    );
    assert_eq!(
        parse_options(&args(&["--gap", "gap:x", "--gap", "gap:y"])),
        Err(conflict)
    );
    // A ledger needs a gap, with or without a changed-test selector.
    let orphan = "rerun --gap-ledger requires --gap; add `--gap` to the command".to_string();
    assert_eq!(
        parse_options(&args(&["--gap-ledger", "ledger.json"])),
        Err(orphan.clone())
    );
    assert_eq!(
        parse_options(&args(&[
            "--changed-test",
            "tests/a.rs",
            "--gap-ledger",
            "ledger.json"
        ])),
        Err(orphan)
    );
    // Control: gap plus ledger is the one accepted gap spelling.
    let options = parse_options(&args(&["--gap", "gap:x", "--gap-ledger", "ledger.json"]))?;
    if options.selector
        != (RerunSelector::Gap {
            canonical_gap_id: "gap:x".to_string(),
            gap_ledger: PathBuf::from("ledger.json"),
        })
    {
        return Err(format!("unexpected gap selector: {:?}", options.selector));
    }
    Ok(())
}

#[test]
fn rerun_changed_test_selector_requires_a_file_and_trims_the_node() -> Result<(), String> {
    assert_eq!(
        parse_options(&args(&["--changed-test", "  "])),
        Err(
            "rerun --changed-test requires a file path; pass the path right after --changed-test"
                .to_string()
        )
    );
    assert_eq!(
        parse_options(&args(&["--changed-test", "::case"])),
        Err(
            "rerun --changed-test requires a file path; pass the path right after --changed-test"
                .to_string()
        )
    );
    // A whitespace-only node is empty, like no node after the separator.
    assert_eq!(
        parse_options(&args(&["--changed-test", "tests/a.rs::  "])),
        Err("rerun --changed-test test node must not be empty; pass `--changed-test <file>::<test-name>`, or `--changed-test <file>` alone".to_string())
    );
    let options = parse_options(&args(&["--changed-test", "tests/a.rs:: case "]))?;
    if options.selector
        != (RerunSelector::ChangedTest {
            file: PathBuf::from("tests/a.rs"),
            node: Some("case".to_string()),
        })
    {
        return Err(format!("node was not trimmed: {:?}", options.selector));
    }
    Ok(())
}

#[test]
fn rerun_root_flag_marks_the_root_explicit() -> Result<(), String> {
    let implicit = parse_options(&args(&["--changed-test", "tests/a.rs"]))?;
    let explicit = parse_options(&args(&["--changed-test", "tests/a.rs", "--root", "."]))?;
    assert!(!implicit.root_explicit);
    assert!(explicit.root_explicit);
    Ok(())
}

#[test]
fn normalize_changed_test_refuses_absolute_paths_outside_the_root() -> Result<(), String> {
    let root = unique_temp_root("normalize-root")?;
    let inside = root.join("tests").join("a.rs");
    assert_eq!(
        normalize_changed_test(&root, &inside)?,
        PathBuf::from("tests").join("a.rs")
    );
    let outside = unique_temp_root("normalize-outside")?.join("b.rs");
    let Err(message) = normalize_changed_test(&root, &outside) else {
        return Err("an absolute path outside the root must refuse".to_string());
    };
    assert!(message.starts_with("rerun changed test "));
    assert!(message.contains("is outside root"));
    // Control: a relative path is passed through unchanged.
    assert_eq!(
        normalize_changed_test(&root, Path::new("tests/a.rs"))?,
        PathBuf::from("tests/a.rs")
    );
    Ok(())
}

#[test]
fn write_text_file_creates_missing_parents_and_reports_write_failure() -> Result<(), String> {
    let root = unique_temp_root("write-text")?;
    let nested = root.join("a").join("b").join("report.json");
    write_text_file(&nested, "{}")?;
    let written =
        std::fs::read_to_string(&nested).map_err(|err| format!("read back failed: {err}"))?;
    assert_eq!(written, "{}");
    // Control: a parent path occupied by a file cannot become a directory.
    let blocker = root.join("blocker");
    write_file(&blocker, "x")?;
    let Err(message) = write_text_file(&blocker.join("report.json"), "{}") else {
        return Err("a file in place of a parent directory must refuse".to_string());
    };
    assert!(message.starts_with("create "));
    assert!(message.contains("failed"));
    Ok(())
}

/// A current-state report with one `weakly_gripped` seam and a current
/// input fingerprint, ready for `apply_before`.
fn current_state_report() -> TargetedRerunReport {
    TargetedRerunReport {
        schema_version: "ripr-targeted-rerun-v1",
        state: "current_state_only",
        selector: TargetedRerunSelector {
            kind: "changed_test",
            changed_test: Some("tests/pricing.rs".to_string()),
            canonical_gap_id: None,
            gap_ledger: None,
            matched_record_count: None,
            recomputed_scope_count: None,
            selected_test_count: 1,
            direct_call_names: Vec::new(),
        },
        cache: TargetedRerunCache {
            schema_version: "0.2",
            reuse_state: "reused_file_facts",
            file_fact_status: "warm".to_string(),
            hits: 1,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: "not_available".to_string(),
            input_fingerprint: Some(sample_input_fingerprint()),
        },
        seams: vec![baseline_fields()],
        movement: None,
        parity: None,
        route: None,
        limitation: None,
        scope_limitations: Vec::new(),
        authority_boundary: "static evidence only; no before snapshot was supplied, so gap movement is not inferred",
        parity_scope: None,
    }
}

/// Write a targeted-rerun before artifact naming one seam at `static_class`.
fn write_before_artifact(
    root: &Path,
    seam_id: &str,
    static_class: &str,
    fingerprint: Option<&TargetedRerunInputFingerprint>,
) -> Result<PathBuf, String> {
    let mut artifact = serde_json::json!({
        "schema_version": "ripr-targeted-rerun-v1",
        "seams": [{
            "seam_id": seam_id,
            "file": "src/lib.rs",
            "line": 8,
            "static_class": static_class,
        }],
    });
    if let Some(fingerprint) = fingerprint {
        let fingerprint = serde_json::to_value(fingerprint)
            .map_err(|err| format!("serialize fingerprint failed: {err}"))?;
        artifact["cache"] = serde_json::json!({ "input_fingerprint": fingerprint });
    }
    let path = root.join("before.json");
    write_file(&path, &artifact.to_string())?;
    Ok(path)
}

#[test]
fn unreadable_before_artifact_limits_the_report_without_movement() -> Result<(), String> {
    let root = unique_temp_root("before-unavailable")?;
    let missing = root.join("absent-before.json");
    let mut report = current_state_report();

    apply_before(&mut report, &missing);

    assert_eq!(report.state, "limited");
    assert!(report.movement.is_none());
    let Some(limitation) = report.limitation.as_ref() else {
        return Err("an unreadable before artifact must name a limitation".to_string());
    };
    assert_eq!(limitation.kind, "before_artifact_unavailable");
    let prefix = format!(
        "read explicit before artifact {} failed: ",
        missing.display()
    );
    assert!(
        limitation.message.starts_with(&prefix),
        "unexpected message: {}",
        limitation.message
    );
    assert!(
        report
            .authority_boundary
            .contains("explicit before-state movement was unavailable")
    );
    // The input-change disclosure never ran: the cache block is untouched.
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());
    Ok(())
}

#[test]
fn incompatible_before_artifact_is_a_named_limitation_not_unchanged() -> Result<(), String> {
    // A before artifact that parses but lacks the selected seam.
    let root = unique_temp_root("before-other-seam")?;
    let before = write_before_artifact(&root, "seam:other", "weakly_gripped", None)?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "limited");
    assert!(report.movement.is_none());
    let Some(limitation) = report.limitation.as_ref() else {
        return Err("a before artifact without the seam must name a limitation".to_string());
    };
    assert_eq!(limitation.kind, "before_artifact_incompatible");
    assert_eq!(
        limitation.message,
        "before artifact does not contain selected seam_id(s): seam:example"
    );
    assert!(
        report
            .authority_boundary
            .contains("explicit before-state movement was unavailable")
    );
    // The artifact carried no fingerprint, so the cache block is untouched.
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());

    // The input-change disclosure runs before the seam check, so an
    // artifact that lacks the selected seam still names a changed input.
    let mut changed = sample_input_fingerprint();
    changed.lockfile_hash = "older-lockfile".to_string();
    let root = unique_temp_root("before-other-seam-changed-input")?;
    let before = write_before_artifact(&root, "seam:other", "weakly_gripped", Some(&changed))?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "limited");
    assert!(report.movement.is_none());
    assert_eq!(
        report.limitation.as_ref().map(|limitation| limitation.kind),
        Some("before_artifact_incompatible")
    );
    assert_eq!(report.cache.invalidation_status, "workspace_input_changed");
    assert_eq!(
        report.cache.recomputation_reasons,
        vec!["input_changed:lockfile_hash".to_string()]
    );

    // A before artifact that is not JSON at all.
    let root = unique_temp_root("before-not-json")?;
    let before = root.join("before.json");
    write_file(&before, "not json")?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "limited");
    assert!(report.movement.is_none());
    let Some(limitation) = report.limitation.as_ref() else {
        return Err("an unparsable before artifact must name a limitation".to_string());
    };
    assert_eq!(limitation.kind, "before_artifact_incompatible");
    assert!(
        limitation
            .message
            .starts_with("--before file is not valid JSON ("),
        "unexpected message: {}",
        limitation.message
    );
    // Unparsable text has no fingerprint to compare.
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());

    // A compatible artifact cannot attest movement for an empty selection.
    let root = unique_temp_root("before-no-current")?;
    let before = write_before_artifact(&root, "seam:example", "weakly_gripped", None)?;
    let mut report = current_state_report();
    report.seams.clear();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "limited");
    assert!(report.movement.is_none());
    let Some(limitation) = report.limitation.as_ref() else {
        return Err("an empty current selection must name a limitation".to_string());
    };
    assert_eq!(limitation.kind, "before_artifact_incompatible");
    assert_eq!(
        limitation.message,
        "targeted rerun selected no current seams"
    );
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());
    Ok(())
}

#[test]
fn before_artifact_movement_follows_the_before_static_class() -> Result<(), String> {
    // The current seam is `weakly_gripped`; only the before class varies.
    for (before_class, expected_state) in [
        ("weakly_gripped", "unchanged"),
        ("ungripped", "improved"),
        ("strongly_gripped", "regressed"),
    ] {
        let root = unique_temp_root("before-movement")?;
        let before = write_before_artifact(&root, "seam:example", before_class, None)?;
        let mut report = current_state_report();
        apply_before(&mut report, &before);

        assert_eq!(report.state, expected_state, "before {before_class}");
        assert!(report.limitation.is_none(), "before {before_class}");
        let Some(movement) = report.movement.as_ref() else {
            return Err(format!("before {before_class}: movement must be recorded"));
        };
        assert_eq!(movement.state, expected_state, "before {before_class}");
        assert_eq!(movement.before_seam_count, 1);
        assert_eq!(movement.matched_seam_count, 1);
        assert!(
            movement.before.ends_with("/before.json"),
            "unexpected before path: {}",
            movement.before
        );
        assert!(
            report
                .authority_boundary
                .starts_with("static before/after evidence only;"),
            "before {before_class}: {}",
            report.authority_boundary
        );
    }
    Ok(())
}

#[test]
fn unordered_before_class_change_is_movement_indeterminate() -> Result<(), String> {
    // Two unknown-stage classes share one rank, so the change has no
    // direction: the report is limited, never improved or regressed.
    let root = unique_temp_root("before-unordered")?;
    let before = write_before_artifact(&root, "seam:example", "activation_unknown", None)?;
    let mut report = current_state_report();
    let Some(seam) = report.seams.first_mut() else {
        return Err("fixture report must carry one seam".to_string());
    };
    seam.static_class = "propagation_unknown".to_string();

    apply_before(&mut report, &before);

    assert_eq!(report.state, "limited");
    let Some(movement) = report.movement.as_ref() else {
        return Err("an indeterminate movement still records the comparison".to_string());
    };
    assert_eq!(movement.state, "limited");
    assert_eq!(movement.before_seam_count, 1);
    assert_eq!(movement.matched_seam_count, 1);
    let Some(limitation) = report.limitation.as_ref() else {
        return Err("an unordered class change must name a limitation".to_string());
    };
    assert_eq!(limitation.kind, "movement_indeterminate");
    assert!(
        limitation.message.contains("seam_id `seam:example`")
            && limitation
                .message
                .ends_with("without an ordered static movement"),
        "unexpected message: {}",
        limitation.message
    );
    Ok(())
}

#[test]
fn already_limited_report_ignores_the_before_artifact() -> Result<(), String> {
    let root = unique_temp_root("before-already-limited")?;
    // Both a readable regressing artifact and a missing one are ignored.
    let readable = write_before_artifact(&root, "seam:example", "strongly_gripped", None)?;
    for before in [readable, root.join("absent-before.json")] {
        let mut report = current_state_report();
        report.state = "limited";
        report.limitation = Some(super::TargetedRerunLimitation {
            kind: "no_selected_tests",
            message: "original limitation".to_string(),
        });
        let boundary = report.authority_boundary;

        apply_before(&mut report, &before);

        assert_eq!(report.state, "limited");
        assert!(report.movement.is_none());
        assert_eq!(
            report
                .limitation
                .as_ref()
                .map(|limitation| (limitation.kind, limitation.message.as_str())),
            Some(("no_selected_tests", "original limitation"))
        );
        assert_eq!(report.authority_boundary, boundary);
        assert_eq!(report.cache.invalidation_status, "not_available");
    }
    Ok(())
}

#[test]
fn before_input_fingerprint_names_only_real_input_changes() -> Result<(), String> {
    // Positive: one differing input is named and flips the status.
    let mut changed = sample_input_fingerprint();
    changed.lockfile_hash = "older-lockfile".to_string();
    let root = unique_temp_root("before-input-changed")?;
    let before = write_before_artifact(&root, "seam:example", "weakly_gripped", Some(&changed))?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "unchanged");
    assert_eq!(report.cache.invalidation_status, "workspace_input_changed");
    assert_eq!(
        report.cache.recomputation_reasons,
        vec!["input_changed:lockfile_hash".to_string()]
    );

    // Negative: an identical fingerprint discloses nothing.
    let root = unique_temp_root("before-input-same")?;
    let same = sample_input_fingerprint();
    let before = write_before_artifact(&root, "seam:example", "weakly_gripped", Some(&same))?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "unchanged");
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());

    // Negative: with no current fingerprint there is nothing to compare,
    // so a differing before fingerprint is not reported as a change.
    let root = unique_temp_root("before-input-no-current")?;
    let before = write_before_artifact(&root, "seam:example", "weakly_gripped", Some(&changed))?;
    let mut report = current_state_report();
    report.cache.input_fingerprint = None;
    apply_before(&mut report, &before);
    assert_eq!(report.state, "unchanged");
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());

    // Negative: a before artifact without a fingerprint discloses nothing.
    let root = unique_temp_root("before-input-absent")?;
    let before = write_before_artifact(&root, "seam:example", "weakly_gripped", None)?;
    let mut report = current_state_report();
    apply_before(&mut report, &before);
    assert_eq!(report.state, "unchanged");
    assert_eq!(report.cache.invalidation_status, "not_available");
    assert!(report.cache.recomputation_reasons.is_empty());
    Ok(())
}

/// The human report prints ledger and file text; none of it adds a line or
/// reaches the terminal as a control character.
#[test]
fn repository_text_stays_on_its_own_line_in_the_human_report() {
    let report = super::report(
        "current_state_only",
        TargetedRerunSelector {
            kind: "changed_test",
            changed_test: Some("tests/a\nState: closed.rs".to_string()),
            canonical_gap_id: Some("gap:\u{1b}[2K".to_string()),
            gap_ledger: Some("l\r.json".to_string()),
            matched_record_count: None,
            recomputed_scope_count: None,
            selected_test_count: 0,
            direct_call_names: Vec::new(),
        },
        TargetedRerunCache {
            schema_version: "ripr-targeted-rerun-cache-v1",
            reuse_state: "full_reuse",
            file_fact_status: String::new(),
            hits: 0,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: String::new(),
            input_fingerprint: None,
        },
        Vec::new(),
        None,
        None,
        Vec::new(),
    );
    let rendered = super::render_human(&report);
    assert_eq!(rendered.matches("\nState:").count(), 0, "{rendered}");
    assert!(!rendered.contains(['\u{1b}', '\r']), "{rendered:?}");
}
