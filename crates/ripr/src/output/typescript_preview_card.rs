use crate::domain::{
    ExposureClass, Finding, LanguageId, LanguageStatus, OracleKind, OracleStrength, ProbeFamily,
    RelatedTest, STRONG_CHECK_UNTIED_NEXT_STEP, StageState, StaticLimitKind,
};
use crate::output::preview_actionability::{
    PreviewActionability, PreviewRawEvidenceRef, preview_actionability_for,
};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptPreviewCard {
    pub(crate) card_version: String,
    pub(crate) source: String,
    pub(crate) language: String,
    pub(crate) language_status: String,
    pub(crate) authority_boundary: String,
    pub(crate) owner: String,
    pub(crate) owner_kind: Option<String>,
    pub(crate) probe_family: String,
    pub(crate) changed_behavior: String,
    pub(crate) related_test: Option<TypeScriptPreviewCardRelatedTest>,
    pub(crate) oracle_kind: String,
    pub(crate) oracle_strength: String,
    pub(crate) bun_cross_language_grip: Option<TypeScriptBunCrossLanguageGrip>,
    pub(crate) bun_cross_language_grips: Vec<TypeScriptBunCrossLanguageGrip>,
    pub(crate) missing_discriminator: Option<String>,
    pub(crate) suggested_assertion_shape: String,
    pub(crate) static_limits: Vec<String>,
    pub(crate) verify_command: Option<String>,
    /// Root-relative package directory the verify command runs from (#18019);
    /// `None` for a root-level package.
    pub(crate) verify_cwd: Option<String>,
    pub(crate) why_not_actionable: String,
    pub(crate) repair_route: String,
    pub(crate) repair_packet_ready: bool,
    pub(crate) limits: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptPreviewCardRelatedTest {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBunCrossLanguageGrip {
    pub(crate) state: String,
    pub(crate) rust_file: String,
    pub(crate) rust_owner: String,
    pub(crate) rust_boundary: String,
    pub(crate) ts_test_file: String,
    pub(crate) ts_verdict: String,
    pub(crate) bridge_confidence: String,
    pub(crate) missing_discriminators: Vec<String>,
    pub(crate) limitation_category: String,
    pub(crate) repair_route: String,
    pub(crate) missing_graph_legs: Vec<String>,
    pub(crate) unlock_condition: Option<String>,
    pub(crate) raw_evidence_refs: Vec<PreviewRawEvidenceRef>,
    pub(crate) action: String,
    pub(crate) suggested_test_file: String,
    pub(crate) placement: Option<TypeScriptBunTestPlacement>,
    pub(crate) authority_boundary: String,
    pub(crate) repair_packet_ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBunTestPlacement {
    pub(crate) rank: usize,
    pub(crate) suggested_test_file: String,
    pub(crate) reason: String,
    pub(crate) basis: Vec<String>,
    pub(crate) authority_boundary: String,
    pub(crate) repair_packet_ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBunCrossLanguageAdvisoryPacket {
    pub(crate) packet_version: String,
    pub(crate) cross_language_state: String,
    pub(crate) rust_file: String,
    pub(crate) rust_owner: String,
    pub(crate) rust_boundary: String,
    pub(crate) ts_test_file: Option<String>,
    pub(crate) missing_discriminators: Vec<String>,
    pub(crate) suggested_shape: String,
    pub(crate) bridge_confidence: String,
    pub(crate) missing_graph_legs: Vec<String>,
    pub(crate) proof_mode: TypeScriptBunStableByteProofMode,
    pub(crate) next_action: String,
    pub(crate) authority_boundary: String,
    pub(crate) repair_packet_ready: bool,
    pub(crate) public_repair_packet: bool,
    pub(crate) must_not_change: Vec<String>,
    pub(crate) stop_condition: String,
    pub(crate) raw_evidence_refs: Vec<PreviewRawEvidenceRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBunStableByteProofMode {
    pub(crate) mode: String,
    pub(crate) reason: String,
    pub(crate) authority_boundary: String,
    pub(crate) runtime_execution: bool,
    pub(crate) mutation_execution: bool,
    pub(crate) miri_execution: bool,
    pub(crate) proof_claim: bool,
}

/// The adapter established that the observed inputs never exercise the edit.
/// Its infection summary names the missed guard or default and the calls read.
pub(crate) fn unactivated_typescript_input(finding: &Finding) -> Option<&str> {
    let infect = &finding.ripr.infect;
    let reach_established = finding.ripr.reach.state == StageState::Yes
        && !finding
            .ripr
            .reach
            .summary
            .starts_with(crate::domain::CALLEE_ONLY_REACH_PREFIX);
    (matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) && finding.class == ExposureClass::ReachableUnrevealed
        && reach_established
        && infect.state == StageState::No
        && !infect.summary.is_empty())
    .then_some(infect.summary.as_str())
}

/// Input guidance can describe either every related call or only the calls a
/// strong whole-result assertion observes. Only the former establishes absence.
pub(crate) enum TypeScriptInputGap<'a> {
    Unreached(&'a str),
    AssertedCalls(&'a crate::domain::MissingDiscriminatorFact),
}

impl TypeScriptInputGap<'_> {
    pub(crate) fn reason(&self) -> &str {
        match self {
            Self::Unreached(reason) => reason,
            Self::AssertedCalls(input) => &input.reason,
        }
    }

    pub(crate) fn manual_step(&self) -> &'static str {
        match self {
            Self::Unreached(_) => "add a test input that exercises the changed behavior",
            Self::AssertedCalls(_) => "try the input described in the Next step below",
        }
    }

    pub(crate) fn repair_refusal_step(&self) -> &'static str {
        match self {
            Self::Unreached(_) => "add the missing input described in the Next step above",
            Self::AssertedCalls(_) => "try the input described in the Next step above",
        }
    }
}

pub(crate) fn typescript_input_gap(finding: &Finding) -> Option<TypeScriptInputGap<'_>> {
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) {
        return None;
    }
    let infect = &finding.ripr.infect;
    match (&finding.class, &infect.state) {
        (ExposureClass::ReachableUnrevealed, StageState::No) => {
            unactivated_typescript_input(finding).map(TypeScriptInputGap::Unreached)
        }
        (ExposureClass::InfectionUnknown, StageState::Unknown)
            if evidence_value(finding, "typescript_infection: ")
                == Some("unknown (fallback_literal)") =>
        {
            finding
                .activation
                .missing_discriminators
                .first()
                .map(TypeScriptInputGap::AssertedCalls)
        }
        _ => None,
    }
}

pub(crate) fn typescript_preview_card(finding: &Finding) -> Option<TypeScriptPreviewCard> {
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) || finding.language_status != Some(LanguageStatus::Preview)
        // A deleted or moved line is base-side evidence (#7689): it names a
        // line the candidate no longer has, so it gets no card.
        || finding.source_currentness.is_base_side()
    {
        return None;
    }

    let actionability = preview_actionability_for(finding)?;
    let language = finding.language?.as_str().to_string();
    let owner = evidence_value(finding, "owner: ")
        .or_else(|| {
            finding
                .probe
                .owner
                .as_ref()
                .and_then(|owner| owner.0.rsplit("::").next())
        })
        .unwrap_or("unknown")
        .to_string();
    let strongest =
        crate::output::related_test_miss::typescript_script_preview_related_test(finding);
    let oracle_kind = strongest
        .map(|test| test.oracle_kind.as_str())
        .unwrap_or("unknown")
        .to_string();
    let oracle_strength = strongest
        .map(|test| test.oracle_strength.as_str())
        .unwrap_or("none")
        .to_string();
    let missing_discriminator = finding
        .activation
        .missing_discriminators
        .first()
        .map(|missing| missing.value.clone());
    let mut static_limits = finding
        .static_limit_kind
        .map(static_limit_label)
        .into_iter()
        .collect::<Vec<_>>();
    // Adapter limits that have no `StaticLimitKind` (for example
    // `typescript_owner_extraction_partial`) travel as `static_limit <name>:`
    // evidence; project them so the card names what it cannot see.
    for name in evidence_static_limit_names(finding) {
        if !static_limits.iter().any(|existing| existing == name) {
            static_limits.push(name.to_string());
        }
    }
    let bun_cross_language_grips = bun_cross_language_grips(finding, &actionability);
    let bun_cross_language_grip = bun_cross_language_grips.first().cloned();

    Some(TypeScriptPreviewCard {
        card_version: "typescript_preview_card.v1".to_string(),
        source: "check_typescript_preview".to_string(),
        language,
        language_status: "preview".to_string(),
        authority_boundary: actionability.authority_boundary.clone(),
        owner,
        owner_kind: finding.owner_kind.map(|kind| kind.as_str().to_string()),
        probe_family: finding.probe.family.as_str().to_string(),
        changed_behavior: changed_behavior(finding),
        related_test: strongest.map(related_test_card),
        oracle_kind,
        oracle_strength,
        bun_cross_language_grip,
        bun_cross_language_grips,
        missing_discriminator: missing_discriminator.clone(),
        suggested_assertion_shape: suggested_assertion_shape(
            finding,
            strongest.map(|test| &test.oracle_kind),
            strongest.map(|test| &test.oracle_strength),
            missing_discriminator.as_deref(),
            &static_limits,
            strongest
                .and_then(|test| test.oracle.as_deref())
                .is_none_or(oracle_text_is_jest_matcher_form),
        ),
        static_limits,
        verify_command: evidence_value(finding, "typescript_verify_command: ")
            .map(ToString::to_string),
        // A cwd qualifies a command; it is never carried without one.
        verify_cwd: evidence_value(finding, "typescript_verify_command: ")
            .and_then(|_| typescript_nested_verify_cwd(finding)),
        why_not_actionable: actionability.why_not_actionable,
        repair_route: actionability.repair_route,
        repair_packet_ready: actionability.repair_packet_ready,
        limits: limits(actionability.repair_packet_ready),
    })
}

pub(crate) fn typescript_preview_card_json_value(card: &TypeScriptPreviewCard) -> Value {
    let mut bun_grip = card
        .bun_cross_language_grip
        .as_ref()
        .map(bun_cross_language_grip_json);
    if card.bun_cross_language_grips.len() > 1
        && let Some(Value::Object(object)) = bun_grip.as_mut()
    {
        object.insert(
            "profiles".to_string(),
            Value::Array(
                card.bun_cross_language_grips
                    .iter()
                    .map(bun_cross_language_grip_json)
                    .collect(),
            ),
        );
    }

    let mut verify = serde_json::Map::new();
    verify.insert("command".to_string(), json!(card.verify_command.as_deref()));
    if let Some(cwd) = &card.verify_cwd {
        verify.insert("cwd".to_string(), json!(cwd));
    }

    json!({
        "card_version": card.card_version.as_str(),
        "source": card.source.as_str(),
        "language": card.language.as_str(),
        "language_status": card.language_status.as_str(),
        "authority_boundary": card.authority_boundary.as_str(),
        "owner": card.owner.as_str(),
        "owner_kind": card.owner_kind.as_deref(),
        "probe_family": card.probe_family.as_str(),
        "changed_behavior": card.changed_behavior.as_str(),
        "related_test": card.related_test.as_ref().map(|test| json!({
            "name": test.name.as_str(),
            "file": test.file.as_str(),
            "line": test.line,
        })),
        "oracle_kind": card.oracle_kind.as_str(),
        "oracle_strength": card.oracle_strength.as_str(),
        "bun_cross_language_grip": bun_grip,
        "missing_discriminator": card.missing_discriminator.as_deref(),
        "suggested_assertion_shape": card.suggested_assertion_shape.as_str(),
        "static_limits": &card.static_limits,
        "verify": verify,
        "why_not_actionable": card.why_not_actionable.as_str(),
        "repair_route": card.repair_route.as_str(),
        "repair_packet_ready": card.repair_packet_ready,
        "limits": &card.limits,
    })
}

fn changed_behavior(finding: &Finding) -> String {
    let expression = finding
        .probe
        .after
        .as_deref()
        .unwrap_or(finding.probe.expression.as_str())
        .trim();
    format!(
        "{} changed at {}:{}: `{expression}`",
        finding.probe.family.as_str(),
        crate::output::path::display_path(&finding.probe.location.file),
        finding.probe.location.line
    )
}

fn related_test_card(test: &RelatedTest) -> TypeScriptPreviewCardRelatedTest {
    TypeScriptPreviewCardRelatedTest {
        name: test.name.clone(),
        file: crate::output::path::display_path(&test.file),
        line: test.line,
    }
}

/// A rendered oracle without the `return` / `await` that hands it to the
/// runner (#20219).
fn without_wait_keyword(oracle: &str) -> &str {
    oracle
        .strip_prefix("return ")
        .or_else(|| oracle.strip_prefix("await "))
        .unwrap_or(oracle)
}

/// Whether a related test's rendered oracle is a Jest-style matcher call:
/// `expect(...)` followed by a `toXxx` matcher. A chai chain
/// (`expect(...).to.equal(...)`), `assert.ok(...)` and AVA's `t.truthy(...)`
/// are not, so advice must not name `toBe` for them (#17786).
fn oracle_text_is_jest_matcher_form(oracle: &str) -> bool {
    let oracle = without_wait_keyword(oracle);
    oracle.starts_with("expect(")
        && oracle.match_indices(".to").any(|(at, matched)| {
            oracle[at + matched.len()..]
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_uppercase())
        })
}

fn suggested_assertion_shape(
    finding: &Finding,
    oracle_kind: Option<&OracleKind>,
    oracle_strength: Option<&OracleStrength>,
    missing_discriminator: Option<&str>,
    static_limits: &[String],
    jest_matcher_form: bool,
) -> String {
    match evidence_value(finding, "actionability_category: ") {
        Some("private_member_reach_unknown") => {
            return evidence_value(finding, "repair_route: ")
                .unwrap_or("Establish private-member reach before choosing an assertion shape.")
                .to_string();
        }
        // #16962: no test was read, so no assertion shape is chosen either.
        Some("unrecognized_test_runner") => {
            return evidence_value(finding, "repair_route: ")
                .unwrap_or("Inspect the suite's tests by hand before choosing an assertion shape.")
                .to_string();
        }
        _ => {}
    }
    if !static_limits.is_empty() {
        return "Resolve the named static limitation before selecting an assertion shape."
            .to_string();
    }

    if let Some(input) = typescript_input_gap(finding) {
        return match input {
            TypeScriptInputGap::Unreached(reason) => {
                format!("{reason} Add a test input that exercises the changed behavior.")
            }
            TypeScriptInputGap::AssertedCalls(input) => format!(
                "{} To exercise the changed fallback, {}.",
                input.reason, input.value
            ),
        };
    }

    if let Some(step) = finding.recommended_next_step.as_deref().filter(|step| {
        if *step == crate::domain::RETURNED_CLAUSE_NEXT_STEP {
            return true;
        }
        matches!(
            *step,
            crate::domain::TERNARY_COMPARISON_NEXT_STEP
                | crate::domain::RETURNED_LITERAL_NEXT_STEP
                | crate::domain::COLLAPSED_CONDITIONAL_NEXT_STEP
        )
    }) {
        return step.to_string();
    }

    // A strong snapshot or exact-value check already exists, so asking for
    // another one is misleading: the gap is the missing tie to the changed line.
    // Fire only when the classifier reached its strong-but-untied conclusion:
    // non-exposed, an oracle-eligible relation, no missing check named and no
    // mock or static-limit gap (its next step is the shared text). Anything
    // else keeps the old shape.
    if finding.class != ExposureClass::Exposed
        && finding.activation.missing_discriminators.is_empty()
        && finding.recommended_next_step.as_deref() == Some(STRONG_CHECK_UNTIED_NEXT_STEP)
        && matches!(oracle_strength, Some(OracleStrength::Strong))
        && matches!(
            oracle_kind,
            Some(OracleKind::Snapshot | OracleKind::ExactValue)
        )
    {
        return "The related test's check is already strong, but ripr cannot tie it to the changed line. Check by hand whether that test already notices this change; only if it does not, exercise the changed branch with an input that flips it."
            .to_string();
    }

    let is_error_path = matches!(finding.probe.family, ProbeFamily::ErrorPath);
    if is_error_path
        && finding.class == ExposureClass::Exposed
        && !matches!(oracle_kind, Some(OracleKind::ExactErrorVariant))
    {
        return "Related evidence already discriminates the changed error-path behavior; no additional assertion shape is suggested.".to_string();
    }
    // A test that already checks for an error, or a mock, keeps the shape that
    // names what its own check lacks (#17576).
    if is_error_path
        && !matches!(
            oracle_kind,
            Some(
                OracleKind::BroadError
                    | OracleKind::ExactErrorVariant
                    | OracleKind::MockExpectation
            )
        )
    {
        let handled = finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| {
                step.contains("return value") || step.contains("handled internally")
            });
        return match oracle_kind {
            Some(OracleKind::SmokeOnly) if handled && jest_matcher_form => {
                "Replace the truthiness check with an exact-value toBe/toEqual/toStrictEqual assertion on the return value or other effect that reaches the caller.".to_string()
            }
            Some(OracleKind::SmokeOnly) if handled => {
                "Replace the truthiness check with an exact-value assertion on the return value or other effect that reaches the caller.".to_string()
            }
            Some(OracleKind::SmokeOnly) if jest_matcher_form => {
                "Use literal `toThrow` or awaited `rejects` matchers for the error that reaches the caller rather than escalating with a value equality check.".to_string()
            }
            Some(OracleKind::SmokeOnly) => {
                "Add a throw, rejection, or caller-observable assertion for the changed error path rather than escalating with a value equality check.".to_string()
            }
            _ if handled => {
                "Add an exact-value assertion on the return value or other effect that reaches the caller.".to_string()
            }
            _ => "Add an exact error payload or variant assertion for the changed error path."
                .to_string(),
        };
    }

    match oracle_kind {
        // #17786: `toBe` is advice only for a test written with Jest-style
        // matchers; a `node:assert`, chai or AVA test has no such call.
        Some(OracleKind::Snapshot) if !jest_matcher_form => {
            "Add an exact-value equality assertion from the test's own assertion library alongside the snapshot."
                .to_string()
        }
        Some(OracleKind::SmokeOnly) if !jest_matcher_form => {
            "Replace or augment the truthiness check with an exact-value equality assertion from the test's own assertion library."
                .to_string()
        }
        Some(OracleKind::Snapshot) => {
            "Add an exact-value toBe/toEqual/toStrictEqual assertion alongside the snapshot."
                .to_string()
        }
        Some(OracleKind::SmokeOnly) => {
            "Replace or augment the truthiness check with an exact-value toBe/toEqual/toStrictEqual assertion."
                .to_string()
        }
        Some(OracleKind::MockExpectation) => {
            if crate::output::related_test_miss::typescript_script_preview_related_test(finding)
                .and_then(|test| test.oracle.as_deref())
                .is_some_and(|oracle| oracle.contains("toHaveBeenCalledWith") || oracle.contains("toHaveBeenCalledTimes"))
            {
                return "Keep the bounded mock interaction evidence advisory until strict packet fields are available."
                    .to_string();
            }
            "Name the mock callee and payload before suggesting a repair shape.".to_string()
        }
        Some(OracleKind::BroadError) => {
            // Name Jest's matchers only for a Jest/Vitest `expect(...)`
            // check: a `node:assert` or AVA suite pins the error through its
            // own assertion's second argument (#17576).
            let non_jest = crate::output::related_test_miss::typescript_script_preview_related_test(
                finding,
            )
            .and_then(|test| test.oracle.as_deref())
            .is_some_and(|oracle| !without_wait_keyword(oracle).starts_with("expect"));
            if non_jest {
                return "Pass the exact expected error (its literal message, or its class and message) to the related error assertion; broad error checks stay weak."
                    .to_string();
            }
            "Use literal toThrow/rejects.toThrow or rejects.toMatchObject payload evidence; broad error checks stay weak."
                .to_string()
        }
        Some(OracleKind::ExactErrorVariant) => {
            "Exact error payload evidence is present; no repair packet is emitted without strict fields."
                .to_string()
        }
        Some(OracleKind::ExactValue) => {
            "Exact-value evidence is present; verify it targets the changed discriminator."
                .to_string()
        }
        _ => match finding.probe.family {
            ProbeFamily::Predicate => {
                if let Some(discriminator) = missing_discriminator {
                    return format!("Add an exact boundary assertion for `{discriminator}`.");
                }
                "Add an exact boundary assertion for the changed predicate.".to_string()
            }
            ProbeFamily::ReturnValue => {
                "Add an exact return-value assertion for the changed output.".to_string()
            }
            ProbeFamily::ErrorPath => {
                "Add an exact error payload or variant assertion for the changed error path."
                    .to_string()
            }
            ProbeFamily::FieldConstruction => {
                "Add an exact field/object assertion for the constructed value.".to_string()
            }
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
                "Add an exact call/output/log assertion for the changed side effect.".to_string()
            }
            _ => "Add an exact assertion for the changed behavior.".to_string(),
        },
    }
}

/// The root-relative directory a nested TypeScript package's verify command
/// runs from (#18019): the package root the producer already resolved
/// (`typescript_package_root`, #5439), reused as-is. `None` for a root-level
/// package (`.`), so root-level output stays unchanged. A root that is not a
/// plain relative path is never rooted: it yields `None`, not a `cd` outside
/// the selected root. The directory is the same on every host: the producer's
/// command is package-relative on Windows too, so dropping it there left a
/// command that names a missing file from the selected root (#20838).
pub(crate) fn typescript_nested_verify_cwd(finding: &Finding) -> Option<String> {
    let dir = evidence_value(finding, "typescript_package_root: ")?;
    let path = std::path::Path::new(dir);
    let plain = path
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)));
    (!dir.is_empty() && dir != "." && plain).then(|| dir.to_string())
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn evidence_values<'a>(finding: &'a Finding, prefix: &str) -> Vec<&'a str> {
    finding
        .evidence
        .iter()
        .filter_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect()
}

fn evidence_static_limit_names(finding: &Finding) -> Vec<&str> {
    evidence_values(finding, "static_limit ")
        .into_iter()
        .filter_map(|entry| entry.split(':').next())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect()
}

/// Grips read from registered cross-language edge evidence, or `None` when
/// the finding carries no such row. A finding can arrive from JSON, so this
/// reading is the same in every build.
fn registered_edge_grips(
    finding: &Finding,
    actionability: &PreviewActionability,
    placements: &[&str],
) -> Option<Vec<TypeScriptBunCrossLanguageGrip>> {
    let edges = crate::analysis::language::registered_edge_evidence_values(finding);
    if edges.is_empty() {
        return None;
    }
    let grips = edges
        .iter()
        .filter_map(|edge| {
            let suggested_test_file =
                super::bun_cross_language_registered_edge::suggested_test_file_for_registered_edge(
                    edge,
                );
            let placement = suggested_test_file.as_deref().and_then(|suggested| {
                placements.iter().copied().find(|candidate| {
                    keyed_value(candidate, "suggested_test_file").as_deref() == Some(suggested)
                })
            });
            super::bun_cross_language_registered_edge::bun_cross_language_grip_from_registered_edge(
                edge,
                actionability,
                placement,
            )
        })
        .collect();
    Some(grips)
}

fn bun_cross_language_grips(
    finding: &Finding,
    actionability: &PreviewActionability,
) -> Vec<TypeScriptBunCrossLanguageGrip> {
    let placements = evidence_values(finding, "typescript_bun_ub_test_placement: ");
    if let Some(grips) = registered_edge_grips(finding, actionability, &placements) {
        return grips;
    }

    let hints = evidence_values(finding, "typescript_bun_ub_bridge_hint: ");
    let verdicts = evidence_values(finding, "typescript_bun_ub_bridge_verdict: ");
    let grips = evidence_values(finding, "typescript_bun_ub_cross_language_grip: ");
    if hints.len() != verdicts.len() || hints.len() != grips.len() {
        return Vec::new();
    }

    hints
        .into_iter()
        .zip(verdicts)
        .zip(grips)
        .enumerate()
        .filter_map(|(index, ((hint, verdict), grip))| {
            let suggested_test_file = keyed_value(verdict, "suggested_test_file")?;
            let placement = placements.get(index).copied().filter(|candidate| {
                keyed_value(candidate, "suggested_test_file").as_deref()
                    == Some(suggested_test_file.as_str())
            });
            bun_cross_language_grip_for_lines(actionability, hint, verdict, grip, placement)
        })
        .collect()
}

fn bun_cross_language_grip_for_lines(
    actionability: &PreviewActionability,
    hint: &str,
    verdict: &str,
    grip: &str,
    placement: Option<&str>,
) -> Option<TypeScriptBunCrossLanguageGrip> {
    let ts_verdict = verdict.split_whitespace().next()?.to_string();
    let missing = keyed_value(verdict, "missing_discriminators")
        .map(|value| {
            if value == "none" {
                Vec::new()
            } else {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(ToString::to_string)
                    .collect()
            }
        })
        .unwrap_or_default();
    let state = keyed_value(grip, "state")
        .unwrap_or_else(|| cross_language_state_for_verdict(&ts_verdict).to_string());

    Some(TypeScriptBunCrossLanguageGrip {
        state,
        rust_file: keyed_value(hint, "rust_file")?,
        rust_owner: keyed_value(hint, "rust_owner")?,
        rust_boundary: keyed_value(hint, "rust_boundary")?,
        ts_test_file: keyed_value(hint, "ts_test_file")?,
        ts_verdict,
        bridge_confidence: keyed_value(hint, "confidence")?,
        missing_discriminators: missing,
        limitation_category: actionability.actionability_category.clone(),
        repair_route: actionability.repair_route.clone(),
        missing_graph_legs: actionability.missing_graph_legs.clone(),
        unlock_condition: actionability.unlock_condition.clone(),
        raw_evidence_refs: actionability.raw_evidence_refs.clone(),
        action: keyed_value(verdict, "action")?,
        suggested_test_file: keyed_value(verdict, "suggested_test_file")?,
        placement: placement.and_then(bun_test_placement),
        authority_boundary: keyed_value(grip, "authority")
            .unwrap_or_else(|| "preview_advisory_only".to_string()),
        repair_packet_ready: keyed_value(grip, "repair_packet_ready")
            .is_some_and(|value| value == "true"),
    })
}

fn bun_cross_language_grip_json(grip: &TypeScriptBunCrossLanguageGrip) -> Value {
    let advisory_packet = bun_cross_language_advisory_packet(grip);
    let proof_mode = stable_byte_proof_mode(grip);
    json!({
        "state": grip.state.as_str(),
        "rust_seam": {
            "file": grip.rust_file.as_str(),
            "owner": grip.rust_owner.as_str(),
            "boundary": grip.rust_boundary.as_str(),
        },
        "typescript_evidence": {
            "test_file": grip.ts_test_file.as_str(),
            "verdict": grip.ts_verdict.as_str(),
            "bridge_confidence": grip.bridge_confidence.as_str(),
            "missing_discriminators": &grip.missing_discriminators,
        },
        "limitation_category": grip.limitation_category.as_str(),
        "repair_route": grip.repair_route.as_str(),
        "missing_graph_legs": &grip.missing_graph_legs,
        "unlock_condition": grip.unlock_condition.as_deref(),
        "raw_evidence_refs": grip.raw_evidence_refs.iter().map(raw_ref_json).collect::<Vec<_>>(),
        "action": grip.action.as_str(),
        "suggested_test_file": grip.suggested_test_file.as_str(),
        "placement": grip.placement.as_ref().map(|placement| json!({
            "rank": placement.rank,
            "suggested_test_file": placement.suggested_test_file.as_str(),
            "reason": placement.reason.as_str(),
            "basis": &placement.basis,
            "authority_boundary": placement.authority_boundary.as_str(),
            "repair_packet_ready": placement.repair_packet_ready,
        })),
        "proof_mode": proof_mode_json(&proof_mode),
        "advisory_packet": advisory_packet_json(&advisory_packet),
        "authority_boundary": grip.authority_boundary.as_str(),
        "repair_packet_ready": grip.repair_packet_ready,
    })
}

pub(crate) fn bun_cross_language_advisory_packet(
    grip: &TypeScriptBunCrossLanguageGrip,
) -> TypeScriptBunCrossLanguageAdvisoryPacket {
    TypeScriptBunCrossLanguageAdvisoryPacket {
        packet_version: "bun_cross_language_advisory_packet.v1".to_string(),
        cross_language_state: grip.state.clone(),
        rust_file: grip.rust_file.clone(),
        rust_owner: grip.rust_owner.clone(),
        rust_boundary: grip.rust_boundary.clone(),
        ts_test_file: advisory_packet_ts_test_file(grip),
        missing_discriminators: grip.missing_discriminators.clone(),
        suggested_shape: advisory_packet_suggested_shape(grip),
        bridge_confidence: grip.bridge_confidence.clone(),
        missing_graph_legs: grip.missing_graph_legs.clone(),
        proof_mode: stable_byte_proof_mode(grip),
        next_action: advisory_packet_next_action(grip).to_string(),
        authority_boundary: grip.authority_boundary.clone(),
        repair_packet_ready: false,
        public_repair_packet: false,
        must_not_change: advisory_packet_must_not_change(),
        stop_condition: advisory_packet_stop_condition(grip),
        raw_evidence_refs: grip.raw_evidence_refs.clone(),
    }
}

fn advisory_packet_json(packet: &TypeScriptBunCrossLanguageAdvisoryPacket) -> Value {
    json!({
        "packet_version": packet.packet_version.as_str(),
        "cross_language_state": packet.cross_language_state.as_str(),
        "rust_file": packet.rust_file.as_str(),
        "rust_owner": packet.rust_owner.as_str(),
        "rust_boundary": packet.rust_boundary.as_str(),
        "ts_test_file": packet.ts_test_file.as_deref(),
        "missing_discriminators": &packet.missing_discriminators,
        "suggested_shape": packet.suggested_shape.as_str(),
        "bridge_confidence": packet.bridge_confidence.as_str(),
        "missing_graph_legs": &packet.missing_graph_legs,
        "proof_mode": proof_mode_json(&packet.proof_mode),
        "next_action": packet.next_action.as_str(),
        "authority_boundary": packet.authority_boundary.as_str(),
        "repair_packet_ready": packet.repair_packet_ready,
        "public_repair_packet": packet.public_repair_packet,
        "must_not_change": &packet.must_not_change,
        "stop_condition": packet.stop_condition.as_str(),
        "raw_evidence_refs": packet.raw_evidence_refs.iter().map(raw_ref_json).collect::<Vec<_>>(),
    })
}

pub(crate) fn stable_byte_proof_mode(
    grip: &TypeScriptBunCrossLanguageGrip,
) -> TypeScriptBunStableByteProofMode {
    let (mode, reason) = if is_bridge_unknown(grip) {
        (
            "bridge_unknown",
            "The binding or FFI edge is missing, so TypeScript evidence cannot be credited to the Rust seam.",
        )
    } else if is_helper_gated(grip) {
        (
            "helper_gated",
            "The route is visible, but proof is blocked on a helper or upstream primitive before a witness can be selected.",
        )
    } else if is_mutation_plus_miri(grip) {
        (
            "mutation_plus_miri",
            "The calibrated route is non-observable through a direct TypeScript assertion and needs mutation plus Miri or model proof.",
        )
    } else if grip.state == "rust_ungripped_ts_discriminated" {
        (
            "observable_red_green",
            "Configured TypeScript stable-byte evidence already observes the bridged Rust seam; future proof should be a system-Bun red/patched-green witness if behavior changes.",
        )
    } else if grip.state == "rust_ungripped_ts_missing_discriminator"
        && !grip.missing_discriminators.is_empty()
        && grip.placement.is_some()
    {
        (
            "observable_red_green",
            "The missing TypeScript discriminator belongs in an existing bridged stable-byte observer route; future proof should be a system-Bun red/patched-green witness after the discriminator is added.",
        )
    } else if grip.state == "ts_mention_not_observer" {
        (
            "static_limitation",
            "Token evidence is not an observer, so proof mode remains a static limitation until callsite and oracle legs are credited.",
        )
    } else {
        (
            "static_limitation",
            "The cross-language route is visible but lacks a credited observer, discriminator, placement, or safe action leg.",
        )
    };

    TypeScriptBunStableByteProofMode {
        mode: mode.to_string(),
        reason: reason.to_string(),
        authority_boundary: "preview_advisory_only".to_string(),
        runtime_execution: false,
        mutation_execution: false,
        miri_execution: false,
        proof_claim: false,
    }
}

fn proof_mode_json(proof_mode: &TypeScriptBunStableByteProofMode) -> Value {
    json!({
        "mode": proof_mode.mode.as_str(),
        "reason": proof_mode.reason.as_str(),
        "authority_boundary": proof_mode.authority_boundary.as_str(),
        "runtime_execution": proof_mode.runtime_execution,
        "mutation_execution": proof_mode.mutation_execution,
        "miri_execution": proof_mode.miri_execution,
        "proof_claim": proof_mode.proof_claim,
    })
}

fn advisory_packet_ts_test_file(grip: &TypeScriptBunCrossLanguageGrip) -> Option<String> {
    if is_bridge_unknown(grip) {
        return None;
    }
    if let Some(placement) = &grip.placement {
        return Some(placement.suggested_test_file.clone());
    }
    if grip.state == "rust_ungripped_ts_discriminated" {
        return Some(grip.ts_test_file.clone());
    }
    None
}

fn advisory_packet_suggested_shape(grip: &TypeScriptBunCrossLanguageGrip) -> String {
    if is_bridge_unknown(grip) {
        return "Inspect or add binding/FFI edge evidence before editing TypeScript tests."
            .to_string();
    }
    if grip.state == "rust_ungripped_ts_discriminated" {
        return "No missing bridge discriminator; continue manual review without adding duplicate tests."
            .to_string();
    }
    if grip.state == "ts_mention_not_observer" {
        return "Replace token mention with Blob/view input and stable-byte observer evidence only after bridge and observer evidence are credited."
            .to_string();
    }
    if grip.state == "rust_ungripped_ts_missing_external_oracle"
        || grip
            .missing_graph_legs
            .iter()
            .any(|leg| leg == "external_oracle:stable_byte_copy")
    {
        return "Connect the external callsite and stable-byte byte/text/value oracle before suggesting test placement."
            .to_string();
    }
    if grip.missing_discriminators.is_empty() {
        return "Inspect the named static limitation before editing tests.".to_string();
    }

    let missing_shared = grip
        .missing_discriminators
        .iter()
        .any(|missing| missing == "shared_array_buffer");
    let missing_resizable = grip
        .missing_discriminators
        .iter()
        .any(|missing| missing == "resizable_array_buffer");
    match (missing_shared, missing_resizable) {
        (true, true) => {
            "Add SharedArrayBuffer and resizable ArrayBuffer Blob/view cases with stable-byte byte/text/value assertions."
                .to_string()
        }
        (true, false) => {
            "Add a new SharedArrayBuffer(...) Blob/view case with a stable-byte byte/text/value assertion."
                .to_string()
        }
        (false, true) => {
            "Add new ArrayBuffer(..., { maxByteLength: ... }) through Blob/view with a stable-byte byte/text/value assertion."
                .to_string()
        }
        (false, false) => format!(
            "Add TypeScript discriminator coverage for {} with a stable-byte byte/text/value assertion.",
            grip.missing_discriminators.join(", ")
        ),
    }
}

fn advisory_packet_next_action(grip: &TypeScriptBunCrossLanguageGrip) -> &'static str {
    if is_bridge_unknown(grip) {
        return "inspect_or_add_bridge_evidence";
    }
    if grip.state == "rust_ungripped_ts_discriminated" {
        return "continue_manual_review_no_missing_bridge_discriminator";
    }
    if grip.state == "ts_mention_not_observer" {
        return "replace_mention_with_observer_before_credit";
    }
    if grip.state == "rust_ungripped_ts_missing_external_oracle" {
        return "connect_external_oracle_before_test_placement";
    }
    if !grip.missing_discriminators.is_empty() && grip.placement.is_some() {
        return "add_typescript_discriminator_in_suggested_file";
    }
    if !grip.missing_discriminators.is_empty() {
        return "inspect_typescript_placement_evidence";
    }
    "inspect_named_static_limitation"
}

fn advisory_packet_must_not_change() -> Vec<String> {
    vec![
        "Rust production behavior".to_string(),
        "public API".to_string(),
        "test framework shape".to_string(),
        "generated tests".to_string(),
        "runtime Bun/TypeScript execution".to_string(),
        "public repair-packet authority".to_string(),
    ]
}

fn advisory_packet_stop_condition(grip: &TypeScriptBunCrossLanguageGrip) -> String {
    if is_bridge_unknown(grip) {
        return "Stop before editing tests; missing binding_or_ffi_edge.".to_string();
    }
    if grip.state == "rust_ungripped_ts_discriminated" {
        return "Stop if the configured Rust seam or TypeScript witness route does not match the reviewed Bun change."
            .to_string();
    }
    if grip.state == "ts_mention_not_observer" {
        return "Stop before adding tests from token-only evidence; require observer and bridge evidence first."
            .to_string();
    }
    if grip.state == "rust_ungripped_ts_missing_external_oracle" {
        return "Stop before adding tests until the external stable-byte oracle graph leg is credited."
            .to_string();
    }
    if !grip.missing_discriminators.is_empty() && grip.placement.is_some() {
        return "Stop if placement evidence disappears or the stable-byte assertion requires production-code, public API, or test-framework changes."
            .to_string();
    }
    if !grip.missing_discriminators.is_empty() {
        return "Stop before adding tests until TypeScript placement evidence is credited."
            .to_string();
    }
    "Stop before emitting public repair packets from preview evidence.".to_string()
}

fn is_bridge_unknown(grip: &TypeScriptBunCrossLanguageGrip) -> bool {
    grip.state == "bridge_unknown"
        || grip.bridge_confidence == "unknown"
        || grip
            .missing_graph_legs
            .iter()
            .any(|leg| leg == "binding_or_ffi_edge")
}

fn is_helper_gated(grip: &TypeScriptBunCrossLanguageGrip) -> bool {
    grip.state == "helper_gated"
        || grip.state == "rust_ungripped_ts_helper_gated"
        || grip.action.contains("helper_gated")
        || grip
            .missing_graph_legs
            .iter()
            .any(|leg| leg == "helper_gated" || leg.starts_with("helper:"))
}

fn is_mutation_plus_miri(grip: &TypeScriptBunCrossLanguageGrip) -> bool {
    grip.state == "mutation_plus_miri"
        || grip.state == "rust_ungripped_ts_mutation_plus_miri"
        || grip.action.contains("mutation_plus_miri")
        || grip
            .missing_graph_legs
            .iter()
            .any(|leg| leg == "mutation_model" || leg == "miri_model" || leg.contains("miri"))
}

fn raw_ref_json(raw_ref: &PreviewRawEvidenceRef) -> Value {
    json!({
        "raw": raw_ref.raw.as_str(),
        "file": raw_ref.file.as_deref(),
        "line": raw_ref.line,
        "kind": raw_ref.kind.as_deref(),
        "source_id": raw_ref.source_id.as_deref(),
        "owner": raw_ref.owner.as_deref(),
        "leg": raw_ref.leg.as_deref(),
        "sample": raw_ref.sample.as_deref(),
    })
}

pub(crate) fn bun_test_placement_from_evidence(input: &str) -> Option<TypeScriptBunTestPlacement> {
    bun_test_placement(input)
}

fn bun_test_placement(input: &str) -> Option<TypeScriptBunTestPlacement> {
    Some(TypeScriptBunTestPlacement {
        rank: keyed_value(input, "rank")?.parse().ok()?,
        suggested_test_file: keyed_value(input, "suggested_test_file")?,
        reason: keyed_value(input, "reason")?,
        basis: keyed_value(input, "basis")
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        authority_boundary: keyed_value(input, "authority")
            .unwrap_or_else(|| "preview_advisory_only".to_string()),
        repair_packet_ready: keyed_value(input, "repair_packet_ready")
            .is_some_and(|value| value == "true"),
    })
}

fn keyed_value(input: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let start = input.find(&needle)? + needle.len();
    let rest = &input[start..];
    if let Some(quoted) = rest.strip_prefix('"') {
        return quoted.split_once('"').map(|(value, _)| value.to_string());
    }
    rest.split_whitespace().next().map(ToString::to_string)
}

fn cross_language_state_for_verdict(verdict: &str) -> &'static str {
    match verdict {
        "ts_discriminated" => "rust_ungripped_ts_discriminated",
        "ts_missing_resizable" | "ts_missing_shared" | "ts_missing_shared_and_resizable" => {
            "rust_ungripped_ts_missing_discriminator"
        }
        "ts_missing_external_oracle" => "rust_ungripped_ts_missing_external_oracle",
        "ts_mention_not_observer" => "ts_mention_not_observer",
        "bridge_unknown" => "bridge_unknown",
        _ => "bridge_unknown",
    }
}

fn static_limit_label(kind: StaticLimitKind) -> String {
    kind.as_str().to_string()
}

fn limits(repair_packet_ready: bool) -> Vec<String> {
    // #10709: a card whose shared validator reports `repair_packet_ready:
    // true` must not also say it is not a repair packet. The card is still
    // only a summary; the complete packet is a separate, equally advisory
    // projection.
    let card_boundary = if repair_packet_ready {
        "This card is an advisory summary; the complete repair packet is projected separately and is also advisory."
    } else {
        "This card is advisory and is not a repair packet."
    };
    vec![
        "Syntax-first TypeScript/JavaScript preview evidence only.".to_string(),
        "No tsc, tsserver, package graph, Jest/Vitest runtime, mutation execution, generated tests, provider calls, source edits, gate authority, or badge authority.".to_string(),
        card_boundary.to_string(),
    ]
}

#[cfg(test)]
mod tests;
