#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::domain::{OracleStrength, ProbeFamily, StageState};
use crate::output::agent_seam_packets::validate_agent_gap_record_packet;
use crate::output::typescript_packet_projection::tests::complete_finding;

#[test]
fn a_forged_gap_binding_never_yields_a_gap_start() {
    for subject in [
        "seam:src/lib.rs:1",
        "gap:python:",
        "gap:python:pricing/core.py:f:\nx",
        "gap:typescript:typescript_preview:",
        "gap:typescript:typescript_preview:a b",
    ] {
        let command = repair_start_command(".", "", subject, Some("HEAD~1"));
        assert!(!command.contains("--gap-id"), "{subject}: {command}");
        assert!(!command.contains("--seam-id"), "{subject}: {command}");
    }
    let ok = repair_start_command(".", "", "gap:typescript:typescript_preview:1a2b", Some("B"));
    assert!(ok.contains("--gap-id"), "{ok}");
    let python = repair_start_command(".", "", PY_GAP, Some("B"));
    assert!(python.contains("--gap-id"), "{python}");
}

#[test]
fn a_malformed_binding_fallback_drops_the_store_flag() {
    let store = " --store /tmp/s";
    for (subject, base) in [
        ("seam:src/lib.rs:1", "HEAD~1"),
        ("gap:typescript:typescript_preview:1a2b", "  "),
    ] {
        let command = repair_start_command(".", store, subject, Some(base));
        assert!(!command.contains("--store"), "{subject}: {command}");
        assert!(command.starts_with("ripr check --root"), "{command}");
    }
    let ok = repair_start_command(
        ".",
        store,
        "gap:typescript:typescript_preview:1a2b",
        Some("B"),
    );
    assert!(ok.contains("--gap-id"), "{ok}");
}

fn gap_of(finding: &Finding) -> String {
    typescript_canonical_gap_id(&finding.id)
}

/// A workspace root where the `complete_finding` packet resolves: the probe
/// file (`src/discount.ts`, reached at line 3) and the related test file
/// (`tests/discount.test.ts`) both exist, and the verify display
/// (`jest tests/discount.test.ts`) names the surface.
fn startable_root() -> Result<(std::path::PathBuf, impl FnOnce()), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-gap-start-{stamp}-{}", std::process::id()));
    for (relative, contents) in [
        ("src/discount.ts", "export function a() {\n  return 1;\n}\n"),
        (
            "tests/discount.test.ts",
            "import { a } from '../src/discount';\ntest('a', () => { expect(a()).toBe(1); });\n",
        ),
    ] {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|error| format!("mkdir: {error}"))?;
        std::fs::write(&path, contents).map_err(|error| format!("write: {error}"))?;
    }
    let cleanup_root = root.clone();
    let cleanup = move || {
        let _ = std::fs::remove_dir_all(&cleanup_root);
    };
    Ok((root, cleanup))
}

/// An effect-family finding whose strong borrowed assertion is not
/// confirmed still projects a diagnostic record, but with
/// `agent_packet.eligible = false`; only the shared validator refuses it.
fn ineligible_finding() -> Finding {
    let mut finding = complete_finding();
    finding.probe.family = ProbeFamily::SideEffect;
    finding.related_tests[0].oracle_strength = OracleStrength::Strong;
    finding.ripr.reveal.observe.state = StageState::Weak;
    finding
}

#[test]
fn a_validated_record_is_startable_and_resolves() -> Result<(), String> {
    let (root, cleanup) = startable_root()?;
    let proof = (|| -> Result<(), String> {
        let finding = complete_finding();
        if startable_typescript_gap_record_in(&finding, &root).is_none() {
            return Err("control: the complete finding must be startable".to_string());
        }
        match lookup_gap_start(std::slice::from_ref(&finding), &gap_of(&finding), &root) {
            GapStartLookup::Ready(_) => Ok(()),
            _ => Err("control: the complete finding must resolve Ready".to_string()),
        }
    })();
    cleanup();
    proof
}

#[test]
fn a_record_the_shared_validator_refuses_is_neither_startable_nor_ready() -> Result<(), String> {
    let (root, cleanup) = startable_root()?;
    let proof = (|| -> Result<(), String> {
        let finding = ineligible_finding();
        let record = typescript_gap_record_for(&finding)
            .ok_or("the ineligible finding must retain a diagnostic record")?;
        if validate_agent_gap_record_packet(&record).is_ok() {
            return Err("the record must be refused by the shared validator".to_string());
        }
        if startable_typescript_gap_record_in(&finding, &root).is_some() {
            return Err("an ineligible record must not be startable".to_string());
        }
        match lookup_gap_start(std::slice::from_ref(&finding), &gap_of(&finding), &root) {
            GapStartLookup::NotReady { .. } => Ok(()),
            _ => Err("an ineligible record must resolve NotReady".to_string()),
        }
    })();
    cleanup();
    proof
}

#[test]
fn a_static_limited_finding_is_not_a_start() -> Result<(), String> {
    let (root, cleanup) = startable_root()?;
    let proof = (|| -> Result<(), String> {
        let mut finding = complete_finding();
        finding.class = crate::domain::ExposureClass::StaticUnknown;
        if startable_typescript_gap_record_in(&finding, &root).is_some() {
            return Err("a static-limited finding must not be startable".to_string());
        }
        match lookup_gap_start(std::slice::from_ref(&finding), &gap_of(&finding), &root) {
            GapStartLookup::NotReady { .. } => Ok(()),
            _ => Err("a static-limited finding must resolve NotReady".to_string()),
        }
    })();
    cleanup();
    proof
}

/// #15926: a no-path finding whose owner nothing in the workspace names
/// is a test-side gap, not a static limit; dropping the marker or adding
/// a named limitation keeps it limited.
#[test]
fn an_unreferenced_no_path_owner_is_not_static_limited() -> Result<(), String> {
    let unreferenced = || {
        let mut finding = complete_finding();
        finding.class = crate::domain::ExposureClass::NoStaticPath;
        finding.ripr.reach.state = StageState::No;
        finding.ripr.reach.summary = format!(
            "no caller of the owner {}",
            crate::domain::UNREFERENCED_IN_WORKSPACE
        );
        finding
    };
    if !unreferenced().is_unreferenced_no_static_path() {
        return Err("fixture: the finding must read as unreferenced".to_string());
    }
    if finding_is_static_limited(&unreferenced()) {
        return Err("an unreferenced no-path owner must not be static-limited".to_string());
    }
    let mut referenced = unreferenced();
    referenced.ripr.reach.summary = "no caller of the owner".to_string();
    if !finding_is_static_limited(&referenced) {
        return Err("a referenced no-path finding stays static-limited".to_string());
    }
    let mut named = unreferenced();
    named.static_limit_kind = Some(crate::domain::StaticLimitKind::ProofHarnessNotEvaluated);
    if !finding_is_static_limited(&named) {
        return Err("a named limitation stays static-limited".to_string());
    }
    Ok(())
}

const PY_GAP: &str =
    "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20";

#[test]
fn python_gap_subjects_need_a_printable_tail() {
    assert!(is_python_gap_bound_subject(PY_GAP));
    assert!(is_gap_bound_subject(PY_GAP));
    for forged in [
        "gap:python:",
        "gap:python:   ",
        "gap:python:a\tb",
        "gap:perl:x",
    ] {
        assert!(!is_python_gap_bound_subject(forged), "{forged:?}");
    }
}

/// A Python finding carrying `PY_GAP`; its record comes from check JSON,
/// so the lookup's fail-closed branches are exercised here and the Ready
/// path end to end in `installed_python_typescript_journeys`.
fn python_finding() -> Finding {
    let mut finding = complete_finding();
    finding.language = Some(crate::domain::LanguageId::Python);
    finding.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: PY_GAP.to_string(),
        language: "python".to_string(),
        file: "pricing/core.py".to_string(),
        owner: "bulk_discount_rate".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "units>=20".to_string(),
    });
    finding
}

#[test]
fn a_python_lookup_fails_closed_without_one_validated_record() -> Result<(), String> {
    let finding = python_finding();
    let typescript = complete_finding();
    if !matches!(
        lookup_python_gap_start(std::slice::from_ref(&typescript), "{}", ".", PY_GAP),
        GapStartLookup::NoSuchGap
    ) {
        return Err("a non-Python finding must not resolve a Python gap".to_string());
    }
    if !matches!(
        lookup_python_gap_start(
            std::slice::from_ref(&finding),
            "{}",
            ".",
            &format!("{PY_GAP}_forged")
        ),
        GapStartLookup::NoSuchGap
    ) {
        return Err("a forged id must resolve NoSuchGap".to_string());
    }
    let twice = [finding.clone(), finding.clone()];
    let mut limited = finding.clone();
    limited.class = crate::domain::ExposureClass::StaticUnknown;
    for (findings, json, what) in [
        (&twice[..], "{}", "duplicate findings"),
        (
            std::slice::from_ref(&limited),
            "{}",
            "a static-limited finding",
        ),
        (
            std::slice::from_ref(&finding),
            "not json",
            "unparseable check JSON",
        ),
        (
            std::slice::from_ref(&finding),
            r#"{"findings":[]}"#,
            "check JSON with no record",
        ),
    ] {
        if !matches!(
            lookup_python_gap_start(findings, json, ".", PY_GAP),
            GapStartLookup::NotReady { .. }
        ) {
            return Err(format!("{what} must resolve NotReady"));
        }
    }
    Ok(())
}

/// The actionability flip: a Python finding with no repair card still
/// projects a record, and only the shared validator keeps it from
/// starting, in the lookup and in the printed start alike.
#[test]
fn a_python_record_the_shared_validator_refuses_is_not_a_start() -> Result<(), String> {
    let finding = python_finding();
    let output = crate::app::tests::check_output_with(vec![finding.clone()]);
    let config = crate::config::RiprConfig::default();
    let check_json = crate::output::json::render_with_config(&output, &config, None);
    let records = crate::output::gap_decision_ledger::check_output_gap_records(&check_json, ".")?;
    let record = records
        .iter()
        .find(|record| record.language == "python" && record.canonical_gap_id == PY_GAP)
        .ok_or("control: the carded-less finding must still project a Python record")?;
    if validate_agent_gap_record_packet(record).is_ok() {
        return Err("control: the shared validator must refuse the record".to_string());
    }
    if !matches!(
        lookup_python_gap_start(std::slice::from_ref(&finding), &check_json, ".", PY_GAP),
        GapStartLookup::NotReady { .. }
    ) {
        return Err("a refused record must resolve NotReady".to_string());
    }
    if startable_python_gap_record(&output, &config, &finding).is_some() {
        return Err("a refused record must not be a printed start".to_string());
    }
    if !startable_python_finding_ids(&output, &config).is_empty() {
        return Err("a refused record must not be listed as a start".to_string());
    }
    Ok(())
}

#[test]
fn a_python_start_sees_every_finding_that_shares_its_gap() {
    let finding = python_finding();
    let output = crate::app::tests::check_output_with(vec![finding.clone(), finding.clone()]);
    let config = crate::config::RiprConfig::default();
    assert!(startable_python_gap_record(&output, &config, &finding).is_none());
    assert!(startable_python_finding_ids(&output, &config).is_empty());
}

#[test]
fn an_unknown_gap_id_is_no_such_gap() -> Result<(), String> {
    fn proof(root: &Path) -> Result<(), String> {
        let finding = complete_finding();
        match lookup_gap_start(
            std::slice::from_ref(&finding),
            "gap:typescript:typescript_preview:00000000",
            root,
        ) {
            GapStartLookup::NoSuchGap => Ok(()),
            _ => Err("an unknown id must resolve NoSuchGap".to_string()),
        }
    }
    let (root, cleanup) = startable_root()?;
    let result = proof(&root);
    cleanup();
    result
}

const MULTI_MISSING: &str = "A strong Python oracle reaches `discount`, but static evidence does not place a related test input at the changed predicate boundary. The changed predicate `rate < 0 or rate >= 1` holds 2 relational comparisons; static evidence cannot establish which boundary a related test call pins.";

fn no_card_record() -> GapRecord {
    GapRecord {
        static_limit_kind: Some(
            crate::output::gap_decision_ledger::PYTHON_REPAIR_CARD_UNAVAILABLE_STATIC_LIMIT_KIND
                .to_string(),
        ),
        ..GapRecord::default()
    }
}

#[test]
fn a_declined_multi_comparison_gap_names_the_reason_and_rows() {
    // #13790: the owner already refused; the reason gains the cause and
    // the by-hand shape.
    let mut finding = complete_finding();
    finding.missing = vec![MULTI_MISSING.to_string()];
    finding.activation.missing_discriminators.clear();
    let reason = python_not_ready_reason(
        &finding,
        &no_card_record(),
        "is not agent-packet eligible: not_repairable".to_string(),
    );
    assert_eq!(
        reason,
        "is not agent-packet eligible: not_repairable (the changed predicate `rate < 0 or rate >= 1` holds 2 comparisons, so static evidence cannot tell which boundary a test pins).\nBy hand: add one test row per boundary (`rate == 0`, `rate == 1`)"
    );
}

#[test]
fn a_generic_no_card_decline_carries_the_shared_explanation() {
    let owner = "is not agent-packet eligible: not_repairable".to_string();
    let mut finding = complete_finding();
    finding.activation.missing_discriminators.clear();
    finding.missing = vec![
        "A strong Python oracle reaches `pack`, but its assertion does not observe the changed owner's output.".to_string(),
    ];
    assert_eq!(
        python_not_ready_reason(&finding, &no_card_record(), owner.clone()),
        format!(
            "{owner} ({})",
            crate::output::human::python_no_card_generic_reason(&finding.missing)
        )
    );
    finding.missing.clear();
    assert_eq!(
        python_not_ready_reason(&finding, &no_card_record(), owner.clone()),
        format!("{owner} (static evidence names no concrete missing check)")
    );
}

#[test]
fn other_declines_keep_the_owner_reason_unchanged() {
    let owner = "is not agent-packet eligible: not_repairable".to_string();
    let mut finding = complete_finding();
    finding.activation.missing_discriminators.clear();
    // A record that is not the no-repair-card decline: unchanged, even
    // when the Missing check names several comparisons.
    finding.missing = vec![MULTI_MISSING.to_string()];
    assert_eq!(
        python_not_ready_reason(&finding, &GapRecord::default(), owner.clone()),
        owner
    );
}

#[test]
fn a_bare_not_repairable_reason_reads_in_plain_words() {
    // #19533: the validator's bare wire token never reaches the refusal.
    assert_eq!(
        plain_not_ready_reason("is not agent-packet eligible: not_repairable"),
        "ripr has no bounded repair route and verify command for this gap"
    );
    assert_eq!(
        plain_not_ready_reason(
            "is not agent-packet eligible: not_repairable (the predicate holds 2 comparisons).\nBy hand: add rows"
        ),
        "ripr has no bounded repair route and verify command for this gap (the predicate holds 2 comparisons).\nBy hand: add rows"
    );
    // Negative: a named reason, another reason and a longer token sharing the
    // prefix all pass through unchanged.
    for unchanged in [
        "is not agent-packet eligible: a test already observes this gap, so there is no repair to drive",
        "is not agent-packet eligible",
        "several findings carry this gap id",
        "is not agent-packet eligible: not_repairable_or_missing_anchor",
    ] {
        assert_eq!(plain_not_ready_reason(unchanged), unchanged);
    }
}
