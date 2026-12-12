//! Shared static test activation contract (#6387). Framework producers interpret
//! configuration and syntax. These facts bound the evidence a single test may
//! contribute; they never record that the test executed or that an oracle exists.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::LanguageId;
use crate::cache_integrity::semantic_body_digest;

/// Wire generation of the internal fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivationGeneration {
    /// Registration, selection, activation and outcome are independent fields.
    #[serde(rename = "test_activation_fact.v1")]
    V1,
}

/// The producer-owned identity of one test in a package, target or equivalent owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestIdentity {
    /// The source language, including the JavaScript/TypeScript distinction.
    pub language: LanguageId,
    /// Native framework identity, such as libtest or pytest.
    pub framework: String,
    /// Portable package/target or equivalent producer-qualified container.
    pub owner: String,
    /// Stable test or case identity within the container.
    pub test: String,
}

/// How the native framework identifies the test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Registration {
    /// The producer identified a concrete test declaration.
    Registered,
    /// The framework registers a declaration without establishing that its body can run.
    RegistrationOnly,
    /// A parameterized or generated test identity. Selection and activation are still independent.
    Generated,
    /// The registration mechanism is outside the producer’s support.
    Unsupported,
    /// No registration is established.
    NotProven,
}

/// Whether the test belongs to the configuration being analyzed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    /// The producer established selection.
    Selected,
    /// A known selector excludes the test.
    Filtered,
    /// Selection depends on an unresolved input.
    Unknown,
    /// The producer established that no selection step applies.
    NotApplicable,
}

/// Whether static evidence permits the selected body to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    /// The producer established ordinary body activation under its configuration.
    Active,
    /// An unconditional skip disables the body.
    InactiveSkip,
    /// A condition can change activation and has not been resolved.
    ConditionalUnknown,
    /// A pending test has no established runnable body.
    TodoPending,
    /// The current configuration ignores or quarantines the body.
    QuarantinedIgnored,
    /// The producer cannot interpret this activation mechanism.
    Unsupported,
    /// Body activation was not established.
    NotProven,
}

/// How this test’s framework interprets success and failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedOutcome {
    /// The test expects ordinary success.
    OrdinaryPass,
    /// The framework expects the test body to fail.
    ExpectedFailure,
    /// The result is subject to a known-issue rule.
    KnownIssue,
    /// The expected outcome is unresolved.
    Unknown,
}

/// Strength of the producer’s static interpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactCertainty {
    /// The producer resolved the applicable facts.
    Established,
    /// The producer has only indirect evidence.
    Inferred,
    /// The producer could not determine the relevant configuration or facts.
    Unknown,
}

/// Whether the recorded test and configuration inputs still match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactCurrentness {
    /// Source and configuration match the producer’s basis.
    Current,
    /// At least one dependency of this fact changed.
    Stale,
    /// The producer cannot establish freshness.
    Unknown,
}

/// One test's semantic facts. Checkout display paths and observation timestamps
/// belong to the surrounding diagnostic or receipt, outside this identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestActivationFactV1 {
    /// Contract generation, required on decode.
    pub generation: ActivationGeneration,
    /// The test to which every fact in this row applies.
    pub identity: TestIdentity,
    /// Framework registration evidence.
    pub registration: Registration,
    /// Selection for this configuration.
    pub selection: Selection,
    /// Body activation for this case.
    pub activation: Activation,
    /// Expected result semantics, even when the body can run.
    pub expected_outcome: ExpectedOutcome,
    /// Static certainty of the producer’s interpretation.
    pub certainty: FactCertainty,
    /// Freshness of the test and its configuration.
    pub currentness: FactCurrentness,
    /// Stable source/configuration identities that support this fact.
    pub basis: BTreeSet<String>,
    /// Producer-owned limitation codes.
    pub limitations: BTreeSet<String>,
}

/// Earliest reason this row cannot donate stronger ordinary evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EligibilityBlocker {
    /// A framework, owner or test identity is absent.
    IncompleteIdentity,
    /// There is no usable source/configuration basis.
    MissingBasis,
    /// The basis is stale or its freshness is unknown.
    Currentness(FactCurrentness),
    /// Registration does not establish a concrete body identity.
    Registration(Registration),
    /// The facts are indirect or uncertain.
    Certainty(FactCertainty),
    /// The test is filtered or selection remains unknown.
    Selection(Selection),
    /// The body lacks established activation.
    Activation(Activation),
    /// The body may run with other than ordinary pass semantics.
    ExpectedOutcome(ExpectedOutcome),
}

/// The strongest ordinary contribution this row permits before witness checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contribution {
    None(EligibilityBlocker),
    Relation(EligibilityBlocker),
    Activation(EligibilityBlocker),
    OrdinaryOracleEligible,
}

/// Row-local eligibility. Observation, discrimination and repair each still
/// need independent witness or route evidence for this exact test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OracleEligibilityV1<'a> {
    /// Test identity to which the ceiling applies.
    identity: &'a TestIdentity,
    /// The producer's semantic source and configuration identities.
    basis: &'a BTreeSet<String>,
    contribution: Contribution,
}

impl TestActivationFactV1 {
    /// Deterministic digest over all semantic fields, including generation,
    /// limitations and configuration basis. Set iteration is ordered.
    pub fn semantic_digest(&self) -> Result<String, String> {
        semantic_body_digest("test_activation_fact.v1", self)
    }

    /// Project the ordinary evidence ceiling without parsing framework strings.
    pub fn oracle_eligibility(&self) -> OracleEligibilityV1<'_> {
        OracleEligibilityV1 {
            identity: &self.identity,
            basis: &self.basis,
            contribution: self.contribution(),
        }
    }

    fn contribution(&self) -> Contribution {
        let identity = &self.identity;
        if [&identity.framework, &identity.owner, &identity.test]
            .into_iter()
            .any(|part| part.trim().is_empty())
        {
            return Contribution::None(EligibilityBlocker::IncompleteIdentity);
        }
        if self.basis.is_empty() || self.basis.iter().any(|key| key.trim().is_empty()) {
            return Contribution::None(EligibilityBlocker::MissingBasis);
        }
        if self.currentness != FactCurrentness::Current {
            return Contribution::None(EligibilityBlocker::Currentness(self.currentness));
        }
        match self.registration {
            Registration::Unsupported | Registration::NotProven => {
                return Contribution::None(EligibilityBlocker::Registration(self.registration));
            }
            Registration::RegistrationOnly => {
                return Contribution::Relation(EligibilityBlocker::Registration(self.registration));
            }
            Registration::Registered | Registration::Generated => {}
        }
        if self.certainty != FactCertainty::Established {
            return Contribution::Relation(EligibilityBlocker::Certainty(self.certainty));
        }
        if matches!(self.selection, Selection::Filtered | Selection::Unknown) {
            return Contribution::Relation(EligibilityBlocker::Selection(self.selection));
        }
        if self.activation != Activation::Active {
            return Contribution::Relation(EligibilityBlocker::Activation(self.activation));
        }
        if self.expected_outcome != ExpectedOutcome::OrdinaryPass {
            return Contribution::Activation(EligibilityBlocker::ExpectedOutcome(
                self.expected_outcome,
            ));
        }
        Contribution::OrdinaryOracleEligible
    }
}

impl OracleEligibilityV1<'_> {
    /// The original test owner and case to which this result applies.
    pub fn identity(&self) -> &TestIdentity {
        self.identity
    }

    /// The provenance of this decision, bound to the same case as the blocker.
    pub fn basis(&self) -> &BTreeSet<String> {
        self.basis
    }

    /// May contribute a related-test pointer.
    pub fn may_establish_relation(&self) -> bool {
        !matches!(self.contribution, Contribution::None(_))
    }

    /// May contribute activation evidence when an independent witness supports it.
    pub fn may_establish_activation(&self) -> bool {
        matches!(
            self.contribution,
            Contribution::Activation(_) | Contribution::OrdinaryOracleEligible
        )
    }

    /// May contribute ordinary observation evidence if an observer is independently established.
    pub fn may_establish_observation(&self) -> bool {
        self.contribution == Contribution::OrdinaryOracleEligible
    }

    /// May contribute ordinary discrimination evidence if the assertion supports it.
    pub fn may_establish_discrimination(&self) -> bool {
        self.contribution == Contribution::OrdinaryOracleEligible
    }

    /// May be considered for an independently supported ordinary repair route.
    pub fn may_be_repair_target(&self) -> bool {
        self.contribution == Contribution::OrdinaryOracleEligible
    }

    /// The earliest blocking fact, retaining its precise producer state.
    pub fn first_blocker(&self) -> Option<EligibilityBlocker> {
        match self.contribution {
            Contribution::None(reason)
            | Contribution::Relation(reason)
            | Contribution::Activation(reason) => Some(reason),
            Contribution::OrdinaryOracleEligible => None,
        }
    }
}

#[cfg(test)]
mod tests;
