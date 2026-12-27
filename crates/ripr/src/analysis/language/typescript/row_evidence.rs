//! One observation per candidate in producer order (#5504).
//!
//! The candidate borrows the complete test, including its assertion inventory,
//! identity and admission state. Keep the selected assertion by reference:
//! multiple matchers can share a test name, line and even an observed value.

use super::row_discriminator::Coverage;
use super::*;

pub(super) struct RowEvidence<'a> {
    pub(super) candidate: TypeScriptRelatedCandidate<'a>,
    pub(super) selection: TypeScriptAssertionSelection<'a>,
    /// The repair disclosure compares the family selection with raw strength
    /// before a change-specific mock or instance pin can strengthen the row.
    pub(super) projection_move: Option<assertion_selection::TypeScriptRowProjectionMove>,
    pub(super) activation: TypeScriptPredicateActivation,
}

pub(super) struct Observation<'a> {
    pub(super) sink: TypeScriptChangedSinkObservation,
    pub(super) coverage: Coverage<'a>,
}

impl<'a> RowEvidence<'a> {
    pub(super) fn new(
        candidate: TypeScriptRelatedCandidate<'a>,
        family: Option<&ProbeFamily>,
    ) -> Self {
        let selection = select_family_relevant_assertion(&candidate.test.assertions, family);
        Self {
            candidate,
            selection,
            projection_move: row_projection_move(&candidate.test.assertions, selection),
            activation: TypeScriptPredicateActivation::NotApplicable,
        }
    }

    pub(super) fn project_credit(
        &mut self,
        row: &mut RelatedTest,
        assertion: &'a TypeScriptAssertion,
        kind: OracleKind,
    ) {
        self.selection = TypeScriptAssertionSelection::Selected(assertion);
        row.oracle_kind = kind;
        row.oracle_strength = OracleStrength::Strong;
        row.oracle = Some(assertion_oracle_text(assertion));
    }

    /// Resolve only the selected assertion. The aggregate classifier can
    /// still consider *all* of this candidate's assertions.
    pub(super) fn observation<'f>(&self, context: &TsRowMissContext<'f>) -> Observation<'f> {
        use TypeScriptChangedSinkObservation as Sink;
        let Some(assertion) = self.selection.assertion().filter(|_| {
            self.candidate.owner_path() == TypeScriptOwnerPathDisposition::TrustedOwnerPath
                && self.candidate.test.assertion_admission
                    == TypeScriptAssertionAdmission::Recognized
        }) else {
            return Observation {
                sink: Sink::Unresolved,
                coverage: Coverage::NotApplicable,
            };
        };
        let sink = ts_row_changed_sink_observation(
            TsChangedSinkObservationInput {
                probe_shape: context.probe_shape,
                line_text: context.line_text,
                owner: context.owner,
                alias_map: context.alias_map,
                workspace_root: context.workspace_root,
                credits: context.credits,
            },
            &self.candidate,
            assertion,
        );
        Observation {
            sink,
            coverage: row_discriminator::coverage(context, &self.candidate, assertion, sink),
        }
    }
}
