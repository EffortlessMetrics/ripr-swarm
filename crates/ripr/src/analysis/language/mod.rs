//! Language adapter boundary for the analysis pipeline.
//!
//! See `docs/specs/RIPR-SPEC-0026-language-adapter-contract.md`.
//!
//! This module introduces the typed seam between the diff/workspace router
//! and per-language fact extraction. The Rust adapter is the reference
//! adapter; TypeScript and Python preview adapters are added under later
//! work items in Campaign 27.
//!
//! The seam is scaffolding-only in this work item:
//!
//! - the `LanguageAdapter` trait declares the routing predicate
//! - the [`route`] function maps paths to language identifiers
//! - [`RustAdapter`] is the reference type for Rust and is wired into
//!   workspace discovery so the seam is alive without changing Rust
//!   analyzer behavior, fixtures, or goldens
//!
//! Subsequent work items add the `language` discriminator alongside the
//! additive optional `language` / `language_status` output metadata, move
//! Rust fact extraction behind this trait, and add the preview adapters
//! per RIPR-SPEC-0027 and RIPR-SPEC-0028.

pub(crate) mod adapter;
/// Evidence lines for other programs: the id of a gap that a finding counts
/// without listing it, and of a changed place that stayed undecided. The check
/// JSON shows them as `unlisted_gaps`, and no renderer prints the lines.
pub(crate) const COUNTED_GAP_PREFIX: &str = "unlisted_gap_counted: ";
pub(crate) const UNDECIDED_GAP_PREFIX: &str = "unlisted_gap_undecided: ";
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
mod first_test;
#[cfg(feature = "lang-go")]
mod go;
mod id;
#[cfg(feature = "lang-perl")]
mod perl;
#[cfg(feature = "lang-python")]
mod python;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
use ripr_contract::analysis::read_limit_disclosure;
pub(crate) mod registered_edge_evidence;
pub(crate) use registered_edge_evidence::registered_edge_evidence_values;
use ripr_contract::analysis::router;
mod rust;
pub(in crate::analysis) use rust::oracles::PropertyMacroMentionIndex;
pub(in crate::analysis) use rust::oracles::apply_complete_proximity_macro_limit;
pub(crate) use rust::{producer_gap_names_seam_shape, rust_gap_id_for_seam_shape};
#[cfg(feature = "lang-typescript")]
mod typescript;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
mod unparsed_test_files;
#[cfg(all(test, feature = "lang-typescript"))]
pub(crate) use typescript::committed_snapshot_strengths;
#[cfg(all(test, feature = "lang-typescript"))]
pub(crate) use typescript::{
    BUN_ARRAY_BUFFER_COPY_TO_UNSHARED_BRIDGE_PROFILE, BUN_BLOB_ARRAY_BUFFER_BRIDGE_PROFILE,
    TypeScriptBunBridgeConfidence, TypeScriptBunBridgeHint,
    build_registered_edge_evidence_line_for_profile,
};
#[cfg(feature = "lang-typescript")]
pub(crate) use typescript::{
    NestedOwnerIdentity, TypeScriptFileFactStore, nested_owner_call, snapshot_repository_boundary,
};

pub(crate) use adapter::{
    LanguageAdapter, LanguageDiffResult, LanguageRepoResult, PreviewFactCacheStats,
};
#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use adapter::{RepoCapFired, RepoFileAccounting, RepoLimitingStage};
#[cfg(all(test, feature = "lang-go"))]
pub(crate) use go::project_packet as project_go_packet;
#[cfg(feature = "lang-go")]
pub(crate) use go::{GO_FACTS_FAILURE_REASON_PREFIX, GoAdapter};
pub(crate) use id::LanguageId;
#[cfg(all(test, feature = "lang-perl"))]
pub(crate) use perl::{
    EXACT_RETURN_PACKET, only_finding, perl_direct_and_advisory_finding, perl_miss_matrix_findings,
    with_concrete_discriminator,
};
#[cfg(feature = "lang-perl")]
pub(crate) use perl::{PERL_PRODUCER_FAILURE_REASON_PREFIX, PerlAdapter};
#[cfg(feature = "lang-python")]
pub(crate) use python::{
    PythonAdapter, PythonDoctestInputs, PythonFileFactStore, detect_python_test_framework,
    detect_python_test_frameworks, src_layout_import_unestablished,
};
#[cfg(all(test, feature = "lang-python"))]
pub(crate) use python::{
    python_direct_and_advisory_finding, python_miss_matrix_findings,
    python_module_fstring_reader_finding, python_module_reader_assertion_parses,
    python_module_string_reader_finding, python_module_value_without_import_identity,
};
#[cfg(test)]
pub(crate) use router::UNANALYZED_SOURCE_LANGUAGES_FOR_TESTS;

/// A source extension no adapter in this build reads, and its language name:
/// Go, or Java when `lang-go` reads Go.
#[cfg(test)]
pub(crate) const UNREAD_LANGUAGE_FOR_TESTS: (&str, &str) = if cfg!(feature = "lang-go") {
    ("java", "Java")
} else {
    ("go", "Go")
};
pub(crate) use router::{
    JAVASCRIPT_SOURCE_EXTENSIONS, TYPESCRIPT_SOURCE_EXTENSIONS, TsJsSourceKind, is_script_language,
    is_ts_js_source_extension, route, snapshot_input, ts_js_source_kind,
    unanalyzed_source_language,
};
#[cfg(test)]
pub(crate) use rust::with_forced_diff_limit_env;
pub(crate) use rust::{
    GeneratedRustSources, RustAdapter, changed_let_binding, diff_changed_rust_line_limit,
    diff_limit_env, is_generated_rust_file_with_patterns, mask_rust_char_literals,
    mask_rust_comments, mask_rust_comments_and_strings, positive_limit_from_env,
    select_partial_diff_scope,
};
pub use rust::{
    OverLimitFile, PARTIAL_DIFF_LANGUAGE_TIER_VERSION, PARTIAL_DIFF_SELECTION_VERSION,
    PartialDiffScope, PartialDiffStopReason,
};
#[cfg(feature = "lang-typescript")]
pub(crate) use typescript::TypeScriptAdapter;
#[cfg(feature = "lang-typescript")]
pub(crate) use typescript::{
    TsPackageConfidence, WorkspaceVitest, detect_framework_for_root, file_has_direct_vitest,
    file_has_node_test_registration, file_names_node_test, is_test_file, resolve_package_discovery,
    verify_command_for_test_file,
};

#[cfg(test)]
mod tests;
