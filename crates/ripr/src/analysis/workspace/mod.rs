mod assertion_dependency;
mod cargo_input_identity;
mod cargo_targets;
mod classify;
mod discover;
mod enclosing;
mod enclosing_package;
mod module_graph;
mod named_dependent_scope;
mod path_dependencies;
pub(super) mod project_facts_digest;
mod project_root;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "policy:6423-projection-slice: adapter is not wired to command or LSP consumers yet (#6423)"
    )
)]
mod rust_project_facts;
mod select;
mod source_role;

pub(crate) use assertion_dependency::{
    AnyhowIdentity, JsonRootEligibilityMemo, MetadataProbeFailure, ProviderPass,
    config_snapshot_identity, locked_audited_version, locked_audited_versions,
};
#[cfg(test)]
pub(crate) use assertion_dependency::{
    locked_at_audited_version, verified_anyhow_identity, verified_bolero_identity,
    verified_proptest_identity,
};
pub(crate) use cargo_input_identity::{
    cargo_configuration_may_select_a_target, cargo_input_identity, in_root_configuration_identity,
    root_depends_on_ancestor_cargo_inputs,
};
pub(in crate::analysis) use cargo_targets::manifest_targets_scanned;
pub(crate) use cargo_targets::{
    CargoHarnessVerdict, ManifestInventory, context_for_files,
    declared_crate_root_paths_from_manifest, declared_crate_roots_for_files,
    explicit_target_roots_are_covered, linked_production_roots, manifest_side_module_identity,
};
pub(crate) use discover::is_regular_source_below_root;
pub(crate) use enclosing::enclosing_workspace;
pub(crate) use enclosing_package::{EnclosingCargoPackage, enclosing_cargo_package};
pub(crate) use module_graph::{
    apply_module_graph_evidence, apply_module_graph_evidence_inside_workspace,
    autodiscovered_test_is_shadowed, covered_rust_source_manifest_dirs, directory_cache_paths,
    discovers_targets, excludes_existing_tests, excludes_new_tests, inherited_workspace_edition,
    is_declared_directory_module, loaded_files_in_shadowed_test_root_trees,
    names_manifest_or_rust_source, normalize_components, shadowed_tree_files_running_tests_load,
    standalone_packages_have_no_source_aliases, target_manifest_directories,
    workspace_symlink_identity,
};
pub(crate) use path_dependencies::{
    PathDependencyAdjacency, PathDependencyGraphStatus, reverse_dependent_scope_expansion,
};
pub(crate) use source_role::{
    DiffOnlySource, SourceRole, SourceRoleContext, classify_with, diff_only_source,
    is_declared_cargo_test_surface, is_declared_cargo_test_surface_in, is_test_surface,
    is_test_surface_path, may_be_diff_only_source, seeds_diff_probes, seeds_repo_seams,
};

pub(crate) use classify::{normalize_path, package_root};
pub(crate) use discover::UnlinkedPythonTests;
#[cfg(test)]
pub(crate) use discover::discover_probe;
pub use discover::discover_rust_files;
pub(crate) use discover::{
    changed_source_files_absent_from_worktree, discover_preview_language_files,
    discover_preview_language_files_bounded, discover_python_test_files,
    discover_readable_rust_files, discover_routed_language_files,
    discover_rust_files_tolerating_unreadable, discover_unanalyzed_source_files_bounded,
    has_inspectable_source_file, limitations_for_absent_changed_files,
    limitations_for_unreadable_unchanged_paths, refuse_unreadable_dir_over_changed_path,
    split_unreadable_unchanged_files, supplement_absent_file_limitations,
    unreadable_paths_partial_reason, worktree_contains_regular_source_file,
    worktree_regular_source_file,
};
pub(crate) use discover::{
    clear_command_walk_prune_cache, is_ignored_dir_name, is_source_target_dir,
    path_enters_ignored_dir, walk_enters, walk_skips_build_dir, walk_skips_rust_dir,
};
pub(crate) use module_graph::{keep_module_tree_scans, stored_module_tree_edges};
pub(crate) use named_dependent_scope::{
    composes_modules, unparsed_file_may_mount, unparsed_source_may_mount,
};
#[cfg(test)]
pub(crate) use project_root::resolve_workspace_root;
pub(crate) use project_root::{ImplicitRootReason, resolve_project_root};
pub(crate) use project_root::{enclosing_cargo_package_above, owning_manifest_dir};
pub(crate) use select::{
    module_parent_candidates, select_rust_files_for_mode_with_dependent_packages,
    with_module_context_files,
};
