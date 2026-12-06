//! Perl preview → complete repair-packet projection (RIPR-SPEC-0064, ADR 0019).
//!
//! This module implements the **projection** side of the Perl-actionability
//! gate mandated by [ADR 0019](../../docs/adr/0019-language-adapters-reuse-shared-packet-contract.md):
//! it reads `perl_*:` evidence lines from a `preview`-language Perl finding
//! and — when every fail-closed precondition holds — builds a `GapRecord`
//! that can be fed to the **shared** Rust validator
//! `validate_agent_gap_record_packet` to determine `repair_packet_ready`.
//!
//! Architectural constraints (non-negotiable, ADR 0019 §55-86):
//! - The validator lives in `output::agent_seam_packets`; this module may call
//!   it because both modules are inside `output/`.
//! - Analysis modules (`analysis/**`) must NOT import `crate::output`, so the
//!   projection CANNOT live there.
//! - No parallel Perl-specific completeness validator is introduced.
//!   The only flip gate is `validate_agent_gap_record_packet(..) == Ok(())`.
//! - A Perl-local `repair_packet_ready` boolean or bespoke renderer is
//!   forbidden (ADR 0019 §83-86).
//!
//! This projection mirrors `typescript_gap_record_for`
//! (`output/typescript_packet_projection.rs`). It reads the producer-owned
//! `perl_*:` evidence keys once, projects them into the shared `GapRecord`
//! container, derives the public advisory card view from that projection, and
//! serializes a redacted advisory `GapRecord` for ledger rehydration. JSON,
//! SARIF, human, GitHub, Markdown and ledger output therefore share one
//! construction authority instead of rebuilding Perl semantics per renderer.
//!
//! The public record remains preview-advisory only: no public repair packet,
//! receipt delegation, gate, badge or support authority is emitted. Strict
//! validator parity below is producer scaffolding for future promotion; it is
//! not public output authority.

use crate::domain::{
    EvidenceState, ExposureClass, Finding, LanguageId, LanguageStatus, OracleStrength, RelatedTest,
    perl_suggested_related_test,
};
use crate::output::gap_decision_ledger::{
    GapAnchor, GapRecord, GapRepairRoute, ProjectionEligibility,
};
use crate::output::preview_card_projection::{
    PreviewCardProjection, PreviewCardRawEvidenceRef, preview_card_projection_json_value,
};
use crate::output::receipt_write::receipt_write_command;
use serde_json::Value;
use std::collections::BTreeMap;

/// The authority-boundary string carried by all Perl preview packets.
///
/// Matches the TypeScript projection's
/// `TS_AUTHORITY_BOUNDARY` — `preview_advisory_only` is the cross-language
/// constant (ADR 0019 §71-73: render via the shared helpers, do not fork).
pub(crate) const PERL_AUTHORITY_BOUNDARY: &str = "preview_advisory_only";

/// Project a Perl preview finding into a `GapRecord` for shared-validator
/// consumption, applying every fail-closed precondition (P-language through
/// P-missing-disc).
///
/// Returns `None` whenever ANY precondition fails — the false case requires
/// no positive proof. Only `Ok(())` from the shared validator leads to a flip.
///
/// # Preconditions checked (fail-closed)
/// - P-language: `finding.language == Perl` and `language_status == Preview`
/// - P-class: `finding.class == WeaklyExposed` (the only class the preview
///   card / projection accepts)
/// - P-dynamic: no dynamic-or-partial-boundary sentinel evidence
///   (`perl_dynamic_boundary: true` / `perl_boundary_status: dynamic` /
///   `perl_packet_status: partial` / `perl_fact_packet_status: partial`)
/// - P-gap: the finding carries a `canonical_gap` (source of the gap id)
/// - P-repair-kind / P-target-shape / P-test-location / P-assertion /
///   P-verify: the corresponding `perl_*:` evidence keys are present
/// - P-stop / P-must-not-change: at least one `perl_stop_if:` and one
///   `perl_must_not_change:` line
/// - P-related-test: the declared file/name identifies exactly one retained
///   oracle-related test
/// - P-missing-disc: at least one canonical activation missing discriminator,
///   or the producer's explicit `perl_missing_discriminator:` fallback
pub(crate) fn perl_gap_record_for(finding: &Finding) -> Option<GapRecord> {
    // P-language + P-status: only Perl preview findings are eligible.
    if finding.language != Some(LanguageId::Perl)
        || finding.language_status != Some(LanguageStatus::Preview)
    {
        return None;
    }

    // P-class: the preview projection accepts only WeaklyExposed (mirrors
    // public preview visibility contract.
    if finding.class != ExposureClass::WeaklyExposed {
        return None;
    }

    // P-dynamic: fail closed on any dynamic/partial-boundary sentinel.
    if has_dynamic_or_partial_boundary(finding) {
        return None;
    }

    // P-gap: the canonical gap is the source of the gap id (Perl findings
    // carry it on the Finding struct; TS re-derives from the probe id).
    let canonical_gap = finding.canonical_gap.as_ref()?;
    let canonical_gap_id = canonical_gap.id.clone();

    // P-repair-kind / P-target-shape / P-test-location / P-assertion /
    // P-verify: every required perl_* evidence key must be present.
    let repair_kind = evidence_value(finding, "perl_repair_kind: ")?;
    let _target_test_shape = evidence_value(finding, "perl_target_test_shape: ")?;
    let suggested_assertion = evidence_value(finding, "perl_suggested_assertion: ")?;
    let verify_command = evidence_value(finding, "perl_verify_command: ")?;

    // P-stop / P-must-not-change: at least one of each (mirrors the preview
    // card's non-empty requirement).
    let stop_conditions = evidence_values(finding, "perl_stop_if: ");
    if stop_conditions.is_empty() {
        return None;
    }
    let must_not_change = evidence_values(finding, "perl_must_not_change: ");
    if must_not_change.is_empty() {
        return None;
    }

    // Keep the producer's location, assertion and command beside the same
    // declared test; consumers do not make another ranking decision.
    let related_test = perl_suggested_related_test(finding)?;
    let target_file = related_test.file.display().to_string().replace('\\', "/");

    // P-missing-disc: at least one named missing discriminator. Canonical
    // activation evidence wins; the producer's explicit Perl evidence key is
    // the compatibility fallback the public preview contract already used.
    let missing_discriminator = finding
        .activation
        .missing_discriminators
        .first()
        .map(|d| d.value.clone())
        .or_else(|| evidence_value(finding, "perl_missing_discriminator: ").map(str::to_string));
    if missing_discriminator.is_none() {
        return None;
    }

    // Build the receipt command (mirrors the TS receipt shape — no external
    // provider, no curl/http; the shared validator only checks non-empty).
    let receipt_command = perl_receipt_command(&canonical_gap_id, verify_command);

    // route_kind: map the Perl repair kind onto the shared Rust taxonomy.
    // (Mirrors `perl_route_kind` at gap_decision_ledger.rs:1142-1154 — kept
    // private here to avoid cross-module visibility churn; the two must stay
    // in lockstep. If they drift, the validator-parity test catches it.)
    let route_kind = perl_route_kind_for(repair_kind);

    let repair_route = GapRepairRoute {
        route_kind: route_kind.to_string(),
        target_file: Some(target_file.clone()),
        related_test: Some(format!("{target_file}::{}", related_test.name)),
        assertion_shape: Some(suggested_assertion.to_string()),
        missing_discriminator,
        changed_behavior: None,
        target_line: if related_test.line > 0 {
            Some(related_test.line as u64)
        } else {
            None
        },
        inspection_command: None,
        proposed_target: None,
        stop_conditions,
    };

    // Anchor: probe location + owner from the canonical gap (Perl fixtures
    // carry the owner on canonical_gap; probe.owner is often None).
    let probe_file = finding
        .probe
        .location
        .file
        .display()
        .to_string()
        .replace('\\', "/");
    let probe_line = finding.probe.location.line as u64;
    let owner_name = finding
        .probe
        .owner
        .as_ref()
        .and_then(|sym| sym.0.rsplit("::").next().map(ToString::to_string))
        .or_else(|| {
            canonical_gap
                .owner
                .rsplit("::")
                .next()
                .map(ToString::to_string)
                .or_else(|| Some(canonical_gap.owner.clone()))
        });
    let anchor = GapAnchor {
        file: Some(probe_file),
        line: Some(probe_line),
        owner: owner_name,
        dedupe_fingerprint: Some(finding.id.clone()),
    };

    // Projection eligibility: mark agent_packet eligible (validator cond. 1).
    let mut projection_eligibility = BTreeMap::new();
    projection_eligibility.insert(
        "agent_packet".to_string(),
        ProjectionEligibility {
            eligible: true,
            reason: "Perl preview complete-contract projection (RIPR-SPEC-0064, ADR 0019)"
                .to_string(),
        },
    );

    Some(GapRecord {
        source_currentness: Some(finding.source_currentness.as_str().to_string()),
        gap_id: finding.id.clone(),
        canonical_gap_id,
        seam_id: None,
        kind: "perl_preview_boundary".to_string(),
        language: LanguageId::Perl.as_str().to_string(),
        language_status: LanguageStatus::Preview.as_str().to_string(),
        scope: "diff".to_string(),
        evidence_class: finding.class.as_str().to_string(),
        gap_state: EvidenceState::Unknown.as_str().to_string(),
        policy_state: "preview".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(repair_route),
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(anchor),
        evidence_ids: vec![finding.id.clone()],
        projection_eligibility,
        verification_commands: vec![verify_command.to_string()],
        command_specs: None,
        receipt_command: Some(receipt_command),
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: PERL_AUTHORITY_BOUNDARY.to_string(),
        typescript_package_root: None,
        verify_cwd: None,
    })
}

/// Derive the receipt command for a Perl preview finding.
///
/// The canonical `ripr receipt write` form (RIPR-SPEC-0079), the same builder
/// the TypeScript projection uses, with no external provider, curl, or http
/// request. It feeds only the shared validator, which checks that
/// `receipt_command` is non-empty (`agent_seam_packets.rs:904-911`); public
/// Perl output carries `receipt.command = null`. An earlier `ripr outcome
/// ... --verify-cmd` shape named a flag `outcome` never accepted.
pub(crate) fn perl_receipt_command(canonical_gap_id: &str, verify_command: &str) -> String {
    let slug = canonical_gap_id
        .chars()
        .map(|c| if c == ':' || c == '/' { '_' } else { c })
        .collect::<String>();
    let receipt_path = format!("target/ripr/receipts/{slug}.targeted-test-outcome.json");
    // The shared builder routes every operator-supplied value through the bash
    // encoder, so a verify command holding `$`, a backtick, or a redirect
    // cannot execute when this advisory string is copied into a shell (#2347).
    receipt_write_command(canonical_gap_id, verify_command, Some(&receipt_path))
}

/// Map the Perl repair kind (from `perl_repair_kind:` evidence) onto the
/// shared Rust `route_kind` taxonomy.
///
/// Kept in lockstep with `perl_route_kind` at
/// `gap_decision_ledger.rs:1142-1154`. The two must agree — if they drift,
/// the validator-parity test (`validator_parity_complete_finding_passes_*`)
/// catches it because a wrong route_kind can fail the shared validator.
pub(crate) fn perl_route_kind_for(repair_kind: &str) -> &'static str {
    match repair_kind {
        "add_exact_return_assertion" | "exact_return_assertion" | "return_value" => {
            "AddExactReturnAssertion"
        }
        "add_predicate_boundary_assertion" | "predicate_boundary" => "AddBoundaryAssertion",
        "add_exception_observer" | "exception_path" | "error_path" => "AddExceptionObserver",
        "add_field_assertion" | "hash_field" | "object_field" | "field" => "AddFieldAssertion",
        "add_output_observer" | "output_log" | "warn_log" => "AddOutputObserver",
        "strengthen_existing_test" | "upgrade_assertion" => "StrengthenExistingTest",
        _ => "AddPerlPreviewAssertion",
    }
}

/// True if any dynamic/partial-boundary sentinel evidence is present.
///
/// Dynamic or partial producer boundaries fail closed before either the
/// internal projection or the public advisory view can be constructed.
fn has_dynamic_or_partial_boundary(finding: &Finding) -> bool {
    finding.evidence.iter().any(|entry| {
        matches!(
            entry.as_str(),
            "perl_dynamic_boundary: true"
                | "perl_boundary_status: dynamic"
                | "perl_packet_status: partial"
                | "perl_fact_packet_status: partial"
        )
    })
}

/// Extract a value from the finding's evidence vec by prefix (mirrors the TS
/// helper at `typescript_packet_projection.rs:260-267`).
fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix(prefix))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Extract all values matching a prefix (for multi-line keys like
/// `perl_stop_if:` and `perl_must_not_change:`).
fn evidence_values(finding: &Finding, prefix: &str) -> Vec<String> {
    finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix(prefix))
        .flat_map(split_csv)
        .collect()
}

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Build the public advisory `GapRecord` carried by the Perl preview card.
/// This record is the ledger authority: it is derived from the same shared
/// `GapRecord` projection, then mechanically redacted to the preview-advisory
/// boundary (no receipt route, command specs, gate predicate or authority
/// projection). Renderers and the ledger consume this record instead of
/// reconstructing Perl semantics themselves.
fn perl_preview_gap_record_from_shared(finding: &Finding, shared: &GapRecord) -> Option<GapRecord> {
    // The public advisory projection keeps the strict producer inputs of the
    // retired card: receipt evidence is required internally, but the command
    // itself is never delegated publicly; raw provenance must be complete.
    evidence_value(finding, "perl_receipt_command: ")?;
    raw_evidence_refs(finding)?;

    let canonical_gap = finding.canonical_gap.as_ref()?;
    let canonical_gap_id = canonical_gap.id.clone();
    let behavior_kind = if canonical_gap.behavior_kind.trim().is_empty() {
        finding.probe.family.as_str()
    } else {
        canonical_gap.behavior_kind.as_str()
    };
    let source_file = finding
        .probe
        .location
        .file
        .display()
        .to_string()
        .replace('\\', "/");
    let source_line = u64::try_from(finding.probe.location.line).ok()?;
    let changed_owner = canonical_gap.owner.clone();
    let suggested = perl_suggested_related_test(finding)?;
    let suggested_test_file = crate::output::path::display_path(&suggested.file);
    let suggested_test_name = suggested.name.clone();
    let shared_route = shared.repair_route.as_ref()?;
    let repair_route = GapRepairRoute {
        route_kind: shared_route.route_kind.clone(),
        target_file: Some(suggested_test_file),
        target_line: shared_route.target_line,
        related_test: Some(suggested_test_name),
        assertion_shape: shared_route.assertion_shape.clone(),
        missing_discriminator: shared_route.missing_discriminator.clone(),
        changed_behavior: Some(changed_owner.clone()),
        inspection_command: None,
        proposed_target: None,
        stop_conditions: shared_route.stop_conditions.clone(),
    };
    let projection_eligibility = BTreeMap::from([
        (
            "markdown_advisory".to_string(),
            ProjectionEligibility {
                eligible: true,
                reason: "Perl preview cards may appear in gap-ledger Markdown planning only."
                    .to_string(),
            },
        ),
        (
            "agent_packet".to_string(),
            ProjectionEligibility {
                eligible: false,
                reason: "Perl preview cards are not public agent packets.".to_string(),
            },
        ),
        (
            "pr_comment".to_string(),
            ProjectionEligibility {
                eligible: false,
                reason: "Perl preview cards are not PR comment routes yet.".to_string(),
            },
        ),
        (
            "gate_candidate".to_string(),
            ProjectionEligibility {
                eligible: false,
                reason: "Preview Perl evidence has no gate authority.".to_string(),
            },
        ),
        (
            "ripr_zero_count".to_string(),
            ProjectionEligibility {
                eligible: false,
                reason: "Preview Perl evidence does not contribute to RIPR Zero.".to_string(),
            },
        ),
        (
            "ripr_plus_count".to_string(),
            ProjectionEligibility {
                eligible: false,
                reason: "Preview Perl evidence does not contribute to calibrated RIPR 0 or ripr+ badge gap counts.".to_string(),
            },
        ),
    ]);
    let mut evidence_ids = vec![finding.id.clone()];
    if !evidence_ids.iter().any(|id| id == &canonical_gap_id) {
        evidence_ids.push(canonical_gap_id.clone());
    }

    Some(GapRecord {
        source_currentness: None,
        gap_id: format!("gap:pr:{canonical_gap_id}"),
        canonical_gap_id,
        seam_id: None,
        kind: crate::output::gap_decision_ledger::gap_kind_from_evidence(
            EvidenceState::Actionable.as_str(),
            behavior_kind,
        )
        .to_string(),
        language: LanguageId::Perl.as_str().to_string(),
        language_status: LanguageStatus::Preview.as_str().to_string(),
        scope: "pr_local".to_string(),
        evidence_class: behavior_kind.to_string(),
        gap_state: EvidenceState::Actionable.as_str().to_string(),
        policy_state: "not_policy_targeted".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(repair_route),
        static_limit_kind: Some("perl_preview".to_string()),
        static_limit_detail: Some(
            "Perl preview cards are advisory Markdown planning evidence only.".to_string(),
        ),
        static_limits: perl_preview_limits()
            .into_iter()
            .map(|limit| {
                serde_json::json!({
                    "kind": "perl_preview_limit",
                    "detail": limit,
                })
            })
            .collect(),
        anchor: Some(GapAnchor {
            file: Some(source_file),
            line: Some(source_line),
            owner: Some(changed_owner),
            dedupe_fingerprint: Some(shared.canonical_gap_id.clone()),
        }),
        evidence_ids,
        projection_eligibility,
        verification_commands: shared.verification_commands.clone(),
        command_specs: None,
        receipt_command: None,
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: PERL_AUTHORITY_BOUNDARY.to_string(),
        typescript_package_root: None,
        verify_cwd: None,
    })
}

/// Project the public advisory preview card from the shared Perl `GapRecord`
/// authority. The returned `GapRecord` is serialized beside the public card
/// as the ledger input; renderers consume the view and do not rebuild Perl
/// repair semantics.
pub(crate) fn perl_preview_projection_for(
    finding: &Finding,
) -> Option<(PreviewCardProjection, GapRecord)> {
    let shared = perl_gap_record_for(finding)?;
    let ledger_record = perl_preview_gap_record_from_shared(finding, &shared)?;
    let route = shared.repair_route.as_ref()?;
    let related_test = perl_suggested_related_test(finding)?;
    let gap = finding.canonical_gap.as_ref()?;
    let repair_route = evidence_value(finding, "perl_repair_kind: ")?;
    let target_test_shape = evidence_value(finding, "perl_target_test_shape: ")?;
    let suggested_test_location = format!(
        "{}::{}",
        crate::output::path::display_path(&related_test.file),
        related_test.name
    );
    let missing_discriminator = route
        .missing_discriminator
        .clone()
        .or_else(|| evidence_value(finding, "perl_missing_discriminator: ").map(str::to_string))?;
    let packet_id = evidence_value(finding, "perl_packet_id: ")
        .map(str::to_string)
        .unwrap_or_else(|| format!("perl-preview:{}", gap.id));
    let confidence = evidence_value(finding, "perl_confidence: ")
        .unwrap_or("medium")
        .to_string();
    let current_test_evidence = evidence_value(finding, "perl_current_test_evidence: ")
        .map(str::to_string)
        .or_else(|| {
            (related_test.oracle_strength != OracleStrength::None)
                .then(|| current_test_evidence(related_test))
        })?;

    Some((
        PreviewCardProjection {
            card_version: "perl_preview_card.v1".to_string(),
            source: "check_perl_preview".to_string(),
            language: LanguageId::Perl.as_str().to_string(),
            language_status: LanguageStatus::Preview.as_str().to_string(),
            authority_boundary: PERL_AUTHORITY_BOUNDARY.to_string(),
            surface_scope: "check_json_human_sarif_github_gap_ledger_markdown".to_string(),
            public_projection_ready: true,
            public_repair_packet: false,
            repair_packet_ready: false,
            agent_packet_ready: false,
            gate_candidate: false,
            badge_candidate: false,
            ripr_zero_candidate: false,
            packet_id,
            canonical_gap_id: shared.canonical_gap_id.clone(),
            gap_state: EvidenceState::Actionable.as_str().to_string(),
            changed_owner: gap.owner.clone(),
            evidence_class: finding.class.as_str().to_string(),
            repair_route: repair_route.to_string(),
            current_test_evidence,
            missing_discriminator,
            target_test_shape: target_test_shape.to_string(),
            suggested_test_location,
            suggested_assertion: route.assertion_shape.clone()?,
            verify_command: shared.verification_commands.first().cloned()?,
            confidence,
            raw_evidence_refs: raw_evidence_refs(finding)?,
            stop_if: route.stop_conditions.clone(),
            must_not_change: evidence_values(finding, "perl_must_not_change: "),
            limits: perl_preview_limits(),
        },
        ledger_record,
    ))
}

/// Serialize the public Perl preview projection once for JSON and SARIF. The
/// nested `gap_record` is the advisory ledger projection derived above; it is
/// machine-readable authority, while the surrounding card remains the stable
/// human/integrator-facing shape. Private receipt/edit-boundary evidence is
/// not serialized.
pub(crate) fn perl_preview_projection_json(finding: &Finding) -> Option<Value> {
    let (card, record) = perl_preview_projection_for(finding)?;
    let mut value = preview_card_projection_json_value(&card);
    value
        .as_object_mut()?
        .insert("gap_record".to_string(), serde_json::to_value(record).ok()?);
    Some(value)
}

fn current_test_evidence(test: &RelatedTest) -> String {
    let oracle = test
        .oracle
        .as_deref()
        .map(|value| format!(": {value}"))
        .unwrap_or_default();
    format!(
        "{}:{} {} currently has oracle_strength={}, oracle_kind={}{}",
        crate::output::path::display_path(&test.file),
        test.line,
        test.name,
        test.oracle_strength.as_str(),
        test.oracle_kind.as_str(),
        oracle
    )
}

fn raw_evidence_refs(finding: &Finding) -> Option<Vec<PreviewCardRawEvidenceRef>> {
    let mut refs = Vec::new();
    for entry in &finding.evidence {
        if let Some(value) = entry.strip_prefix("raw_evidence_ref: ") {
            refs.push(parse_raw_evidence_ref(value)?);
        }
    }
    if refs.is_empty() { None } else { Some(refs) }
}

fn parse_raw_evidence_ref(value: &str) -> Option<PreviewCardRawEvidenceRef> {
    let mut file = None;
    let mut line = None;
    let mut kind = None;
    let mut source_id = None;
    let mut owner = None;
    let mut leg = None;
    let mut sample = None;

    for part in value.split(';') {
        let Some((key, raw_value)) = part.split_once('=') else {
            continue;
        };
        let raw_value = raw_value.trim();
        if raw_value.is_empty() {
            continue;
        }
        match key.trim() {
            "file" => {
                if !is_safe_repo_relative_path(raw_value) {
                    return None;
                }
                file = Some(raw_value.to_string());
            }
            "line" => line = raw_value.parse::<usize>().ok().filter(|value| *value > 0),
            "kind" => kind = Some(raw_value.to_string()),
            "source_id" => source_id = Some(raw_value.to_string()),
            "owner" => owner = Some(raw_value.to_string()),
            "leg" => leg = Some(raw_value.to_string()),
            "sample" => sample = Some(raw_value.to_string()),
            _ => {}
        }
    }

    Some(PreviewCardRawEvidenceRef {
        raw: value.trim().to_string(),
        file: file?,
        line: line?,
        kind: kind?,
        source_id: source_id?,
        owner: owner?,
        leg: leg?,
        sample,
    })
}

fn is_safe_repo_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && !value.contains("://")
        && !value.starts_with('/')
        && value.as_bytes().get(1).is_none_or(|byte| *byte != b':')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn perl_preview_limits() -> Vec<String> {
    vec![
        "Perl preview fact-packet evidence only.".to_string(),
        "No live perl-lsp session, Perl runtime execution, generated tests, source edits, provider calls, badge authority, gate authority, or RIPR Zero authority.".to_string(),
        "This JSON card is advisory; public agent-packet, PR, CI, LSP, and swarm routing surfaces remain separate work.".to_string(),
    ]
}

#[cfg(test)]
pub(crate) mod tests;
