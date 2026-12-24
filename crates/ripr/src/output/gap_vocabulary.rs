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
use crate::domain::StageState;

/// The canonical sentence for the shared missing-discriminator state.
/// `ripr check` renders it as the `WeaklyExposed` classification hint.
/// Surfaces that carry a specific missing value without reach evidence,
/// such as the first-action repair start and pilot `why` line, use
/// [`MISSING_DISCRIMINATOR_LABEL`] without inferring that a test reaches it.
pub(crate) const MISSING_DISCRIMINATOR_SENTENCE: &str =
    "a related test reaches this change but does not observe the exact changed value";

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
