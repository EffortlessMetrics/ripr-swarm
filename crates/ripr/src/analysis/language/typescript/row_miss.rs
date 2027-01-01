//! Row-local related-test miss assignment for ordinary TypeScript findings
//! (#5495, RIPR-SPEC-0224 "Language-neutral contract").
//!
//! `miss` explains one related-test row. It is non-decisional: this module is
//! called after the finding's class, stages, confidence, actionability and
//! evidence are final, writes only `RelatedTest::miss`, and reads only facts
//! the merged TypeScript row substrate already owns:
//!
//! - the owner-path disposition of the row (#5523);
//! - the row's assertion admission state (#5524);
//! - the row's family-relevant assertion (#5525);
//! - the row's predicate-boundary activation (#5527);
//! - the selected assertion's typed sink and discriminator coverage (#5528, #5529).
//!
//! Every fact is the row's own. A finding-wide boolean is never stamped on a
//! row, and one test's assertion, boundary input or observed expression never
//! satisfies another row. A row whose own evidence is unresolved keeps
//! `miss: None`; there is no fill-every-row fallback.
//!
//! `weak_assertion` is limited to weak and smoke oracles; a medium oracle keeps no miss.
//!
//! A strong class check can establish `missing_exact_assertion` on a literal
//! error-message edit. It requires the selected check to be the row's sole
//! statement. A broad throw matcher keeps `weak_assertion`.
//!
//! Deliberately not emitted:
//!
//! - `no_call_path`: absence of a call path cannot be proved from one file.
//!   A heuristic-only row can still reach the owner through an alias,
//!   callback or table (`const f = owner; f(1)`, `[1].map(owner)`,
//!   `it.each([[owner, 1]])`), and even the affirmative shadow or unrelated
//!   import rejections refute only the apparent call, not hooks, helpers,
//!   re-exports or mocks. Those rows keep `miss: None`.
//! - `observation_unconfirmed` on an unanchored or unresolved-alias owner
//!   call: identity is unproved, so no row-to-owner relationship exists to
//!   leave unconfirmed.
//! - `no_assertion`: the admission scan sees one file and cannot see project
//!   setup files or runner plugins (`admission.rs` known blind spots), so
//!   `NoAssertionLike` is not strong enough to claim absence. The row stays
//!   `miss: None`, and [`assign_row_misses`] returns the finding's `missing`
//!   line that states this limit.
//! - `assertion_not_credited`: reserved for a typed established refusal
//!   (#5446), which TypeScript does not produce.
//!
//! Bun bridge findings are built in `bun_bridge.rs`, never reach this module,
//! and keep `miss: None`.

use super::*;
use crate::domain::{RelatedTestMiss, RelatedTestMissSupport};

/// The finding-level facts row assignment reads. All are already final.
pub(crate) struct TsRowMissContext<'a> {
    pub(crate) class: &'a ExposureClass,
    /// A static limit marks the finding as an advisory static-limit state;
    /// no row inside it receives a speculative reason.
    pub(crate) static_limited: bool,
    pub(crate) probe_shape: &'a TypeScriptProbeShape,
    pub(crate) line_text: &'a str,
    pub(crate) owner: &'a TypeScriptOwner,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
    pub(crate) credits: CreditFacts<'a>,
    /// Only a row's own activation or coverage can attach this fact.
    pub(crate) discriminator: Option<&'a MissingDiscriminatorFact>,
    pub(crate) error_facts: &'a ErrorChangeFacts,
}

/// The public rows were projected from these records in this order.
/// Credited pins can strengthen a projected oracle but cannot reorder rows.
///
/// Returns the `missing` line for rows whose `no_assertion` reason is
/// withheld, if any.
pub(super) fn assign_row_misses(
    context: &TsRowMissContext<'_>,
    evidence: &[row_evidence::RowEvidence<'_>],
    rows: &mut [RelatedTest],
) -> Option<String> {
    if !matches!(context.class, ExposureClass::WeaklyExposed) || context.static_limited {
        return None;
    }
    debug_assert_eq!(rows.len(), evidence.len());
    let mut unread_setup = Vec::new();
    for (row, evidence) in rows.iter_mut().zip(evidence) {
        let observed = evidence.observation(context);
        row.miss = ts_row_miss(evidence, row, &observed);
        let support = match (row.miss, observed.coverage) {
            (Some(RelatedTestMiss::MissingInput), _) => context.discriminator,
            (
                Some(RelatedTestMiss::MissingExactAssertion),
                row_discriminator::Coverage::ObservesSurfaceButNotExact(fact),
            ) => Some(fact),
            _ => None,
        };
        row.miss_support = support.map(RelatedTestMissSupport::from_fact);
        if no_assertion_withheld(evidence, row) {
            unread_setup.push(&*row);
        }
    }
    unread_setup_limit(&unread_setup)
}

/// A row that would read `no_assertion` if one file were the whole run: the
/// path is established and the admission scan saw nothing assertion-like.
fn no_assertion_withheld(evidence: &row_evidence::RowEvidence<'_>, row: &RelatedTest) -> bool {
    use TypeScriptOwnerPathDisposition as Disp;
    row.miss.is_none()
        && row.oracle.is_none()
        && matches!(
            evidence.candidate.owner_path(),
            Disp::TrustedOwnerPath | Disp::ModuleEntryPath
        )
        && evidence.candidate.test.assertion_admission
            == TypeScriptAssertionAdmission::NoAssertionLike
}

/// One line for all such rows, naming the first. It is a limit of what RIPR
/// read, not a missing check, and claims nothing about the test.
fn unread_setup_limit(rows: &[&RelatedTest]) -> Option<String> {
    let first = rows.first()?;
    let name = first.name.split_whitespace().collect::<Vec<_>>().join(" ");
    let file = first.file.to_string_lossy().replace('\\', "/");
    let (others, their, whether) = match rows.len() - 1 {
        0 => (String::new(), "its test file", "this test asserts"),
        more => (
            format!(" and {more} more"),
            "their test files",
            "these tests assert",
        ),
    };
    Some(format!(
        "No miss reason is given for related test `{name}` ({file}:{line}){others}: ripr saw no \
         assertion in {their}, but it does not check project setup files or runner plugins for \
         assertions, so it cannot tell whether {whether}",
        line = first.line
    ))
}

fn is_strong(strength: &OracleStrength) -> bool {
    strength.rank() >= OracleStrength::Strong.rank()
}

/// One row's miss from its own evidence, or `None` when that evidence is
/// below the honesty threshold.
fn ts_row_miss(
    evidence: &row_evidence::RowEvidence<'_>,
    row: &RelatedTest,
    observation: &row_evidence::Observation<'_>,
) -> Option<RelatedTestMiss> {
    use TypeScriptOwnerPathDisposition as Disp;
    let candidate = &evidence.candidate;
    let test = candidate.test;
    let admission = test.assertion_admission;
    match candidate.owner_path() {
        // 1. Relation path. `no_call_path` is withheld for every state: a
        // single-file reading cannot prove a call path absent. `HeuristicOnly`
        // only means no literal `owner(` text appears while the body may still
        // name the owner (`const f = owner; f(1)`, `[1].map(owner)`,
        // `it.each([[owner, 1]])`). The local-shadow and unrelated-import
        // rejections refute only the apparent call; the test can still reach
        // the owner through hooks (`beforeEach`), helpers, re-exports or mocks
        // this scan does not follow.
        Disp::HeuristicOnly
        | Disp::RejectedLocalShadow
        | Disp::RejectedUnrelatedImportOrDestructure => None,
        // The call reaches a replacement, so the row does call something, but
        // whether the assertion observes the changed owner is unknown.
        Disp::RejectedOwnerModuleMock | Disp::RejectedSpyFabrication => {
            admitted_assertion_row(admission, test)
                .then_some(RelatedTestMiss::AssertionNotObserving)
        }
        // Identity is unproved: the name may be a same-named function from an
        // enclosing scope or an import the resolver cannot place. No path or
        // assertion relationship to the changed owner is established.
        Disp::OwnerNameCallUnanchored | Disp::UnresolvedAliasOrReexport => None,
        // The path is established (a module entry's path is real but
        // indirect). Judge admission, then the family-relevant assertion.
        Disp::TrustedOwnerPath | Disp::ModuleEntryPath => {
            established_path_miss(evidence, row, observation)
        }
    }
}

/// A relationship exists only when an assertion was admitted.
fn admitted_assertion_row(admission: TypeScriptAssertionAdmission, test: &TypeScriptTest) -> bool {
    admission == TypeScriptAssertionAdmission::Recognized && !test.assertions.is_empty()
}

fn established_path_miss(
    evidence: &row_evidence::RowEvidence<'_>,
    row: &RelatedTest,
    observation: &row_evidence::Observation<'_>,
) -> Option<RelatedTestMiss> {
    let candidate = &evidence.candidate;
    let activation = evidence.activation;
    let admission = candidate.test.assertion_admission;
    let selection = evidence.selection;
    // 2. Assertion admission. Absence is never claimed (see the module docs),
    // so an unresolved or merely unobserved test keeps no reason.
    if admission != TypeScriptAssertionAdmission::Recognized {
        return None;
    }
    let assertion = match selection {
        TypeScriptAssertionSelection::Selected(assertion) => assertion,
        // Every admitted assertion observes another behavior family. A strong
        // one leaves the observed sink unconfirmed; a weak one says nothing.
        TypeScriptAssertionSelection::NoFamilyRelevant => {
            return candidate
                .test
                .assertions
                .iter()
                .any(|assertion| is_strong(&assertion.oracle_strength))
                .then_some(RelatedTestMiss::ObservationUnconfirmed);
        }
        TypeScriptAssertionSelection::NoAssertion => return None,
    };
    // 3. Weak oracle. The row's own oracle (selected assertion plus any
    // credit projected onto it) is below the strong threshold.
    let strength = if row.oracle_strength == OracleStrength::Unknown {
        &assertion.oracle_strength
    } else {
        &row.oracle_strength
    };
    // Only a weak or smoke oracle is "too weak". A medium oracle (snapshot,
    // an uncredited mock expectation) may pin the changed value, and an
    // unknown or absent one says nothing, so both keep no miss.
    match strength {
        OracleStrength::Weak | OracleStrength::Smoke => {
            return Some(RelatedTestMiss::WeakAssertion);
        }
        OracleStrength::Medium | OracleStrength::Unknown | OracleStrength::None => return None,
        OracleStrength::Strong => {}
    }
    // 4. Predicate activation: the row's own module-derived boundary fact
    // says every owner call it makes passes a plain integer input off the
    // boundary. The shared renderer words a TypeScript row as "no input this
    // test passes was seen ..." (#10040), so the claim stays at what one
    // file's text shows.
    if activation == TypeScriptPredicateActivation::MissedBoundary {
        return Some(RelatedTestMiss::MissingInput);
    }
    // 7. Observation. A module entry's own code stands between the assertion
    // and the owner, so observation is never confirmed from here.
    if candidate.owner_path() == TypeScriptOwnerPathDisposition::ModuleEntryPath {
        return Some(RelatedTestMiss::ObservationUnconfirmed);
    }
    // A predicate row that is not the witness has a boundary question this
    // row cannot answer.
    if !matches!(
        activation,
        TypeScriptPredicateActivation::NotApplicable | TypeScriptPredicateActivation::Witnessed
    ) {
        return Some(RelatedTestMiss::ObservationUnconfirmed);
    }
    // Row-local changed-sink observation (#5528): the family-relevant assertion
    // only; aggregate classification still OR-reduces the same per-candidate
    // states through `ts_changed_value_is_observed`.
    match observation.sink {
        // Error paths use their typed payload check in place of the
        // value/effect guard. The unchanged class pins no changed message.
        TypeScriptChangedSinkObservation::NotApplicable
            if row.oracle_kind == OracleKind::ExactErrorVariant
                && matches!(
                    observation.coverage,
                    row_discriminator::Coverage::ObservesSurfaceButNotExact(_)
                ) =>
        {
            Some(RelatedTestMiss::MissingExactAssertion)
        }
        TypeScriptChangedSinkObservation::ConfirmedChangedSink
        | TypeScriptChangedSinkObservation::NotApplicable => None,
        TypeScriptChangedSinkObservation::AffirmativelyOtherSink => {
            Some(RelatedTestMiss::AssertionNotObserving)
        }
        TypeScriptChangedSinkObservation::Unresolved => {
            Some(RelatedTestMiss::ObservationUnconfirmed)
        }
    }
}
