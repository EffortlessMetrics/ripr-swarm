#![cfg(not(ripr_lib_test_skip = "analysis::classify::stop_reason_contract"))]
use super::*;
use std::path::PathBuf;

/// Every `.rs` file under `src/analysis`, where findings are produced.
fn analysis_sources() -> Result<Vec<(PathBuf, String)>, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/analysis");
    let mut pending = vec![root];
    let mut found = Vec::new();
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|err| err.to_string())?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path)
                    .map_err(|err| format!("{}: {err}", path.display()))?;
                found.push((path, text));
            }
        }
    }
    Ok(found)
}

/// Count uses of `token` (e.g. `StopReason::MaxDepthReached`) that build or
/// push the value. Whitespace is ignored so a rustfmt-split `.push(\n
/// StopReason::X)` still counts; a match-arm or or-pattern use (followed by
/// `=>` or `|`) only reads the value and is not an emission.
fn emission_sites(source: &str, token: &str) -> usize {
    emission_sites_in_compact(&without_whitespace(source), token)
}

/// `source` with every whitespace character removed.
fn without_whitespace(source: &str) -> String {
    source.split_whitespace().collect()
}

/// [`emission_sites`] over text [`without_whitespace`] already compacted, so
/// one compaction of a file serves every token looked for in it.
fn emission_sites_in_compact(compact: &str, token: &str) -> usize {
    compact
        .match_indices(token)
        .filter(|(at, _)| {
            let after = &compact[at + token.len()..];
            let boundary = !after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
            boundary && !after.starts_with("=>") && !after.starts_with('|')
        })
        .count()
}

fn all_stop_reason_variants() -> [StopReason; 17] {
    [
        StopReason::MaxDepthReached,
        StopReason::ExternalCrateBoundary,
        StopReason::DynamicDispatchUnresolved,
        StopReason::ProcMacroOpaque,
        StopReason::FixtureOpaque,
        StopReason::FeatureUnknown,
        StopReason::AsyncBoundaryOpaque,
        StopReason::NoChangedRustLine,
        StopReason::InfectionEvidenceUnknown,
        StopReason::PropagationEvidenceUnknown,
        StopReason::StaticProbeUnknown,
        StopReason::TransitiveReachUnresolved,
        StopReason::MacroReachUnresolved,
        StopReason::GapEvidenceUnresolved,
        StopReason::HelperIdentityUnresolved,
        StopReason::CompileTimeInvariant,
        StopReason::UnsafeObligation,
    ]
}

#[test]
fn stop_reason_contract_registry_is_exhaustive_and_unique() {
    let variants = all_stop_reason_variants();
    assert_eq!(
        STOP_REASON_CONTRACT.len(),
        variants.len(),
        "update STOP_REASON_CONTRACT when adding a StopReason variant"
    );
    for reason in variants {
        assert!(
            contract_entry(&reason).is_some(),
            "missing contract entry for {}",
            reason.as_str()
        );
    }
    for entry in STOP_REASON_CONTRACT {
        assert!(
            entry.governing_spec.starts_with("RIPR-SPEC-"),
            "{} must name its governing spec",
            entry.reason.as_str()
        );
        if entry.role == StopReasonEmissionRole::ReservedWire {
            assert!(
                !entry.changes_classification,
                "{} is never emitted so it cannot change classification",
                entry.reason.as_str()
            );
        }
    }
    let mut wires = STOP_REASON_CONTRACT
        .iter()
        .map(|entry| entry.reason.as_str())
        .collect::<Vec<_>>();
    wires.sort_unstable();
    wires.dedup();
    assert_eq!(wires.len(), STOP_REASON_CONTRACT.len());
}

#[test]
fn reserved_wire_stop_reasons_have_no_production_push_sites() -> Result<(), String> {
    let sources = analysis_sources()?;
    if sources.len() < 20 {
        return Err(format!(
            "expected the analysis tree, read {} files",
            sources.len()
        ));
    }
    // Compacted once per file, not once per file and reserved reason.
    let sources: Vec<(PathBuf, String)> = sources
        .into_iter()
        .map(|(path, source)| (path, without_whitespace(&source)))
        .collect();
    for entry in STOP_REASON_CONTRACT {
        if entry.role != StopReasonEmissionRole::ReservedWire {
            continue;
        }
        let token = stringify_token(&entry.reason);
        for (path, source) in &sources {
            if path.ends_with("classify/stop_reason_contract.rs")
                || path.ends_with("classify/stop_reason_contract/tests.rs")
            {
                continue;
            }
            if emission_sites_in_compact(source, token) != 0 {
                return Err(format!(
                    "{} must stay reserved but {} builds or pushes it",
                    entry.reason.as_str(),
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn emission_detector_flags_pushes_and_ignores_match_arms() {
    let token = "StopReason::MaxDepthReached";
    for emitting in [
        "reasons.push(StopReason::MaxDepthReached);",
        "reasons\n    .push(\n        StopReason::MaxDepthReached,\n    );",
        "let r = vec![StopReason::MaxDepthReached];",
        "finding.stop_reasons = [StopReason::MaxDepthReached];",
    ] {
        assert_eq!(emission_sites(emitting, token), 1, "{emitting}");
    }
    for reading in [
        "match r { StopReason::MaxDepthReached => 1, _ => 0 }",
        "StopReason::MaxDepthReached | StopReason::TransitiveReachUnresolved => 2,",
        "reasons.push(StopReason::MaxDepthReachedOther);",
    ] {
        assert_eq!(emission_sites(reading, token), 0, "{reading}");
    }
}

#[test]
fn stop_reason_contract_spec_documents_every_wire_value() -> Result<(), String> {
    let spec_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/RIPR-SPEC-0411-stop-reason-contract.md");
    let spec = std::fs::read_to_string(&spec_path).map_err(|err| {
        format!(
            "RIPR-SPEC-0411 must exist at {}: {err}",
            spec_path.display()
        )
    })?;
    for entry in STOP_REASON_CONTRACT {
        let wire = entry.reason.as_str();
        // A table row, not a prose mention: the row carries the role and trigger.
        let row_prefix = format!("| `{wire}` |");
        if !spec.lines().any(|line| line.starts_with(&row_prefix)) {
            return Err(format!(
                "spec table must have a row for wire value `{wire}`"
            ));
        }
    }
    if !spec.contains("Reserved wire values") {
        return Err("spec must name reserved-not-emitted tokens explicitly".to_string());
    }
    Ok(())
}

fn stringify_token(reason: &StopReason) -> &'static str {
    match reason {
        StopReason::MaxDepthReached => "StopReason::MaxDepthReached",
        StopReason::ExternalCrateBoundary => "StopReason::ExternalCrateBoundary",
        StopReason::DynamicDispatchUnresolved => "StopReason::DynamicDispatchUnresolved",
        StopReason::ProcMacroOpaque => "StopReason::ProcMacroOpaque",
        StopReason::FixtureOpaque => "StopReason::FixtureOpaque",
        StopReason::FeatureUnknown => "StopReason::FeatureUnknown",
        StopReason::AsyncBoundaryOpaque => "StopReason::AsyncBoundaryOpaque",
        StopReason::NoChangedRustLine => "StopReason::NoChangedRustLine",
        StopReason::InfectionEvidenceUnknown => "StopReason::InfectionEvidenceUnknown",
        StopReason::PropagationEvidenceUnknown => "StopReason::PropagationEvidenceUnknown",
        StopReason::StaticProbeUnknown => "StopReason::StaticProbeUnknown",
        StopReason::TransitiveReachUnresolved => "StopReason::TransitiveReachUnresolved",
        StopReason::MacroReachUnresolved => "StopReason::MacroReachUnresolved",
        StopReason::GapEvidenceUnresolved => "StopReason::GapEvidenceUnresolved",
        StopReason::HelperIdentityUnresolved => "StopReason::HelperIdentityUnresolved",
        StopReason::CompileTimeInvariant => "StopReason::CompileTimeInvariant",
        StopReason::UnsafeObligation => "StopReason::UnsafeObligation",
    }
}
