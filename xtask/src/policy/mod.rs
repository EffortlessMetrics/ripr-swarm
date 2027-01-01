mod all;
mod allow_attributes;
mod capability_cells;
mod capability_docs;
mod capability_producers;
mod ci_lane_whitelist;
mod cli_exit_contract;
mod covered_by;
mod dependency_expiry;
pub(crate) mod distribution;
mod doc_roles;
pub(crate) mod droid_review;
pub(crate) mod evidence_state_literals;
mod executable_files;
mod file_policy;
pub(crate) mod file_policy_retained_evidence;
mod fold_changelog;
pub(crate) mod freeze_readiness;
pub(crate) mod inline_test_modules;
mod install_receipt;
mod lib_test_area_uses;
pub(crate) mod lib_test_areas;
mod library_selector;
mod lint_ledger;
mod local_context;
mod network;
mod no_panic;
mod package_content;
mod packaged_readme;
mod path_length;
mod process;
mod product_copy;
pub(crate) mod proof_packs;
mod release_selection;
mod release_targets;
#[path = "user_text_frontdoor.rs"]
mod user_text;

pub(crate) use release_targets::{CandidateAuthoritySnapshot, capture_candidate_authority};
mod static_language;
mod test_inventory;
mod text_encoding;
pub(crate) mod unreached_sources;
mod workflows;
mod workspace_lint_inheritance;
mod workspace_lints;

pub(crate) use all::check_policy_all;
pub(crate) use allow_attributes::check_allow_attributes;
pub(crate) use capability_cells::check_capability_cells;
pub(crate) use capability_docs::capability_docs;
pub(crate) use capability_producers::check_capability_producers;
pub(crate) use changelog_fragments::{
    check_changelog_fragments, check_changelog_fragments_with_args, unfolded_fragment_paths,
};
pub(crate) use ci_lane_whitelist::check_ci_lane_whitelist;
pub(crate) use cli_exit_contract::check_cli_exit_contract;
pub(crate) use covered_by::check_covered_by;
pub(crate) use dependency_expiry::{
    check_dependency_receipt_bound_files, check_dependency_suppression_expiry,
    check_post_0_11_dependency_defer_tracking,
};
pub(crate) use doc_roles::check_doc_roles;
pub(crate) use droid_review::check_droid_review_config;
pub(crate) use executable_files::check_executable_files;
#[cfg(all(test, windows))]
pub(crate) use file_policy::FILE_POLICY_COVERED_BY_BUILD_BUDGET;
pub(crate) use file_policy::{
    CoverageEnumeration, check_file_policy, check_file_policy_with, check_selectors_in_test_lists,
    is_covered_by_instrument_failure, native_compiler_probe, run_native_policy,
};
pub(crate) use fold_changelog::fold_changelog;
pub(crate) use install_receipt::install_receipt;
pub(crate) use lint_ledger::parse_clippy_lints_ledger;
pub(crate) use local_context::check_local_context;
pub(crate) use network::check_network_policy;
pub(crate) use no_panic::check_no_panic_family;
pub(crate) use package_content::check_package_content;
pub(crate) use packaged_readme::{check_packaged_readme, workspace_package_version};
pub(crate) use process::check_process_policy;
pub(crate) use product_copy::check_product_copy;
pub(crate) use proof_packs::check_proof_packs;
pub(crate) use release_selection::retention::check as check_release_retention;
pub(crate) use release_targets::milestone_parity::check_fixture as check_release_milestone_fixture;
pub(crate) use release_targets::milestone_parity::check_live as check_release_milestone_live;
use repo_policy::changelog_fragments;
pub(crate) use repo_policy::positioning_language::check_positioning_language;
pub(crate) use static_language::check_static_language;
pub(crate) use text_encoding::check_text_encoding;
pub(crate) use user_text::{check_user_text, check_user_text_full, check_user_text_with_args};
pub(crate) use workflows::check_workflows;
pub(crate) use workspace_lint_inheritance::workspace_lint_inheritance_violations;
pub(crate) use workspace_lints::parse_workspace_lints_section;

pub(crate) fn check_release_targets() -> Result<(), String> {
    let mut failures = Vec::new();
    if let Err(error) = release_targets::check_release_targets() {
        failures.push(error);
    }
    if let Err(error) = distribution::check_distribution_contract() {
        failures.push(error);
    }
    if let Err(error) = release_selection::check_release_selection() {
        failures.push(error);
    }
    if let Err(error) = crate::version::check_release_version_sync() {
        failures.push(error);
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

pub(crate) fn qualify_python_wheelhouse(args: &[String]) -> Result<(), String> {
    distribution::wheelhouse::run(args)
}
