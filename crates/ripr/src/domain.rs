//! Facade for the domain compartment (ADR 0027, #8382/#12726).
//!
//! The domain DTOs live in `ripr-contract` and are re-exported here at their
//! established `ripr::domain` paths, item by item, so every existing
//! consumer keeps its import path and the public API is unchanged (the
//! explicit list is what `check-public-api` records; no glob). Seven modules
//! stay in this crate because they consume analysis/agent/app helpers that
//! have not moved: `context_packet`, `diagnostic_witness`, `next_action`,
//! `fix_instruction`, `repair_card`, and `verification_result`.

pub(crate) use ripr_contract::domain::ARM_UNSELECTED_REASON_PREFIX;
pub(crate) use ripr_contract::domain::ASSERTION_CONTEXT_UNESTABLISHED;
pub(crate) use ripr_contract::domain::ASSERTION_NOT_CREDITED_PREFIX;
pub(crate) use ripr_contract::domain::ASSERTION_SHAPED_INFECTION_UNKNOWN_NEXT_STEP;
pub(crate) use ripr_contract::domain::ASSERTION_SHAPED_NO_STATIC_PATH_NEXT_STEP;
pub(crate) use ripr_contract::domain::ASSERTION_SHAPED_OWNER_REASON;
pub(crate) use ripr_contract::domain::ASSERTION_SHAPED_REACHABLE_UNREVEALED_NEXT_STEP;
pub(crate) use ripr_contract::domain::ASSERTION_SHAPED_WEAKLY_EXPOSED_NEXT_STEP;
pub use ripr_contract::domain::ActivationEvidence;
pub(crate) use ripr_contract::domain::ActorKind;
pub(crate) use ripr_contract::domain::AnalysisAttemptId;
pub use ripr_contract::domain::AnalysisScope;
pub use ripr_contract::domain::AttributionBasis;
pub(crate) use ripr_contract::domain::BOUNDARY_INPUT_OBSERVED_SUMMARY;
pub(crate) use ripr_contract::domain::BOUNDARY_OBSERVED_WEAK_ORACLE_NEXT_STEP;
pub(crate) use ripr_contract::domain::BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP;
pub(crate) use ripr_contract::domain::CALLEE_ONLY_REACH_PREFIX;
pub use ripr_contract::domain::CancellationPolicy;
pub use ripr_contract::domain::CandidateRelation;
pub use ripr_contract::domain::CanonicalDelta;
pub use ripr_contract::domain::CanonicalEvidenceState;
pub use ripr_contract::domain::CanonicalItemId;
pub use ripr_contract::domain::CanonicalItemParseError;
pub use ripr_contract::domain::CommandAuthorityBoundary;
pub use ripr_contract::domain::CommandCostClass;
pub use ripr_contract::domain::CommandExecutionMode;
pub use ripr_contract::domain::CommandId;
pub use ripr_contract::domain::CommandPlatform;
pub use ripr_contract::domain::CommandRole;
pub use ripr_contract::domain::CommandSpec;
pub use ripr_contract::domain::CommandSpecValidationError;
pub use ripr_contract::domain::ComparisonConfidence;
pub use ripr_contract::domain::ComparisonCoverage;
pub(crate) use ripr_contract::domain::CompletedAnalysisSnapshotId;
pub use ripr_contract::domain::Confidence;
pub(crate) use ripr_contract::domain::ConfidenceBasisEntry;
#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use ripr_contract::domain::ConfidenceBasisInputs;
pub use ripr_contract::domain::ConfidenceCap;
pub(crate) use ripr_contract::domain::ContinuationId;
pub use ripr_contract::domain::DeltaAttribution;
pub use ripr_contract::domain::DeltaKind;
pub(crate) use ripr_contract::domain::DiagnosticResultId;
pub use ripr_contract::domain::DiscriminatorShape;
pub use ripr_contract::domain::DraftedBoundaryAssertion;
pub(crate) use ripr_contract::domain::EXECUTED_CONTROL_PACKET_KIND;
pub(crate) use ripr_contract::domain::EXECUTED_CONTROL_SCHEMA_VERSION;
pub use ripr_contract::domain::EnvironmentAssignment;
pub use ripr_contract::domain::EnvironmentPolicy;
pub(crate) use ripr_contract::domain::EvidenceState;
pub(crate) use ripr_contract::domain::ExecutedControlPacketV1;
pub use ripr_contract::domain::ExpectedResultParser;
pub use ripr_contract::domain::ExposureClass;
pub(crate) use ripr_contract::domain::FEEDBACK_NOTE_MAX_BYTES;
pub(crate) use ripr_contract::domain::FEEDBACK_SCHEMA_VERSION;
pub(crate) use ripr_contract::domain::FeedbackJudgment;
pub(crate) use ripr_contract::domain::FeedbackPayload;
pub(crate) use ripr_contract::domain::FeedbackReason;
pub(crate) use ripr_contract::domain::FeedbackReceipt;
pub use ripr_contract::domain::Finding;
pub use ripr_contract::domain::FindingCanonicalGap;
pub use ripr_contract::domain::FlowSinkFact;
pub use ripr_contract::domain::FlowSinkKind;
pub use ripr_contract::domain::GOVERNED_IDENTITY_SURFACES;
pub(crate) use ripr_contract::domain::GUARD_UNENTERED_REASON_PREFIX;
pub use ripr_contract::domain::GapState;
pub use ripr_contract::domain::GitCandidateBase;
pub use ripr_contract::domain::GitCandidateDiffSemantics;
pub use ripr_contract::domain::GitCandidateSubject;
pub use ripr_contract::domain::GitCandidateSubjectError;
pub use ripr_contract::domain::GitHashFormat;
pub use ripr_contract::domain::GitObjectId;
pub use ripr_contract::domain::GitTreeish;
pub(crate) use ripr_contract::domain::GuardRefusalKind;
pub use ripr_contract::domain::IDENTITY_REGISTRY_JSON_PATH;
pub use ripr_contract::domain::IDENTITY_REGISTRY_MARKDOWN_PATH;
pub(crate) use ripr_contract::domain::InterventionStudyError;
pub(crate) use ripr_contract::domain::LIMITATION_ANALYZER_ROUTE_PREFIX;
pub(crate) use ripr_contract::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX;
pub(crate) use ripr_contract::domain::LIMITATION_HELPER_BOUNDARY_PREFIX;
pub use ripr_contract::domain::OperationalIdentityParseError;
pub use ripr_contract::domain::ReceiptId;
/// Evidence line of a transitive helper-path limit whose reaching test lives
/// in the changed owner's own file (#18998): a test there can call the owner
/// directly. Names a route only; it clears no limit and claims no gap.
pub(crate) const LIMITATION_DIRECT_TEST_ROUTE_PREFIX: &str = "limitation_direct_test_route: ";
pub(crate) use ripr_contract::domain::LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX;
pub(crate) use ripr_contract::domain::LIMITATION_NON_CLAIM_PREFIX;
pub(crate) use ripr_contract::domain::LIVE_PYTHON_TRUTHINESS_ALIGNMENT;
pub use ripr_contract::domain::LanguageFileCount;
pub use ripr_contract::domain::LanguageId;
pub use ripr_contract::domain::LanguageStatus;
pub(crate) use ripr_contract::domain::MISSING_DISCRIMINATOR_VALUE_PREFIX;
pub use ripr_contract::domain::MissingDiscriminatorFact;
pub(crate) use ripr_contract::domain::NO_STATIC_PATH_NEXT_STEP;
/// Diff guidance on one package of a larger Cargo workspace (#20826).
pub(crate) const UNREAD_WORKSPACE_PACKAGES_NEXT_STEP: &str = "ripr read only this package, and no test in it reaches this change. A test in another package of the same Cargo workspace may: rerun with `--root` set to the workspace directory. If none reaches it there, add a test that does and that checks the result or effect you expect.";
/// Diff guidance when the complete Rust workspace index contains no tests.
pub(crate) const NO_INDEXED_RUST_TESTS_NEXT_STEP: &str = "Add a Rust test with an input that reaches the changed line and assert the result or effect you expect.";
/// Diff guidance for an unreached change in the `main` of a binary (#23112):
/// tests run a program, they do not call its entry point. A package whose
/// tests do run it gets a named limit instead.
pub(crate) const PROGRAM_ENTRY_NEXT_STEP: &str = "`main` starts the program, so a test does not call it, and ripr sees no test that runs the program. If none does, add one under `tests/` that runs it and checks its output or exit code, or move the changed code into a function and test that function.";
/// Said of a Python finding when the workspace holds no Python tests.
pub(crate) const NO_PYTHON_TESTS: &str = "ripr found no Python tests in the analyzed workspace";
/// Said of a TypeScript finding when the workspace holds no tests in either
/// language the adapter reads.
pub(crate) const NO_TYPESCRIPT_TESTS: &str =
    "ripr found no TypeScript or JavaScript tests in the analyzed workspace";
/// The inspection a TypeScript `no_static_path` Next step asks for before any
/// new test. The producer writes it only for an ordinary owner; a method,
/// module value or replaced member gets another step. The repair-start line
/// looks for it in the finding's own Next step (#18347).
pub(crate) const TYPESCRIPT_INSPECT_CALLS_STEP: &str =
    "inspect existing test calls and their import/export paths";
pub use ripr_contract::domain::NetworkPolicy;
pub use ripr_contract::domain::ORACLE_ALIGNMENT_VALUES;
pub(crate) use ripr_contract::domain::ObligationSatisfaction;
pub use ripr_contract::domain::OracleKind;
pub use ripr_contract::domain::OracleStrength;
pub use ripr_contract::domain::OwnerKind;
pub(crate) use ripr_contract::domain::PERL_FACT_EXPORTER;
pub use ripr_contract::domain::Probe;
pub use ripr_contract::domain::ProbeFamily;
pub use ripr_contract::domain::ProbeId;
#[cfg(any(test, feature = "lang-python"))]
pub(crate) use ripr_contract::domain::RELATED_TEST_CHANGED_IN_DIFF_PREFIX;
pub(crate) use ripr_contract::domain::REMOVED_FUNCTION_STILL_CALLED;
pub use ripr_contract::domain::REQUIRED_TAXONOMY_KINDS;
pub(crate) use ripr_contract::domain::RIPR_INTERVENTION_STUDY_SCHEMA_VERSION;
pub(crate) use ripr_contract::domain::ReferenceState;
pub(crate) use ripr_contract::domain::RefusalRemedy;
pub use ripr_contract::domain::RelatedTest;
pub(crate) use ripr_contract::domain::RelatedTestEvidenceFacts;
pub use ripr_contract::domain::RelatedTestMiss;
pub use ripr_contract::domain::RelatedTestMissSupport;
pub use ripr_contract::domain::RelatedTestRole;
pub use ripr_contract::domain::RelatedTestRowIdentity;
pub use ripr_contract::domain::RelationConfidence;
pub use ripr_contract::domain::RelationReason;
pub(crate) use ripr_contract::domain::ResourceAccessKindV1;
pub(crate) use ripr_contract::domain::ResourceCompletenessClassV1;
pub(crate) use ripr_contract::domain::ResourceDependencyEdgeV1;
pub(crate) use ripr_contract::domain::ResourceKindV1;
pub(crate) use ripr_contract::domain::ResourcePresenceV1;
pub(crate) use ripr_contract::domain::ResultIdentity;
pub(crate) use ripr_contract::domain::ResultState;
pub use ripr_contract::domain::RevealEvidence;
pub(crate) use ripr_contract::domain::ReviewStatus;
pub use ripr_contract::domain::RiprEvidence;
pub(crate) use ripr_contract::domain::RiprInterventionStudyV1;
pub use ripr_contract::domain::SOURCE_CURRENTNESS_VALUES;
pub(crate) use ripr_contract::domain::STRONG_CHECK_UNTIED_NEXT_STEP;
pub use ripr_contract::domain::SourceCurrentness;
pub use ripr_contract::domain::SourceLocation;
pub use ripr_contract::domain::StageAttributedTestRef;
pub use ripr_contract::domain::StageEvidence;
pub use ripr_contract::domain::StageState;
pub use ripr_contract::domain::StageTestAttributionRole;
pub use ripr_contract::domain::StaticLimitKind;
pub use ripr_contract::domain::StdinPolicy;
pub use ripr_contract::domain::StopReason;
pub use ripr_contract::domain::Summary;
pub use ripr_contract::domain::SymbolId;
pub(crate) use ripr_contract::domain::TRANSITIVE_REACH_WITNESS_PREFIX;
pub use ripr_contract::domain::TestCandidateNextRoute;
pub use ripr_contract::domain::TestCandidateRow;
pub use ripr_contract::domain::TestCandidateSet;
pub use ripr_contract::domain::TestEvidenceEntry;
pub use ripr_contract::domain::TestEvidenceSummary;
pub(crate) use ripr_contract::domain::TestEvidenceSummaryAnchor;
pub(crate) use ripr_contract::domain::UNREFERENCED_IN_WORKSPACE;
pub use ripr_contract::domain::ValueContext;
pub use ripr_contract::domain::ValueFact;
pub use ripr_contract::domain::actionable_verify_source_is_supported;
pub(crate) use ripr_contract::domain::assertion_not_credited_entry_for_test;
pub(crate) use ripr_contract::domain::assertion_not_credited_reason;
pub(crate) use ripr_contract::domain::basis_entries;
pub(crate) use ripr_contract::domain::boundary_input_observed_with_weak_oracle;
pub(crate) use ripr_contract::domain::classify_reference;
pub(crate) use ripr_contract::domain::command_tokens;
pub use ripr_contract::domain::compare_fixture_delta;
pub(crate) use ripr_contract::domain::declared_const_name;
pub(crate) use ripr_contract::domain::enablement_tip_keeps_rust;
pub(crate) use ripr_contract::domain::enablement_tip_languages;
pub(crate) use ripr_contract::domain::enablement_tip_nested_cargo;
pub(crate) use ripr_contract::domain::exact_assertion_fact;
#[cfg(test)]
pub(crate) use ripr_contract::domain::example_preregistered_study;
pub(crate) use ripr_contract::domain::format_languages_enabled_toml;
pub(crate) use ripr_contract::domain::guard_refusal_digest_classification_hint;
pub(crate) use ripr_contract::domain::guard_refusal_kind;
pub(crate) use ripr_contract::domain::guard_refusal_limitation_edge;
pub use ripr_contract::domain::identity_field_disposition;
pub use ripr_contract::domain::identity_registry_canonical_json;
pub use ripr_contract::domain::identity_registry_markdown;
pub use ripr_contract::domain::identity_registry_violations;
pub(crate) use ripr_contract::domain::indefinite_article;
pub(crate) use ripr_contract::domain::input_boundary_fact;
pub(crate) use ripr_contract::domain::intervention_study_codes;
pub(crate) use ripr_contract::domain::is_pytest_verify_command;
pub(crate) use ripr_contract::domain::is_unselected_input_reason;
#[cfg(feature = "go-identity-preview")]
pub use ripr_contract::domain::language::PreviewLanguageId;
#[cfg(feature = "lang-perl")]
pub(crate) use ripr_contract::domain::perl_fact_packet_guidance;
pub(crate) use ripr_contract::domain::pytest_verify_interpreter;
#[cfg(feature = "lang-python")]
pub(crate) use ripr_contract::domain::python_pytest_verify_display;
pub(crate) use ripr_contract::domain::python_pytest_verify_display_for;

/// Evidence line of a Python repair that adds a new test: the related test it
/// goes beside. The finding's verify command then names the whole test file
/// and no pytest node, because the new test has no name yet (#22006).
pub(crate) const PYTHON_NEW_TEST_BESIDE: &str = "suggested_new_test_beside: ";
/// Evidence line that names a function the change adds and no test calls. The
/// test that [`PYTHON_NEW_TEST_BESIDE`] names then tests another function of
/// the module and is no related test of the finding (#21206).
pub(crate) const PYTHON_NEW_FUNCTION: &str = "new_function_without_test: ";

/// Alternate cwd for the Windows Python project route. The legacy command
/// continues to use the workspace root.
pub(crate) const WINDOWS_PYTEST_PROJECT_CWD: &str = "suggested_pytest_project_cwd: ";
#[cfg(feature = "lang-python")]
pub(crate) use ripr_contract::domain::python_pytest_verify_display_for_unittest_label;
pub(crate) use ripr_contract::domain::python_unittest_verify_display;
#[cfg(feature = "lang-python")]
pub(crate) use ripr_contract::domain::row_exact_discriminator_fact;
pub(crate) use ripr_contract::domain::rust_markers_at;
#[cfg(feature = "lang-typescript")]
pub(crate) use ripr_contract::domain::shell_quote_file_arg_for_host;
#[cfg(feature = "lang-typescript")]
pub(crate) use ripr_contract::domain::test_activation;
#[cfg(feature = "lang-typescript")]
pub(crate) use ripr_contract::domain::ts_oracle_kind_matches_seam;
pub use ripr_contract::domain::verify_command_is_unbounded_repo_exposure_snapshot_compare;
pub(crate) use ripr_contract::domain::verify_config_path_is_package_local;
pub(crate) use ripr_contract::domain::why_capped_line;
pub(crate) use ripr_contract::domain::{
    CanonicalSourceRole, FactCurrentnessV1, PROJECT_FACTS_SCHEMA_VERSION, ProjectFactsV1,
    SourceUnitFactV1, TestEnvironmentFactV1, typescript_script_preview_related_test,
};

/// The marker a proximity-only reach summary carries: every related test shares
/// only the changed file or a name token with the owner, and none is seen
/// calling it (`analysis::classify::reach`). The human `Why` line reads it to
/// name that link instead of a bare "not established" (#15336), so producer
/// and renderer share one spelling.
pub(crate) const PROXIMITY_ONLY_REACH_MARKER: &str = "; tests share only ";

/// The Python producer's `python -m unittest` verify prefix.
pub(crate) const PYTHON_UNITTEST_VERIFY_PREFIX: &str = "python -m unittest ";

/// The shell-quoted label of a `<interpreter> -m unittest <label>` command
/// whose interpreter is PATH `python` or the project venv's, the same set a
/// pytest route may name (#20823).
pub(crate) fn python_unittest_verify_label(command: &str) -> Option<&str> {
    ripr_contract::domain::PYTEST_VERIFY_INTERPRETERS
        .into_iter()
        .find_map(|interpreter| {
            command
                .strip_prefix(interpreter)?
                .strip_prefix(" -m unittest ")
        })
}
/// Django's own runner (#18098): `manage.py test` takes the same dotted
/// unittest label, so the producer swaps only this prefix for a Django test
/// module whose project `manage.py` names the settings module.
pub(crate) const PYTHON_DJANGO_MANAGE_TEST_PREFIX: &str = "python manage.py test ";

/// The `python manage.py test` spelling of a `python -m unittest` display:
/// the same shell-quoted label after the runner prefix.
pub(crate) fn python_django_manage_test_display(unittest_display: &str) -> Option<String> {
    let label = unittest_display.strip_prefix(PYTHON_UNITTEST_VERIFY_PREFIX)?;
    Some(format!("{PYTHON_DJANGO_MANAGE_TEST_PREFIX}{label}"))
}

/// A Python verify command run by a unittest-style runner: `python -m
/// unittest` or Django's `python manage.py test` (#18098).
pub(crate) fn is_python_unittest_style_verify_command(command: &str) -> bool {
    python_unittest_verify_label(command).is_some()
        || command.starts_with(PYTHON_DJANGO_MANAGE_TEST_PREFIX)
}

#[doc(hidden)]
pub mod context_packet;
mod diagnostic_witness;
mod fix_instruction;
#[doc(hidden)]
pub mod guarded_edit;
#[doc(hidden)]
pub mod language_availability;
mod next_action;
mod python_owner_result_field;
mod repair_card;
mod verification_result;

pub use diagnostic_witness::{
    DiagnosticConfidence, DiagnosticFixSite, DiagnosticSourceLocation, DiagnosticWitness,
    DiagnosticWitnessLimitation,
};
pub(crate) use diagnostic_witness::{
    WITNESS_LIMIT_NO_ASSERTION, WITNESS_LIMIT_NO_DISCRIMINATOR, WITNESS_LIMIT_NO_FIX_SITE,
    WITNESS_LIMIT_NO_ORACLE_LINE, WITNESS_LIMIT_NO_ORACLE_TEXT, contract_confidence,
    perl_suggested_related_test, python_suggested_related_test,
};
pub use fix_instruction::{
    FixInstructionIdentityContext, FixInstructionState, FixInstructionSummary,
    InstructionIdentityParseError, InstructionInstanceId, InstructionSemanticId,
    InstructionSnapshotCurrentness,
};
pub use next_action::{
    CanonicalNextActionV1, NextActionAlternative, NextActionCheckCase, NextActionClass,
    NextActionCommandRef, NextActionCurrentness, NextActionDiffSource, NextActionProducer,
    NextActionStop, NextActionSubject, NextActionTransition,
};
pub(crate) use next_action::{
    NO_SCOPE_BASE_COMMAND, NextActionAttemptView, NextActionDoctorRecovery, NextActionInput,
    NextActionPilotDelegation, WHOLE_REPO_PILOT_COMMAND, current_command_platform,
    select_canonical_next_action, unborn_first_commit_check_command, unborn_first_commit_route,
    whole_repo_pilot_command,
};
#[cfg(feature = "lang-python")]
pub(crate) use python_owner_result_field::python_owner_result_field_unread_line;
pub(crate) use python_owner_result_field::python_unread_owner_result_field;
#[cfg(test)]
pub(crate) use repair_card::REPAIR_CARD_NO_CONTENT_DIGEST;
pub use repair_card::{
    AgentCardRefusalKind, CardCurrentnessGoal, DEFAULT_REPAIR_CARD_MAX_DETAIL_ITEMS,
    DEFAULT_REPAIR_CARD_MAX_INLINE_DETAIL_BYTES, DEFAULT_REPAIR_CARD_MAX_SERIALIZED_BYTES,
    EditCageGoal, FocusedExecutionGoal, MAX_REPAIR_CARD_REJECTED_ALTERNATIVES,
    MutationConfirmationGoal, REPAIR_CARD_BUDGET_VERSION, REPAIR_CARD_CLAIM_BOUNDARY,
    REPAIR_CARD_SCHEMA_VERSION, RepairCardAssertionGoal, RepairCardAttempt, RepairCardBudget,
    RepairCardCommandRef, RepairCardDetailFamily, RepairCardDetailRef, RepairCardDetailState,
    RepairCardDetailSummary, RepairCardDoneWhen, RepairCardOmissionClass,
    RepairCardProposedTestKind, RepairCardReadinessFacts, RepairCardRejectedAlternative,
    RepairCardSnapshot, RepairCardSnapshotCurrentness, RepairCardSubject, RepairCardTarget,
    RepairCardTestKind, RepairCardV1, StaticMovementGoal, repair_card_route_exposable,
};
pub(crate) use verification_result::CommandSpecDigest;
pub use verification_result::{
    VERIFICATION_EXECUTION_RESULT_SCHEMA_VERSION, VerificationCurrentnessV1,
    VerificationExecutionResultV1, VerificationExecutionResultValidationError,
    VerificationProcessDispositionV1, command_spec_sha256,
};

/// Cause and next step for Python call and collection evidence. The reader
/// records the same diagnosis that the human limitation section displays.
pub(crate) const PYTHON_CALL_ARGUMENT_LIMIT: (&str, &str) = (
    "The test does not establish that its arguments can be evaluated before entering the owner.",
    "Bind the argument values in the test and rerun its exact assertion.",
);
pub(crate) const PYTHON_CASE_ID_LIMIT: (&str, &str) = (
    "Python evaluates the pytest.param case ID while importing the test module.",
    "Use a defined string ID or None and run pytest --collect-only to check that the module collects.",
);
/// A pydantic validator runs when the model is built (#18099).
pub(crate) const PYTHON_MODEL_VALIDATOR_LIMIT: (&str, &str) = (
    "The changed method is a model validator: it runs when the model is built, and ripr does not model its effect on the built value.",
    "Build the model (`Model(...)` or `Model.model_validate(...)`) with an input that reaches the validator, and assert the exact validated field value or the `ValidationError` it raises.",
);
/// A view or permission decorator acts on the request (#18099).
pub(crate) const PYTHON_REQUEST_GUARD_LIMIT: (&str, &str) = (
    "The changed owner is a view behind a request or permission decorator, whose behavior only a request through the framework observes.",
    "Send requests through the framework's test client as a caller the decorator allows and as one it rejects (for example the wrong role or no login), and assert the exact status code or response for each.",
);

/// A view decorator that relaxes a request check (#18590 review).
pub(crate) const PYTHON_REQUEST_EXEMPTION_LIMIT: (&str, &str) = (
    "The changed owner is a view behind a decorator that relaxes a request check, whose behavior only a request through the framework observes.",
    "Send a request through the framework's test client that the relaxed check would otherwise reject (for example a POST without a CSRF token, or no login), and assert the exact status code or response.",
);
/// A builtin `@property` getter is read through an attribute access, not a call
/// (#21864).
pub(crate) const PYTHON_PROPERTY_LIMIT: (&str, &str) = (
    "Reading the property runs the decorated getter; calling the undecorated function directly would not exercise the property read the test performs.",
    "Assert the property with an exact comparison on a receiver ripr can read (for example `assert Box(12).<name> == <literal>`, or the same through a literal fixture or parametrized row).",
);

pub(crate) const PYTHON_PYTEST_COLLECTION_LIMIT: (&str, &str) = (
    "Static analysis could not establish that pytest collects the related test.",
    "Run `python -m pytest --collect-only -q` from the project root. If the test is missing, check the collection settings or add a test that pytest collects.",
);

/// Cause and next step for a nested Python function a test may reach only
/// through a value its enclosing function hands out: the function it returns,
/// or a callback it passes on (#17437). The witness pointer names the function
/// the test reaches, so the next step stays route-level.
pub(crate) const PYTHON_ENCLOSING_FACTORY_LIMIT: (&str, &str) = (
    "No statically reachable Python test path was found; a test may run this nested function through a value its enclosing function returns or passes on as a callback, which ripr does not trace.",
    "Check the tests that reach the enclosing function first. If it returns this function, call the returned function in a test and assert on that call's result or the exception it raises; if it passes this function on as a callback, assert on the enclosing function's result.",
);

/// Route-specific Python static-limit `(cause, next step)` pairs the producer
/// records on a finding's `missing` lines. Surfaces that show a limitation's
/// reason and recovery read this before the limit kind's generic vocabulary
/// (#18099, #19934).
pub(crate) fn python_static_limit_guidance(
    missing: &[String],
) -> Option<(&'static str, &'static str)> {
    [
        PYTHON_CALL_ARGUMENT_LIMIT,
        PYTHON_CASE_ID_LIMIT,
        PYTHON_PYTEST_COLLECTION_LIMIT,
        PYTHON_ENCLOSING_FACTORY_LIMIT,
    ]
    .into_iter()
    .find(|(cause, _)| missing.iter().any(|line| line.starts_with(cause)))
    .or_else(|| {
        // A decorator's own cause follows the generic decorator sentence on
        // the same line, so it is read anywhere in the line (#18099).
        [
            PYTHON_MODEL_VALIDATOR_LIMIT,
            PYTHON_REQUEST_GUARD_LIMIT,
            PYTHON_REQUEST_EXEMPTION_LIMIT,
            PYTHON_PROPERTY_LIMIT,
        ]
        .into_iter()
        .find(|(cause, _)| missing.iter().any(|line| line.contains(cause)))
    })
}

/// Advice shared by the TypeScript classifier and its preview card.
pub(crate) const TERNARY_COMPARISON_NEXT_STEP: &str = "Check whether the two comparisons take different branches for a reachable input. Follow both paths for that input. If the result or side effects differ, assert that difference. If both paths have the same observable behavior, the edit may be behavior-preserving.";
/// The same, for a withheld collapsed conditional (#20257).
pub(crate) const COLLAPSED_CONDITIONAL_NEXT_STEP: &str = "Look for an input on which the old and the new code return different results. If there is one, make sure a test passes it and asserts the exact result. If there is none, the edit may be behavior-preserving. No repair packet is emitted, because the related test's own call is not shown to be such an input.";
/// The same sharing for a return replaced by a literal every related exact
/// assertion already expects (#18936).
pub(crate) const RETURNED_LITERAL_NEXT_STEP: &str = "Add a case where the replaced expression gives a result other than the new literal, and expect that result; every related exact assertion already expects the literal.";
/// The same for a returned condition whose edit keeps the one result every
/// related exact assertion expects (#18936).
pub(crate) const RETURNED_CLAUSE_NEXT_STEP: &str = "Add a case where the replaced and the changed condition give different results, and expect the replaced one's result; every related exact assertion already expects a result both conditions give.";
pub(crate) const TYPESCRIPT_DEFAULT_CONTEXT_PREFIX: &str = "typescript_default_context: ";

/// Evidence-line prefix the TypeScript preview classifier writes on a
/// `weakly_exposed` finding whose related tests already hold a strong oracle
/// on the changed owner, where the only shortfall is that static evidence
/// cannot tie that oracle to the changed line: the line shape is not
/// recognised, or the predicate boundary is not witnessed and no missing
/// boundary input is named (#19531). On the Stryker corpus these readings are
/// missed at about the `exposed` rate, so reader-facing surfaces show them as
/// a possible gap (`note`) ranked behind other findings. The class, counts and
/// JSON severity are unchanged.
pub(crate) const UNTIED_STRONG_ORACLE_PREFIX: &str = "untied_strong_oracle: ";

/// The words of the Python missing line for a change every related test reaches
/// only through helper calls (#18015). Readers match this shared phrase, so the
/// producer and the advice stay in step.
pub(crate) const PYTHON_HELPER_ONLY_REACH_MARKER: &str = "reach it only through helper calls";

/// The words of the Python missing line for a strong assertion ripr could
/// neither confirm nor rule out (#22151). Readers match this shared phrase, so
/// no other line of the finding says the assertion misses the change.
pub(crate) const PYTHON_UNCONFIRMED_ORACLE_MARKER: &str =
    "ripr cannot tell whether it would notice this change";

/// Whether `finding` is a `weakly_exposed` finding the producer marked with
/// [`UNTIED_STRONG_ORACLE_PREFIX`]. Any other class never qualifies, so a later
/// pass that changes the class drops the demotion with it.
pub(crate) fn is_untied_strong_oracle(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && finding
            .evidence
            .iter()
            .any(|line| line.starts_with(UNTIED_STRONG_ORACLE_PREFIX))
}
