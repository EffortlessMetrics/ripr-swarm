mod base_owner;
mod copy_section;
#[cfg(test)]
mod differential_tests;
mod every_section;
#[cfg(test)]
mod limitations_tests;
mod load;
mod model;
pub(crate) mod moved_declarations;
mod parse;
mod path;
mod separator;
mod side_prefix;
mod source;
#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
mod unchanged_lines;
pub(crate) use base_owner::{
    BaseOwner, ModuleDeclarations, OldSources, OmittedGateSources, OwnerChanges, OwnerSource,
    added_owner_may_be_swapped, function_gates_hold_by_default, function_gates_provably,
    may_declare_module, owner_has_same_path_twin, owner_may_be_swapped,
    rust_gap_qualified_owner_still_in_file_source, verified_base_owner,
};
pub(crate) use copy_section::expand_copy_destinations;
pub(crate) use separator::separator_only_lines;
#[cfg(feature = "lang-python")]
pub(crate) use separator::{MAX_LINES_BACK as SEPARATOR_MAX_LINES_BACK, differ_by_one_comma};
pub(crate) use source::{reconstruct_old_lines_with_origins, reconstruct_old_source};
#[cfg(any(test, feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use unchanged_lines::unchanged_lines;
pub mod records;

pub(crate) use every_section::{
    every_changed_file, has_a_rust_binary_patch, rust_source_hidden_by_deleted_or_binary,
};
pub(crate) use load::WORKING_TREE_PROBE_DEADLINE;
#[cfg(test)]
pub(crate) use load::bare_repository_message;
pub(crate) use load::editor_root_remedies;
pub(crate) use load::load_ci_packet_diff_bytes;
pub(crate) use load::no_work_tree_message;
#[cfg(test)]
pub(crate) use load::not_a_work_tree_message;
pub(crate) use load::root_is_outside_git;
pub(crate) use load::{
    AnalyzedRevisions, HeadRefState, LoadedDiff, NoDefaultBaseStep, WorktreeCommitMatch,
    default_base_unresolved_message, doctor_base_history, git_operation_advisory,
    git_operation_step, merge_head_commit_naming_limitation, no_default_base_step,
    origin_lacks_head_pointer, probe_head_ref_state, resolve_analyzed_revisions,
    working_tree_has_uncommitted_changes, worktree_tracked_content_matches_commit,
};
pub(crate) use load::{
    another_base_candidate, base_is_checked_out_head, base_is_checked_out_head_with_parent,
    is_shallow_repository, load_diff_core, load_diff_range_with_deadline_and_git_stdout_limit_core,
    load_diff_with_effective_base_core, load_worktree_diff_with_effective_base_core,
    names_shallow_no_merge_base, no_merge_base_diagnosis, resolve_effective_base_core,
};
pub(crate) use load::{editor_next_step_for_unresolved_base, editor_next_step_outside_git};
pub use load::{
    load_diff, load_diff_range, load_pr_evidence_diff_range, load_worktree_diff,
    probe_working_tree_tracked_changes_within, resolve_base_commit, resolve_default_base_commit,
    resolve_effective_base, working_tree_has_tracked_changes,
};
pub(crate) use parse::{ParsedDiff, parse_unified_diff_with_metadata, stated_old_paths};

#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use model::lines_look_alike;
#[allow(
    unused_imports,
    reason = "ChangedLine is re-exported for use by probes.rs and other external modules; not used within diff module itself."
)]
pub use model::{ChangedFile, ChangedLine};
pub use parse::parse_unified_diff;
#[cfg(test)]
pub(crate) use parse::parse_unified_diff_bounded_with_metadata;
pub(crate) use parse::{
    parse_unified_diff_bounded_scoped_core, parse_unified_diff_bounded_with_metadata_core,
};
#[cfg(test)]
pub(crate) use path::diff_path_identity_key_with;
pub(crate) use path::{
    artifact_root_gitignore_entry, artifact_root_pathspec, diff_path_identity_key,
    is_ripr_artifact_path_under, ripr_artifact_roots, untrack_artifacts_command,
};
