//! Detail/budget engine for `RepairCardV1` (RIPR-SPEC-0193, #4666).
//!
//! The engine lives at the crate root, not in `domain`, because byte
//! budgeting must measure the normalized serialized representation and domain
//! must not know JSON rendering (the same split as `repair_card_digest.rs`).
//!
//! The engine keeps the default wire card finite without discarding evidence:
//! every load-bearing detail family rides behind a stable typed reference
//! (digest + measured bytes + route, or an exact unavailable reason), and the
//! card's own compact prose fields are fail-closed against the inline budget.
//! Budgeting changes presentation/detail only — it never changes readiness,
//! target selection, actionability, or the semantic card identity.

use crate::domain::{
    RepairCardBudget, RepairCardDetailFamily, RepairCardDetailRef, RepairCardDetailState,
    RepairCardDetailSummary, RepairCardOmissionClass, RepairCardV1,
};

/// Producer-owned detail source for one evidence family. `content` is the
/// authority's own serialization; the engine only normalizes and measures it.
#[derive(Clone)]
pub(crate) struct RepairCardDetailSource {
    pub(crate) family: RepairCardDetailFamily,
    pub(crate) state: RepairCardDetailState,
    /// Stable portable retrieval route (`None` exactly when unavailable).
    pub(crate) route: Option<String>,
    /// Exact producer-owned reason (`Some` exactly when unavailable).
    pub(crate) unavailable_reason: Option<String>,
    /// Authority-owned content. `Null` exactly for Missing/Unavailable
    /// families; the engine never invents content.
    pub(crate) content: serde_json::Value,
}

impl RepairCardDetailSource {
    pub(crate) fn current(
        family: RepairCardDetailFamily,
        route: &str,
        content: serde_json::Value,
    ) -> Self {
        Self {
            family,
            state: RepairCardDetailState::Current,
            route: Some(route.to_string()),
            unavailable_reason: None,
            content,
        }
    }

    pub(crate) fn unavailable(family: RepairCardDetailFamily, reason: &str) -> Self {
        Self {
            family,
            state: RepairCardDetailState::Unavailable,
            route: None,
            unavailable_reason: Some(reason.to_string()),
            content: serde_json::Value::Null,
        }
    }
}

/// Apply the versioned item/byte budget to a freshly built card, attaching
/// detail references, measured accounting, and the complete-evidence digest.
/// The semantic id is minted here over the attached references for measurement
/// and evidence binding; the builder re-mints `repair_card_id` afterwards and
/// recomputes the identical value (the digest input excludes the id field,
/// the summary, and the complete-evidence digest).
pub(crate) fn apply_repair_card_budget(
    card: &mut RepairCardV1,
    sources: &[RepairCardDetailSource],
    budget: &RepairCardBudget,
) -> Result<(), String> {
    budget.validate()?;
    enforce_inline_budget(card, budget)?;

    if sources.len() > budget.max_detail_items {
        return Err(format!(
            "{} detail families exceed the reviewed item bound {}; report this as a ripr bug with the command that produced it",
            sources.len(),
            budget.max_detail_items
        ));
    }

    let ordered = sources.to_vec_sorted_by_family()?;
    let mut references = Vec::with_capacity(ordered.len());
    let mut omitted_bytes = 0usize;
    let mut omission_classes = Vec::new();
    let mut identity_pairs = Vec::with_capacity(ordered.len());
    let mut unavailable_items = 0usize;

    for (ordinal, source) in ordered.into_iter().enumerate() {
        let class = omission_class(source);
        let (digest, bytes) = normalize_source(source)?;
        if source.state == RepairCardDetailState::Unavailable {
            unavailable_items += 1;
        } else {
            omitted_bytes = omitted_bytes.saturating_add(bytes);
        }
        identity_pairs.push((family_key(source.family), digest.clone()));
        omission_classes.push(class);
        references.push(RepairCardDetailRef {
            family: source.family,
            state: source.state,
            route: source.route.clone(),
            unavailable_reason: source.unavailable_reason.clone(),
            detail_digest: digest,
            omitted_bytes: bytes,
            ordinal,
            omission_class: class,
        });
    }

    omission_classes.sort();
    omission_classes.dedup();

    // Attach references with a zeroed summary first so the measured
    // `selected_bytes` is deterministic (the card serialized with a zeroed
    // self-reference), then record the real accounting.
    card.detail_references = references;
    card.detail_summary = RepairCardDetailSummary {
        referenced_items: card.detail_references.len() - unavailable_items,
        unavailable_items,
        selected_bytes: 0,
        omitted_bytes,
        complete_bytes: 0,
        omission_classes,
        ..RepairCardDetailSummary::default()
    };

    // Mint the semantic id over the attached references before measuring or
    // binding the complete evidence. The digest input excludes
    // `repair_card_id`, `detail_summary`, and `complete_evidence_digest`, so
    // the builder's later mint recomputes this identical id: the complete
    // digest binds card identity to evidence identity without a cycle.
    let semantic_id = crate::repair_card_digest::repair_card_semantic_digest(card)?;
    card.complete_evidence_digest = complete_digest(&semantic_id, &identity_pairs);

    // Measure the wire bound against the finalized card. The semantic id is
    // part of the serialized card and is not the summary self-reference the
    // spec zeroes, so the measured copy carries the real id with the summary
    // counts still zeroed.
    let mut measured = card.clone();
    measured.repair_card_id = semantic_id;
    let selected_bytes = normalized_len(&measured)?;
    if selected_bytes > budget.max_serialized_bytes {
        return Err(format!(
            "wire card needs {selected_bytes} normalized bytes, exceeding the reviewed byte bound {}; report this as a ripr bug with the command that produced it",
            budget.max_serialized_bytes
        ));
    }
    card.detail_summary.selected_bytes = selected_bytes;
    card.detail_summary.complete_bytes = selected_bytes.saturating_add(omitted_bytes);
    Ok(())
}

/// Fail closed when a compact prose field exceeds the inline budget: the full
/// content must live behind the owning family's detail reference instead of
/// being silently truncated or serialized unbounded. Fields are measured as
/// serialized JSON so escaping cannot smuggle extra wire bytes past the bound.
fn enforce_inline_budget(card: &RepairCardV1, budget: &RepairCardBudget) -> Result<(), String> {
    let fields: Vec<(&str, String)> = vec![
        (
            "changed_behavior",
            serde_json::to_string(&card.changed_behavior).map_err(|error| error.to_string())?,
        ),
        (
            "exact_blocker",
            serde_json::to_string(&card.exact_blocker).map_err(|error| error.to_string())?,
        ),
        (
            "assertion_goal_detail",
            serde_json::to_string(&card.assertion_goal_detail)
                .map_err(|error| error.to_string())?,
        ),
        (
            "candidate_value",
            serde_json::to_string(&card.candidate_value).map_err(|error| error.to_string())?,
        ),
        (
            "limitations",
            serde_json::to_string(&card.limitations).map_err(|error| error.to_string())?,
        ),
        (
            "stop_conditions",
            serde_json::to_string(&card.stop_conditions).map_err(|error| error.to_string())?,
        ),
        (
            "allowed_files",
            serde_json::to_string(&card.allowed_files).map_err(|error| error.to_string())?,
        ),
        (
            "forbidden_files",
            serde_json::to_string(&card.forbidden_files).map_err(|error| error.to_string())?,
        ),
    ];
    for (name, serialized) in fields {
        let bytes = serialized.len();
        if bytes > budget.max_inline_detail_bytes {
            return Err(format!(
                "compact field `{name}` needs {bytes} normalized bytes, exceeding the inline bound {}; move the full content behind its detail reference",
                budget.max_inline_detail_bytes
            ));
        }
    }
    Ok(())
}

fn omission_class(source: &RepairCardDetailSource) -> RepairCardOmissionClass {
    if source.state == RepairCardDetailState::Unavailable {
        return RepairCardOmissionClass::Unavailable;
    }
    if source.family == RepairCardDetailFamily::CanonicalPacket {
        return RepairCardOmissionClass::NotEmbeddable;
    }
    RepairCardOmissionClass::AuthorityOwnedDetail
}

/// Validate the source state/route/reason/content contract, then normalize the
/// content and return (content digest, byte count). An unavailable or missing
/// family hashes the normalized `null` and carries no omitted bytes.
fn normalize_source(source: &RepairCardDetailSource) -> Result<(String, usize), String> {
    let unavailable = source.state == RepairCardDetailState::Unavailable;
    if unavailable {
        if source.route.is_some() {
            return Err(format!(
                "unavailable family {} must not carry a retrieval route; report this as a ripr bug with the command that produced it",
                family_key(source.family)
            ));
        }
        let reason = source
            .unavailable_reason
            .as_deref()
            .unwrap_or_default()
            .trim();
        if reason.is_empty() {
            return Err(format!(
                "unavailable family {} must record an exact unavailable reason; report this as a ripr bug with the command that produced it",
                family_key(source.family)
            ));
        }
        if !source.content.is_null() {
            return Err(format!(
                "unavailable family {} must not claim content; report this as a ripr bug with the command that produced it",
                family_key(source.family)
            ));
        }
    } else {
        if source.unavailable_reason.is_some() {
            return Err(format!(
                "family {} with state {:?} must not carry an unavailable reason; report this as a ripr bug with the command that produced it",
                family_key(source.family),
                source.state
            ));
        }
        let route = source.route.as_deref().unwrap_or_default().trim();
        if route.is_empty() {
            return Err(format!(
                "family {} with state {:?} must carry a stable retrieval route; report this as a ripr bug with the command that produced it",
                family_key(source.family),
                source.state
            ));
        }
        reject_root_specific_route(source.family, route)?;
        let expects_content = source.state != RepairCardDetailState::Missing;
        if expects_content && source.content.is_null() {
            return Err(format!(
                "family {} with state {:?} must carry authority-owned content; report this as a ripr bug with the command that produced it",
                family_key(source.family),
                source.state
            ));
        }
        if !expects_content && !source.content.is_null() {
            return Err(format!(
                "missing family {} must not claim content; report this as a ripr bug with the command that produced it",
                family_key(source.family)
            ));
        }
    }
    let normalized = serde_json::to_string(&source.content).map_err(|error| error.to_string())?;
    let digest = sha256_hex(normalized.as_bytes());
    let bytes = if unavailable || source.state == RepairCardDetailState::Missing {
        0
    } else {
        normalized.len()
    };
    Ok((digest, bytes))
}

/// Portable identities only: an absolute checkout spelling would make
/// equivalent roots mint different references, so the engine refuses to carry
/// one. A producer that observes a wrong-root route reports that state
/// instead; the card shows it visibly and never repairs it silently.
fn reject_root_specific_route(family: RepairCardDetailFamily, route: &str) -> Result<(), String> {
    let root_specific = route.starts_with('/')
        || route
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
            && route.as_bytes().get(1) == Some(&b':')
            && matches!(route.as_bytes().get(2), Some(b'/') | Some(b'\\'));
    if root_specific {
        return Err(format!(
            "family {} route is a root-specific spelling, not a portable route; report this as a ripr bug with the command that produced it",
            family_key(family)
        ));
    }
    Ok(())
}

/// Deterministic family ordering key. The spelling is pinned against the
/// serde snake_case wire name by the `detail_vocabulary_round_trips_snake_case`
/// round-trip test, so the static table cannot drift from the wire spelling.
fn family_key(family: RepairCardDetailFamily) -> &'static str {
    match family {
        RepairCardDetailFamily::FixInstruction => "fix_instruction",
        RepairCardDetailFamily::WitnessStageEvidence => "witness_stage_evidence",
        RepairCardDetailFamily::RelatedTestCandidates => "related_test_candidates",
        RepairCardDetailFamily::LimitationDetail => "limitation_detail",
        RepairCardDetailFamily::CanonicalPacket => "canonical_packet",
        RepairCardDetailFamily::RepairAttemptStatus => "repair_attempt_status",
        RepairCardDetailFamily::FocusedProofReceipt => "focused_proof_receipt",
        RepairCardDetailFamily::StaticMovement => "static_movement",
        RepairCardDetailFamily::MutationCalibration => "mutation_calibration",
    }
}

/// The identity of the complete evidence: the semantic card id joined with
/// every routed family's content digest in deterministic family order, so the
/// digest binds the card's repair facts to its routed evidence. Budget-independent.
fn complete_digest(semantic_id: &str, identity_pairs: &[(&str, String)]) -> String {
    let mut joined = String::with_capacity(semantic_id.len() + identity_pairs.len() * 80 + 1);
    joined.push_str(semantic_id);
    joined.push('|');
    for (index, (family, digest)) in identity_pairs.iter().enumerate() {
        if index > 0 {
            joined.push(',');
        }
        joined.push_str(family);
        joined.push('=');
        joined.push_str(digest);
    }
    sha256_hex(joined.as_bytes())
}

fn normalized_len(card: &RepairCardV1) -> Result<usize, String> {
    let serialized = serde_json::to_string(card).map_err(|error| error.to_string())?;
    Ok(serialized.len())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    let mut hex = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

trait SortByFamily {
    fn to_vec_sorted_by_family(&self) -> Result<Vec<&RepairCardDetailSource>, String>;
}

impl SortByFamily for [RepairCardDetailSource] {
    fn to_vec_sorted_by_family(&self) -> Result<Vec<&RepairCardDetailSource>, String> {
        let mut ordered = self.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|source| family_key(source.family));
        for window in ordered.windows(2) {
            if window[0].family == window[1].family {
                return Err(format!(
                    "duplicate detail family {} in one card",
                    family_key(window[0].family)
                ));
            }
        }
        Ok(ordered)
    }
}

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod kani_proofs;
