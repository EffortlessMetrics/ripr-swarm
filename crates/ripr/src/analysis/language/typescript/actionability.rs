//! Actionability analysis for the TypeScript preview adapter.

use super::*;
use crate::domain::EvidenceState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptActionability {
    pub(crate) gap_state: &'static str,
    pub(crate) category: &'static str,
    pub(crate) why_not_actionable: String,
    pub(crate) repair_route: String,
    pub(crate) missing_fields: Vec<&'static str>,
    pub(crate) evidence_needed: &'static str,
}

impl TypeScriptActionability {
    pub(crate) fn evidence(&self, raw_evidence_ref: String) -> Vec<String> {
        let mut evidence = self.evidence_fields();
        evidence.push(raw_evidence_ref);
        evidence
    }

    fn evidence_fields(&self) -> Vec<String> {
        let mut evidence = vec![
            format!("gap_state: {}", self.gap_state),
            format!("actionability_category: {}", self.category),
            format!("why_not_actionable: {}", self.why_not_actionable),
            format!("repair_route: {}", self.repair_route),
        ];
        if !self.missing_fields.is_empty() {
            evidence.push(format!(
                "missing_actionability_fields: {}",
                self.missing_fields.join(", ")
            ));
        }
        evidence.push(format!(
            "evidence_needed_to_promote: {}",
            self.evidence_needed
        ));
        evidence
    }

    /// A package under a test runner ripr does not recognise (#16962): no
    /// related test was linked, and none was read either way.
    pub(crate) fn for_unrecognized_runner(runner: &str) -> Self {
        Self {
            gap_state: EvidenceState::Unknown.as_str(),
            category: "unrecognized_test_runner",
            why_not_actionable: format!(
                "the package's tests run under `{runner}`, which ripr does not recognise, so no related test or missing assertion is inferred"
            ),
            repair_route: "inspect the suite's test files by hand, or run it; ripr cannot select an assertion shape for this runner".to_string(),
            missing_fields: vec!["related_test_or_observer"],
            evidence_needed: "a recognised test runner's related test or observer of the changed behavior",
        }
    }

    fn for_static_limit(kind: StaticLimitKind, repair_route: &str) -> Self {
        Self {
            gap_state: EvidenceState::StaticLimitation.as_str(),
            category: kind.as_str(),
            why_not_actionable: format!(
                "static limit `{}` prevents bounded TypeScript repair guidance",
                kind.as_str()
            ),
            repair_route: normalize_repair_route(repair_route),
            missing_fields: Vec::new(),
            evidence_needed: "resolve the named static limit and re-run TypeScript preview evidence extraction",
        }
    }

    pub(crate) fn missing_summary(&self) -> String {
        format!(
            "TypeScript preview actionability `{}` / `{}`: {}. Repair route: {}",
            self.gap_state, self.category, self.why_not_actionable, self.repair_route
        )
    }
}

/// Keep the producer-owned actionability fields aligned when workspace read
/// admission withholds a finding after its initial evidence was assembled.
/// Raw evidence references and all non-actionability facts retain their identity.
pub(crate) fn refresh_static_limit_actionability(finding: &mut Finding) {
    let Some(kind) = finding.static_limit_kind else {
        return;
    };
    let actionability = TypeScriptActionability::for_static_limit(
        kind,
        finding.recommended_next_step.as_deref().unwrap_or_else(|| {
            kind.next_step_for_language(Some(crate::domain::LanguageId::TypeScript))
        }),
    );
    const FIELDS: [&str; 6] = [
        "gap_state:",
        "actionability_category:",
        "why_not_actionable:",
        "repair_route:",
        "missing_actionability_fields:",
        "evidence_needed_to_promote:",
    ];
    finding
        .evidence
        .retain(|line| !FIELDS.iter().any(|field| line.starts_with(field)));
    finding.evidence.extend(actionability.evidence_fields());
}

pub(crate) fn typescript_actionability_for(
    class: &ExposureClass,
    static_limit: Option<&TypeScriptStaticLimit>,
    has_owner_call_evidence: bool,
    missing_discriminators: &[MissingDiscriminatorFact],
    unexercised_fallback: Option<&MissingDiscriminatorFact>,
    observed_evidence_label: &'static str,
    private_member_unknown: bool,
) -> TypeScriptActionability {
    if private_member_unknown {
        return TypeScriptActionability {
            gap_state: EvidenceState::Unknown.as_str(),
            category: "private_member_reach_unknown",
            why_not_actionable: "reach into the private member through public callers is not established; no related-test path or missing assertion is inferred".to_string(),
            repair_route: "establish reach through a public caller before selecting an assertion shape; a private member cannot be called directly from a test".to_string(),
            missing_fields: vec!["related_test_or_observer"],
            evidence_needed: "modeled public-to-private reach and an observer of the changed behavior",
        };
    }
    if let Some(limit) = static_limit {
        return TypeScriptActionability::for_static_limit(limit.kind, &limit.repair_route);
    }

    if matches!(class, ExposureClass::Exposed) {
        return TypeScriptActionability {
            gap_state: EvidenceState::AlreadyObserved.as_str(),
            category: "strong_oracle_observed",
            why_not_actionable: format!(
                "{observed_evidence_label} already has a strong exact oracle; no repair packet should be emitted"
            ),
            repair_route:
                "keep the finding advisory preview and verify the existing assertion still targets the changed behavior"
                    .to_string(),
            missing_fields: Vec::new(),
            evidence_needed:
                "none for a repair packet; retain strong related-test evidence as non-actionable context",
        };
    }

    if matches!(class, ExposureClass::NoStaticPath) {
        return TypeScriptActionability {
            gap_state: EvidenceState::Unknown.as_str(),
            category: "missing_context",
            why_not_actionable:
                "no trusted related test or observer is available for a bounded TypeScript repair route"
                    .to_string(),
            repair_route:
                "add trusted related-test matching for this owner shape before emitting a repair packet"
                    .to_string(),
            missing_fields: vec![
                "related_test_or_observer",
                "target_test_shape",
                "verify_command",
                "receipt_command",
                "must_not_change",
                "allowed_edit_surface",
                "raw_evidence_refs",
            ],
            evidence_needed:
                "trusted related test or observer, target shape, verify command, receipt command, and edit boundaries",
        };
    }

    // `ambiguous_related_test` is reserved for tests whose link to the owner
    // carries no owner-name call at all (pure proximity/name links): their
    // assertions cannot be attributed to the owner. A gate-denied relation
    // whose test still calls the owner by name has real oracle evidence, so
    // it falls through to the packet-contract branches instead.
    if !has_owner_call_evidence {
        return TypeScriptActionability {
            gap_state: EvidenceState::Unknown.as_str(),
            category: "ambiguous_related_test",
            why_not_actionable:
                "related-test link is heuristic-only and cannot safely borrow extracted assertions as proof"
                    .to_string(),
            repair_route:
                "add a direct owner-call, import-aware, or receiver-aware relation before repair packet projection"
                    .to_string(),
            missing_fields: vec![
                "related_test_or_observer",
                "verify_command",
                "receipt_command",
                "must_not_change",
                "allowed_edit_surface",
                "raw_evidence_refs",
            ],
            evidence_needed:
                "trusted token-aware relation plus complete verify, receipt, and edit-boundary fields",
        };
    }

    if missing_discriminators.is_empty() || unexercised_fallback.is_some() {
        return TypeScriptActionability {
            gap_state: EvidenceState::Unknown.as_str(),
            category: "missing_target_shape",
            why_not_actionable: if unexercised_fallback.is_some() {
                "The asserted inputs skip the fallback and the effect on other calls is unknown"
                    .to_string()
            } else {
                "TypeScript preview found related test evidence but cannot name a safe target check or observer shape"
                    .to_string()
            },
            repair_route: unexercised_fallback.map_or_else(
                || "add probe-specific discriminator extraction for this expression before repair packet projection".to_string(),
                |input| format!("To exercise the changed fallback, {}.", input.value),
            ),
            missing_fields: vec![
                "repair_kind",
                "target_test_shape",
                "verify_command",
                "receipt_command",
                "must_not_change",
                "allowed_edit_surface",
                "raw_evidence_refs",
            ],
            evidence_needed:
                "safe probe discriminator, repair kind, target shape, verify command, receipt command, and edit boundaries",
        };
    }

    TypeScriptActionability {
        gap_state: EvidenceState::Unknown.as_str(),
        category: "incomplete_repair_packet",
        why_not_actionable:
            "TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract"
                .to_string(),
        repair_route:
            "project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available"
                .to_string(),
        missing_fields: vec![
            "canonical_gap_id",
            "repair_kind",
            "target_test_shape",
            "related_test_or_observer",
            "verify_command",
            "receipt_command",
            "must_not_change",
            "allowed_edit_surface",
            "raw_evidence_refs",
        ],
        evidence_needed:
            "canonical gap identity, repair kind, target test shape, related observer, verify command, receipt command, raw evidence refs, and edit constraints",
    }
}

/// Remove a single named field from a `missing_actionability_fields: f1, f2, f3`
/// evidence line.  Returns the original string when the field is not present or
/// the line does not have the expected prefix.
///
/// Called by `mod.rs` at the assembly point where `inferred_cmd` is known, so
/// that the emitted JSON does not claim `verify_command` is missing while also
/// carrying `typescript_verify_command: <cmd>` two lines over.
pub(crate) fn remove_field_from_missing_list(line: &str, field: &str) -> String {
    const PREFIX: &str = "missing_actionability_fields: ";
    let Some(rest) = line.strip_prefix(PREFIX) else {
        return line.to_string();
    };
    let updated: Vec<&str> = rest.split(", ").filter(|f| f.trim() != field).collect();
    if updated.is_empty() {
        // All fields removed — omit the key entirely by returning an empty
        // sentinel; the caller's `!is_empty()` guard in `evidence()` handles
        // the normal `Vec<&'static str>` path, but here we are operating on
        // the already-emitted string. Return an empty string so the caller
        // can filter it out if desired; in practice at least `receipt_command`
        // and `canonical_gap_id` remain so this branch is unreachable under
        // the current blocked-category field lists.
        String::new()
    } else {
        format!("{PREFIX}{}", updated.join(", "))
    }
}

pub(crate) fn normalize_repair_route(route: &str) -> String {
    route
        .strip_prefix("Repair route: ")
        .unwrap_or(route)
        .trim_end_matches('.')
        .to_string()
}

pub(crate) fn typescript_raw_evidence_ref(
    file: &Path,
    line: usize,
    owner: Option<&TypeScriptOwner>,
    source_id: &str,
) -> String {
    let mut parts = vec![
        format!("file={}", normalized_path(file)),
        format!("line={line}"),
        "kind=typescript_preview_probe".to_string(),
        format!("source_id={source_id}"),
    ];
    if let Some(owner) = owner {
        parts.push(format!("owner={}", owner.name));
    }
    format!("raw_evidence_ref: {}", parts.join(";"))
}

#[cfg(test)]
mod tests;
