//! When the preview adapters may rewrite a plain `no_static_path` finding to
//! ask for a first test (#20297, #21966).

#[cfg(feature = "lang-python")]
use super::first_test_workspace::PythonWorkspaceWalkStats;
#[cfg(feature = "lang-typescript")]
use super::first_test_workspace::typescript_pruned_dirs_may_hold_tests;

/// Whether Python analysis may claim the workspace holds no tests (#21966).
#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) fn python_workspace_admits_no_tests_message(
    walk: &PythonWorkspaceWalkStats,
    excluded_file_patterns: &[String],
    sources: impl IntoIterator<Item = impl AsRef<str>>,
    root: &std::path::Path,
) -> bool {
    walk.admits_no_tests_claim()
        && excluded_file_patterns.is_empty()
        && !super::first_test_pytest_hints::pytest_config_suggests_unindexed_tests(root)
        && !sources.into_iter().any(|source| {
            super::first_test::python_source_may_hold_unindexed_tests(source.as_ref())
        })
}

/// Whether TypeScript analysis may claim the workspace holds no tests (#21966).
#[cfg(feature = "lang-typescript")]
pub(in crate::analysis::language) fn typescript_workspace_admits_no_tests_message(
    workspace_walk_complete: bool,
    excluded_file_patterns: &[String],
    sources: impl IntoIterator<Item = impl AsRef<str>>,
    root: &std::path::Path,
) -> bool {
    workspace_walk_complete
        && excluded_file_patterns.is_empty()
        && !sources
            .into_iter()
            .any(|source| super::first_test::source_text_may_hold_tests(source.as_ref()))
        && !typescript_pruned_dirs_may_hold_tests(root)
}
