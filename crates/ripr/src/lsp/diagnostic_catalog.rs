//! Governed diagnostic-code catalog for RIPR LSP diagnostics.
//!
//! RIPR-SPEC-0127 (issue #1662 slice A + #4675 / PR C first slice). One
//! registry owns the closed set of stable `code` values every RIPR diagnostic
//! may carry, plus the producer-owned recovery, actionability, and profile
//! metadata for those codes. The message text is presentation; the catalog
//! owns identity and the default machine metadata.
//!
//! Slice A established the typed registry, the current-code inventory, the
//! single-source constructors that build every emitted code, and fail-closed
//! resolution. This first #4675 slice extends each entry with closed
//! recovery / actionability / profile fields and projects them through the
//! shared #1663 `FixInstructionState` vocabulary. Constructors still emit the
//! same code strings; renderers may omit optional presentation but must not
//! invent a recovery or strengthen a limited catalog state.
//!
//! Still out of scope: per-code title/summary/docs and `codeDescription.href`
//! (#1662 PR B); live-code migration and the conformance gate (#4676 / PR D);
//! analyzer classification, severity-policy, or support-tier changes.

use crate::analysis::seams::SeamGripClass;
use crate::domain::{ExposureClass, FixInstructionState};

/// One governed diagnostic code, the deprecated aliases that still resolve
/// to it, and the producer-owned recovery / actionability / profile metadata
/// this code earns by default.
pub(crate) struct CatalogEntry {
    /// The stable, emitted diagnostic code.
    pub(crate) code: &'static str,
    /// Deprecated codes that still resolve to this entry but are no longer
    /// emitted. Empty unless current output already requires an alias.
    pub(crate) aliases: &'static [&'static str],
    /// Default #1663 instruction state this code earns. Instance witness
    /// state may weaken this default (stale / unavailable) but must not
    /// invent a stronger state than the catalog records.
    pub(crate) actionability: FixInstructionState,
    /// Closed recovery kinds this code may advertise. Empty means typed
    /// unavailable — never a guessed command or action.
    pub(crate) recovery_kinds: &'static [CatalogRecoveryKind],
    /// Why recovery is unavailable when `recovery_kinds` is empty.
    pub(crate) unavailable_reason: Option<CatalogUnavailableReason>,
    /// Which diagnostic profiles include this code by default.
    pub(crate) default_visibility: CatalogProfileVisibility,
    /// Where the default LSP severity comes from. Catalog metadata does not
    /// change the live severity policy.
    pub(crate) severity_source: CatalogSeveritySource,
    /// Default severity class this code earns before instance policy applies.
    pub(crate) default_severity: CatalogDefaultSeverity,
    /// Freshness / completed-result preconditions for current recovery.
    pub(crate) preconditions: &'static [CatalogPrecondition],
    /// Honesty bounds that travel with this code.
    pub(crate) non_claims: &'static [CatalogNonClaim],
}

/// Declares a closed diagnostic vocabulary from one list of
/// `Variant => "label"` pairs. The enum, its `as_str` match and the `LABELS`
/// list the well-formedness check reads are all generated from that list, so a
/// variant cannot exist without its label being checked (#12853).
macro_rules! closed_vocabulary {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$vmeta:meta])* $variant:ident => $label:literal,)+
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)+
                }
            }

            /// Every wire label of this vocabulary, one per variant.
            pub(crate) const LABELS: &'static [&'static str] = &[$(Self::$variant.as_str(),)+];

            /// Every variant, generated from the same list as `LABELS`.
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant,)+];
        }
    };
}

closed_vocabulary! {
    /// Closed recovery vocabulary for catalogued diagnostics (#1662 PR C).
    /// Kinds name an inspect / open / retry / refresh / setup / verify / repair
    /// route. Absence of a kind is represented by an empty `recovery_kinds`
    /// list plus [`CatalogUnavailableReason`], not by guessing a command.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogRecoveryKind {
        InspectEvidence => "inspect_evidence",
        InspectFullProfile => "inspect_full_profile",
        OpenFixSite => "open_fix_site",
        RefreshAnalysis => "refresh_analysis",
        Retry => "retry",
        SelectWorkspaceRoot => "select_workspace_root",
        RepairConfiguration => "repair_configuration",
        RetrieveOverflow => "retrieve_overflow",
        RunVerification => "run_verification",
        RecordReceipt => "record_receipt",
    }
}

closed_vocabulary! {
    /// Why a catalog entry has no bounded recovery. Used only when
    /// `recovery_kinds` is empty so missing recovery stays typed.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogUnavailableReason {
        NoBoundedAction => "no_bounded_action",
        MissingProducerEvidence => "missing_producer_evidence",
        UnsafeWithoutRefresh => "unsafe_without_refresh",
    }
}

closed_vocabulary! {
    /// Default profile membership for a catalogued code. Client capability may
    /// hide presentation; it cannot change this membership.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogProfileVisibility {
        /// Shown in the default actionable profile and in full.
        ActionableAndFull => "actionable_and_full",
        /// Structural / inspect-only evidence reserved for the full profile.
        FullOnly => "full_only",
        /// Delivery and lifecycle markers served regardless of profile.
        Always => "always",
    }
}

closed_vocabulary! {
    /// Authority that owns the default severity. The catalog records the source;
    /// it does not replace RIPR-SPEC-0076 or `SeverityConfig`.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogSeveritySource {
        AdvisoryPolicy => "advisory_policy",
        SeverityConfig => "severity_config",
        DeliveryLimitation => "delivery_limitation",
    }
}

closed_vocabulary! {
    /// Default LSP severity class the code earns before instance policy.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogDefaultSeverity {
        Warning => "warning",
        Information => "information",
        Hint => "hint",
    }
}

closed_vocabulary! {
    /// Freshness or completed-result precondition for catalog recovery.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogPrecondition {
        CurrentSnapshot => "current_snapshot",
        CompletedResult => "completed_result",
    }
}

closed_vocabulary! {
    /// Honesty bounds that a catalogued code must not be read as proving.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum CatalogNonClaim {
        RuntimeProof => "not_runtime_proof",
        TestAdequacy => "not_test_adequacy",
        RepairAuthorization => "not_repair_authorization",
        CleanWorkspace => "not_clean_workspace",
        SupportPromotion => "not_support_promotion",
    }
}

/// Client capability that may omit optional presentation. It cannot change
/// catalog actionability, recovery, visibility, or severity source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CatalogClientView {
    pub(crate) supports_diagnostic_data: bool,
}

impl CatalogClientView {
    pub(crate) const FULL: Self = Self {
        supports_diagnostic_data: true,
    };

    pub(crate) const MINIMAL: Self = Self {
        supports_diagnostic_data: false,
    };
}

/// Catalog state projected for a consumer. Optional presentation may be
/// omitted; the underlying catalog fields stay identical.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CatalogProjection {
    pub(crate) code: &'static str,
    pub(crate) actionability: FixInstructionState,
    pub(crate) recovery_kinds: &'static [CatalogRecoveryKind],
    pub(crate) unavailable_reason: Option<CatalogUnavailableReason>,
    pub(crate) default_visibility: CatalogProfileVisibility,
    pub(crate) severity_source: CatalogSeveritySource,
    pub(crate) default_severity: CatalogDefaultSeverity,
    pub(crate) preconditions: &'static [CatalogPrecondition],
    pub(crate) non_claims: &'static [CatalogNonClaim],
    pub(crate) present_optional_fields: bool,
}

const fn project(entry: &CatalogEntry, view: CatalogClientView) -> CatalogProjection {
    CatalogProjection {
        code: entry.code,
        actionability: entry.actionability,
        recovery_kinds: entry.recovery_kinds,
        unavailable_reason: entry.unavailable_reason,
        default_visibility: entry.default_visibility,
        severity_source: entry.severity_source,
        default_severity: entry.default_severity,
        preconditions: entry.preconditions,
        non_claims: entry.non_claims,
        present_optional_fields: view.supports_diagnostic_data,
    }
}

/// Project catalog metadata for a governed code. Unknown codes return
/// nothing — they are not given a guessed recovery.
pub(crate) fn metadata_for(code: &str) -> Option<CatalogProjection> {
    let projection = metadata_for_client(code, CatalogClientView::FULL)?;
    Some(CatalogProjection {
        actionability: join_instruction_state(projection.actionability, projection.actionability),
        ..projection
    })
}

/// Same catalog state with optional presentation omitted. Actionability,
/// recovery, visibility, and severity source stay identical.
pub(crate) fn metadata_for_client(
    code: &str,
    view: CatalogClientView,
) -> Option<CatalogProjection> {
    resolve(code).map(|entry| project(entry, view))
}

fn limitation_rank(state: FixInstructionState) -> u8 {
    match state {
        FixInstructionState::FixSiteReady => 0,
        FixInstructionState::InspectOnly => 1,
        FixInstructionState::StaticLimitation => 2,
        FixInstructionState::Stale => 3,
        FixInstructionState::Unavailable => 4,
    }
}

/// Join catalog default actionability with instance #1663 state. The more
/// limited state wins so a renderer cannot strengthen a limited or stale
/// result, and a catalog default cannot invent `FixSiteReady` over a stale
/// or unavailable witness.
pub(crate) fn join_instruction_state(
    catalog: FixInstructionState,
    instance: FixInstructionState,
) -> FixInstructionState {
    if limitation_rank(instance) > limitation_rank(catalog) {
        instance
    } else {
        catalog
    }
}

/// Allow a recovery kind only when the catalog lists it. A requested kind
/// that is not catalogued stays typed unavailable.
pub(crate) fn allow_recovery(
    entry: &CatalogEntry,
    requested: CatalogRecoveryKind,
) -> Option<CatalogRecoveryKind> {
    entry
        .recovery_kinds
        .contains(&requested)
        .then_some(requested)
}

#[derive(Clone, Copy)]
struct CatalogMeta {
    actionability: FixInstructionState,
    recovery_kinds: &'static [CatalogRecoveryKind],
    unavailable_reason: Option<CatalogUnavailableReason>,
    default_visibility: CatalogProfileVisibility,
    severity_source: CatalogSeveritySource,
    default_severity: CatalogDefaultSeverity,
    preconditions: &'static [CatalogPrecondition],
    non_claims: &'static [CatalogNonClaim],
}

const RECOVERY_OPEN_FIX: &[CatalogRecoveryKind] = &[
    CatalogRecoveryKind::OpenFixSite,
    CatalogRecoveryKind::InspectEvidence,
];
const RECOVERY_INSPECT: &[CatalogRecoveryKind] = &[CatalogRecoveryKind::InspectEvidence];
const RECOVERY_NONE: &[CatalogRecoveryKind] = &[];
const RECOVERY_PENDING: &[CatalogRecoveryKind] = &[
    CatalogRecoveryKind::RefreshAnalysis,
    CatalogRecoveryKind::RepairConfiguration,
    CatalogRecoveryKind::SelectWorkspaceRoot,
];
const RECOVERY_OVERFLOW: &[CatalogRecoveryKind] = &[CatalogRecoveryKind::RetrieveOverflow];
const RECOVERY_WITHHELD: &[CatalogRecoveryKind] = &[
    CatalogRecoveryKind::InspectFullProfile,
    CatalogRecoveryKind::RefreshAnalysis,
];
const RECOVERY_QUARANTINE: &[CatalogRecoveryKind] = &[CatalogRecoveryKind::RefreshAnalysis];
const RECOVERY_EMPTY_SCOPE: &[CatalogRecoveryKind] = &[
    CatalogRecoveryKind::RepairConfiguration,
    CatalogRecoveryKind::RefreshAnalysis,
];

const PRECOND_SNAPSHOT: &[CatalogPrecondition] = &[
    CatalogPrecondition::CurrentSnapshot,
    CatalogPrecondition::CompletedResult,
];
const PRECOND_COMPLETED: &[CatalogPrecondition] = &[CatalogPrecondition::CompletedResult];
const PRECOND_NONE: &[CatalogPrecondition] = &[];

const NON_CLAIMS_STATIC: &[CatalogNonClaim] = &[
    CatalogNonClaim::RuntimeProof,
    CatalogNonClaim::TestAdequacy,
    CatalogNonClaim::RepairAuthorization,
];
const NON_CLAIMS_DELIVERY: &[CatalogNonClaim] = &[
    CatalogNonClaim::RuntimeProof,
    CatalogNonClaim::TestAdequacy,
    CatalogNonClaim::RepairAuthorization,
    CatalogNonClaim::CleanWorkspace,
    CatalogNonClaim::SupportPromotion,
];

const EXPOSURE_ACTIONABLE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::FixSiteReady,
    recovery_kinds: RECOVERY_OPEN_FIX,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::ActionableAndFull,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Warning,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const EXPOSURE_INSPECT: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_INSPECT,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const EXPOSURE_STATIC: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::StaticLimitation,
    recovery_kinds: RECOVERY_NONE,
    unavailable_reason: Some(CatalogUnavailableReason::NoBoundedAction),
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const SEAM_INSPECT: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_INSPECT,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::SeverityConfig,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const SEAM_STATIC: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::StaticLimitation,
    recovery_kinds: RECOVERY_NONE,
    unavailable_reason: Some(CatalogUnavailableReason::NoBoundedAction),
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::SeverityConfig,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const GAP_ACTIONABLE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::FixSiteReady,
    recovery_kinds: RECOVERY_OPEN_FIX,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::ActionableAndFull,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Warning,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const GAP_INSPECT: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_INSPECT,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const GAP_STATIC: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::StaticLimitation,
    recovery_kinds: RECOVERY_NONE,
    unavailable_reason: Some(CatalogUnavailableReason::NoBoundedAction),
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const GAP_UNAVAILABLE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::Unavailable,
    recovery_kinds: RECOVERY_NONE,
    unavailable_reason: Some(CatalogUnavailableReason::MissingProducerEvidence),
    default_visibility: CatalogProfileVisibility::FullOnly,
    severity_source: CatalogSeveritySource::AdvisoryPolicy,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_SNAPSHOT,
    non_claims: NON_CLAIMS_STATIC,
};

const DELIVERY_PENDING: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_PENDING,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_NONE,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_OVERFLOW: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_OVERFLOW,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_COMPLETED,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_QUARANTINE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_QUARANTINE,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_NONE,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_UNSUPPORTED: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_NONE,
    unavailable_reason: Some(CatalogUnavailableReason::NoBoundedAction),
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_NONE,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_EMPTY_SCOPE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_EMPTY_SCOPE,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_COMPLETED,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_UNTRACKED_FILE: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_QUARANTINE,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Information,
    preconditions: PRECOND_COMPLETED,
    non_claims: NON_CLAIMS_DELIVERY,
};

const DELIVERY_WITHHELD: CatalogMeta = CatalogMeta {
    actionability: FixInstructionState::InspectOnly,
    recovery_kinds: RECOVERY_WITHHELD,
    unavailable_reason: None,
    default_visibility: CatalogProfileVisibility::Always,
    severity_source: CatalogSeveritySource::DeliveryLimitation,
    default_severity: CatalogDefaultSeverity::Hint,
    preconditions: PRECOND_COMPLETED,
    non_claims: NON_CLAIMS_DELIVERY,
};

const fn entry(code: &'static str, meta: CatalogMeta) -> CatalogEntry {
    CatalogEntry {
        code,
        aliases: &[],
        actionability: meta.actionability,
        recovery_kinds: meta.recovery_kinds,
        unavailable_reason: meta.unavailable_reason,
        default_visibility: meta.default_visibility,
        severity_source: meta.severity_source,
        default_severity: meta.default_severity,
        preconditions: meta.preconditions,
        non_claims: meta.non_claims,
    }
}

/// The governed catalog: exactly one entry per emitted code.
///
/// Finding codes are the verbatim `ExposureClass` labels; seam codes are
/// `ripr-seam-{SeamGripClass}` for every grip class; gap codes are
/// `ripr-gap-{GapRecord.kind}` for every known kind. `MissingArtifact` is a
/// value contract an external gap-decision-ledger producer may supply and is
/// catalogued so it never emits an unregistered code.
const CATALOG: &[CatalogEntry] = &[
    // Finding / exposure codes (verbatim ExposureClass labels).
    entry("exposed", EXPOSURE_INSPECT),
    entry("weakly_exposed", EXPOSURE_ACTIONABLE),
    entry("reachable_unrevealed", EXPOSURE_ACTIONABLE),
    entry("no_static_path", EXPOSURE_ACTIONABLE),
    entry("infection_unknown", EXPOSURE_STATIC),
    entry("propagation_unknown", EXPOSURE_STATIC),
    entry("static_unknown", EXPOSURE_STATIC),
    // Seam grip codes (ripr-seam-{SeamGripClass}).
    entry("ripr-seam-strongly-gripped", SEAM_INSPECT),
    entry("ripr-seam-weakly-gripped", SEAM_INSPECT),
    entry("ripr-seam-ungripped", SEAM_INSPECT),
    entry("ripr-seam-reachable-unrevealed", SEAM_INSPECT),
    entry("ripr-seam-activation-unknown", SEAM_STATIC),
    entry("ripr-seam-propagation-unknown", SEAM_STATIC),
    entry("ripr-seam-observation-unknown", SEAM_STATIC),
    entry("ripr-seam-discrimination-unknown", SEAM_STATIC),
    entry("ripr-seam-opaque", SEAM_STATIC),
    entry("ripr-seam-intentional", SEAM_INSPECT),
    entry("ripr-seam-suppressed", SEAM_INSPECT),
    // Gap decision codes (ripr-gap-{GapRecord.kind}).
    entry("ripr-gap-NoActionAlreadyObserved", GAP_INSPECT),
    entry("ripr-gap-NoActionInternal", GAP_INSPECT),
    entry("ripr-gap-NoActionNoRelatedTest", GAP_INSPECT),
    entry("ripr-gap-NoActionHeuristicOnly", GAP_INSPECT),
    entry("ripr-gap-StaticLimitation", GAP_STATIC),
    entry("ripr-gap-MissingOutputContract", GAP_ACTIONABLE),
    entry("ripr-gap-MissingBoundaryAssertion", GAP_ACTIONABLE),
    entry("ripr-gap-MissingErrorDiscriminator", GAP_ACTIONABLE),
    entry("ripr-gap-MissingValueAssertion", GAP_ACTIONABLE),
    entry("ripr-gap-MissingSideEffectObserver", GAP_ACTIONABLE),
    entry("ripr-gap-Unknown", GAP_UNAVAILABLE),
    entry("ripr-gap-MissingArtifact", GAP_UNAVAILABLE),
    // Scope-limitation codes (workspace-scoped guard disclosures).
    entry(
        DIFF_SCOPE_OVERSIZED_CODE,
        CatalogMeta {
            default_severity: CatalogDefaultSeverity::Warning,
            ..DELIVERY_OVERFLOW
        },
    ),
    // Passive delivery limitations; never analyzer findings or repair routes.
    entry("ripr-diagnostic-budget-omitted", DELIVERY_OVERFLOW),
    entry("ripr-diagnostic-quarantine-withdrawn", DELIVERY_QUARANTINE),
    entry("ripr-diagnostic-analysis-pending", DELIVERY_PENDING),
    entry("ripr-diagnostic-analysis-failed", DELIVERY_PENDING),
    entry(
        "ripr-diagnostic-language-not-analyzed",
        DELIVERY_UNSUPPORTED,
    ),
    entry("ripr-diagnostic-empty-scope", DELIVERY_EMPTY_SCOPE),
    entry("ripr-diagnostic-untracked-file", DELIVERY_UNTRACKED_FILE),
    entry("ripr-diagnostic-preview-withheld", DELIVERY_WITHHELD),
];

/// The workspace-scoped warning code emitted when the fail-closed
/// diff-scope guard converts to a limited snapshot (#2299).
pub(crate) const DIFF_SCOPE_OVERSIZED_CODE: &str = "ripr-scope-diff-oversized";
pub(crate) const DIAGNOSTIC_BUDGET_OMITTED_CODE: &str = "ripr-diagnostic-budget-omitted";
pub(crate) const DIAGNOSTIC_QUARANTINE_WITHDRAWN_CODE: &str =
    "ripr-diagnostic-quarantine-withdrawn";
/// The Information marker served on both pull paths while no analysis
/// snapshot exists yet (#7774): an empty report would claim a clean
/// workspace, which the server cannot support.
pub(crate) const DIAGNOSTIC_ANALYSIS_PENDING_CODE: &str = "ripr-diagnostic-analysis-pending";
/// The same no-snapshot marker after the latest analysis attempt failed, and
/// the withdrawal marker after a failure (#17006): "has not run yet" resolves
/// on its own, "failed" needs the user to fix something, so a client that
/// filters or styles by `Diagnostic.code` must be able to tell them apart.
/// Same catalog metadata as the pending code; only the code differs.
pub(crate) const DIAGNOSTIC_ANALYSIS_FAILED_CODE: &str = "ripr-diagnostic-analysis-failed";
/// The Information marker on a changed file whose language adapter is not
/// enabled (#10715): the file was not analyzed, so an empty list for it is
/// not a clean result. Mirrors the typed `language_adapter_unavailable`
/// limitation that `check` and MCP carry. It also marks (#11799) a changed Rust
/// or Python file whose per-file parse/read failure the adapter recorded.
pub(crate) const DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE: &str =
    "ripr-diagnostic-language-not-analyzed";

/// The Information marker served on every in-root document of a snapshot
/// whose analysis scope was empty (#13441) and that holds no row: Rust was
/// analyzed, but the diff against the base held no behavior change to read, so
/// an empty list is not an all-clear. It had shared the not-analyzed code,
/// which named the wrong cause (#17338). Its recovery is a different base or a
/// saved change, then a refresh.
pub(crate) const DIAGNOSTIC_EMPTY_SCOPE_CODE: &str = "ripr-diagnostic-empty-scope";

/// The Information marker on an open document Git does not track (#20388):
/// the working-tree diff covers tracked files only, so its own lines were not
/// analyzed. Its recovery is intent-to-add, then a refresh.
pub(crate) const DIAGNOSTIC_UNTRACKED_FILE_CODE: &str = "ripr-diagnostic-untracked-file";

/// The Hint marker on a changed file whose preview-language findings the
/// actionable profile withheld (#11296): an empty list for that file would
/// read as clean. It carries no finding identity, repair data, or
/// actionability, and sits outside the delivery budget.
pub(crate) const DIAGNOSTIC_PREVIEW_WITHHELD_CODE: &str = "ripr-diagnostic-preview-withheld";

/// A closed vocabulary is usable on the wire only when every label is
/// non-empty snake_case and no two labels collide. Takes the label list so a
/// negative test can feed a violating vocabulary.
const fn labels_are_distinct_snake_case(labels: &[&str]) -> bool {
    let mut i = 0;
    while i < labels.len() {
        let bytes = labels[i].as_bytes();
        if bytes.is_empty() {
            return false;
        }
        let mut k = 0;
        while k < bytes.len() {
            let b = bytes[k];
            if !(b.is_ascii_lowercase() || b == b'_') {
                return false;
            }
            // No leading, trailing or doubled underscore.
            if b == b'_' && (k == 0 || k + 1 == bytes.len() || bytes[k + 1] == b'_') {
                return false;
            }
            k += 1;
        }
        let mut j = i + 1;
        while j < labels.len() {
            if bytes_equal(bytes, labels[j].as_bytes()) {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

const fn bytes_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Every closed vocabulary has distinct, non-empty snake_case labels and the
/// client views still differ on optional presentation. Evaluated at compile
/// time by [`catalog`]; a collapsed or duplicated label fails the build.
const fn closed_vocabulary_is_well_formed() -> bool {
    labels_are_distinct_snake_case(CatalogRecoveryKind::LABELS)
        && labels_are_distinct_snake_case(CatalogUnavailableReason::LABELS)
        && labels_are_distinct_snake_case(CatalogProfileVisibility::LABELS)
        && labels_are_distinct_snake_case(CatalogSeveritySource::LABELS)
        && labels_are_distinct_snake_case(CatalogDefaultSeverity::LABELS)
        && labels_are_distinct_snake_case(CatalogPrecondition::LABELS)
        && labels_are_distinct_snake_case(CatalogNonClaim::LABELS)
        && CatalogClientView::FULL.supports_diagnostic_data
        && !CatalogClientView::MINIMAL.supports_diagnostic_data
}

/// An entry's recovery declaration is coherent when every listed kind is
/// allowed, no kind repeats, and an empty list carries a typed unavailable
/// reason while a non-empty list carries none.
pub(crate) fn recovery_is_coherent(entry: &CatalogEntry) -> bool {
    let kinds = entry.recovery_kinds;
    for (index, kind) in kinds.iter().enumerate() {
        if allow_recovery(entry, *kind).is_none() || kinds[..index].contains(kind) {
            return false;
        }
    }
    kinds.is_empty() == entry.unavailable_reason.is_some()
}

/// The governed catalog of diagnostic codes.
pub(crate) fn catalog() -> &'static [CatalogEntry] {
    const {
        assert!(closed_vocabulary_is_well_formed());
    }
    CATALOG
}

/// Resolve a code (or a deprecated alias) to its catalog entry, if any. An
/// unknown code resolves to `None` and must not be emitted as a diagnostic.
pub(crate) fn resolve(code: &str) -> Option<&'static CatalogEntry> {
    catalog()
        .iter()
        .find(|entry| entry.code == code || entry.aliases.contains(&code))
}

fn emit_catalog_code(code: &str) -> Option<String> {
    let entry = resolve(code)?;
    let projection = metadata_for(code)?;
    // Fail closed if the entry's recovery declaration is incoherent: the
    // constructor must not emit a code whose catalog recovery is malformed.
    if !recovery_is_coherent(entry) {
        return None;
    }
    Some(projection.code.to_string())
}

/// Build the catalog-backed diagnostic code for a finding exposure class.
///
/// `ExposureClass` is a closed enum whose every label is a governed code, so
/// this is infallible. The emitted string is the catalog code; recovery and
/// actionability ride on the entry and do not rewrite the wire identity.
pub(crate) fn finding_code(class: &ExposureClass) -> String {
    let code = class.as_str();
    emit_catalog_code(code).unwrap_or_else(|| code.to_string())
}

/// Build the catalog-backed diagnostic code for a seam grip class.
///
/// `SeamGripClass` is a closed enum whose every label is a governed code, so
/// this is infallible.
pub(crate) fn seam_code(class: SeamGripClass) -> String {
    // user-text-exempt: machine diagnostic code, not prose
    let code = format!("ripr-seam-{}", class.as_str().replace('_', "-"));
    emit_catalog_code(&code).unwrap_or(code)
}

/// Build the catalog-backed diagnostic code for a gap-decision record kind.
///
/// `GapRecord.kind` is an open string that may come from an external ledger, so
/// this fails closed: it returns `Some` only when the resulting code is a
/// governed catalog entry, and `None` for an unregistered kind so the caller
/// under-emits rather than surfacing an unknown code.
pub(crate) fn gap_code(kind: &str) -> Option<String> {
    let code = format!("ripr-gap-{}", kind.replace('_', "-"));
    emit_catalog_code(&code)
}

#[cfg(test)]
mod tests;
