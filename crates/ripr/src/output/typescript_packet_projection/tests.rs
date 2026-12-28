use super::*;

// ──────────────────────────────────────────────────────────────────────
// §7.4 Validator-parity test: proves the flip is driven by the shared
// validator and not a parallel TypeScript-specific path.
// ──────────────────────────────────────────────────────────────────────

use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, SymbolId,
};
use crate::output::agent_seam_packets::{
    gap_record_packet_do_not_do, validate_agent_gap_record_packet,
};
use std::path::PathBuf;

pub(crate) fn complete_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_discount.ts:typescript_preview:a1b2c3d4".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_discount.ts:typescript_preview:a1b2c3d4".to_string()),
            location: SourceLocation::new("src/discount.ts", 3, 1),
            owner: Some(SymbolId(
                "typescript:src/discount.ts::applyDiscount".to_string(),
            )),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("  if (amount >= threshold) {".to_string()),
            expression: "  if (amount >= threshold) {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Low, "1 related test"),
            infect: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model infection.",
            ),
            propagate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model propagation.",
            ),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Low, "weak oracle"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Low,
                    "weak discriminator",
                ),
            },
        },
        confidence: 0.4,
        evidence: vec![
            "owner: applyDiscount".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract".to_string(),
            "repair_route: project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available".to_string(),
            "evidence_needed_to_promote: canonical gap identity, repair kind, target test shape, related observer, verify command, receipt command, raw evidence refs, and edit constraints".to_string(),
            "raw_evidence_ref: leg=rust_seam;file=src/discount.ts;line=3;kind=typescript_preview_probe;source_id=probe:src_discount.ts:typescript_preview:a1b2c3d4;owner=applyDiscount".to_string(),
            "typescript_package_root: .".to_string(),
            "typescript_workspace_root: .".to_string(),
            "typescript_framework_hint: jest".to_string(),
            "typescript_runner_hint: npm".to_string(),
            "typescript_package_confidence: high".to_string(),
            "typescript_verify_command: jest tests/discount.test.ts".to_string(),
            "typescript_oracle_observed: applyDiscount(100, 100)".to_string(),
            "typescript_repair_witness: applyDiscount = applyDiscount(100, 100)".to_string(),
            "typescript_oracle_expected: 90".to_string(),
            "typescript_oracle_confidence: high".to_string(),
            "typescript_oracle_evidence_ref: tests/discount.test.ts:5".to_string(),
            "missing_discriminator: amount >= threshold".to_string(),
            // The analysis side pinned both sides as read-only owner
            // parameters, so `applyDiscount(100, 100)` is shown to hit
            // the boundary (#4759).
            "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1".to_string(),
        ],
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "amount >= threshold".to_string(),
                reason: "changed TypeScript equality-boundary at line 3 lacks a concrete preview discriminator".to_string(),
                flow_sink: None,
                                shape: DiscriminatorShape::Other,
                                drafted_boundary: None,
}],
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "applyDiscount applies discount".to_string(),
            file: PathBuf::from("tests/discount.test.ts"),
            line: 4,
            oracle_strength: OracleStrength::Weak,
            oracle_kind: OracleKind::ExactValue,
            oracle: Some("expect(...).toBe(...)".to_string()),
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: None,
        language: Some(LanguageId::TypeScript),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(OwnerKind::Function),
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
    }
}

/// #5531: the capability table has no repo-mode `repair_routing` cell for
/// TypeScript or JavaScript, so a repo-scoped finding projects no gap
/// record even though the identical diff-scoped finding does.
/// RIPR-SPEC-0026/0088: the TypeScript-family packet projection preserves
/// the producer language instead of collapsing JavaScript into TypeScript.
#[test]
fn gap_record_preserves_typescript_family_language() -> Result<(), String> {
    for (language, wire) in [
        (LanguageId::TypeScript, "typescript"),
        (LanguageId::JavaScript, "javascript"),
    ] {
        let mut finding = complete_finding();
        finding.language = Some(language);
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| format!("{wire} finding must project a record"))?;
        assert_eq!(record.language, wire);
    }
    Ok(())
}

#[test]
fn packet_call_requires_a_unique_witness_for_the_selected_expression_and_callable() {
    let mut finding = complete_finding();
    finding
        .evidence
        .retain(|line| !line.starts_with("typescript_repair_witness: "));
    for proof in [
        None,
        Some("another = applyDiscount(100, 100)"),
        Some("applyDiscount = applyDiscount(50, 100)"),
    ] {
        let mut input = finding.clone();
        if let Some(proof) = proof {
            input
                .evidence
                .push(format!("typescript_repair_witness: {proof}"));
        }
        assert!(typescript_gap_record_for(&input).is_none(), "{proof:?}");
    }
    let mut duplicate = complete_finding();
    duplicate
        .evidence
        .push("typescript_repair_witness: applyDiscount = applyDiscount(100, 100)".into());
    assert!(typescript_gap_record_for(&duplicate).is_none());
}

/// A declaration proof belongs to the oracle's own test. When the packet
/// row is a different test file, the proof (and any alias it names) is not in
/// scope where the agent edits, so the call-based packet is withheld.
#[test]
fn packet_call_requires_the_proof_from_the_packet_target_file() {
    let finding = complete_finding();
    assert!(typescript_gap_record_for(&finding).is_some());
    for (reference, alias) in [
        ("tests/other.test.ts:5", None),
        ("tests/other.test.ts:5", Some("d")),
    ] {
        let mut input = finding.clone();
        for line in &mut input.evidence {
            if line.starts_with("typescript_oracle_evidence_ref: ") {
                *line = format!("typescript_oracle_evidence_ref: {reference}");
            }
        }
        if let Some(alias) = alias {
            input.evidence.retain(|line| {
                !line.starts_with("typescript_repair_witness: ")
                    && !line.starts_with("typescript_oracle_observed: ")
            });
            input.evidence.extend([
                format!("typescript_oracle_observed: {alias}(100, 100)"),
                format!("typescript_repair_witness: {alias} = {alias}(100, 100)"),
                format!("typescript_repair_callable: {alias}"),
            ]);
        }
        assert!(
            typescript_gap_record_for(&input).is_none(),
            "{reference} {alias:?}"
        );
    }
}

#[test]
fn repo_scoped_finding_projects_no_gap_record() {
    for language in [LanguageId::TypeScript, LanguageId::JavaScript] {
        let mut diff = complete_finding();
        diff.language = Some(language);
        assert!(
            typescript_gap_record_for(&diff).is_some(),
            "{language:?} diff control must keep its record"
        );
        let mut repo = diff.clone();
        repo.mark_repo_scoped();
        assert!(
            typescript_gap_record_for(&repo).is_none(),
            "{language:?} repo-scoped finding must fail closed"
        );
    }
    let mut unlabeled = complete_finding();
    unlabeled.language = None;
    assert!(
        typescript_gap_record_for(&unlabeled).is_none(),
        "a finding with no language must fail closed"
    );
}

/// #5531 negative experiments: the typed scope alone drives the gate. A
/// typed `Repo` finding with the evidence line removed still projects
/// nothing, and a legacy `analysis_scope: repo` evidence line on a finding
/// whose typed scope is `Diff` (contradictory) fails closed too.
#[test]
fn typed_scope_is_authority_and_contradiction_fails_closed() {
    use ripr_contract::domain::language_capability::REPO_SCOPE_EVIDENCE_LINE;
    let mut typed_only = complete_finding();
    typed_only.analysis_scope = crate::domain::AnalysisScope::Repo;
    assert!(
        typed_only
            .evidence
            .iter()
            .all(|l| l != REPO_SCOPE_EVIDENCE_LINE)
    );
    assert!(typescript_gap_record_for(&typed_only).is_none());

    let mut legacy_line_only = complete_finding();
    legacy_line_only
        .evidence
        .push(REPO_SCOPE_EVIDENCE_LINE.to_string());
    assert!(legacy_line_only.analysis_mode().is_none());
    assert!(typescript_gap_record_for(&legacy_line_only).is_none());

    let mut marked = complete_finding();
    marked.mark_repo_scoped();
    marked.mark_repo_scoped();
    assert_eq!(
        marked
            .evidence
            .iter()
            .filter(|l| *l == REPO_SCOPE_EVIDENCE_LINE)
            .count(),
        1,
        "the compatibility evidence line is derived once"
    );
}

/// #7689: a deleted or moved line is base-side evidence, so the same
/// complete finding projects no gap record once its source is the base.
#[test]
fn base_side_finding_projects_no_gap_record() {
    assert!(typescript_gap_record_for(&complete_finding()).is_some());
    for currentness in [
        crate::domain::SourceCurrentness::BaseDeleted,
        crate::domain::SourceCurrentness::MovedOrRenamed,
    ] {
        let mut finding = complete_finding();
        finding.source_currentness = currentness;
        assert!(
            typescript_gap_record_for(&finding).is_none(),
            "{currentness:?}"
        );
    }
}

/// §7.4 Validator-parity test (architectural assertion):
/// The GapRecord produced by `typescript_gap_record_for` for the complete
/// fixture MUST pass `validate_agent_gap_record_packet`. Any future fork
/// of the logic would break this test.
#[test]
fn validator_parity_complete_finding_passes_shared_validator() {
    let finding = complete_finding();
    let maybe_record = typescript_gap_record_for(&finding);
    assert!(
        maybe_record.is_some(),
        "complete finding must produce a GapRecord"
    );
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    let result = validate_agent_gap_record_packet(&record);
    assert!(
        result.is_ok(),
        "shared validator must accept complete TS GapRecord, got: {:?}",
        result
    );
}

/// The target shape keeps the borrowed call but never the borrowed literal:
/// the borrowed assertion belongs to a weaker check that does not pin the
/// change, so `toBe(<its literal>)` would be a fabricated expectation.
#[test]
fn assertion_shape_keeps_the_call_and_drops_the_borrowed_literal() -> Result<(), String> {
    let finding = complete_finding();
    let record = typescript_gap_record_for(&finding)
        .ok_or_else(|| "complete finding must produce a GapRecord".to_string())?;
    let shape = record
        .repair_route
        .and_then(|route| route.assertion_shape)
        .ok_or_else(|| "complete packet must carry an assertion shape".to_string())?;
    assert_eq!(shape, "expect(applyDiscount(100, 100)).toBe(expected)");
    Ok(())
}

/// RIPR-SPEC-0224 (#5525): a finding whose related row moved under
/// family-relevant assertion selection is never delegated, for either
/// disclosed move; the same complete finding without the disclosure is.
#[test]
fn moved_assertion_selection_is_never_agent_packet_eligible() -> Result<(), String> {
    let baseline = typescript_gap_record_for(&complete_finding())
        .ok_or_else(|| "complete finding must produce a GapRecord".to_string())?;
    if validate_agent_gap_record_packet(&baseline).is_err() {
        return Err("control: the undisclosed finding must stay eligible".to_string());
    }
    for disclosure in [
        "typescript_assertion_selection: other_behavior_assertion_passed_over (t)",
        "typescript_assertion_selection: no_predicate_relevant_assertion (t)",
    ] {
        let mut finding = complete_finding();
        finding.evidence.push(disclosure.to_string());
        if typescript_gap_record_for(&finding).is_some() {
            return Err(format!(
                "`{disclosure}` must keep the finding non-delegatable"
            ));
        }
    }
    Ok(())
}

fn incomplete_packet_finding() -> Finding {
    complete_finding()
}

/// The plain blockers name the test line, the matcher and the test that
/// moved, never the raw limitation id, and stay absent on a clean finding.
#[test]
fn plain_blockers_name_the_test_and_hide_the_limit_id() -> Result<(), String> {
    let clean = complete_finding();
    if typescript_advisory_blocker(&clean).is_some() {
        return Err("a clean finding has no advisory blocker".to_string());
    }
    let mut dynamic = incomplete_packet_finding();
    dynamic.evidence.push(
        "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at tests/a.test.ts:12"
            .to_string(),
    );
    dynamic.evidence.push(
        "typescript_limitation_why: typescript_dynamic_assertion_unresolved \u{2014} the matcher `.deepEqual(...)` receives a non-literal dynamic argument; x"
            .to_string(),
    );
    let text = typescript_advisory_blocker(&dynamic)
        .ok_or_else(|| "dynamic limitation must read a blocker".to_string())?;
    if !text.contains("`tests/a.test.ts:12`")
        || !text.contains("`.deepEqual(...)`")
        || text.contains("typescript_dynamic_assertion_unresolved")
    {
        return Err(format!("unexpected dynamic blocker: {text}"));
    }
    let mut moved = incomplete_packet_finding();
    moved.evidence.push(
        "typescript_assertion_selection: no_predicate_relevant_assertion (throws on bad input)"
            .to_string(),
    );
    moved.evidence.push(
        "typescript_assertion_selection: no_predicate_relevant_assertion (other)".to_string(),
    );
    let text = typescript_advisory_blocker(&moved)
        .ok_or_else(|| "moved selection must read a blocker".to_string())?;
    if !text.contains("`throws on bad input` and 1 more")
        || !text.contains(" 1 more asserts a different")
        || text.contains("no_predicate")
    {
        return Err(format!("unexpected moved blocker: {text}"));
    }
    moved.evidence.push(
        "typescript_assertion_selection: no_predicate_relevant_assertion (third)".to_string(),
    );
    let three = typescript_advisory_blocker(&moved)
        .ok_or_else(|| "three moved selections must read a blocker".to_string())?;
    if !three.contains(" 2 more assert a different") {
        return Err(format!("plural group must use `assert`: {three}"));
    }
    let mut single = incomplete_packet_finding();
    single.evidence.push(
        "typescript_assertion_selection: no_predicate_relevant_assertion (only one)".to_string(),
    );
    let text = typescript_advisory_blocker(&single)
        .ok_or_else(|| "single moved selection must read a blocker".to_string())?;
    if !text.contains("`only one` asserts a different") {
        return Err(format!("singular wording must use `asserts`: {text}"));
    }
    // A different actionability category keeps its own cause.
    let mut other = complete_finding();
    other
        .evidence
        .retain(|l| !l.starts_with("actionability_category: "));
    other
        .evidence
        .push("actionability_category: missing_target_shape".to_string());
    other
        .evidence
        .push("typescript_assertion_selection: no_predicate_relevant_assertion (x)".to_string());
    if typescript_advisory_blocker(&other).is_some() {
        return Err("another category must not read a moved-selection blocker".to_string());
    }
    // The blocker is wording only: the guard still refuses the packet.
    if typescript_gap_record_for(&moved).is_some() {
        return Err("moved selection must stay non-delegatable".to_string());
    }
    Ok(())
}

/// §7.4: Missing verify command → validator fails (cond. 3), stays preview.
#[test]
fn validator_parity_missing_verify_command_returns_none() {
    let mut finding = complete_finding();
    finding
        .evidence
        .retain(|l| !l.starts_with("typescript_verify_command:"));
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "missing verify command must return None (stay preview)"
    );
}

/// §7.4: Missing oracle expected value → G-C fails, returns None.
#[test]
fn validator_parity_missing_oracle_expected_returns_none() {
    let mut finding = complete_finding();
    finding
        .evidence
        .retain(|l| !l.starts_with("typescript_oracle_expected:"));
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "missing oracle expected value must return None (G-C)"
    );
}

/// #12953: a bare `toThrow()` error-path finding shaped like the issue
/// repro (no `typescript_oracle_expected`, discriminator names the new
/// thrown variant).
fn bare_throw_finding(discriminator: &str) -> Finding {
    let mut finding = complete_finding();
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.probe.owner = Some(SymbolId("typescript:src/parse.ts::parse".to_string()));
    finding.evidence.retain(|line| {
        !line.starts_with("typescript_oracle_expected:")
            && !line.starts_with("typescript_boundary_parameters: ")
    });
    for line in finding.evidence.iter_mut() {
        if line.starts_with("typescript_oracle_observed: ") {
            *line = "typescript_oracle_observed: () => parse('abcdefghijklmnop')".to_string();
        } else if line.starts_with("typescript_repair_witness: ") {
            *line =
                "typescript_repair_witness: parse = () => parse('abcdefghijklmnop')".to_string();
        } else if line.starts_with("missing_discriminator: ") {
            *line = format!("missing_discriminator: {discriminator}");
        }
    }
    finding.activation.missing_discriminators[0].value = discriminator.to_string();
    finding.related_tests[0].oracle_kind = OracleKind::BroadError;
    finding.related_tests[0].oracle_strength = OracleStrength::Weak;
    finding.related_tests[0].oracle = Some("expect(...).toThrow()".to_string());
    finding
}

/// #12953 (a): the bare `toThrow()` packet is validator-complete and
/// its edit target pins the named thrown variant.
#[test]
fn bare_tothrow_error_variant_projects_a_complete_packet() -> Result<(), String> {
    let finding = bare_throw_finding("throws TooLongError");
    let record = typescript_gap_record_for(&finding)
        .ok_or("bare toThrow error-variant finding must project a record")?;
    validate_agent_gap_record_packet(&record)?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or("record must carry a repair route")?;
    if route.route_kind != "AddErrorDiscriminator" {
        return Err(format!("unexpected route kind: {}", route.route_kind));
    }
    let shape = route.assertion_shape.as_deref().unwrap_or_default();
    if shape != "expect(() => parse('abcdefghijklmnop')).toThrow(TooLongError)" {
        return Err(format!("assertion shape must pin the variant: {shape}"));
    }
    Ok(())
}

/// #17346: the packet's own shape runs under the related test's assertion
/// library. AVA has no `expect`, and the observed value is already a function.
#[test]
fn a_pinned_throw_packet_is_spelled_for_the_related_tests_library() -> Result<(), String> {
    for (oracle, expected) in [
        (
            "t.throws(() => parse(-1), { message: \"neg\" })",
            "t.throws(() => parse(-1), expected)",
        ),
        (
            "assert.throws(() => parse(-1), { message: \"neg\" })",
            "assert.throws(() => parse(-1), expected)",
        ),
        (
            "expect(() => parse(-1)).toThrow(\"neg\")",
            "expect(() => parse(-1)).toThrow(expected)",
        ),
        // A promise never throws, so the synchronous form would always fail.
        // These are the texts the analyzer renders for such assertions.
        (
            "t.throwsAsync(...)",
            "await t.throwsAsync(() => parse(-1), expected)",
        ),
        (
            "assert.rejects(...)",
            "await assert.rejects(() => parse(-1), expected)",
        ),
        (
            "expect(...).rejects.toBe(...)",
            "await expect(() => parse(-1)).rejects.toThrow(expected)",
        ),
        (
            "await expect(...).rejects.toThrow()",
            "await expect(() => parse(-1)).rejects.toThrow(expected)",
        ),
    ] {
        let mut finding = bare_throw_finding("throws TypeError matching 'neg'");
        for line in finding.evidence.iter_mut() {
            if line.starts_with("typescript_oracle_observed: ") {
                *line = "typescript_oracle_observed: () => parse(-1)".to_string();
            } else if line.starts_with("typescript_repair_witness: ") {
                *line = "typescript_repair_witness: parse = () => parse(-1)".to_string();
            }
        }
        finding
            .evidence
            .push("typescript_oracle_expected: \"neg\"".to_string());
        finding.related_tests[0].oracle_kind = OracleKind::ExactErrorVariant;
        finding.related_tests[0].oracle = Some(oracle.to_string());
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| format!("`{oracle}` must project a record"))?;
        validate_agent_gap_record_packet(&record)?;
        let shape = record
            .repair_route
            .as_ref()
            .and_then(|route| route.assertion_shape.as_deref())
            .unwrap_or_default();
        assert_eq!(shape, expected, "{oracle}");
    }
    Ok(())
}

/// A bare `toThrow()` on a generic `Error` with a literal message pins
/// that message: `toThrow(Error)` could not discriminate, but the message
/// the change fixes can (repair-start set, `typescript/panic-guard`).
#[test]
fn bare_tothrow_generic_error_message_projects_a_message_packet() -> Result<(), String> {
    for (discriminator, line, expected) in [
        (
            "throws Error matching 'division by zero'",
            "    throw new Error('division by zero');",
            "expect(() => parse('abcdefghijklmnop')).toThrow('division by zero')",
        ),
        (
            "throws Error matching \"too long\"",
            "throw new Error(\"too long\")",
            "expect(() => parse('abcdefghijklmnop')).toThrow('too long')",
        ),
    ] {
        let mut finding = bare_throw_finding(discriminator);
        finding.probe.expression = line.to_string();
        let message = line
            .split(['\'', '"'])
            .nth(1)
            .ok_or("fixture line must quote its message")?;
        finding
            .evidence
            .push(format!("typescript_error_message_pin: {message}"));
        let record = typescript_gap_record_for(&finding)
            .ok_or(format!("`{discriminator}` must project a record"))?;
        validate_agent_gap_record_packet(&record)?;
        let route = record
            .repair_route
            .as_ref()
            .ok_or("record must carry a repair route")?;
        let shape = route.assertion_shape.as_deref().unwrap_or_default();
        if shape != expected {
            return Err(format!(
                "`{discriminator}` shape must pin the message: {shape}"
            ));
        }
        if !route
            .stop_conditions
            .iter()
            .any(|stop| stop.contains("different `throw`"))
        {
            return Err(format!("`{discriminator}` must carry the other-throw stop"));
        }
    }
    Ok(())
}

/// #12953 negative controls: a discriminator that names no specific
/// variant and no plain literal message (generic `Error` alone, a
/// lowercase class, or a message that would need escaping, could be read
/// as a template, or is too short to pin anything) still projects no
/// record, so the shared validator is never reached with a packet whose
/// `toThrow(...)` edit could not discriminate the change.
#[test]
fn bare_tothrow_without_a_specific_variant_stays_not_ready() {
    for discriminator in [
        "throws Error",
        "throws Error matching",
        "throws Error matching ''",
        "throws Error matching \"   \"",
        "throws Error matching 'a'",
        "throws Error matching 'e1 x2'",
        "throws error matching \"too long\"",
        "throws Error matching 'it\\'s gone'",
        "throws Error matching 'don't'",
        "throws Error matching 'bad ${value}'",
        "throws Error matching \"too long'",
        "throws Error matching /too long/",
        "throws Error matching `too long`",
        "throws Error matching 'too long' extra",
    ] {
        let mut finding = bare_throw_finding(discriminator);
        finding.probe.expression = format!(
            "throw new Error({})",
            discriminator.trim_start_matches("throws Error matching ")
        );
        // The analyzer pin names the same text, so only the message rules
        // themselves can refuse these.
        let tail = discriminator.trim_start_matches("throws Error matching ");
        finding.evidence.push(format!(
            "typescript_error_message_pin: {}",
            tail.trim_matches(|c| c == '\'' || c == '"')
        ));
        assert!(
            typescript_gap_record_for(&finding).is_none(),
            "`{discriminator}` must project no record"
        );
    }
}

/// The discriminator's literal is only the first string on the changed
/// line. Unless that literal is the whole `new Error(...)` argument, the
/// error may carry a different message, so no message packet projects.
#[test]
fn bare_tothrow_message_needs_the_analyzer_pin_fact() {
    for pin in [None, Some("division by"), Some("division by zero occurred")] {
        let mut finding = bare_throw_finding("throws Error matching 'division by zero'");
        finding.probe.expression = "throw new Error('division by zero');".to_string();
        if let Some(pin) = pin {
            finding
                .evidence
                .push(format!("typescript_error_message_pin: {pin}"));
        }
        assert!(
            typescript_gap_record_for(&finding).is_none(),
            "pin {pin:?} must project no message record"
        );
    }
}

#[test]
fn bare_tothrow_message_must_be_the_whole_error_argument() {
    for line in [
        "throw new Error(t('too long'));",
        "throw new Error(MESSAGES['too long']);",
        "throw new Error(strict ? 'too long' : 'too short');",
        "throw new Error(detail || 'too long');",
        "throw new Error('too long' + suffix);",
        "throw new Error('too long', { cause });",
        "throw new RangeError('too long');",
        "throw makeError('too long');",
        "reject(new Error('too long'));",
        "",
    ] {
        let mut finding = bare_throw_finding("throws Error matching 'too long'");
        finding.probe.expression = line.to_string();
        finding
            .evidence
            .push("typescript_error_message_pin: too long".to_string());
        assert!(
            typescript_gap_record_for(&finding).is_none(),
            "`{line}` must project no message record"
        );
    }
}

#[test]
fn unconfirmed_strong_effect_observers_fail_shared_packet_validation() -> Result<(), String> {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        for state in [StageState::Weak, StageState::No, StageState::Unknown] {
            let mut finding = complete_finding();
            finding.probe.family = family.clone();
            finding.related_tests[0].oracle_strength = OracleStrength::Strong;
            finding.ripr.reveal.observe.state = state;
            let record = typescript_gap_record_for(&finding)
                .ok_or("the refused target must retain a diagnostic record")?;
            let reason = validate_agent_gap_record_packet(&record)
                .err()
                .ok_or("an unconfirmed effect target must not be delegatable")?;
            assert!(reason.contains("effect-observing assertion"), "{reason}");
            assert!(
                record
                    .repair_route
                    .as_ref()
                    .is_some_and(|route| { route.assertion_shape.is_none() })
            );
        }
    }
    Ok(())
}

#[test]
fn effect_refusal_preserves_other_packet_target_paths() -> Result<(), String> {
    for (family, strength, observation) in [
        (
            ProbeFamily::Predicate,
            OracleStrength::Strong,
            StageState::Weak,
        ),
        (
            ProbeFamily::ReturnValue,
            OracleStrength::Strong,
            StageState::Weak,
        ),
        (
            ProbeFamily::SideEffect,
            OracleStrength::Medium,
            StageState::Weak,
        ),
        (
            ProbeFamily::SideEffect,
            OracleStrength::Strong,
            StageState::Yes,
        ),
    ] {
        let mut finding = complete_finding();
        finding.probe.family = family;
        finding.related_tests[0].oracle_strength = strength;
        finding.ripr.reveal.observe.state = observation;
        let record = typescript_gap_record_for(&finding).ok_or("missing control packet")?;
        validate_agent_gap_record_packet(&record)?;
        assert!(
            record
                .repair_route
                .as_ref()
                .is_some_and(|route| { route.assertion_shape.is_some() })
        );
    }
    Ok(())
}

/// §7.4: Dynamic oracle limitation → G-C fails, returns None.
#[test]
fn validator_parity_dynamic_oracle_returns_none() {
    let mut finding = complete_finding();
    finding
        .evidence
        .push("typescript_limitation: typescript_dynamic_assertion_unresolved".to_string());
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "dynamic oracle limitation must return None (G-C)"
    );
}

/// RIPR-SPEC-0250 rule 4: a scalar `toMatchObject` limitation withholds the
/// start and is worded as the scalar, not as a variable or computed value.
#[test]
fn match_object_scalar_limitation_withholds_the_start_with_its_own_wording() {
    let mut finding = complete_finding();
    assert!(typescript_match_object_scalar_blocker(&finding).is_none());
    assert!(typescript_gap_record_for(&finding).is_some());
    finding
        .evidence
        .push("typescript_limitation: typescript_match_object_scalar_unresolved".to_string());
    finding.evidence.push(
        "typescript_limitation_sample: typescript_match_object_scalar_unresolved at tests/a.test.ts:12"
            .to_string(),
    );
    assert!(
        typescript_gap_record_for(&finding).is_none(),
        "a named limitation must withhold the start"
    );
    let text = typescript_match_object_scalar_blocker(&finding).unwrap_or_default();
    assert!(text.contains("`tests/a.test.ts:12`"), "{text}");
    assert!(text.contains("scalar literal"), "{text}");
    assert!(!text.contains("variable or computed"), "{text}");
}

/// Named TypeScript limitations fail closed before packet validation.
#[test]
fn validator_parity_named_typescript_limitation_returns_none() {
    let mut finding = complete_finding();
    finding
        .evidence
        .push("typescript_limitation: typescript_custom_matcher_unresolved".to_string());
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "named TypeScript limitation must return None before packet validation"
    );
}

/// §7.4: Wrong category → G-A fails, returns None.
#[test]
fn validator_parity_wrong_category_returns_none() {
    let mut finding = complete_finding();
    for line in finding.evidence.iter_mut() {
        if line.starts_with("actionability_category: ") {
            *line = "actionability_category: strong_oracle_observed".to_string();
        }
    }
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "non-incomplete-repair-packet category must return None (G-A)"
    );
}

/// §7.4: No related tests → projection fails, returns None.
#[test]
fn validator_parity_no_related_tests_returns_none() {
    let mut finding = complete_finding();
    finding.related_tests.clear();
    let record = typescript_gap_record_for(&finding);
    assert!(record.is_none(), "no related tests must return None (G-D)");
}

/// §7.4: Empty missing_discriminators → G-E fails, returns None.
#[test]
fn validator_parity_no_missing_discriminators_returns_none() {
    let mut finding = complete_finding();
    finding.activation.missing_discriminators.clear();
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "empty missing_discriminators must return None (G-E)"
    );
}

/// §7.4: Cross-language bridge limitation → G-F fails, returns None.
#[test]
fn validator_parity_cross_language_bridge_returns_none() {
    let mut finding = complete_finding();
    finding
        .evidence
        .push("typescript_limitation: typescript_cross_language_bridge_unresolved".to_string());
    let record = typescript_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "cross-language bridge limitation must return None (G-F)"
    );
}

#[test]
fn canonical_gap_id_derives_from_finding_id() {
    let id = "probe:src_discount.ts:typescript_preview:a1b2c3d4";
    let gap_id = typescript_canonical_gap_id(id);
    assert_eq!(gap_id, "gap:typescript:typescript_preview:a1b2c3d4");
}

#[test]
fn canonical_gap_id_normalizes_backslashes() {
    let id = r"probe:src\discount.ts:typescript_preview:a1b2c3d4";
    let gap_id = typescript_canonical_gap_id(id);
    // After backslash normalization, result still starts with gap:typescript:
    assert!(gap_id.starts_with("gap:typescript:"));
}

/// RIPR-SPEC-0079 `canonical_receipt_command` field rule: the projected
/// record's `receipt_command` is the canonical `ripr receipt write …`
/// form carrying the record's canonical gap id, its verify command, and
/// the ledger's default preview receipt path — never `ripr outcome`.
#[test]
fn projected_receipt_command_is_canonical_receipt_write() -> Result<(), String> {
    let record = typescript_gap_record_for(&complete_finding())
        .ok_or("complete finding must produce a GapRecord")?;
    let cmd = record
        .receipt_command
        .as_deref()
        .ok_or("projected record must carry a receipt command")?;
    // Host-aware quoting (#7729).
    assert_eq!(
        cmd,
        format!(
            "ripr receipt write --gap gap:typescript:typescript_preview:a1b2c3d4 \
                 --verify-command {} --status not_run \
                 --out 'target/ripr/receipts/gap%3Atypescript%3Atypescript_preview%3Aa1b2c3d4.json'",
            "'jest tests/discount.test.ts'"
        )
    );
    assert!(
        !cmd.contains("ripr outcome"),
        "receipt_command must not be a movement command: {cmd}"
    );
    assert!(!cmd.contains("curl"), "F7: must not contain curl");
    assert!(!cmd.contains("http"), "F7: must not contain http");
    Ok(())
}

/// §3.2 / F14: The shared `gap_record_packet_do_not_do` function must include
/// the preview-language clause when `language_status == "preview"`.
/// This proves the TS packet reuses the shared boundary list (not a fork).
#[test]
fn must_not_change_includes_preview_clause_via_shared_function() {
    let finding = complete_finding();
    let maybe_record = typescript_gap_record_for(&finding);
    assert!(
        maybe_record.is_some(),
        "complete finding must produce a GapRecord for do_not_do test"
    );
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    let do_not_do = gap_record_packet_do_not_do(&record);
    let has_preview_clause = do_not_do
        .iter()
        .any(|s| s.contains("preview-language evidence"));
    assert!(
        has_preview_clause,
        "F14: gap_record_packet_do_not_do must include preview clause for language_status=preview; got: {do_not_do:?}"
    );
}

// ──────────────────────────────────────────────────────────────────────
// #4105: observed-input vs discriminator-boundary reachability.
// A complete packet must not present an observed call input that provably
// cannot reach the named boundary as the shape for that boundary.
// ──────────────────────────────────────────────────────────────────────

/// A complete finding shaped like the #4105 repro: owner `login` with the
/// changed boundary `user.length >= 3`, a related test asserting on
/// `login(<observed>)`, and the missing discriminator naming the boundary.
fn boundary_finding(observed: &str, expected: &str, discriminator: &str) -> Finding {
    let mut finding = complete_finding();
    finding.id = "probe:src_auth.ts:typescript_preview:23e9836b".to_string();
    finding.evidence.retain(|line| {
        !line.starts_with("typescript_boundary_parameters: ")
            && !line.starts_with("typescript_repair_witness: ")
    });
    if let Some(subject) = parse_static_call_expression(observed) {
        finding.evidence.push(format!(
            "typescript_repair_witness: {} = {observed}",
            subject.callee
        ));
    }
    finding.probe.owner = Some(SymbolId("typescript:src/auth.ts::login".to_string()));
    for line in finding.evidence.iter_mut() {
        if line.starts_with("typescript_oracle_observed: ") {
            *line = format!("typescript_oracle_observed: {observed}");
        } else if line.starts_with("typescript_oracle_expected: ") {
            *line = format!("typescript_oracle_expected: {expected}");
        } else if line.starts_with("missing_discriminator: ") {
            *line = format!("missing_discriminator: {discriminator}");
        }
    }
    finding.activation.missing_discriminators[0].value = discriminator.to_string();
    finding
}

/// Wrongfam: the observed input `'alice'` has length 5, so it provably
/// does NOT reach the `user.length == 3` boundary. The shape must become
/// an explicit boundary placeholder and the packet must fail closed.
#[test]
fn observed_input_not_reaching_boundary_downgrades_to_placeholder_and_fails_closed()
-> Result<(), String> {
    let finding = boundary_finding("login('alice')", "'session-for-alice'", "user.length == 3");
    let record = typescript_gap_record_for(&finding)
        .ok_or_else(|| "record must still project for the wrongfam finding".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    let shape = route
        .assertion_shape
        .as_deref()
        .ok_or_else(|| "shape must be present".to_string())?;
    assert_eq!(
        shape, "expect(login(/* boundary input for user.length == 3 */)).toBe(expected)",
        "shape must name the boundary, not the observed input"
    );
    assert!(
        !shape.contains("'alice'"),
        "placeholder shape must not reuse the observed input: {shape}"
    );
    assert!(
        route.stop_conditions.iter().any(|stop| {
            stop.contains("Do not reuse the observed call input")
                && stop.contains("user.length == 3")
        }),
        "a stop condition must forbid reusing the observed input: {:?}",
        route.stop_conditions
    );
    let error = match validate_agent_gap_record_packet(&record) {
        Err(error) => error,
        Ok(()) => {
            return Err(
                "packet must fail closed when the observed input cannot reach the boundary"
                    .to_string(),
            );
        }
    };
    assert!(
        error.contains("user.length == 3") && error.contains("login('alice')"),
        "validator reason must name the boundary and the observed input: {error}"
    );
    Ok(())
}

/// Hon-style control: an observed input that DOES hit the boundary
/// (`'abc'` has length 3) keeps today's derived shape and the packet
/// stays delegatable through the shared validator.
#[test]
fn observed_input_hitting_boundary_keeps_observed_shape_and_validator_pass() -> Result<(), String> {
    let finding = boundary_finding("login('abc')", "'session-for-alice'", "user.length == 3");
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(login('abc')).toBe(expected)"),
        "boundary-hitting observed input keeps the derived shape"
    );
    if let Err(error) = validate_agent_gap_record_packet(&record) {
        return Err(format!(
            "boundary-hitting input keeps the packet delegatable; got: {error}"
        ));
    }
    Ok(())
}

/// Multi-argument call: without signature evidence the argument binding
/// would be a guess, so the observed shape stands (undecided, fail-open).
#[test]
fn undecidable_argument_binding_is_not_offered_as_a_finished_repair() -> Result<(), String> {
    let finding = boundary_finding(
        "login('alice', true)",
        "'session-for-alice'",
        "user.length == 3",
    );
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(login(/* boundary input for user.length == 3 */)).toBe(expected)")
    );
    let error = validate_agent_gap_record_packet(&record)
        .err()
        .ok_or_else(|| "a call not shown to reach the boundary must not be ready".to_string())?;
    assert!(
        error.contains("`user.length == 3`") && error.contains("login('alice', true)"),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_different_selected_callee_cannot_supply_the_packet() {
    let finding = boundary_finding("helper('alice')", "'session-for-alice'", "user.length == 3");
    assert!(typescript_gap_record_for(&finding).is_none());
}

#[test]
fn typeof_kind_discriminator_never_reuses_the_observed_input_or_the_kind_name() {
    for (observed, discriminator, example) in [
        (
            "resolveValue(42)",
            "typeof input == \"function\"",
            "a function value, e.g. () => value",
        ),
        // An observed local binding is not a call this projection can
        // read; the kind test still asks for a value of the kind.
        (
            "result",
            "typeof input == \"string\"",
            "a string value, e.g. 'value'",
        ),
    ] {
        let shape = typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            observed,
            Some(discriminator),
            Some("resolveValue"),
        );
        assert!(
            matches!(shape, TargetAssertionShape::KindInput { .. }),
            "expected a kind-input shape for {discriminator}, got {shape:?}"
        );
        let shape = shape.shape();
        assert_eq!(
            shape,
            format!("expect(resolveValue(/* {example} */)).toBe(expected)")
        );
        assert!(
            !shape.contains("42") && !shape.contains("as any"),
            "{shape}"
        );
    }
}

#[test]
fn typeof_kind_shape_keeps_the_packet_delegatable_and_forbids_the_name_string() {
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "resolveValue(42)",
        Some("typeof input == \"function\""),
        Some("resolveValue"),
    );
    assert_eq!(shape.packet_ineligibility_reason(), None);
    let stop = shape.boundary_stop_condition().unwrap_or_default();
    assert!(
        stop.contains("resolveValue(42)") && stop.contains("the string \"function\""),
        "{stop}"
    );
}

#[test]
fn a_non_typeof_discriminator_is_not_read_as_a_kind_test() {
    for discriminator in [
        "kind == \"function\"",
        "typeof input == function",
        "typeof input == \"\"",
        "typeof input == \"two words\"",
        // A member read or a local is never credited by an argument, so
        // no kind-input shape may be offered for it.
        "typeof opts.cb == \"function\"",
        "typeof opts[0] == \"function\"",
    ] {
        let shape = typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            "resolveValue(42)",
            Some(discriminator),
            Some("resolveValue"),
        );
        assert!(
            !matches!(shape, TargetAssertionShape::KindInput { .. }),
            "{discriminator}: {shape:?}"
        );
    }
}

#[test]
fn target_shape_numeric_boundary_miss_downgrades_to_placeholder() {
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "limit(5)",
        Some("amount == 3"),
        Some("limit"),
    );
    assert_eq!(
        shape,
        TargetAssertionShape::Unreachable {
            shape: "expect(limit(/* boundary input for amount == 3 */)).toBe(expected)".to_string(),
            observed_call: "limit(5)".to_string(),
            discriminator: "amount == 3".to_string(),
        }
    );
}

#[test]
fn target_shape_numeric_boundary_hit_keeps_observed() {
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "limit(3)",
        Some("amount == 3"),
        Some("limit"),
    );
    assert_eq!(
        shape,
        TargetAssertionShape::Observed {
            shape: "expect(limit(3)).toBe(expected)".to_string(),
        }
    );
}

/// #16458: the classifier refuses a wrapper around the owner call as a
/// discriminator, so the packet projects the wrapped direct owner call
/// rather than repeating the wrapper. A call with no owner inside keeps
/// its observed shape.
#[test]
fn target_shape_unwraps_a_wrapper_around_the_owner_call() {
    let hit = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "Math.max(limit(3), 3)",
        Some("amount == 3"),
        Some("limit"),
    );
    assert_eq!(
        hit,
        TargetAssertionShape::Observed {
            shape: "expect(limit(3)).toBe(expected)".to_string(),
        }
    );
    let miss = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "Math.max(limit(5), 3)",
        Some("amount == 3"),
        Some("limit"),
    );
    assert!(
        matches!(&miss, TargetAssertionShape::Unreachable { observed_call, .. } if observed_call == "limit(5)"),
        "{miss:?}"
    );
    assert!(!miss.shape().contains("Math.max"), "{miss:?}");
    let unrelated = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "format(total)",
        Some("amount == 3"),
        Some("limit"),
    );
    assert_eq!(
        unrelated,
        TargetAssertionShape::Observed {
            shape: "expect(format(total)).toBe(expected)".to_string(),
        }
    );
}

#[test]
fn nested_owner_packet_withholds_without_callable_shape_evidence() -> Result<(), String> {
    for call in [
        // The inner hits the first slot but could be missing later
        // required arguments. The outer can instead supply extra args.
        "discount(90, discount(100))",
        // The outer hits the first slot but its extra argument might
        // not belong to the owner. Keep this non-ready as well.
        "discount(100, discount(90))",
        "discount(unknown, discount(100))",
        "discount(getTotal(), discount(100))",
        "discount(90, getTier(), discount(100))",
        "discount(90, discount(100), discount(100))",
        "discount(90, discount(100), wrapper(discount(100)))",
        "discount(90, wrapper(discount(100)))",
        "discount(90, (discount(100)))",
        #[cfg(feature = "lang-typescript")]
        "discount<number>(90, discount(100))",
        #[cfg(feature = "lang-typescript")]
        "discount /* outer */ (90, discount(100))",
        #[cfg(feature = "lang-typescript")]
        "(discount)(90, discount(100))",
        #[cfg(feature = "lang-typescript")]
        "(discount(90, discount(100)))",
        #[cfg(feature = "lang-typescript")]
        "discount(90, (() => discount(100))())",
        #[cfg(feature = "lang-typescript")]
        "price(90, price(100))",
        #[cfg(feature = "lang-typescript")]
        "Math.max(discount<number>(90, discount(100)), 90)",
        #[cfg(feature = "lang-typescript")]
        "discount(90, { immediate: (function () { return discount(100); })() })",
    ] {
        let mut finding = boundary_finding(call, "90", "total == 100");
        finding.probe.owner = Some(SymbolId("typescript:src/price.ts::discount".to_string()));
        finding
            .evidence
            .push(boundary_input_fact("total", 0, "100", 100));
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| "preview record must project".to_string())?;
        let callee = if call.starts_with("price(") {
            "price"
        } else {
            "discount"
        };
        let placeholder =
            format!("expect({callee}(/* boundary input for total == 100 */)).toBe(expected)");
        assert_eq!(
            record
                .repair_route
                .as_ref()
                .and_then(|route| route.assertion_shape.as_deref()),
            Some(placeholder.as_str()),
            "{call}"
        );
        let error = validate_agent_gap_record_packet(&record)
            .err()
            .ok_or_else(|| {
                "an unverified nested call must not produce a ready packet".to_string()
            })?;
        assert!(error.contains("do not replay the nested call"), "{error}");
        assert!(error.contains("total == 100"), "{error}");
    }
    Ok(())
}

#[test]
fn nested_owner_packet_guard_leaves_ordinary_multi_argument_calls_alone() {
    let fact = TypeScriptBoundaryInputFact {
        parameter: "total".to_string(),
        index: 0,
        operand: "100".to_string(),
        value: 100,
    };
    for (call, expected) in [
        ("discount(90, getTier())", "discount(100, getTier())"),
        #[cfg(feature = "lang-typescript")]
        (
            "discount(90, () => discount(100))",
            "discount(100, () => discount(100))",
        ),
        #[cfg(feature = "lang-typescript")]
        (
            "discount(90, { deferred: () => discount(100) })",
            "discount(100, { deferred: () => discount(100) })",
        ),
        #[cfg(feature = "lang-typescript")]
        (
            "discount(90, [() => discount(100)])",
            "discount(100, [() => discount(100)])",
        ),
        (
            "discount(90, other.discount(100))",
            "discount(100, other.discount(100))",
        ),
        (
            "discount(90, wrapper('discount(100)'))",
            "discount(100, wrapper('discount(100)'))",
        ),
        ("Math.max(discount(100), 100)", "discount(100)"),
    ] {
        let target = typescript_target_assertion_shape_with_boundary_input(
            &ProbeFamily::Predicate,
            call,
            Some("total == 100"),
            Some("discount"),
            Some(&fact),
        );
        assert_eq!(target.shape(), format!("expect({expected}).toBe(expected)"));
        assert!(target.packet_ineligibility_reason().is_none(), "{target:?}");
    }
}

#[test]
fn target_shape_string_equality_boundary_respects_operator() {
    let miss = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "greet('bob')",
        Some("name == 'admin'"),
        Some("greet"),
    );
    assert!(matches!(miss, TargetAssertionShape::Unreachable { .. }));
    let hit = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "greet('admin')",
        Some("name == 'admin'"),
        Some("greet"),
    );
    assert!(matches!(hit, TargetAssertionShape::Observed { .. }));
    // `!=` flips both verdicts.
    let ne_miss = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "greet('admin')",
        Some("name != 'admin'"),
        Some("greet"),
    );
    assert!(matches!(ne_miss, TargetAssertionShape::Unreachable { .. }));
    let ne_hit = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "greet('bob')",
        Some("name != 'admin'"),
        Some("greet"),
    );
    assert!(matches!(ne_hit, TargetAssertionShape::Observed { .. }));
}

#[test]
fn target_shape_length_comparison_operators_are_evaluated() {
    // `'ab'.length == 3` is false → downgrade.
    let miss = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "pad('ab')",
        Some("user.length == 3"),
        Some("pad"),
    );
    assert!(matches!(miss, TargetAssertionShape::Unreachable { .. }));
    // `'abcd'.length < 3` is false → downgrade.
    let miss_lt = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "pad('abcd')",
        Some("user.length < 3"),
        Some("pad"),
    );
    assert!(matches!(miss_lt, TargetAssertionShape::Unreachable { .. }));
    // `'ab'.length < 3` is true → keep the observed shape.
    let hit_lt = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "pad('ab')",
        Some("user.length < 3"),
        Some("pad"),
    );
    assert!(matches!(hit_lt, TargetAssertionShape::Observed { .. }));
}

#[test]
fn target_shape_escaped_literal_is_undecided() {
    // Escape sequences make the static length unreliable.
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "login('a\\t')",
        Some("user.length == 3"),
        Some("login"),
    );
    assert!(
        matches!(shape, TargetAssertionShape::UnboundOperand { .. }),
        "escaped literals must stay undecided: {shape:?}"
    );
}

#[test]
fn target_shape_without_discriminator_or_owner_keeps_observed() {
    let no_discriminator = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "login('alice')",
        None,
        Some("login"),
    );
    assert!(matches!(
        no_discriminator,
        TargetAssertionShape::Observed { .. }
    ));
    let no_owner = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "login('alice')",
        Some("user.length == 3"),
        None,
    );
    assert!(matches!(no_owner, TargetAssertionShape::Observed { .. }));
    // A plain-identifier boundary (`amount >= threshold`) without the
    // parameter-pair fact is not shown to be bound by the observed
    // arguments, so it fails closed instead of standing (#4759).
    let non_literal = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "applyDiscount(100, 100)",
        Some("amount >= threshold"),
        Some("applyDiscount"),
    );
    assert!(matches!(
        non_literal,
        TargetAssertionShape::UnboundOperand { .. }
    ));
}

#[test]
fn compound_expression_is_not_one_static_call() {
    // `login('a') + login('b')` and `login('ab')('c')` must not parse as a
    // single static call, or reachability would be judged on fabricated
    // arguments (review: reject compounds before static reachability).
    for expr in ["login('a') + login('b')", "login('ab')('c')"] {
        assert!(
            parse_static_call_expression(expr).is_none(),
            "compound expression must be refused: {expr}"
        );
    }
}

#[test]
fn string_literal_with_inner_matching_quote_is_undecided() {
    // `login('ab' + 'c')`: the argument is not a plain string literal, so
    // its length must not be judged statically.
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "login('ab' + 'c')",
        Some("user.length == 3"),
        Some("login"),
    );
    assert!(
        matches!(shape, TargetAssertionShape::UnboundOperand { .. }),
        "non-literal argument must stay undecided: {shape:?}"
    );
}

/// #22231: only a call that may hit the boundary is repeated, because the
/// test that makes it exists already.
#[test]
fn a_call_is_repeated_only_when_an_argument_may_hit_the_boundary() {
    let shape_of = |call: &str| {
        typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            call,
            Some("n == 50"),
            Some("free"),
        )
    };
    for call in [
        "free(n)",
        "free(3 + 1)",
        "free(make(50))",
        "free(3, 4)",
        "free({ n: 3 })",
        "free()",
    ] {
        let shape = shape_of(call);
        assert!(
            matches!(&shape, TargetAssertionShape::UnboundOperand { operand, .. } if operand == "n"),
            "{call}: {shape:?}"
        );
        assert!(shape.packet_ineligibility_reason().is_some(), "{call}");
    }
    // Which parameter is compared is not known here, so either place counts.
    for call in ["free(50)", "free(50, 4)", "free(4, 50)"] {
        let shape = shape_of(call);
        assert!(
            matches!(shape, TargetAssertionShape::Observed { .. }),
            "{call}: {shape:?}"
        );
    }
}

/// #22231: the same for a comparison whose sides are not read as a parameter
/// and a value.
#[test]
fn an_unread_comparison_repeats_only_a_call_that_writes_the_boundary() {
    let shape_of = |call: &str, discriminator: &str| {
        typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            call,
            Some(discriminator),
            Some("free"),
        )
    };
    for (call, discriminator, compared) in [
        ("free({ n: 3 })", "o.n == 5", "o.n"),
        ("free({ n: 15 })", "o.n == 5", "o.n"),
        ("free({ n: -5 })", "o.n == 5", "o.n"),
        ("free({ n: 3 })", "5 == o.n", "o.n"),
        ("free([1, 2])", "xs[0] == 5", "xs[0]"),
        ("free({ n: 3 })", "o.n == LIMIT", "o.n"),
    ] {
        let shape = shape_of(call, discriminator);
        assert!(
            matches!(&shape, TargetAssertionShape::UnboundOperand { operand, .. } if operand == compared),
            "{call} for {discriminator}: {shape:?}"
        );
    }
    for (call, discriminator) in [
        ("free({ n: 5 })", "o.n == 5"),
        ("free({ n: LIMIT })", "o.n == LIMIT"),
        ("free([5, 2])", "xs[0] == 5"),
    ] {
        let shape = shape_of(call, discriminator);
        assert!(
            matches!(shape, TargetAssertionShape::Observed { .. }),
            "{call} for {discriminator}: {shape:?}"
        );
    }
}

#[test]
fn string_length_uses_utf16_code_units() {
    // JavaScript `String.prototype.length` counts UTF-16 code units: an
    // astral character (e.g. emoji) counts as 2, so `login('a😀')` has
    // length 3 and hits a `user.length == 3` boundary.
    let shape = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "login('a😀')",
        Some("user.length == 3"),
        Some("login"),
    );
    assert!(
        matches!(shape, TargetAssertionShape::Observed { .. }),
        "UTF-16 length 3 must reach the boundary: {shape:?}"
    );
}

// ──────────────────────────────────────────────────────────────────────
// #4215: an unresolved named-constant boundary is not evidence that the
// observed input discriminates it; the packet fails closed.
// ──────────────────────────────────────────────────────────────────────

/// The onboarding `tsapp` repro: `amount >= DISCOUNT_THRESHOLD` changed,
/// the only related assertion observes `discountedTotal(20000)`, and the
/// missing discriminator names the constant. The packet must not be
/// delegatable, and its shape must name the boundary, not `20000`.
#[test]
fn unresolved_constant_boundary_fails_closed_with_boundary_placeholder() -> Result<(), String> {
    let mut finding = boundary_finding(
        "discountedTotal(20000)",
        "18000",
        "amount == DISCOUNT_THRESHOLD",
    );
    finding.probe.owner = Some(SymbolId(
        "typescript:src/pricing.ts::discountedTotal".to_string(),
    ));
    let record = typescript_gap_record_for(&finding)
        .ok_or_else(|| "record must still project for the named-constant finding".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some(
            "expect(discountedTotal(/* boundary input for amount == DISCOUNT_THRESHOLD */)).toBe(expected)"
        ),
        "shape must name the boundary, not the observed input"
    );
    assert!(
        route.stop_conditions.iter().any(|stop| {
            stop.contains("Do not reuse the observed call input")
                && stop.contains("DISCOUNT_THRESHOLD")
        }),
        "a stop condition must forbid reusing the observed input: {:?}",
        route.stop_conditions
    );
    let error = match validate_agent_gap_record_packet(&record) {
        Err(error) => error,
        Ok(()) => {
            return Err(
                "packet must fail closed when the boundary constant is unresolved".to_string(),
            );
        }
    };
    assert!(
        error.contains("DISCOUNT_THRESHOLD") && error.contains("discountedTotal(20000)"),
        "validator reason must name the constant and the observed input: {error}"
    );
    Ok(())
}

/// The same finding with a literal threshold that the observed input
/// hits stays complete: the fail-closed arm is specific to unresolved
/// constants, not to every `>=`/`==` boundary.
#[test]
fn literal_boundary_hit_by_observed_input_stays_delegatable() -> Result<(), String> {
    let mut finding = boundary_finding("discountedTotal(10000)", "9000", "amount == 10000");
    finding.probe.owner = Some(SymbolId(
        "typescript:src/pricing.ts::discountedTotal".to_string(),
    ));
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(discountedTotal(10000)).toBe(expected)")
    );
    validate_agent_gap_record_packet(&record)
        .map_err(|error| format!("literal boundary hit must stay delegatable; got: {error}"))
}

/// A literal written first is read with the operator mirrored:
/// `3 < amount` is `amount > 3`.
#[test]
fn target_shape_literal_first_mirrors_the_operator() {
    let hit = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "limit(5)",
        Some("3 < amount"),
        Some("limit"),
    );
    assert!(
        matches!(hit, TargetAssertionShape::Observed { .. }),
        "{hit:?}"
    );
    let miss = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "limit(2)",
        Some("3 < amount"),
        Some("limit"),
    );
    assert!(
        matches!(miss, TargetAssertionShape::Unreachable { .. }),
        "{miss:?}"
    );
}

#[test]
fn target_shape_constant_boundary_is_judged_at_any_arity_unless_an_argument_names_it() {
    for (observed, discriminator) in [
        ("discountedTotal(20000)", "amount == DISCOUNT_THRESHOLD"),
        ("discountedTotal(20000)", "amount >= DISCOUNT_THRESHOLD"),
        (
            "discountedTotal(20000, true)",
            "amount == DISCOUNT_THRESHOLD",
        ),
        ("pad('abc')", "user.length == MIN_LEN"),
    ] {
        let owner = observed.split('(').next();
        let shape = typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            observed,
            Some(discriminator),
            owner,
        );
        assert!(
            matches!(shape, TargetAssertionShape::UnresolvedBoundary { .. }),
            "`{observed}` vs `{discriminator}` must fail closed: {shape:?}"
        );
    }
    // A constant written first is still the boundary (the analysis side
    // keeps operand order: `DISCOUNT_THRESHOLD <= amount` becomes
    // `DISCOUNT_THRESHOLD == amount`).
    let constant_first = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "discountedTotal(20000)",
        Some("DISCOUNT_THRESHOLD == amount"),
        Some("discountedTotal"),
    );
    assert!(
        matches!(
            constant_first,
            TargetAssertionShape::UnresolvedBoundary { ref constant, .. }
                if constant == "DISCOUNT_THRESHOLD"
        ),
        "a leading constant boundary must fail closed: {constant_first:?}"
    );
    // An argument that IS the constant may hit the boundary: undecided.
    let names_constant = typescript_target_assertion_shape(
        &ProbeFamily::Predicate,
        "discountedTotal(DISCOUNT_THRESHOLD)",
        Some("amount == DISCOUNT_THRESHOLD"),
        Some("discountedTotal"),
    );
    assert!(
        matches!(names_constant, TargetAssertionShape::Observed { .. }),
        "an argument naming the constant stays undecided: {names_constant:?}"
    );
}

fn boundary_input_fact(parameter: &str, index: usize, operand: &str, value: i64) -> String {
    format!(
        "typescript_boundary_input: parameter={parameter};index={index};operand={operand};value={value}"
    )
}

fn parsed_fact(line: &str) -> Result<TypeScriptBoundaryInputFact, String> {
    TypeScriptBoundaryInputFact::parse(line).ok_or_else(|| format!("fact must parse: {line}"))
}

/// #4410 / RC rehearsal: a literal boundary the observed input misses
/// (`shipping(1000)` vs `amount == 5000`) projects the derived boundary
/// input and stays delegatable through the shared validator; the observed
/// input stays as context in a stop condition.
#[test]
fn missed_literal_boundary_with_input_fact_derives_the_boundary_call() -> Result<(), String> {
    let mut finding = boundary_finding("shipping(1000)", "500", "amount == 5000");
    finding.probe.owner = Some(SymbolId(
        "typescript:src/shipping.mts::shipping".to_string(),
    ));
    // Control: without the fact the packet fails closed (#4105).
    let closed =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    assert!(validate_agent_gap_record_packet(&closed).is_err());

    finding
        .evidence
        .push(boundary_input_fact("amount", 0, "5000", 5000));
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(shipping(5000)).toBe(expected)")
    );
    assert!(
        route.stop_conditions.iter().any(|stop| stop
            .contains("The observed call `shipping(1000)` is not shown to hit")
            && stop.contains("`shipping(5000)` is derived from the literal boundary")),
        "{:?}",
        route.stop_conditions
    );
    validate_agent_gap_record_packet(&record)
        .map_err(|error| format!("derived literal boundary must be delegatable: {error}"))
}

/// #9107: a member-path boundary (mutable object property, enum member)
/// is never resolved, so the packet fails closed with a precise reason
/// even if the observed input looks plausible; the single immutable
/// same-file numeric const still resolves (alternate proof below and in
/// `resolved_constant_boundary_with_input_fact_is_delegatable`).
#[test]
fn member_path_boundaries_fail_closed_while_immutable_const_resolves() -> Result<(), String> {
    for (label, discriminator, operand) in [
        (
            "object property",
            "subtotal == pricingConfig.discountThreshold",
            "pricingConfig.discountThreshold",
        ),
        (
            "enum member",
            "subtotal == DiscountTier.Volume",
            "DiscountTier.Volume",
        ),
        (
            "mirrored object property",
            "pricingConfig.discountThreshold == subtotal",
            "pricingConfig.discountThreshold",
        ),
    ] {
        let mut finding = boundary_finding("discountedTotal(10001)", "9501", discriminator);
        finding.probe.owner = Some(SymbolId(
            "typescript:src/pricing.ts::discountedTotal".to_string(),
        ));
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| format!("{label}: record must project"))?;
        let error = match validate_agent_gap_record_packet(&record) {
            Ok(()) => return Err(format!("{label}: member boundary must fail closed")),
            Err(error) => error.to_string(),
        };
        assert!(error.contains(operand), "{label}: {error}");
        let route = record
            .repair_route
            .as_ref()
            .ok_or_else(|| format!("{label}: repair route must be present"))?;
        assert!(
            route
                .assertion_shape
                .as_deref()
                .is_some_and(|shape| shape.contains("/* boundary input for ")),
            "{label}: {:?}",
            route.assertion_shape
        );
    }
    // A member receiver against a literal or constant is not a member
    // boundary and keeps its previous verdict.
    for discriminator in [
        "order.total >= 100",
        "user.profile.age > 18",
        "this.count == 3",
        "order.total >= LIMIT",
    ] {
        assert_eq!(
            unresolved_member_boundary(discriminator),
            None,
            "{discriminator}"
        );
    }
    // A `.length`-named member path in boundary position is still an
    // unresolved member operand; a `.length` receiver parses upstream.
    assert!(is_unresolved_member_operand("pricingConfig.length"));
    assert_eq!(
        unresolved_member_boundary("subtotal == pricingConfig.length").as_deref(),
        Some("pricingConfig.length")
    );
    assert_eq!(unresolved_member_boundary("items.length == 3"), None);
    assert!(is_unresolved_member_operand("DiscountTier.Volume"));
    Ok(())
}

/// The onboarding `tsapp` shape: the constant resolved on the analysis
/// side turns the #4215 fail-closed packet into a delegatable one.
#[test]
fn resolved_constant_boundary_with_input_fact_is_delegatable() -> Result<(), String> {
    let mut finding = boundary_finding(
        "discountedTotal(20000)",
        "18000",
        "amount == DISCOUNT_THRESHOLD",
    );
    finding.probe.owner = Some(SymbolId(
        "typescript:src/pricing.ts::discountedTotal".to_string(),
    ));
    finding.evidence.push(boundary_input_fact(
        "amount",
        0,
        "DISCOUNT_THRESHOLD",
        10000,
    ));
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(discountedTotal(10000)).toBe(expected)")
    );
    assert!(
        route
            .stop_conditions
            .iter()
            .any(|stop| stop.contains("derived from `DISCOUNT_THRESHOLD` = 10000")),
        "{:?}",
        route.stop_conditions
    );
    validate_agent_gap_record_packet(&record)
        .map_err(|error| format!("resolved constant must be delegatable: {error}"))
}

#[test]
fn input_fact_binds_its_argument_position_and_both_operand_orders() -> Result<(), String> {
    let rate_fact = parsed_fact(&boundary_input_fact("amount", 1, "100", 100))?;
    let shape = typescript_target_assertion_shape_with_boundary_input(
        &ProbeFamily::Predicate,
        "applyRate(0.1, 50)",
        Some("amount == 100"),
        Some("applyRate"),
        Some(&rate_fact),
    );
    assert_eq!(shape.shape(), "expect(applyRate(0.1, 100)).toBe(expected)");
    assert!(shape.packet_ineligibility_reason().is_none());

    let constant_fact = parsed_fact(&boundary_input_fact("amount", 0, "LIMIT", 7))?;
    let first = typescript_target_assertion_shape_with_boundary_input(
        &ProbeFamily::Predicate,
        "check(1)",
        Some("LIMIT == amount"),
        Some("check"),
        Some(&constant_fact),
    );
    assert_eq!(first.shape(), "expect(check(7)).toBe(expected)");
    Ok(())
}

/// Codex on #4429: the analysis side reads `5_000` as 5000, so the
/// projection must too, or the literal route never becomes delegatable.
#[test]
fn separator_literal_boundary_derives_the_boundary_call() -> Result<(), String> {
    let fact = parsed_fact(&boundary_input_fact("amount", 0, "5_000", 5000))?;
    let shape = typescript_target_assertion_shape_with_boundary_input(
        &ProbeFamily::Predicate,
        "shipping(1_000)",
        Some("amount == 5_000"),
        Some("shipping"),
        Some(&fact),
    );
    assert_eq!(shape.shape(), "expect(shipping(5000)).toBe(expected)");
    assert!(shape.packet_ineligibility_reason().is_none());
    for malformed in ["5__000", "5000_", "_5000", "0_5"] {
        assert_eq!(parse_integer_literal(malformed), None, "{malformed}");
    }
    Ok(())
}

/// An escaped quote no longer ends the string when splitting arguments.
#[test]
fn argument_split_keeps_escaped_quotes_inside_their_string() {
    assert_eq!(
        split_top_level_args(r#""a\",b", 50"#),
        vec![r#""a\",b""#.to_string(), "50".to_string()]
    );
}

/// An observed input that already hits the boundary keeps its own shape.
#[test]
fn input_fact_never_overrides_an_observed_input_that_hits() -> Result<(), String> {
    let fact = parsed_fact(&boundary_input_fact("amount", 0, "5000", 5000))?;
    let shape = typescript_target_assertion_shape_with_boundary_input(
        &ProbeFamily::Predicate,
        "shipping(5000)",
        Some("amount == 5000"),
        Some("shipping"),
        Some(&fact),
    );
    assert!(
        matches!(shape, TargetAssertionShape::Observed { .. }),
        "{shape:?}"
    );
    Ok(())
}

/// A fact that does not name exactly this comparison, or cannot bind the
/// observed call, leaves the fail-closed verdict in place.
#[test]
fn mismatched_input_facts_keep_the_packet_closed() -> Result<(), String> {
    for (label, observed, discriminator, fact) in [
        (
            "other parameter",
            "shipping(1000)",
            "amount == 5000",
            boundary_input_fact("total", 0, "5000", 5000),
        ),
        (
            "other literal value",
            "shipping(1000)",
            "amount == 5000",
            boundary_input_fact("amount", 0, "4000", 4000),
        ),
        (
            "operand text differs from value",
            "shipping(1000)",
            "amount == 5000",
            boundary_input_fact("amount", 0, "LIMIT", 5000),
        ),
        (
            "other constant",
            "discountedTotal(20000)",
            "amount == DISCOUNT_THRESHOLD",
            boundary_input_fact("amount", 0, "OTHER_LIMIT", 10000),
        ),
        (
            "position beyond the observed arguments",
            "shipping(1000)",
            "amount == 5000",
            boundary_input_fact("amount", 1, "5000", 5000),
        ),
        (
            "spread argument",
            "shipping(...orders)",
            "amount == 5000",
            boundary_input_fact("amount", 0, "5000", 5000),
        ),
        (
            "length receiver",
            "login('alice')",
            "user.length == 3",
            boundary_input_fact("user", 0, "3", 3),
        ),
        (
            "escaped quote in another argument",
            r#"apply("a\",b", 50)"#,
            "amount == 100",
            boundary_input_fact("amount", 1, "100", 100),
        ),
    ] {
        let fact = parsed_fact(&fact)?;
        let owner = observed.split('(').next();
        let shape = typescript_target_assertion_shape_with_boundary_input(
            &ProbeFamily::Predicate,
            observed,
            Some(discriminator),
            owner,
            Some(&fact),
        );
        assert!(
            !matches!(shape, TargetAssertionShape::DerivedBoundary { .. }),
            "{label}: {shape:?}"
        );
    }
    Ok(())
}

#[test]
fn malformed_or_duplicate_input_facts_are_ignored() {
    for line in [
        "typescript_boundary_input: parameter=amount;index=0;operand=5000",
        "typescript_boundary_input: parameter=amount;index=x;operand=5000;value=5000",
        "typescript_boundary_input: parameter=amount;index=0;operand=5000;value=5.5",
        "typescript_boundary_input: parameter=a b;index=0;operand=5000;value=5000",
        "typescript_boundary_input: parameter=amount;index=0;operand=5000;value=5000;extra=1",
        "typescript_boundary_input: parameter=amount;parameter=total;index=0;operand=5000",
    ] {
        assert!(TypeScriptBoundaryInputFact::parse(line).is_none(), "{line}");
    }
    let mut finding = boundary_finding("shipping(1000)", "500", "amount == 5000");
    finding
        .evidence
        .push(boundary_input_fact("amount", 0, "5000", 5000));
    finding
        .evidence
        .push(boundary_input_fact("amount", 0, "5000", 5000));
    assert!(typescript_boundary_input_fact(&finding).is_none());
}

fn boundary_parameters_fact(
    parameter: &str,
    index: usize,
    operand: &str,
    operand_index: usize,
) -> String {
    format!(
        "typescript_boundary_parameters: parameter={parameter};index={index};operand={operand};operand_index={operand_index}"
    )
}

fn parsed_parameters_fact(line: &str) -> Result<TypeScriptBoundaryParametersFact, String> {
    TypeScriptBoundaryParametersFact::parse(line)
        .ok_or_else(|| format!("parameters fact must parse: {line}"))
}

fn parameter_pair_shape(
    observed: &str,
    discriminator: &str,
    fact: Option<&TypeScriptBoundaryParametersFact>,
) -> TargetAssertionShape {
    typescript_target_assertion_shape_with_boundary_facts(
        &ProbeFamily::Predicate,
        observed,
        Some(discriminator),
        Some("discount"),
        None,
        fact,
        None,
    )
}

/// #4759 repro: `discount(50, 100)` cannot tell `>` from `>=` at
/// `amount == threshold`. Without the analysis-side parameter-pair fact
/// the packet fails closed; with it, the observed literals decide Misses
/// and the receiver takes the boundary's argument.
#[test]
fn missed_parameter_pair_boundary_derives_the_boundary_call() -> Result<(), String> {
    let mut finding = boundary_finding("discount(50, 100)", "0", "amount == threshold");
    finding.probe.owner = Some(SymbolId("typescript:src/pricing.ts::discount".to_string()));
    let closed =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let closed_route = closed
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        closed_route.assertion_shape.as_deref(),
        Some("expect(discount(/* boundary input for amount == threshold */)).toBe(expected)")
    );
    assert!(
        closed_route
            .stop_conditions
            .iter()
            .any(|stop| stop.starts_with("Do not reuse the observed call input")),
        "{:?}",
        closed_route.stop_conditions
    );
    assert!(validate_agent_gap_record_packet(&closed).is_err());

    finding
        .evidence
        .push(boundary_parameters_fact("amount", 0, "threshold", 1));
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let route = record
        .repair_route
        .as_ref()
        .ok_or_else(|| "repair route must be present".to_string())?;
    assert_eq!(
        route.assertion_shape.as_deref(),
        Some("expect(discount(100, 100)).toBe(expected)")
    );
    assert!(
        route.stop_conditions.iter().any(|stop| stop
            .contains("The observed call `discount(50, 100)` is not shown to hit")
            && stop.contains("derived from `threshold` = 100")),
        "{:?}",
        route.stop_conditions
    );
    validate_agent_gap_record_packet(&record)
        .map_err(|error| format!("derived parameter boundary must be delegatable: {error}"))
}

#[test]
fn parameter_pair_fact_decides_hits_and_binds_either_operand_order() -> Result<(), String> {
    let fact = parsed_parameters_fact(&boundary_parameters_fact("amount", 0, "threshold", 1))?;
    let hits = parameter_pair_shape("discount(100, 100)", "amount == threshold", Some(&fact));
    assert_eq!(
        hits,
        TargetAssertionShape::Observed {
            shape: "expect(discount(100, 100)).toBe(expected)".to_string()
        }
    );
    let separators =
        parameter_pair_shape("discount(1_000, 1000)", "amount == threshold", Some(&fact));
    assert!(
        matches!(separators, TargetAssertionShape::Observed { .. }),
        "{separators:?}"
    );
    // `threshold == amount` reads `threshold` as the receiver, so the
    // derivation gives it the value bound to `amount`.
    let reversed = parameter_pair_shape("discount(50, 100)", "threshold == amount", Some(&fact));
    assert_eq!(reversed.shape(), "expect(discount(50, 50)).toBe(expected)");
    assert!(reversed.packet_ineligibility_reason().is_none());
    Ok(())
}

/// A parameter-pair fact that does not name this comparison, or observed
/// arguments that are not both integer literals, keep the packet closed.
#[test]
fn unbound_parameter_pair_boundaries_keep_the_packet_closed() -> Result<(), String> {
    let fact = parsed_parameters_fact(&boundary_parameters_fact("amount", 0, "threshold", 1))?;
    let other = parsed_parameters_fact(&boundary_parameters_fact("amount", 0, "limit", 1))?;
    for (label, observed, discriminator, fact) in [
        ("no fact", "discount(50, 100)", "amount == threshold", None),
        (
            "other parameter",
            "discount(50, 100)",
            "amount == threshold",
            Some(&other),
        ),
        (
            "variable argument",
            "discount(amount, 100)",
            "amount == threshold",
            Some(&fact),
        ),
        (
            "float argument",
            "discount(50.5, 100)",
            "amount == threshold",
            Some(&fact),
        ),
        (
            "missing argument",
            "discount(50)",
            "amount == threshold",
            Some(&fact),
        ),
        (
            "spread argument",
            "discount(...pair)",
            "amount == threshold",
            Some(&fact),
        ),
        (
            "length receiver",
            "discount(50, 100)",
            "amount.length == threshold",
            Some(&fact),
        ),
    ] {
        let shape = parameter_pair_shape(observed, discriminator, fact);
        assert!(
            matches!(shape, TargetAssertionShape::UnboundOperand { .. }),
            "{label}: {shape:?}"
        );
        assert!(
            shape.packet_ineligibility_reason().is_some(),
            "{label}: {shape:?}"
        );
        assert!(shape.shape().contains("/* boundary input for "), "{label}");
        // #11592: the remedy leads so the digest line budget cuts the
        // cause, never the remedy.
        let reason = shape.packet_ineligibility_reason().unwrap_or_default();
        assert!(
            reason.starts_with("derive an input where `"),
            "{label}: {reason}"
        );
    }
    Ok(())
}

/// #4759 review: a CONSTANT_CASE owner parameter (`LIMIT`) carries the
/// parameter-pair fact on the analysis side, but the constant-shaped
/// parse fallback closed the packet. When the fact names both comparison
/// sides, they are read as parameters; without a matching fact the
/// constant reading stays.
#[test]
fn parameter_pair_fact_reads_a_constant_shaped_owner_parameter() -> Result<(), String> {
    let fact = parsed_parameters_fact(&boundary_parameters_fact("amount", 0, "LIMIT", 1))?;
    // Without the fact, `LIMIT` parses as a constant and the packet
    // fails closed on the unresolved constant.
    let without = parameter_pair_shape("discount(50, 100)", "amount == LIMIT", None);
    assert!(
        matches!(without, TargetAssertionShape::UnresolvedBoundary { .. }),
        "{without:?}"
    );
    // With the fact, both sides are parameters and the observed integer
    // literals decide; a miss derives the boundary call.
    let derived = parameter_pair_shape("discount(50, 100)", "amount == LIMIT", Some(&fact));
    assert_eq!(derived.shape(), "expect(discount(100, 100)).toBe(expected)");
    assert!(
        derived.packet_ineligibility_reason().is_none(),
        "{derived:?}"
    );
    let pair_parse = parse_static_comparison("amount == LIMIT", Some(&fact));
    assert!(matches!(
        pair_parse.map(|c| (c.receiver, c.boundary)),
        Some((receiver, StaticBoundary::Parameter(name)))
            if receiver == "amount" && name == "LIMIT"
    ));
    // A hit keeps the observed call.
    let hits = parameter_pair_shape("discount(100, 100)", "amount == LIMIT", Some(&fact));
    assert!(
        matches!(hits, TargetAssertionShape::Observed { .. }),
        "{hits:?}"
    );
    // The written order `LIMIT == amount` binds the same two positions.
    let reversed = parameter_pair_shape("discount(50, 100)", "LIMIT == amount", Some(&fact));
    assert_eq!(reversed.shape(), "expect(discount(50, 50)).toBe(expected)");
    // A fact naming other parameters leaves the constant reading alone.
    let other = parsed_parameters_fact(&boundary_parameters_fact("amount", 0, "ceiling", 1))?;
    let mismatch = parameter_pair_shape("discount(50, 100)", "amount == LIMIT", Some(&other));
    assert!(
        matches!(mismatch, TargetAssertionShape::UnresolvedBoundary { .. }),
        "{mismatch:?}"
    );
    Ok(())
}

/// Literal and constant sides keep their #4105/#4215 reading in either
/// order, and value keywords stay unparsed (an input that does not write one is
/// not shown to meet it, #22231), so the identifier reading
/// only takes comparisons the earlier rules left unparsed.
#[test]
fn identifier_boundary_reading_leaves_earlier_comparisons_alone() {
    let constant_first = parse_static_comparison("LIMIT == amount", None);
    assert!(matches!(
        constant_first.map(|c| (c.receiver, c.boundary)),
        Some((receiver, StaticBoundary::Constant(name))) if receiver == "amount" && name == "LIMIT"
    ));
    let literal_first = parse_static_comparison("5 == amount", None);
    assert!(matches!(
        literal_first.map(|c| c.boundary),
        Some(StaticBoundary::Int(5))
    ));
    for keyword in [
        "flag == true",
        "value == null",
        "value === undefined",
        "ratio == NaN",
    ] {
        assert!(
            parse_static_comparison(keyword, None).is_none(),
            "{keyword}"
        );
        let shape = typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            "discount(1)",
            Some(keyword),
            Some("discount"),
        );
        assert!(
            matches!(shape, TargetAssertionShape::UnboundOperand { .. }),
            "{keyword}"
        );
    }
}

#[test]
fn malformed_parameter_pair_facts_do_not_parse() {
    for line in [
        "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold",
        "typescript_boundary_parameters: parameter=amount;index=0;operand=amount;operand_index=1",
        "typescript_boundary_parameters: parameter=amount;index=1;operand=threshold;operand_index=1",
        "typescript_boundary_parameters: parameter=amount;index=x;operand=threshold;operand_index=1",
        "typescript_boundary_parameters: parameter=a b;index=0;operand=threshold;operand_index=1",
        "typescript_boundary_parameters: parameter=amount;index=0;operand=100;operand_index=1",
        "typescript_boundary_parameters: parameter=amount;index=0;index=0;operand=threshold",
    ] {
        assert!(
            TypeScriptBoundaryParametersFact::parse(line).is_none(),
            "{line}"
        );
    }
    let mut finding = boundary_finding("discount(50, 100)", "0", "amount == threshold");
    finding
        .evidence
        .push(boundary_parameters_fact("amount", 0, "threshold", 1));
    finding
        .evidence
        .push(boundary_parameters_fact("amount", 0, "threshold", 1));
    assert!(typescript_boundary_parameters_fact(&finding).is_none());
}

/// #21888: after `value === 'z'` becomes `value === null`, only `'z'` and
/// `null` tell the versions apart, so the packet must not ask for one more
/// check of `login('a')`. Without the analysis fact, or where the argument may
/// be one of the two, the shape is unchanged.
#[test]
fn an_argument_that_misses_a_keyword_boundary_gets_no_complete_packet() -> Result<(), String> {
    let fact = |index: usize, keyword: &str| {
        Some(format!(
            "typescript_boundary_keyword: parameter=value;index={index};operand={keyword};replaced='z'"
        ))
    };
    let replaced = |value: &str| {
        Some(format!(
            "typescript_boundary_keyword: parameter=value;index=0;operand=null;replaced={value}"
        ))
    };
    for (observed, keyword, fact, misses) in [
        ("login('a')", "null", fact(0, "null"), true),
        ("login(3)", "undefined", fact(0, "undefined"), true),
        ("login(false)", "true", fact(0, "true"), true),
        ("login({})", "null", fact(0, "null"), true),
        ("login(1.5)", "null", fact(0, "null"), true),
        ("await login('a')", "null", fact(0, "null"), true),
        ("login(/* c */ 'a')", "null", fact(0, "null"), true),
        ("!login('a')", "null", fact(0, "null"), true),
        ("login('a') === false", "null", fact(0, "null"), true),
        ("login('a') !== true", "null", fact(0, "null"), true),
        ("login('a')!", "null", fact(0, "null"), true),
        ("login('a') as boolean", "null", fact(0, "null"), true),
        (
            "login('a') satisfies boolean",
            "null",
            fact(0, "null"),
            true,
        ),
        ("login('z') as boolean", "null", fact(0, "null"), false),
        ("login('z')", "null", fact(0, "null"), false),
        ("!login('z')", "null", fact(0, "null"), false),
        ("login(null) === false", "null", fact(0, "null"), false),
        ("login(nan)", "null", fact(0, "null"), true),
        ("login(inf)", "null", fact(0, "null"), true),
        ("login([null][0])", "null", fact(0, "null"), false),
        ("login('a', null)", "null", fact(1, "null"), false),
        ("login(undefined)", "null", fact(0, "null"), true),
        ("login()", "null", fact(0, "null"), true),
        ("login(...['a'])", "null", fact(0, "null"), true),
        ("login(...names, 'a')", "null", fact(1, "null"), true),
        // A comma inside an earlier argument moves no position.
        ("login(/a,b/, 'tag', 'c')", "null", fact(2, "null"), true),
        ("login(/a,b/, 'z', 'c')", "null", fact(1, "null"), false),
        ("login(/a,b/, 'tag', 'z')", "null", fact(2, "null"), false),
        (
            "login(m as Map<A, B>, 'a', 'z')",
            "null",
            fact(2, "null"),
            false,
        ),
        (
            "login(`${a ? `p,q` : ''}`, 'y', 'z')",
            "null",
            fact(2, "null"),
            false,
        ),
        ("login('a/b', 'c')", "null", fact(1, "null"), true),
        ("login('a')", "null", None, true),
        // One JavaScript number, and two.
        (
            "login(9007199254740993)",
            "null",
            replaced("9007199254740992"),
            false,
        ),
        (
            "login(9007199254740990)",
            "null",
            replaced("9007199254740991"),
            true,
        ),
    ] {
        let mut finding = boundary_finding(observed, "'x'", &format!("value == {keyword}"));
        // An exact check of the call would not be asked for twice.
        for row in &mut finding.related_tests {
            row.oracle_strength = OracleStrength::Weak;
        }
        // `boundary_finding` writes the producer's witness for a bare call only.
        if observed.contains("login") && parse_static_call_expression(observed).is_none() {
            finding
                .evidence
                .push(format!("typescript_repair_witness: login = {observed}"));
        }
        finding.evidence.extend(fact);
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| format!("no record for {observed}"))?;
        let shape = record
            .repair_route
            .as_ref()
            .and_then(|route| route.assertion_shape.clone())
            .ok_or_else(|| format!("no shape for {observed}"))?;
        let wanted = if misses {
            format!("expect(login(/* boundary input for value == {keyword} */)).toBe(expected)")
        } else {
            let call = observed
                .trim_start_matches('!')
                .trim_end_matches(" === false");
            format!("expect({call}).toBe(expected)")
        };
        assert_eq!(shape, wanted);
        assert_eq!(
            validate_agent_gap_record_packet(&record).is_err(),
            misses,
            "{observed} {keyword}"
        );
    }
    Ok(())
}

/// #22152, #22166: `const r = login(...); expect(r)` is judged by the call the
/// local holds. `expect(r)` is repeated only for a call that is shown to meet
/// the missing check, and a new call is written only where the packet's
/// test certainly names the owner.
#[test]
fn a_result_held_in_a_local_is_judged_by_its_call() -> Result<(), String> {
    const INPUT: &str = "typescript_boundary_input: parameter=n;index=0;operand=10;value=10";
    const KEYWORD: &str =
        "typescript_boundary_keyword: parameter=n;index=0;operand=null;replaced='z'";
    const PAIR: &str =
        "typescript_boundary_parameters: parameter=n;index=0;operand=limit;operand_index=1";
    const BOUND: &str = "typescript_repair_file_binding: login";
    let placeholder = |discriminator: &str| {
        format!("expect(login(/* boundary input for {discriminator} */)).toBe(expected)")
    };
    let kept = || "expect(r).toBe(expected)".to_string();
    for (call, discriminator, facts, shape, ready) in [
        (
            Some("login(2, 3)"),
            "n == 10",
            vec![INPUT, BOUND],
            "expect(login(10, 3)).toBe(expected)".to_string(),
            true,
        ),
        (
            Some("await login(2)"),
            "n == 10",
            vec![INPUT, BOUND],
            "expect(await login(10)).toBe(expected)".to_string(),
            true,
        ),
        (
            Some("login(2, 7)"),
            "n == limit",
            vec![PAIR, BOUND],
            "expect(login(7, 7)).toBe(expected)".to_string(),
            true,
        ),
        // The name is not shown to be the owner in the packet's test.
        (
            Some("login(2)"),
            "n == 10",
            vec![INPUT],
            placeholder("n == 10"),
            false,
        ),
        (
            Some("auth.login(2)"),
            "n == 10",
            vec![INPUT, BOUND],
            "expect(auth.login(/* boundary input for n == 10 */)).toBe(expected)".to_string(),
            false,
        ),
        // No fact that places the input.
        (
            Some("login(2)"),
            "n == 10",
            vec![BOUND],
            placeholder("n == 10"),
            false,
        ),
        (
            Some("login(10)"),
            "n == 10",
            vec![INPUT, BOUND],
            kept(),
            true,
        ),
        (
            Some("login('a')"),
            "n == null",
            vec![KEYWORD, BOUND],
            placeholder("n == null"),
            false,
        ),
        (
            Some("login('z')"),
            "n == null",
            vec![KEYWORD, BOUND],
            kept(),
            true,
        ),
        // The input is not shown to meet the missing check.
        (
            Some("login('b', 3)"),
            "n == 'z'",
            vec![BOUND],
            placeholder("n == 'z'"),
            false,
        ),
        (
            Some("login(0.1, 3)"),
            "n == 0.5",
            vec![BOUND],
            placeholder("n == 0.5"),
            false,
        ),
        (
            Some("login(...a)"),
            "n == 10",
            vec![INPUT, BOUND],
            placeholder("n == 10"),
            false,
        ),
        (
            Some("login(process.env.NAME)"),
            "n == null",
            vec![KEYWORD, BOUND],
            placeholder("n == null"),
            false,
        ),
        // The one argument may belong to another parameter.
        (
            Some("login('z')"),
            "n == 'z'",
            vec![BOUND],
            placeholder("n == 'z'"),
            false,
        ),
        (
            Some("login(10)"),
            "m == 10",
            vec![BOUND],
            placeholder("m == 10"),
            false,
        ),
        (
            Some("login(3, LIMIT)"),
            "n == LIMIT",
            vec![BOUND],
            placeholder("n == LIMIT"),
            false,
        ),
        // The local holds something other than the owner's result.
        (
            None,
            "n == 10",
            vec![INPUT, BOUND],
            placeholder("n == 10"),
            false,
        ),
        // Nothing names an input to miss.
        (None, "exact returned value", vec![BOUND], kept(), true),
    ] {
        let mut finding = boundary_finding("r", "1", discriminator);
        finding
            .evidence
            .extend(facts.into_iter().map(str::to_string));
        finding
            .evidence
            .extend(call.map(|call| format!("typescript_oracle_local_call: {call}")));
        let record = typescript_gap_record_for(&finding)
            .ok_or_else(|| format!("no record for {call:?} {discriminator}"))?;
        let route = record.repair_route.as_ref().ok_or("no route")?;
        assert_eq!(
            route.assertion_shape.as_deref(),
            Some(shape.as_str()),
            "{call:?}"
        );
        assert_eq!(
            validate_agent_gap_record_packet(&record).is_ok(),
            ready,
            "{call:?} {discriminator}"
        );
    }
    Ok(())
}

/// A missing check on the result is met by a stricter check of the local,
/// whatever input the call has (`typescript_switch_return_weak_oracle`).
#[test]
fn a_missing_check_on_the_result_keeps_the_local() -> Result<(), String> {
    for (family, missing, ready) in [
        (ProbeFamily::ReturnValue, "return value == 7", true),
        (ProbeFamily::ReturnValue, "return value == '<b>'", true),
        (ProbeFamily::ReturnValue, "return value == (n <= 10)", false),
        (ProbeFamily::ReturnValue, "return value == `<b>${n}`", true),
        (
            ProbeFamily::ReturnValue,
            "return value == `it's ${n <= 10 ? 1 : 2}`",
            false,
        ),
        (
            ProbeFamily::ReturnValue,
            "return value == n.replace(/'/g, '') + (n <= 10)",
            false,
        ),
        (
            ProbeFamily::ReturnValue,
            "return value == [n].map((x) => x + 1)",
            true,
        ),
        (
            ProbeFamily::SideEffect,
            "call out.push includes n <= 10",
            false,
        ),
        (
            ProbeFamily::SideEffect,
            "call out.push includes `${n <= 10}`",
            false,
        ),
        (ProbeFamily::Predicate, "return value == 7", false),
    ] {
        let mut finding = boundary_finding("r", "9", missing);
        finding.probe.family = family;
        finding
            .evidence
            .push("typescript_oracle_local_call: login('b', 3)".to_string());
        let record = typescript_gap_record_for(&finding).ok_or("no record")?;
        assert_eq!(validate_agent_gap_record_packet(&record).is_ok(), ready);
        // The same exact check once more tells no more than the first.
        for row in &mut finding.related_tests {
            row.oracle_kind = OracleKind::ExactValue;
            row.oracle_strength = OracleStrength::Strong;
        }
        let pinned = typescript_gap_record_for(&finding).ok_or("no record")?;
        assert!(validate_agent_gap_record_packet(&pinned).is_err());
        let route = record.repair_route.as_ref().ok_or("no route")?;
        assert_eq!(
            route.assertion_shape.as_deref() == Some("expect(r).toBe(expected)"),
            ready
        );
    }
    Ok(())
}

/// The missing check may name only the first part of the changed value, so the
/// changed line is read. The condition of an `if` is not part of the value.
#[test]
fn a_comparison_the_missing_check_leaves_out_does_not_keep_the_local() -> Result<(), String> {
    for (line, missing, ready) in [
        ("out.push(h, n <= 10);", "call out.push includes h", false),
        (
            "console.log(n <= 10 ? 'a' : 'b');",
            "log contains 'a'",
            false,
        ),
        ("return { m: [h, n <= 10] };", "m == [h", false),
        ("return { m: 7 };", "m == 7", true),
        (
            "return h.map((x) => x + 1);",
            "return value == h.map((x) => x + 1)",
            true,
        ),
        ("if (n <= 10) return 7;", "return value == 7", true),
        (
            "} else if (f(n) <= 10) { return 7; }",
            "return value == 7",
            true,
        ),
        ("if (n) return h <= 10;", "return value == h", false),
    ] {
        let mut finding = boundary_finding("r", "9", missing);
        finding.probe.family = ProbeFamily::ReturnValue;
        finding.probe.expression = line.to_string();
        finding
            .evidence
            .push("typescript_oracle_local_call: login('b', 3)".to_string());
        let record = typescript_gap_record_for(&finding).ok_or("no record")?;
        let ok = validate_agent_gap_record_packet(&record).is_ok();
        assert_eq!(ok, ready, "{line}");
    }
    Ok(())
}

/// #22152: nothing runs after a returned assertion, and one more assertion
/// breaks a test that counts them.
#[test]
fn a_test_without_room_for_one_more_check_gets_no_complete_packet() -> Result<(), String> {
    for (reason, says) in [
        ("returned", "returns its assertion"),
        ("counted", "states how many assertions it makes"),
        ("hook_counted", "`beforeEach` that states how many"),
    ] {
        let mut finding = complete_finding();
        assert!(
            typescript_gap_record_for(&finding)
                .is_some_and(|record| validate_agent_gap_record_packet(&record).is_ok())
        );
        finding.evidence.push(format!(
            "typescript_oracle_second_check: {reason} tests/discount.test.ts:5"
        ));
        // The same fact about another test does not matter.
        let mut other = complete_finding();
        other.evidence.push(format!(
            "typescript_oracle_second_check: {reason} tests/other.test.ts:5"
        ));
        assert!(
            typescript_gap_record_for(&other)
                .is_some_and(|record| validate_agent_gap_record_packet(&record).is_ok())
        );
        let record = typescript_gap_record_for(&finding).ok_or("no record")?;
        let error = validate_agent_gap_record_packet(&record)
            .err()
            .ok_or("the packet must fail closed")?;
        assert!(error.contains(says), "{error}");
    }
    Ok(())
}

/// #20482: `login('abc')` has the boundary's length, but the changed
/// comparison reads a local `login` computes itself, so the packet that
/// [`observed_input_hitting_boundary_keeps_observed_shape_and_validator_pass`]
/// accepts is refused.
#[test]
fn a_boundary_on_a_computed_local_is_not_hit_by_an_equal_argument() -> Result<(), String> {
    let mut finding = boundary_finding("login('abc')", "'session-for-alice'", "user.length == 3");
    finding
        .evidence
        .push("typescript_boundary_local: user".to_string());
    let record =
        typescript_gap_record_for(&finding).ok_or_else(|| "record must project".to_string())?;
    let shape = record
        .repair_route
        .as_ref()
        .and_then(|route| route.assertion_shape.as_deref());
    assert_eq!(
        shape,
        Some("expect(login(/* boundary input for user.length == 3 */)).toBe(expected)")
    );
    match validate_agent_gap_record_packet(&record) {
        Ok(()) => Err("a computed local must fail the packet closed".to_string()),
        Err(error) if error.contains("boundary operand `user`") => Ok(()),
        Err(error) => Err(format!("the reason must name the local: {error}")),
    }
}

/// #22231: `1_000` writes the boundary `1000`.
#[test]
fn a_boundary_written_with_digit_separators_is_shown() -> Result<(), String> {
    for (call, shown) in [
        ("f({ total: 1000 })", true),
        ("f({ total: 1_000 })", true),
        ("f({ total: 1_0001 })", false),
        ("f({ total: a1_000 })", false),
        ("f({ total: 'é_1' })", false),
    ] {
        let parsed = parse_static_call_expression(call).ok_or("not a call")?;
        assert_eq!(
            unshown_comparison_operand("o.total == 1000", &parsed).is_none(),
            shown,
            "{call}"
        );
    }
    Ok(())
}

/// #22231: a weak check of a call is repaired by an exact check of the same
/// call when the missing check names a result, not an input.
#[test]
fn an_exact_check_of_the_same_call_repairs_only_a_named_result() -> Result<(), String> {
    use ProbeFamily::{FieldConstruction, Predicate, ReturnValue};
    for (family, discriminator, expected) in [
        (ReturnValue, "return value == n + 1", true),
        (Predicate, "return value == (age >= 18)", true),
        (FieldConstruction, "v == n + 1", true),
        (Predicate, "n == 50", false),
        (Predicate, "o.n == 5", false),
        (ReturnValue, "changed behavior", false),
    ] {
        assert_eq!(
            names_a_result(&family, discriminator),
            expected,
            "{discriminator}"
        );
    }
    for (call, discriminator, expected) in [
        ("read({ a: 1 })", "return value == info.value + 1", true),
        ("twice([3])", "return value == xs.map((x) => x * 2)", true),
        ("shift(3)", "return value == n << 1", true),
        ("make(2)", "v == n + 1", true),
        ("build(18)", "adult == age >= 18", true),
        ("build(30)", "adult == age >= 18", false),
        ("build(age)", "adult == age >= 18", false),
        ("build(30)", "adult == age>=18", false),
        ("build(18)", "adult == age>18", true),
        ("build(1)", "adult == age - 1 >= 18", false),
        ("build(2)", "v == n as Array<string>", true),
        ("build(8)", "return value == (age >= 18)", false),
    ] {
        let parsed = parse_static_call_expression(call).ok_or("not a call")?;
        assert_eq!(
            exact_check_of_call_is_the_repair(discriminator, &parsed),
            expected,
            "{call} for {discriminator}"
        );
    }
    Ok(())
}

/// #22231: the constant in another place does not hide the call that meets it.
#[test]
fn a_constant_given_to_another_parameter_still_derives_the_boundary_call() {
    let fact = TypeScriptBoundaryInputFact {
        parameter: "n".to_string(),
        index: 0,
        value: 50,
        operand: "LIMIT".to_string(),
    };
    let shape = typescript_target_assertion_shape_with_boundary_input(
        &ProbeFamily::Predicate,
        "f(3, LIMIT)",
        Some("n == LIMIT"),
        Some("f"),
        Some(&fact),
    );
    assert_eq!(shape.shape(), "expect(f(50, LIMIT)).toBe(expected)");
}

/// #22231: a cast, `!`, parentheses and `await` keep the value of the call
/// inside, so they do not hide that its input misses the boundary.
#[test]
fn a_wrapped_owner_call_is_judged_by_the_call_inside() {
    let shape_of = |observed: &str, fact: Option<&TypeScriptBoundaryInputFact>| {
        typescript_target_assertion_shape_with_boundary_input(
            &ProbeFamily::Predicate,
            observed,
            Some("n == 50"),
            Some("free"),
            fact,
        )
    };
    let fact = TypeScriptBoundaryInputFact {
        parameter: "n".to_string(),
        index: 0,
        value: 50,
        operand: "50".to_string(),
    };
    for (observed, derived) in [
        ("free(3, 4) as number", "expect(free(50, 4)).toBe(expected)"),
        ("free(3, 4)!", "expect(free(50, 4)).toBe(expected)"),
        (
            "(free(3, 4) satisfies number)",
            "expect(free(50, 4)).toBe(expected)",
        ),
        (
            "(await free(3, 4)) as number",
            "expect(await free(50, 4)).toBe(expected)",
        ),
    ] {
        let open = shape_of(observed, None);
        assert!(
            open.packet_ineligibility_reason().is_some(),
            "{observed}: {open:?}"
        );
        assert_eq!(shape_of(observed, Some(&fact)).shape(), derived);
    }
    let hits = shape_of("free(50) as number", None);
    assert_eq!(hits.shape(), "expect(free(50) as number).toBe(expected)");
    assert!(hits.packet_ineligibility_reason().is_none(), "{hits:?}");
}

/// #22231: the boundary value may belong to another parameter (`free(4, 50)`),
/// so a test that checks this call exactly is not asked to do so again. A weak
/// check of it still gets the exact one.
#[test]
fn an_exact_check_with_an_unplaced_boundary_is_not_repeated() -> Result<(), String> {
    for (strength, observed, discriminator, ready) in [
        (OracleStrength::Strong, "login(4, 50)", "n == 50", false),
        (OracleStrength::Weak, "login(4, 50)", "n == 50", true),
        (
            OracleStrength::Strong,
            "login({ n: 5 }, 1)",
            "o.n == 5",
            false,
        ),
        (OracleStrength::Weak, "login({ n: 5 }, 1)", "o.n == 5", true),
        (OracleStrength::Strong, "login(null)", "n == null", false),
        (OracleStrength::Weak, "login(null)", "n == null", true),
    ] {
        let mut finding = boundary_finding(observed, "1", discriminator);
        for row in &mut finding.related_tests {
            row.oracle_kind = OracleKind::ExactValue;
            row.oracle_strength = strength.clone();
        }
        let record = typescript_gap_record_for(&finding).ok_or("no record")?;
        assert_eq!(
            validate_agent_gap_record_packet(&record).is_ok(),
            ready,
            "{strength:?} {observed}"
        );
    }
    Ok(())
}
