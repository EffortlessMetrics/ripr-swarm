#![forbid(unsafe_code)]
#![cfg_attr(
    ripr_lib_tests,
    allow(
        unused_imports,
        dead_code,
        unused_macros,
        reason = "a partial lib-test build (RIPR_LIB_TEST_AREAS, #17707) leaves out test modules, so test-only helpers they use look unused there"
    )
)]
#![cfg_attr(not(test), deny(missing_docs))]
//! `ripr` is a static RIPR mutation-exposure analyzer for Rust workspaces.
//!
//! It does not run mutants. It reads changed Rust code, creates mutation-shaped
//! probes, and estimates whether tests appear to reach, infect, propagate, and
//! reveal those changed behaviors through meaningful oracles.
//!
//! # Library entry points
//!
//! Most integrations should start with [`check_workspace`] to analyze a unified
//! diff and obtain structured findings.
//!
//! # Typical integration flow
//!
//! 1. Build a [`CheckInput`] with repository root, target diff, and options.
//! 2. Call [`check_workspace`] to produce a [`CheckOutput`] report.
//! 3. For a specific probe id, call [`explain_finding`] to inspect evidence.
//! 4. Use [`collect_context`] when you need neighboring source context for UX.
//!
//! The CLI wraps these same APIs and renders the resulting model in human,
//! JSON, and annotation formats.
//!
//! # Output and compatibility
//!
//! [`CheckOutput`] and the domain re-exports in this crate are the intended
//! integration surface for editor tooling, CI automation, and custom reporting.
//! Prefer consuming these typed values over parsing CLI output so integrations
//! remain resilient as human-readable formatting evolves.
//!
//! # Exposure language
//!
//! `ripr` reports static exposure estimates such as [`ExposureClass::Exposed`]
//! and [`ExposureClass::WeaklyExposed`]. Findings can also remain unknown when
//! static evidence is incomplete. These results are intended to guide targeted
//! test intent, not to claim runtime mutation outcomes.
//!
//! # Quick start
//!
//! ```no_run
//! use ripr::{CheckInput, check_workspace};
//! use std::path::PathBuf;
//!
//! let report = check_workspace(CheckInput {
//!     root: PathBuf::from("."),
//!     ..CheckInput::default()
//! })?;
//!
//! println!("findings: {}", report.findings.len());
//! # Ok::<(), String>(())
//! ```
//!

// Terminal-safe `eprintln!`/`eprint!` for every module declared below it.
#[macro_use]
mod stderr_guard;
// Shared internal outcome vocabulary for parser and output children under
// #2827. The public Rust API remains unchanged while internal projections
// deliberately carry the contract.
mod analysis_outcome;
mod atomic_file;
// Value-origin shells live in `ripr-contract` (ADR 0027); the crate-private
// path `crate::value_origins` is preserved for existing consumers.
pub(crate) use ripr_contract::value_origins;
// Crate-internal typed error authority (#4859). Git invocation timeout is
// the first migrated family; later slices extend this enum.
pub(crate) use ripr_contract::core_error;
pub(crate) use ripr_contract::diff_scope_guard;
// Bounded reads for user-named CLI file and stdin inputs (#4480).
mod bounded_input;
mod env_progress;
// Public application error boundary (#1986).
mod ripr_error;
// Commit record parser shared with build.rs; the crate only unit-tests it.
#[cfg(test)]
mod build_commit_record;
// Build commit identity for `ripr --version` and `ripr doctor`.
mod build_identity;
// Staged RepairAttempt edit-cage contract. #3163 connects the repository
// baseline/delta producer before any public receipt projection consumes it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "staged internal contract; #3163 connects the RepairAttempt delta producer before receipt projection"
    )
)]
mod edit_cage;
mod repair_card_budget;
mod repair_card_digest;
// Shared internal repair-guidance availability vocabulary for the agent packet
// children under #2830. The public Rust API remains unchanged until those
// consumers adopt and deliberately expose the contract.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "staged internal contract; #2657 connects the first producer before public projection"
    )
)]
mod repair_guidance;

mod path_text;
// Test-only shared helpers (#3742); never part of the library surface.
#[cfg(test)]
pub(crate) mod testing;

#[cfg(not(feature = "lang-rust"))]
compile_error!(
    "ripr requires the `lang-rust` Cargo feature; build rust-only binaries with `--no-default-features --features lang-rust`."
);

// Kept public for compatibility; prefer the crate-root re-exports for new
// integrations.
pub(crate) mod accepted_value;
pub(crate) mod agent;
#[doc(hidden)]
pub mod analysis;
pub(crate) mod git;
// Shared owned-subprocess authority (#3803): one Job-Object-backed owner for
// every shipped bounded Windows subprocess path. `xtask` consumes the same
// adapter so there is no second process-owner implementation; keep the
// surface to the single owner type.
pub mod process_owner;
// Kept public for compatibility; prefer the crate-root re-exports for new
// integrations.
#[doc(hidden)]
pub mod app;
// Kept public for compatibility with existing embedders.
#[doc(hidden)]
pub mod cli;
mod command_spec_digest;
// Bounded model-checking harnesses (RIPR-SPEC-0371); compiled only by `cargo kani`.
pub mod config;
#[cfg(kani)]
mod kani_smoke;
#[cfg(any(test, kani))]
mod proof_domains;
// Kept public for compatibility; prefer the crate-root domain type re-exports
// for new integrations.
#[doc(hidden)]
pub mod domain;
// Kept public for compatibility with experimental editor integrations.
#[doc(hidden)]
pub mod lsp;
// Protocol process entry point selected by the packaged binary before the
// human-oriented CLI dispatcher. The product status producer remains private.
#[doc(hidden)]
pub mod mcp;
// Kept public for compatibility with existing render integrations.
#[doc(hidden)]
pub mod output;
/// Exact-snapshot, read-only provider DTOs for external proof orchestrators.
pub mod provider_contract;
mod terminal_text;
mod work_tree_route;
mod workspace_status;

pub use analysis::DiffScopeFilter;
pub use analysis::LanguageRun;
pub use analysis::LanguageRunStatus;
pub use analysis::PartialDiffScope;
pub use analysis::PartialDiffStopReason;
pub use analysis::PreviewLanguageAdvisory;
/// Analyze a workspace diff using the default RIPR static pipeline.
pub use app::{
    CheckInput, CheckOutput, check_workspace, check_workspace_with_config, collect_context,
    explain_finding, explain_finding_with_input, reject_pr_evidence_error_packet, render_check,
    try_check_workspace, try_check_workspace_with_config,
};
/// Field types of the public entrypoint types (#2112): every public field
/// on `CheckInput` / `CheckOutput` is nameable from the crate root, so a
/// consumer never needs the `#[doc(hidden)]` modules to annotate,
/// pattern-match, or re-render a result.
pub use app::{Mode, OutputFormat};
/// Production-to-provider receipt projection (#11532); used by installed provider
/// adapters and external orchestrators after analysis completes.
pub use app::{
    ProductionProviderBindings, ProductionRiprAnalysisDisposition, ProductionRiprAnalysisResult,
    project_production_ripr_analysis_receipt,
};
pub use domain::{AnalysisScope, LanguageFileCount, SourceCurrentness, Summary};
/// Domain model types exposed as part of the stable public contract.
pub use domain::{
    ExposureClass, Finding, Probe, ProbeFamily, RiprEvidence, TestEvidenceEntry,
    TestEvidenceSummary,
};
/// Immutable Git candidate subject family (#3237 / #3276): construction
/// and validation types for naming an exact base/candidate tree pair as
/// the analysis input.
pub use domain::{
    GitCandidateBase, GitCandidateDiffSemantics, GitCandidateSubject, GitCandidateSubjectError,
    GitHashFormat, GitObjectId, GitTreeish,
};
pub use output::suppressions::CheckSuppressionOutcome;
pub use output::suppressions::SuppressedCheckFinding;
pub use provider_contract::{
    RIPR_ANALYSIS_RECEIPT_SCHEMA_VERSION, RIPR_ANALYSIS_REQUEST_SCHEMA_VERSION,
    RIPR_PROVIDER_CAPABILITY_SCHEMA_VERSION, RIPR_PROVIDER_CLAIM_BOUNDARY,
    RIPR_REQUIRED_EXCLUDED_CLAIMS, RiprAnalysisReceiptV1, RiprAnalysisRequestV1,
    RiprEvidenceSubjectV1, RiprProviderCapabilityDescriptorV1, RiprProviderCapabilitySetV1,
    RiprProviderCapabilityV1, RiprProviderContractErrorCodeV1, RiprProviderContractErrorV1,
    RiprProviderDiagnosticV1, RiprProviderEvidenceEntryV1, RiprProviderEvidenceSummaryV1,
    RiprProviderNativeStatusV1, RiprProviderResultClassV1, RiprRepositorySnapshotV1,
    RiprSourceViewV1,
};
pub use ripr_error::{RiprError, RiprErrorCategory};

// #2610: global verbose flag. Set by the binary entry point before dispatch.
use std::sync::atomic::{AtomicBool, Ordering};

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Set the process-global verbose flag read by diagnostic output.
///
/// This mutates global state shared by the whole process; the binary
/// entry point sets it once before dispatch. Library embedders that run
/// multiple analyses concurrently in one process cannot scope verbosity
/// per call.
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

pub(crate) fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

static STDERR_DIAGNOSTICS: AtomicBool = AtomicBool::new(false);

/// Turn on only the stderr diagnostics of verbose mode (`RIPR_VERBOSE`).
///
/// The explicit `-v`/`--verbose` flag also widens some stdout screens
/// (`doctor`, `agent card`, check JSON cache fields). An ambient environment
/// variable must not change stdout a script or harness parses, so the
/// environment twin sets this stderr-only level instead.
#[doc(hidden)]
pub fn set_stderr_diagnostics(on: bool) {
    STDERR_DIAGNOSTICS.store(on, Ordering::Relaxed);
}

/// Whether stderr diagnostics are on: the `-v` flag or `RIPR_VERBOSE`.
/// Readers that only write stderr use this; readers that change stdout or
/// written artifacts keep [`is_verbose`].
pub(crate) fn stderr_diagnostics() -> bool {
    is_verbose() || STDERR_DIAGNOSTICS.load(Ordering::Relaxed)
}
