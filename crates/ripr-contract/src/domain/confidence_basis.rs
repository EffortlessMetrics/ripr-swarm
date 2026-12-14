//! Why a preview-adapter finding's `confidence` is capped (#10700).
//!
//! TypeScript/JavaScript (and, by adoption, Python) preview findings carry a
//! per-class constant `confidence`. The number alone cannot tell a reader
//! whether it is low because the oracle is weak, because the adapter does not
//! model a stage, or because the finding is unlikely to be right. The
//! `confidence_basis` list names each capping reason as a stable token so the
//! score is never read bare. The score is a preview-only static ordinal; it is
//! not on the same scale as Rust's `confidence` and is not a probability.

use serde::{Deserialize, Serialize};

use super::{ExposureClass, LanguageId};

/// One reason a preview finding's `confidence` is held at its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceCap {
    /// The adapter does not model value-level infection or propagation.
    PreviewStagesNotModeled,
    /// Syntax-first analysis with no type or import resolution.
    SyntaxFirstNoTypeResolution,
    /// No related test reaches the owner, so no oracle was inspected.
    NoRelatedTest,
    /// Related tests exist, but only through heuristic links that are not
    /// trusted as confirmed reach to the changed owner (#16963).
    HeuristicRelatedTestOnly,
    /// Related tests exist but none holds a strong (exact-value) oracle.
    OracleBelowStrong,
    /// A strong oracle exists, but no observed call supplies the changed
    /// boundary input.
    BoundaryInputNotMatched,
    /// The test calls the owner but the operand cannot be bound to its input.
    BoundaryInputNotEstablished,
    /// A strong oracle and the boundary input exist, but the assertion was
    /// not confirmed to observe the changed value.
    ObservationNotConfirmed,
    /// The discriminator is not established either way.
    DiscriminatorNotEstablished,
    /// The adapter could not establish that the changed value alters behavior.
    InfectionNotEstablished,
    /// The adapter could not establish that the changed effect reaches an
    /// observable output.
    PropagationNotEstablished,
}

/// Evidence the semantic owner reads to derive the basis. Each field is a
/// fact the adapter already computed for the classification.
#[derive(Clone, Copy, Debug)]
pub struct ConfidenceBasisInputs {
    /// Some related test reaches the owner with an oracle-eligible relation.
    pub has_related_test: bool,
    /// Some related test was linked to the owner, even if only heuristically
    /// (#16963). When `has_related_test` is `false` and this is `true`, the
    /// cap is [`ConfidenceCap::HeuristicRelatedTestOnly`] instead of
    /// [`ConfidenceCap::NoRelatedTest`].
    pub has_heuristic_related_test: bool,
    /// The strongest oracle matching the changed behavior family is strong
    /// (exact value or exact error variant).
    pub strong_oracle_present: bool,
    /// A strong oracle's observed inputs include the changed boundary input.
    /// `true` when there is no strong oracle or no boundary to witness.
    pub boundary_input_matched: bool,
}

impl ConfidenceCap {
    /// Stable snake_case wire token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreviewStagesNotModeled => "preview_stages_not_modeled",
            Self::SyntaxFirstNoTypeResolution => "syntax_first_no_type_resolution",
            Self::NoRelatedTest => "no_related_test",
            Self::HeuristicRelatedTestOnly => "heuristic_related_test_only",
            Self::OracleBelowStrong => "oracle_below_strong",
            Self::BoundaryInputNotMatched => "boundary_input_not_matched",
            Self::BoundaryInputNotEstablished => "boundary_input_not_established",
            Self::ObservationNotConfirmed => "observation_not_confirmed",
            Self::DiscriminatorNotEstablished => "discriminator_not_established",
            Self::InfectionNotEstablished => "infection_not_established",
            Self::PropagationNotEstablished => "propagation_not_established",
        }
    }

    /// Plain-English reason, without trailing punctuation. `language` is the
    /// finding's adapter language (`None` reads as a generic preview adapter).
    pub fn summary(self, language: Option<LanguageId>) -> String {
        let name = language.map_or("preview", LanguageId::display_name);
        match self {
            Self::PreviewStagesNotModeled => {
                format!("preview adapter: infection/propagation not modeled ({name})")
            }
            Self::SyntaxFirstNoTypeResolution => {
                "syntax-first, no type or import resolution".to_string()
            }
            Self::NoRelatedTest => "no related test reaches the changed owner".to_string(),
            Self::HeuristicRelatedTestOnly => "the related-test link is heuristic only".to_string(),
            Self::OracleBelowStrong => {
                "related tests hold no exact-value oracle (weak or smoke assertion)".to_string()
            }
            Self::BoundaryInputNotMatched => {
                "no observed call supplies the changed boundary input".to_string()
            }
            Self::BoundaryInputNotEstablished => {
                "static evidence cannot tell whether a related test input reaches the changed boundary".to_string()
            }
            Self::ObservationNotConfirmed => {
                "the assertion is not confirmed to observe the changed value".to_string()
            }
            Self::DiscriminatorNotEstablished => {
                "whether a test checks this behavior is not established".to_string()
            }
            Self::InfectionNotEstablished => {
                "whether the changed value alters behavior is not established".to_string()
            }
            Self::PropagationNotEstablished => {
                "whether the changed effect reaches an output is not established".to_string()
            }
        }
    }

    /// The check-JSON `ripr` stage key (`reach`, `infect`, `propagate`,
    /// `observe`, `discriminate`) whose evidence this cap speaks about, when
    /// the cap's plain meaning names exactly one stage (RIPR-SPEC-0429).
    /// `None` for the caps that are finding- or adapter-level
    /// (`preview_stages_not_modeled`, `syntax_first_no_type_resolution`) or
    /// oracle/activation-level (`oracle_below_strong`,
    /// `boundary_input_not_matched`, `boundary_input_not_established`): those do not name a single stage, so a
    /// stage row must not claim them. A display mapping only: it decides
    /// nothing and never changes classification or the score.
    pub fn capped_stage(self) -> Option<&'static str> {
        match self {
            Self::NoRelatedTest | Self::HeuristicRelatedTestOnly => Some("reach"),
            Self::InfectionNotEstablished => Some("infect"),
            Self::PropagationNotEstablished => Some("propagate"),
            Self::ObservationNotConfirmed => Some("observe"),
            Self::DiscriminatorNotEstablished => Some("discriminate"),
            Self::PreviewStagesNotModeled
            | Self::SyntaxFirstNoTypeResolution
            | Self::OracleBelowStrong
            | Self::BoundaryInputNotMatched
            | Self::BoundaryInputNotEstablished => None,
        }
    }

    /// Derives the default capping reasons. An adapter that models both
    /// intermediate stages omits PreviewStagesNotModeled for that finding.
    /// The remaining reasons after the syntax cap name the evidence
    /// that distinguishes findings sharing a per-class score. This only
    /// explains the number: it never changes it and never feeds actionability.
    pub fn for_preview(class: &ExposureClass, inputs: &ConfidenceBasisInputs) -> Vec<Self> {
        let mut caps = vec![
            Self::PreviewStagesNotModeled,
            Self::SyntaxFirstNoTypeResolution,
        ];
        match class {
            ExposureClass::StaticUnknown => caps.push(Self::DiscriminatorNotEstablished),
            ExposureClass::InfectionUnknown => caps.push(Self::InfectionNotEstablished),
            ExposureClass::PropagationUnknown => caps.push(Self::PropagationNotEstablished),
            _ if !inputs.has_related_test && inputs.has_heuristic_related_test => {
                caps.push(Self::HeuristicRelatedTestOnly)
            }
            _ if !inputs.has_related_test => caps.push(Self::NoRelatedTest),
            _ if !inputs.strong_oracle_present => caps.push(Self::OracleBelowStrong),
            ExposureClass::Exposed => {}
            _ if !inputs.boundary_input_matched => caps.push(Self::BoundaryInputNotMatched),
            _ => caps.push(Self::ObservationNotConfirmed),
        }
        caps
    }
}

/// A capping reason rendered for the wire: stable `code` plus plain-English
/// `summary`. Shared by check, explain and context so the shape is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfidenceBasisEntry {
    /// The stable code of the capping reason.
    pub code: &'static str,
    /// The plain-English summary of the reason.
    pub summary: String,
}

/// Wire entries for a finding's capping reasons.
pub fn basis_entries(
    caps: &[ConfidenceCap],
    language: Option<LanguageId>,
) -> Vec<ConfidenceBasisEntry> {
    caps.iter()
        .map(|cap| ConfidenceBasisEntry {
            code: cap.as_str(),
            summary: cap.summary(language),
        })
        .collect()
}

/// One plain-English "why capped" line for a finding, or `None` when the
/// finding carries no basis. States that the score is not Rust-comparable.
pub fn why_capped_line(caps: &[ConfidenceCap], language: Option<LanguageId>) -> Option<String> {
    if caps.is_empty() {
        return None;
    }
    let reasons = caps
        .iter()
        .map(|cap| cap.summary(language))
        .collect::<Vec<_>>()
        .join("; ");
    Some(format!(
        "Why capped: {reasons}. Preview score, not on the same scale as Rust confidence."
    ))
}

#[cfg(test)]
mod tests;
