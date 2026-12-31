//! One shared authority for the cross-surface presentation of the shared
//! weak gap state (issue #4381).
//!
//! The same gap state — "related tests reach the change, but no
//! discriminator would notice" — is named by two published schema tokens:
//! `weakly_exposed` (the exposure/probe class, `ripr check`) and
//! `weakly_gripped` (the seam grip class, `ripr pilot`, seam packets, and
//! evidence records). Both tokens are consumed by external contracts —
//! JSON packets, evidence records, SARIF, config `[severity]` keys, and LSP
//! diagnostic codes — so **neither token changes** (the decision recorded in
//! `docs/STATIC_EXPOSURE_MODEL.md`, option B of #4381, consistent with the
//! PR #4520 wording decision). The exposure and grip domains remain two
//! contracts; this module is the only presentation mapping between them
//! and the only home of the shared discriminator phrasing. Per-surface
//! translation forks — a local `"weakly_gripped" => "weakly_exposed"` table
//! in a renderer — are forbidden; `no_per_surface_translation_forks` below
//! is the drift guard.
//!
//! The mapping is intentionally one-directional: grip-to-exposure. The
//! reverse is not one-to-one (several grip classes present as
//! `static_unknown`), so no reverse lookup is offered and surfaces must not
//! invent one.

use crate::analysis::seams::SeamGripClass;
use crate::domain::{
    ExposureClass, Finding, PYTHON_HELPER_ONLY_REACH_MARKER, PYTHON_UNCONFIRMED_ORACLE_MARKER,
    StageState, is_untied_strong_oracle,
};

/// The canonical sentence for the shared missing-discriminator state.
/// `ripr check` renders it as the `WeaklyExposed` classification hint.
/// Surfaces that carry a specific missing value without reach evidence,
/// such as the first-action repair start and pilot `why` line, use
/// [`MISSING_DISCRIMINATOR_LABEL`] without inferring that a test reaches it.
pub(crate) const MISSING_DISCRIMINATOR_SENTENCE: &str =
    "a related test reaches this change but does not observe the exact changed value";

/// The weak-class hint for a finding whose related test ripr could not read
/// far enough to grade ([`existing_check_unread`]). It says what is unknown
/// instead of [`MISSING_DISCRIMINATOR_SENTENCE`]'s "does not observe".
pub(crate) const EXISTING_CHECK_UNREAD_SENTENCE: &str =
    "a related test reaches this change, but ripr could not tell whether it would notice it";

/// The manual step for a Python finding with no repair card and no more
/// specific step.
pub(crate) const ADD_TEST_BY_HAND: &str = "add or strengthen a test by hand";

/// The manual step for a finding whose existing tests may already notice the
/// change: look before writing a test.
pub(crate) const CHECK_EXISTING_TESTS_FIRST: &str =
    "check by hand whether a test observes this change, and add one only if none does";

/// Whether a `weakly_exposed` TypeScript or Python finding is weak because ripr could
/// not follow an existing check, not because it read the check as too weak:
/// a strong oracle it could not tie to the changed line, an assertion whose
/// expected value it could not resolve, an exact check on a value the owner
/// computes itself (#22023), or a Python assertion it could not confirm
/// (#22151). Wording only: the class, counts and
/// repair readiness never read this.
pub(crate) fn existing_check_unread(finding: &Finding) -> bool {
    existing_check_not_followed(finding)
        || (finding.class == ExposureClass::WeaklyExposed
            && strong_assertion_unconfirmed(&finding.missing))
}

/// [`existing_check_unread`] without the Python case: there ripr read the
/// assertion and only could not judge it, so the finding still counts as an
/// unconfirmed gap for agents (#22151).
fn existing_check_not_followed(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && (is_untied_strong_oracle(finding)
            || unresolved_expected_value_site(finding).is_some()
            || finding
                .evidence
                .iter()
                .any(|line| line.starts_with("typescript_boundary_local_checks: ")))
}

/// The manual step of a Python finding without a repair card: the generic one,
/// except that a strong assertion ripr only could not confirm is looked at
/// before a test is written (#22151). A more specific step stays.
pub(crate) fn python_manual_step(missing: &[String], step: &'static str) -> &'static str {
    if step == ADD_TEST_BY_HAND && strong_assertion_unconfirmed(missing) {
        CHECK_EXISTING_TESTS_FIRST
    } else {
        step
    }
}

/// Whether the producer wrote that it could neither confirm nor rule out a
/// strong Python assertion (#22151).
fn strong_assertion_unconfirmed(missing: &[String]) -> bool {
    missing
        .iter()
        .any(|line| line.contains(PYTHON_UNCONFIRMED_ORACLE_MARKER))
}

/// The `file:line` of the assertion whose expected value ripr could not
/// resolve, from the producer's own limitation line.
pub(crate) fn unresolved_expected_value_site(finding: &Finding) -> Option<&str> {
    finding.evidence.iter().find_map(|line| {
        line.strip_prefix("typescript_limitation_sample: ")
            .and_then(|rest| {
                rest.strip_prefix("typescript_dynamic_assertion_unresolved at ")
                    .or_else(|| rest.strip_prefix("typescript_match_object_scalar_unresolved at "))
            })
            // The path starts here, and a name can start with a line break.
            .map(str::trim_end)
            .filter(|site| !site.trim().is_empty())
    })
}

/// Whether every related Python test reaches the changed code only through
/// helper calls, a chain whose assertions ripr does not grade. Read back from
/// the missing line the classifier writes only on a weak Python finding.
pub(crate) fn reached_only_through_helpers(missing: &[String]) -> bool {
    missing
        .iter()
        .any(|line| line.contains(PYTHON_HELPER_ONLY_REACH_MARKER))
}

/// Whether a weak finding says only that ripr could not follow the existing
/// tests: [`existing_check_not_followed`] or [`reached_only_through_helpers`].
pub(crate) fn existing_tests_not_followed(finding: &Finding) -> bool {
    existing_check_not_followed(finding)
        || (finding.class == ExposureClass::WeaklyExposed
            && reached_only_through_helpers(&finding.missing))
}

/// Why a [`reached_only_through_helpers`] finding has no repair card.
pub(crate) const HELPER_ONLY_REASON: &str = "the related tests reach this code only through helper calls, and ripr does not follow those to their assertions";

/// A computed Python boundary with an existing strong test may already be checked.
pub(crate) const INSPECT_BOUNDARY_INPUTS: &str =
    "inspect the related test inputs and run the focused test";

/// The canonical label for the named missing discriminator value, as
/// opposed to the state sentence above.
pub(crate) const MISSING_DISCRIMINATOR_LABEL: &str = "missing discriminator";

/// The grip-to-exposure presentation mapping — the single translation point
/// between the two vocabularies. Returns `None` for anything that is not a
/// published grip class token, so a caller can never silently invent a
/// counterpart.
pub(crate) fn exposure_counterpart(grip_class: &str) -> Option<&'static str> {
    match grip_class {
        "strongly_gripped" => Some("exposed"),
        "weakly_gripped" => Some("weakly_exposed"),
        "reachable_unrevealed" => Some("reachable_unrevealed"),
        "ungripped" => Some("no_static_path"),
        "infection_unknown" => Some("infection_unknown"),
        "propagation_unknown" => Some("propagation_unknown"),
        "static_unknown" => Some("static_unknown"),
        _ => None,
    }
}

/// The published exposure vocabulary tokens (the `ExposureClass` contract).
const EXPOSURE_TOKENS: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// Resolve any class token — grip or exposure — to its exposure vocabulary
/// token. Exposure tokens resolve as themselves; grip tokens map through
/// [`exposure_counterpart`]; anything else fails closed with `None`. This is
/// the mixed-input contract the front panel consumes: its inputs come from
/// both domains.
pub(crate) fn exposure_class_of(class: &str) -> Option<&'static str> {
    if EXPOSURE_TOKENS.contains(&class) {
        return Some(match class {
            "exposed" => "exposed",
            "weakly_exposed" => "weakly_exposed",
            "reachable_unrevealed" => "reachable_unrevealed",
            "no_static_path" => "no_static_path",
            "infection_unknown" => "infection_unknown",
            "propagation_unknown" => "propagation_unknown",
            _ => "static_unknown",
        });
    }
    exposure_counterpart(class)
}

/// Present any class token — grip or exposure — as the exposure vocabulary
/// token a cross-surface consumer should read. Unknown tokens pass through
/// unchanged so an upstream spelling is never silently dropped.
pub(crate) fn present_exposure_class(class: &str) -> String {
    exposure_class_of(class)
        .map(str::to_string)
        .unwrap_or_else(|| class.to_string())
}

/// Project the seam-side evidence `discriminate` token at render time.
///
/// The producer grades the strongest related oracle; on a `weakly_gripped`
/// seam a bare `yes` reads as "a discriminating test exists" and contradicts
/// the same packet (#12415), so the grade projects `weak` — the classification
/// itself reads weak grip from `discriminate == Weak` or the missing list.
/// Every other class keeps the raw oracle grade: its own stage fields carry
/// the contradicting signal (for example `activate: "unknown"` on an
/// `activation_unknown` seam), and the audited proptest pin
/// `ordinary_nonfree_equal_typed_arguments_keep_existing_boundary_pairing`
/// requires that shape to keep `yes` beside its missing list.
pub(crate) fn seam_discriminate_evidence_token(
    class: SeamGripClass,
    discriminate_state: &StageState,
) -> &'static str {
    if *discriminate_state != StageState::Yes {
        return discriminate_state.as_str();
    }
    if class == SeamGripClass::WeaklyGripped {
        return StageState::Weak.as_str();
    }
    StageState::Yes.as_str()
}

#[cfg(test)]
mod tests;
