//! Python repo-mode input + evidence authorities (#3554 PR A / PR B) and
//! the producer surface `PythonAdapter::analyze_repo` consumes (PR C).
//!
//! PR A builds the input structure beneath the former repo-mode limitation
//! (see `docs/LANGUAGE_ADAPTER_PREVIEW.md`): shared workspace role
//! selection, bounded discovery (#2109), and typed run status. PR B adds
//! the native evidence producer ([`evidence::build_repo_evidence`]): facts
//! built once over the selected production/test set, native Python behavior
//! items with related-test and oracle evidence, typed limitations, and the
//! public `Finding` projection over the same pass. PR C wires
//! `PythonAdapter::analyze_repo` to
//! [`select_repo_input_with_limit`] + [`build_repo_evidence`] and maps
//! [`evidence::partial_disclosure`] onto the pipeline's shared
//! `LanguageRun` partial-run channel.
//!
//! [`select_repo_input_with_limit`] composes the input modules into one
//! [`PythonRepoInput`]: the bounded selected working set partitioned by
//! role, the typed discovery counts, the run status, the effective
//! working-set limit with its cap source, the retained operator recovery
//! routes, and the test framework detected by the shared producer.

mod discovery;
mod evidence;
mod roles;
mod run_status;

use crate::analysis::language::{RepoCapFired, RepoFileAccounting, RepoLimitingStage};
#[cfg(test)]
pub(in crate::analysis::language::python) use discovery::RepoWorkingSetCapSource;
use discovery::{CapRecoveryRoute, DiscoveryCounts, discover_repo_working_set};
pub(in crate::analysis::language::python) use discovery::{
    RepoWorkingSetLimit, repo_working_set_limit,
};
pub(in crate::analysis::language::python) use evidence::{build_repo_evidence, partial_disclosure};
use roles::PythonFileRole;
use run_status::{PartialRunReason, PythonRepoRunStatus};
use std::path::{Path, PathBuf};

use super::super::detect_python_test_framework;
use super::PythonFramework;

/// The selected Python repo analysis input for one workspace.
///
/// Test and helper files are evidence sources; they never appear in
/// `production_files`, so a repo-mode producer cannot seed production
/// findings from them (#3554).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRepoInput {
    pub(in crate::analysis::language::python) status: PythonRepoRunStatus,
    /// Selected production-role files, sorted. The analysis subjects.
    pub(in crate::analysis::language::python) production_files: Vec<PathBuf>,
    /// Selected physical-test files, sorted. Evidence sources.
    pub(in crate::analysis::language::python) test_files: Vec<PathBuf>,
    /// Selected test-support helper files (`conftest.py`), sorted.
    pub(in crate::analysis::language::python) helper_files: Vec<PathBuf>,
    /// Selected files whose role is ambiguous. Retained so the partition
    /// stays exhaustive over the role taxonomy: a routed file is currently
    /// never `Unknown`, and if that changes it must be visible here rather
    /// than silently analyzed as production.
    pub(in crate::analysis::language::python) ambiguous_files: Vec<PathBuf>,
    /// Omitted non-test source paths used only for module identity.
    pub(in crate::analysis::language::python) capped_source_paths: Vec<PathBuf>,
    /// Typed working-set counts (#2109).
    pub(in crate::analysis::language::python) counts: DiscoveryCounts,
    /// The effective working-set limit and its cap source.
    pub(in crate::analysis::language::python) working_set_limit: RepoWorkingSetLimit,
    /// Operator recovery routes retained for capped runs (#2109); stable
    /// typed values any surface can render.
    pub(in crate::analysis::language::python) recovery_routes: &'static [CapRecoveryRoute],
    /// Primary test framework from the shared producer
    /// (`detect_python_test_framework`, pytest-first) at the workspace root.
    /// Doctor prints the full set via `detect_python_test_frameworks` (#7664).
    pub(in crate::analysis::language::python) test_framework: Option<PythonFramework>,
}

/// Select the Python repo analysis input with an explicit working-set limit.
///
/// The deterministic core of the repo input selection; the caller resolves
/// the limit from the shared environment override (#2109, see
/// [`repo_working_set_limit`]) before delegating here.
pub(in crate::analysis::language::python) fn select_repo_input_with_limit(
    root: &Path,
    working_set_limit: RepoWorkingSetLimit,
) -> PythonRepoInput {
    let discovery::RepoDiscovery {
        selected,
        capped_source_paths,
        counts,
    } = discover_repo_working_set(root, working_set_limit.limit);

    let mut production_files = Vec::new();
    let mut test_files = Vec::new();
    let mut helper_files = Vec::new();
    let mut ambiguous_files = Vec::new();
    for (path, role) in selected {
        match role {
            PythonFileRole::Production => production_files.push(path),
            PythonFileRole::PhysicalTest => test_files.push(path),
            PythonFileRole::InlineHelper => helper_files.push(path),
            PythonFileRole::Unknown => ambiguous_files.push(path),
            // Excluded roles never reach the selection: discovery filters
            // them out with counts.
            PythonFileRole::Generated | PythonFileRole::ExcludedEnvironment => {}
        }
    }

    // Status precedence: "no subject" is the more fundamental fact — a run
    // with no production source has nothing to analyze even when the working
    // set was also capped.
    // Status precedence: "no subject" is the more fundamental fact — a run
    // with no production source has nothing to analyze even when the working
    // set was also capped. A discovery-only selection can never be
    // `Complete`: analysis (PR B) has not run, so the honest state is
    // `Selected` (#3666 review).
    // Status precedence: incomplete discovery is the most fundamental
    // fact — an unreadable root or subtree can contain Python source
    // (production or evidence), so source absence is unestablished and
    // the run is partial before the no-source condition is even
    // evaluated (#3666 review). "No subject" is next: a run with no
    // production source has nothing to analyze even when the working set
    // was also capped. A discovery-only selection can never be
    // `Complete`: analysis (PR B) has not run, so the honest state is
    // `Selected`.
    let status = if counts.unreadable_subtrees > 0 {
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::DiscoveryIncomplete {
                unreadable: counts.unreadable_subtrees,
            },
        }
    } else if counts.discovered == 0 || production_files.is_empty() {
        PythonRepoRunStatus::NoPythonSource
    } else if counts.capped > 0 {
        PythonRepoRunStatus::Capped
    } else {
        PythonRepoRunStatus::Selected
    };

    PythonRepoInput {
        status,
        production_files,
        test_files,
        helper_files,
        ambiguous_files,
        capped_source_paths,
        counts,
        working_set_limit,
        recovery_routes: discovery::CAP_RECOVERY_ROUTES,
        test_framework: detect_python_test_framework(root),
    }
}

/// Typed file accounting for one discovery pass (#6466). Python discovery has
/// no walk cap, so the only bound that can fire is the shared working-set
/// limit at selection. Unreadable subtrees were never discovered, so the
/// total, `skipped` and `omitted` (lower bounds only) are unknown then while
/// `selected` stays exact.
pub(in crate::analysis::language::python) fn file_accounting(
    input: &PythonRepoInput,
) -> RepoFileAccounting {
    let counts = &input.counts;
    let complete = counts.unreadable_subtrees == 0;
    RepoFileAccounting {
        discovered: complete.then_some(counts.discovered),
        selected: Some(counts.selected),
        skipped: complete.then_some(counts.excluded_by_role),
        omitted: complete.then_some(counts.capped),
        first_cap_fired: (counts.capped > 0).then_some(RepoCapFired {
            name: discovery::PYTHON_REPO_FILE_LIMIT_ENV,
            stage: RepoLimitingStage::Selection,
            limit: input.working_set_limit.limit,
        }),
    }
}

#[cfg(test)]
mod tests;
