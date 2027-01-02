//! Typed doctor/preflight report for machine-readable output (`ripr doctor --json`).
//!
//! See #1771 / #1614 / #1862. The report captures the core checks (root,
//! Cargo.toml, configuration, and tool availability) as typed `DoctorCheck`
//! values. #5214 adds the environment facts the human screen reports and JSON
//! previously dropped: detected languages, unanalyzed source languages,
//! preview-language enablement gaps, effective config defaults, cache state,
//! detected test surfaces, and the Perl preview/exporter state.
//!
//! Each typed value is produced once per run and both surfaces read it, so a
//! fact cannot be present on one surface and absent from the other.
//!
//! `cli::commands::doctor` is an argv adapter only: it parses `--root` /
//! `--json`, calls into this module to evaluate the core checks and probe
//! tool availability, and prints either the JSON report or the human-prose
//! projection.
//!
//! `Path::is_dir()` is false for a missing path and for an existing file.
//! Doctor classifies those states once ([`DoctorRootPath`]) so the
//! `root_directory` evidence, skip reasons, and MissingRoot guidance cannot
//! claim an existing file does not exist (#5101).

use crate::analysis::NoDefaultBaseStep;
use crate::config::{
    CONFIG_FILE_NAME, ConfigLoadFailure, ConfigValidationMachine, RiprConfig, load_for_root_failure,
};
use crate::domain::NextActionDoctorRecovery;
use crate::domain::{
    CanonicalNextActionV1, LanguageId, LanguageStatus, NextActionCurrentness, NextActionDiffSource,
    NextActionInput, NextActionProducer, NextActionStop, current_command_platform,
    select_canonical_next_action,
};
pub(crate) use crate::output::path::command_root_display as doctor_command_root_display;
use crate::output::path::{
    absolute_command_root_display as absolute_doctor_root_display, human_path,
};
use crate::process_owner::OwnedProcess;
use crate::work_tree_route::{bare_root_work_tree_route_or_plain, require_single_line_command};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A multi-line message as one doctor line: each further non-empty line
/// follows a single space, after a full stop when the text before it ends
/// without punctuation. A doctor row is one line, and its renderer escapes a
/// raw line feed as `\u{0a}` (#20301).
fn joined_onto_one_line(message: &str) -> String {
    let mut joined = String::with_capacity(message.len());
    for line in message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if !joined.is_empty() {
            if !joined.ends_with(['.', ':', ';', ',', '!', '?']) {
                joined.push('.');
            }
            joined.push(' ');
        }
        joined.push_str(line);
    }
    joined
}

/// The shared first-commit route (#16959) bound to the doctor's checked
/// command root: the same physical-root rule as the recommendation lines, so
/// a root that cannot be spelled exactly gets no runnable command, only the
/// commit-first half.
fn doctor_unborn_first_commit_route(root: &Path) -> String {
    let bound = match root.canonicalize() {
        Ok(resolved) => doctor_command_root_display(root, &resolved),
        Err(_) => absolute_doctor_root_display(root),
    };
    match bound {
        Ok(bound) => crate::domain::unborn_first_commit_route(
            &crate::domain::unborn_first_commit_check_command(
                &crate::agent::loop_commands::shell_arg(&bound),
            ),
        ),
        Err(_) => "commit once first".to_string(),
    }
}

/// The closing line of a failing `ripr doctor` run.
///
/// It used to end `run `ripr doctor --help` for usage`. Help is not the
/// remedy for anything doctor reports: every failing check already prints its
/// own fix on its own `!` line (`rustup update stable`, an install command, a
/// config repair), so the closing line sent the reader away from the answer
/// they had just been given. The CLI path prints the same line for the same
/// state, so both read it from here rather than keeping two copies of the
/// text.
///
/// #17835: the line is built in two parts so the run's timing sits beside
/// "failed", where it reads as how long the checks took. Appended to the end
/// of the sentence it read as "its fix in 48ms". The tail names the problems
/// in words first and the `!` mark second, so it still makes sense when a
/// screen reader does not speak the mark.
const DOCTOR_FAILED_HEAD: &str = "! doctor checks failed";
const DOCTOR_FAILED_TAIL: &str = "; each problem above is on a `!` line with its fix";

/// The closing line of a failing run, with `timing` (empty, or
/// ` in 48ms (slowest: ...)`) placed after "failed".
pub(crate) fn doctor_failed_line(timing: &str) -> String {
    format!("{DOCTOR_FAILED_HEAD}{timing}{DOCTOR_FAILED_TAIL}")
}

#[cfg(test)]
pub(crate) const DOCTOR_FAILED_LINE: &str =
    "! doctor checks failed; each problem above is on a `!` line with its fix\n";

/// Name of the check doctor adds only when `ripr check` would refuse the
/// default output location (#14114). Absent on a usable root, so a healthy
/// report is unchanged.
pub(crate) const OUTPUT_LOCATION_CHECK: &str = "output_location";

/// Record a failing [`OUTPUT_LOCATION_CHECK`] when the guard `ripr check`,
/// `ripr pilot`, `explain` and `context` run before analysis refuses this
/// root (#14114): a `target` that is a regular file, or a link that dangles,
/// loops or leaves the workspace. Doctor used to pass and recommend
/// `ripr check` for a root where that command exits 2. The guard is the single
/// owner of the rule; `cache_dir_env` is the `RIPR_CACHE_DIR` value, which
/// waives it exactly as it does for `ripr check`.
#[cfg(test)]
pub(crate) fn add_output_location_check(
    report: &mut DoctorReport,
    root: &Path,
    cache_dir_env: Option<&str>,
) {
    if let Some(refusal) = output_location_refusal(root, cache_dir_env) {
        record_output_location_refusal(report, &refusal);
    }
}

/// The guard's refusal for this root's default output location, or `None`
/// when `ripr check` and `ripr pilot` would accept it (#14114).
fn output_location_refusal(root: &Path, cache_dir_env: Option<&str>) -> Option<String> {
    crate::atomic_file::ensure_default_output_contained_with(root, cache_dir_env).err()
}

/// Name of the advisory doctor adds when only `ripr pilot` would refuse:
/// `RIPR_CACHE_DIR` waives [`OUTPUT_LOCATION_CHECK`] for `ripr check`, but
/// pilot's reports still go under `target/ripr` (#9365).
pub(crate) const PILOT_OUTPUT_LOCATION_CHECK: &str = "pilot_output_location";

/// Pilot's refusal of its default report directory, or `None`.
fn pilot_location_refusal(root: &Path) -> Option<String> {
    crate::atomic_file::pilot_report_output_refusal(root).err()
}

fn record_pilot_location_refusal(report: &mut DoctorReport, refusal: &str) {
    let refusal = refusal
        .strip_prefix("refusing to write ripr output: ")
        .unwrap_or(refusal)
        .replacen(". Next step: ", "; ", 1);
    report.add_advisory_check(
        PILOT_OUTPUT_LOCATION_CHECK,
        format!("`ripr pilot` refuses its default report directory here: {refusal}"),
    );
}

fn record_output_location_refusal(report: &mut DoctorReport, refusal: &str) {
    // The human screen splits evidence into state and fix at the first
    // `; `. One guard refusal carries its recovery after `Next step:`.
    let refusal = refusal
        .strip_prefix("refusing to write ripr output: ")
        .unwrap_or(refusal)
        .replacen(". Next step: ", "; ", 1);
    report.add_check(
        OUTPUT_LOCATION_CHECK,
        DoctorStatus::Fail,
        Some(format!(
            "`ripr check` and `ripr pilot` refuse to run here: {refusal}"
        )),
    );
}

/// Evidence for a bare repository root (#15297): the repair is a checked-out
/// work tree, so no `git init` and no whole-repository route is named.
const BARE_REPOSITORY_EVIDENCE_MARK: &str = "is a bare Git repository with no work tree";

/// Marks the skipped `cargo_toml` evidence of a root that holds only source
/// ripr does not analyze, so the first-command selection reads the same fact
/// the check line printed (#17269).
const ONLY_UNANALYZED_SOURCE_MARK: &str = "it holds only source ripr does not analyze";
/// Opening of the Rust skip reason used when the config load failed. The
/// reduced-build case replaces exactly this reason, so both sites share it.
const CONFIG_UNREAD_SKIP_PREFIX: &str = "ripr.toml could not be read, and ";

fn bare_repository_evidence(root: &Path) -> String {
    format!(
        "{} {BARE_REPOSITORY_EVIDENCE_MARK}; ripr reads checked-out \
         source. {}, then pass `--root <path>`.",
        human_path(root),
        bare_root_work_tree_route_or_plain(root)
    )
}

/// Evidence for a root outside a Git work tree. It names the whole-repository
/// pilot route only when the output location lets pilot run (#14114), and
/// not for a root that holds only source ripr does not analyze, where pilot
/// has nothing to read either (#17269).
fn outside_work_tree_evidence(
    root: &Path,
    output_location_refused: bool,
    only_unanalyzed_source: bool,
) -> String {
    let state = format!(
        "not inside a Git work tree at {}; the diff-scoped commands read committed history \
         and cannot run here.",
        human_path(root)
    );
    if only_unanalyzed_source {
        format!(
            "{state} Whole-repository exploration with `ripr pilot` has nothing to read here \
             either: the root holds only source ripr does not analyze"
        )
    } else if output_location_refused {
        format!(
            "{state} Whole-repository exploration with `ripr pilot` is refused here too until \
             the output location below is fixed"
        )
    } else {
        format!(
            "{state} For whole-repository exploration without Git history, run `ripr pilot \
             --root {}`",
            crate::agent::loop_commands::shell_arg(&human_path(root))
        )
    }
}

/// First command doctor prints after the checks. Git-backed routes are only
/// recommended when the `tool_git` check actually passed (#4735). A root Git
/// refuses gets whole-repository pilot exploration instead of a command that
/// cannot run there (#4531); an unusable root (missing, or present but not a directory)
/// recommends its recovery action, which names the actual filesystem state
/// (#4606 review, #5101), because no check command can run there (#5252 item
/// 3). The lossless root spelling (#5010) still serves the routes that can
/// render one. Unusable roots are never probed for work-tree changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DoctorFirstCommand {
    /// `root_directory` failed: recommend the recovery action with `--root`
    /// guidance that distinguishes a missing path from an existing
    /// non-directory, and never probe the work tree (#4531, #5101). No
    /// check command is named: none can run here (#5252 item 3), whatever
    /// the git state, because `check` validates an explicit `--root`
    /// through `ensure_command_root` before reading any `--diff` input.
    MissingRoot,
    /// `git_repository` failed while git itself runs: whole-repository
    /// pilot exploration is the route that can run here.
    OutsideGit,
    /// `git_repository` failed because the root is a bare repository
    /// (#15297): there is no checked-out source, so neither `ripr check` nor
    /// whole-repository pilot has anything to read. Name a work tree.
    BareRepository,
    /// `git_repository` passed but `HEAD` is unborn (#5259): the repository
    /// has no commit to diff against, so every diff-scoped first command
    /// fails; name the commit-first path and keep pilot exploration.
    UnbornHead,
    /// `HEAD` resolves but no default base does (a shallow CI checkout, a
    /// default branch that is neither `main` nor `master`): a bare
    /// `ripr check` stops there, so name an explicit `--base` that resolves
    /// here, bound to the diagnosed root like every other runnable
    /// recommendation, or the repair when none does (#17363 item 10).
    NoDefaultBase,
    /// Git can read the work tree, but HEAD's metadata needs repair.
    DamagedRefs,
    /// The `config` check failed: `ripr check` loads the same `ripr.toml`
    /// and would hit the same error. Name the config correction, not a
    /// check command (#8168).
    InvalidConfig,
    /// The `config` check failed with no `ripr.toml` to correct: detection
    /// found a language this binary was built without (#20845).
    LanguageNotInBuild(LanguageId),
    /// A cargo_toml or required-runtime failure already named its `Fix:`.
    /// `ripr check` would hit the same prerequisite, so name the repairs
    /// above rather than a check command (#8168).
    FailedPrerequisites,
    /// The root holds only source in languages ripr does not analyze (a Go
    /// or Java repository, #17269). `ripr check` runs there but can only
    /// report every change as not analyzed, so no command is recommended.
    NoAnalyzableSource,
    SavedDiff,
    Worktree,
    DefaultCheck,
}

impl DoctorFirstCommand {
    pub(crate) const SAVED_DIFF_LINE: &'static str = "ripr check --diff PATH";
    pub(crate) const WORKTREE_LINE: &'static str = "ripr check";
    pub(crate) const DEFAULT_LINE: &'static str = "ripr check";
    /// `dirty_worktree` is only evaluated when git can run, so a gitless
    /// environment is not probed (and not told to run `--worktree`).
    pub(crate) fn resolve(git_can_run: bool, dirty_worktree: impl FnOnce() -> bool) -> Self {
        if !git_can_run {
            Self::SavedDiff
        } else if dirty_worktree() {
            Self::Worktree
        } else {
            Self::DefaultCheck
        }
    }

    /// `resolve` for the diagnosed report. The check states decide before any
    /// probe runs: a missing root (#4531) must not be probed for work-tree
    /// changes — the probe would print a raw git failure for a problem the
    /// checks above already name — and a root Git refuses must not be sent to
    /// `ripr check`, which cannot run there. Root usability outranks git
    /// availability: `check` validates an explicit `--root` through
    /// `ensure_command_root` before reading any `--diff` input, so a failed
    /// `root_directory` recommends recovery even on a gitless host. A git
    /// binary that cannot run still outranks the repository state (#4735),
    /// because `--diff PATH` does not need git — only a directory.
    pub(crate) fn resolve_for_report(
        report: &DoctorReport,
        dirty_worktree: impl FnOnce() -> bool,
    ) -> Self {
        let passed = |name: &str| {
            report
                .checks
                .iter()
                .any(|check| check.name == name && check.status == DoctorCheckStatus::Pass)
        };
        let failed_prerequisites = report.checks.iter().any(|check| {
            (check.name == "cargo_toml" || check.name == OUTPUT_LOCATION_CHECK)
                && check.status == DoctorCheckStatus::Fail
        }) || report
            .runtime_probes
            .iter()
            .any(|probe| probe.required && probe.status == DoctorStatus::Fail);
        if !passed("root_directory") {
            // #5010 renders the lossless root spelling for recovery, and the
            // work-tree probe stays withheld (#4531). No `--diff` route is
            // kept: it renders with the same explicit `--root`, which
            // `ensure_command_root` rejects before the diff is read.
            Self::MissingRoot
        } else if report
            .checks
            .iter()
            .any(|check| check.name == "config" && check.status == DoctorCheckStatus::Fail)
        {
            report
                .uncompiled_detected_language
                .map_or(Self::InvalidConfig, Self::LanguageNotInBuild)
        } else if report.checks.iter().any(|check| {
            check.name == OUTPUT_LOCATION_CHECK && check.status == DoctorCheckStatus::Fail
        }) {
            // #14114: every analysis command, whole-repository pilot
            // included, refuses this output location, so it outranks the
            // git-state routes that would recommend one of them.
            Self::FailedPrerequisites
        } else if !failed_prerequisites
            && report.checks.iter().any(|check| {
                check.name == "cargo_toml"
                    && check.status == DoctorCheckStatus::Skipped
                    && check
                        .evidence
                        .as_deref()
                        .is_some_and(|evidence| evidence.contains(ONLY_UNANALYZED_SOURCE_MARK))
            })
        {
            // #17269: no command analyzes this root, so the git-state routes
            // below would only recommend a command with nothing to read. The
            // git checks still print their own state.
            Self::NoAnalyzableSource
        } else if !git_tool_can_run(report) {
            // `--diff PATH` still loads the same crate and required
            // runtimes. A named cargo_toml / runtime failure outranks the
            // git-recovery command (#8168). OutsideGit stays later so an
            // empty or non-git root still gets pilot exploration.
            if failed_prerequisites {
                Self::FailedPrerequisites
            } else {
                Self::SavedDiff
            }
        } else if report.checks.iter().any(|check| {
            check.name == "git_repository"
                && check.status == DoctorCheckStatus::Fail
                && check
                    .evidence
                    .as_deref()
                    .is_some_and(|evidence| evidence.contains(BARE_REPOSITORY_EVIDENCE_MARK))
        }) {
            Self::BareRepository
        } else if !passed("git_repository") {
            Self::OutsideGit
        } else if report
            .checks
            .iter()
            .any(|check| check.name == "git_head" && check.status == DoctorCheckStatus::Fail)
        {
            Self::DamagedRefs
        } else if report
            .checks
            .iter()
            .any(|check| check.name == "git_head" && check.status == DoctorCheckStatus::Advisory)
        {
            // #5259: the work tree is real but `HEAD` is unborn, so no base
            // can resolve; the diff-scoped first commands would all fail.
            Self::UnbornHead
        } else if report.checks.iter().any(|check| {
            matches!(check.name.as_str(), "git_default_base" | "git_base")
                && check.status == DoctorCheckStatus::Advisory
        }) && !failed_prerequisites
        {
            Self::NoDefaultBase
        } else if failed_prerequisites {
            // Missing Cargo.toml and a required runtime are named on the
            // bang lines. DefaultCheck / Worktree would still print
            // `ripr check`, which hits the same failure (#8168).
            Self::FailedPrerequisites
        } else {
            Self::resolve(true, dirty_worktree)
        }
    }

    /// The runnable `ripr check` form, or `None` for the state variants,
    /// which recommend no git-backed command; `recommendation_lines_for`
    /// renders those directly.
    pub(crate) fn command_line(self) -> Option<&'static str> {
        match self {
            Self::SavedDiff => Some(Self::SAVED_DIFF_LINE),
            Self::Worktree => Some(Self::WORKTREE_LINE),
            Self::DefaultCheck => Some(Self::DEFAULT_LINE),
            // Depends on the repository; see `command_line_for_report`.
            Self::NoDefaultBase
            | Self::MissingRoot
            | Self::OutsideGit
            | Self::BareRepository
            | Self::UnbornHead
            | Self::DamagedRefs
            | Self::InvalidConfig
            | Self::LanguageNotInBuild(_)
            | Self::FailedPrerequisites
            | Self::NoAnalyzableSource => None,
        }
    }

    /// The explicit-base check for a root with no default base, or empty when
    /// the repository establishes no base to name.
    fn no_default_base_line(step: &NoDefaultBaseStep) -> String {
        use crate::agent::loop_commands::shell_arg;
        match step {
            NoDefaultBaseStep::OtherBranch { name, .. } => {
                format!("ripr check --base {}", shell_arg(name))
            }
            NoDefaultBaseStep::LastCommit => "ripr check --base HEAD~1".to_string(),
            NoDefaultBaseStep::FirstCommit => "ripr check --base HEAD --worktree".to_string(),
            NoDefaultBaseStep::ShallowClone
            | NoDefaultBaseStep::ConfiguredBase
            | NoDefaultBaseStep::Unknown => String::new(),
        }
    }

    /// The `NoDefaultBase` recommendation: the command and what it compares,
    /// or the repair to make before there is one.
    fn no_default_base_lines(self, step: &NoDefaultBaseStep, root: &Path) -> Vec<String> {
        let note = match step {
            NoDefaultBaseStep::OtherBranch { name, commits } => {
                let plural = if *commits == 1 { "" } else { "s" };
                let name = crate::terminal_text::terminal_safe_inline(name.clone());
                format!(
                    "- Base note: no usable default base here; `{name}` lacks {commits} commit{plural} of HEAD, which this compares. Pass another `--base` if the work started elsewhere."
                )
            }
            NoDefaultBaseStep::LastCommit => {
                "- Base note: there is no usable default base here; this compares the last commit, plus any uncommitted tracked edits. Pass an older commit to `--base` if this work has more than one.".to_string()
            }
            NoDefaultBaseStep::FirstCommit => format!(
                "- Base note: this branch has one commit, so there is no earlier commit to compare. Edit a tracked file (or `git add` a new one) and this command reads the uncommitted change{}.",
                self.after_first_commit_clause(root)
            ),
            NoDefaultBaseStep::ShallowClone => {
                return vec![
                    "- Recommended first command: this is a shallow clone, so fetch the base branch as the Git check above says, then rerun `ripr doctor`"
                        .to_string(),
                ];
            }
            NoDefaultBaseStep::ConfiguredBase => {
                return vec![
                    "- Recommended first command: correct `analysis.base_ref` in ripr.toml and rerun `ripr doctor`, or pass `--base`; see the Git check above"
                        .to_string(),
                ];
            }
            NoDefaultBaseStep::Unknown => {
                return vec![
                    "- Recommended first command: follow the Git check above, then rerun `ripr doctor`"
                        .to_string(),
                ];
            }
        };
        let command = self.bind_command_line(&Self::no_default_base_line(step), root);
        let mut lines = Self::recommendation_lines(command);
        lines.push(note);
        lines
    }

    /// The first-commit note's follow-up command, bound to `root` like the
    /// recommendation. Empty when the root cannot be bound, which the
    /// recommendation line already reports.
    fn after_first_commit_clause(self, root: &Path) -> String {
        let Ok(command) = self.bind_command_line("ripr check --base HEAD~1", root) else {
            return String::new();
        };
        let powershell = match crate::output::markdown::powershell_form(&command) {
            crate::output::markdown::PowershellForm::Translated(powershell) => {
                format!(" (PowerShell: `{powershell}`)")
            }
            _ => String::new(),
        };
        format!("; after committing it, run `{command}`{powershell}")
    }

    /// `command_line_for_root`, plus the `NoDefaultBase` command from the step
    /// the report recorded. Rendering never runs Git for it.
    pub(crate) fn command_line_for_report(
        self,
        report: &DoctorReport,
        root: &Path,
    ) -> Result<String, String> {
        match (self, report.no_default_base.as_ref()) {
            (Self::NoDefaultBase, Some(step)) => {
                self.bind_command_line(&Self::no_default_base_line(step), root)
            }
            _ => self.command_line_for_root(root),
        }
    }

    /// `recommendation_lines_for`, plus the `NoDefaultBase` lines from the
    /// step the report recorded.
    pub(crate) fn recommendation_lines_for_report(
        self,
        report: &DoctorReport,
        root: &Path,
    ) -> Vec<String> {
        match (self, report.no_default_base.as_ref()) {
            (Self::NoDefaultBase, Some(step)) => {
                let mut lines = self.no_default_base_lines(step, root);
                // The line explains the root a command names; these steps
                // print no command.
                let names_command = !matches!(
                    step,
                    NoDefaultBaseStep::ShallowClone
                        | NoDefaultBaseStep::ConfiguredBase
                        | NoDefaultBaseStep::Unknown
                );
                if names_command && root != Path::new(".") {
                    lines.extend(enclosed_root_line(root));
                }
                lines
            }
            _ => self.recommendation_lines_for(root),
        }
    }

    /// `command_line` for the diagnosed `root`. `ripr check` defaults to
    /// `.`, so a doctor run with `--root` from another directory must name
    /// the root, or the recommended command analyzes the caller's directory.
    /// Existing directories use filesystem resolution, matching diagnosis
    /// even when a root traverses a symlink before `..`. Unresolved paths
    /// keep an absolute, uncollapsed spelling for error-recovery guidance.
    /// Empty for the state variant; render that through
    /// `recommendation_lines_for`.
    pub(crate) fn command_line_for_root(self, root: &Path) -> Result<String, String> {
        match self.command_line() {
            Some(line) => self.bind_command_line(line, root),
            None => Ok(String::new()),
        }
    }

    fn bind_command_line(self, line: &str, root: &Path) -> Result<String, String> {
        use crate::agent::loop_commands::shell_arg;
        if line.is_empty() || root == Path::new(".") {
            return Ok(line.to_string());
        }
        // #20825: a subdirectory of a Cargo package analyzes nothing, so the
        // command names the directory that does.
        let enclosing = crate::analysis::rust_subdirectory_of_cargo_package(root);
        let root = enclosing
            .as_ref()
            .map_or(root, |found| found.analysis_root.as_path());
        let flags = line.strip_prefix("ripr check").unwrap_or_default();
        let bound = match root.canonicalize() {
            Ok(resolved) => doctor_command_root_display(root, &resolved)?,
            Err(_) => absolute_doctor_root_display(root)?,
        };
        let line = format!("ripr check --root {}{flags}", shell_arg(&bound));
        require_single_line_command(&line)?;
        Ok(line)
    }

    /// The full recommendation for `root`: the runnable variants render
    /// through the shared physical-root command line, and the #4531 state
    /// variant renders its own line.
    pub(crate) fn recommendation_lines_for(self, root: &Path) -> Vec<String> {
        match self {
            // No check command can run against a root that is not there
            // (#5252 item 3): naming `ripr check --root <missing>` prescribes
            // the same failure doctor just diagnosed. The recovery action is
            // the recommendation. The lossless-spelling machinery (#5010) is
            // untouched for the routes that can render one.
            Self::MissingRoot => {
                let guidance = DoctorRootPath::classify(root).recovery_guidance();
                let action = guidance.strip_prefix("- ").unwrap_or(guidance);
                vec![format!("- Recommended first command: {action}")]
            }
            Self::InvalidConfig => vec![
                "- Recommended first command: correct `ripr.toml` so it loads, then rerun `ripr doctor`"
                    .to_string(),
            ],
            Self::LanguageNotInBuild(language) => vec![format!(
                "- Recommended first command: use a ripr binary built with Cargo feature `{}`, then rerun `ripr doctor`",
                language.required_feature()
            )],
            Self::FailedPrerequisites => vec![
                "- Recommended first command: fix the `!` checks above, then rerun `ripr doctor`"
                    .to_string(),
            ],
            Self::NoAnalyzableSource => vec![
                "- Recommended first command: none for this root; ripr analyzes Rust, plus TypeScript/JavaScript and Python as previews, so run it in a project in one of those languages (or pass `--root` to one)"
                    .to_string(),
            ],
            Self::DamagedRefs => vec![
                "- Recommended first command: correct or restore the ref metadata and its read access using the Git check above, then rerun `ripr doctor`"
                    .to_string(),
            ],
            Self::BareRepository => vec![format!(
                "- Recommended first command: {}, then run `ripr doctor --root <path>`",
                bare_root_work_tree_route_or_plain(root)
            )],
            Self::OutsideGit if pilot_location_refusal(root).is_some() => vec![
                "- Recommended first command: fix the `ripr pilot` report location above to explore without Git history, or fix the Git check, then rerun `ripr doctor`"
                    .to_string(),
            ],
            Self::OutsideGit => {
                use crate::agent::loop_commands::shell_arg;
                // Whole-repository pilot exploration is a runnable command
                // without Git, so its root follows the same physical-root
                // rule as the git-backed recommendations (#5010): a spaced,
                // quoted, or aliased root must still analyze the diagnosed
                // directory after the paste. The translator reads bare
                // commands only, so the prose wrapper wraps each shell form,
                // never enters it.
                let bound = match root.canonicalize() {
                    Ok(resolved) => doctor_command_root_display(root, &resolved),
                    Err(_) => absolute_doctor_root_display(root),
                };
                let bash = bound.and_then(|bound| {
                    let bash = crate::domain::whole_repo_pilot_command(&shell_arg(&bound));
                    require_single_line_command(&bash).map(|()| bash)
                });
                match bash {
                    Ok(bash) => {
                        let mut lines = vec![format!(
                            "- Recommended first command: fix the Git check above, or explore \
                             the repository without Git history: `{bash}`"
                        )];
                        if let crate::output::markdown::PowershellForm::Translated(powershell) =
                            crate::output::markdown::powershell_form(&bash)
                        {
                            lines.push(format!(
                                "- Recommended first command (PowerShell): fix the Git check \
                                 above, or explore the repository without Git history: `{powershell}`"
                            ));
                        }
                        lines
                    }
                    Err(error) => Self::recommendation_lines(Err(error)),
                }
            }
            Self::UnbornHead => {
                use crate::agent::loop_commands::shell_arg;
                let analysis_root_line = enclosed_root_line(root);
                let enclosing = crate::analysis::rust_subdirectory_of_cargo_package(root);
                let root = enclosing
                    .as_ref()
                    .map_or(root, |found| found.analysis_root.as_path());
                // #5259: the diff has no base until the first commit exists,
                // so the line names the commit-first path (the same repair
                // the check-time default-base error states) and keeps
                // whole-repository pilot exploration runnable now. Its root
                // follows the same physical-root rule as the other
                // recommendations.
                let bound = match root.canonicalize() {
                    Ok(resolved) => doctor_command_root_display(root, &resolved),
                    Err(_) => absolute_doctor_root_display(root),
                };
                let bound_arg = bound.clone().ok();
                let bash = bound.and_then(|bound| {
                    let bash = crate::domain::whole_repo_pilot_command(&shell_arg(&bound));
                    require_single_line_command(&bash).map(|()| bash)
                });
                match bash {
                    Ok(bash) => {
                        // #16959: the first-commit route is the one shared
                        // with `ripr check` and `ripr pilot`.
                        let check = crate::domain::unborn_first_commit_check_command(
                            &shell_arg(bound_arg.as_deref().unwrap_or(".")),
                        );
                        let route = crate::domain::unborn_first_commit_route(&check);
                        // #9365: offer pilot only where it would run.
                        let pilot = pilot_location_refusal(root).is_none();
                        let explore = |command: &str| {
                            if pilot {
                                format!(
                                    "; or, without Git history, explore the repository: `{command}`"
                                )
                            } else {
                                String::new()
                            }
                        };
                        let mut lines = vec![format!(
                            "- Recommended first command: this repository has no commits yet, \
                             so `ripr check` has no base to diff; {route}{}",
                            explore(&bash)
                        )];
                        if let crate::output::markdown::PowershellForm::Translated(powershell) =
                            crate::output::markdown::powershell_form(&bash)
                        {
                            let ps_check = match crate::output::markdown::powershell_form(&check) {
                                crate::output::markdown::PowershellForm::Translated(ps) => ps,
                                _ => check.clone(),
                            };
                            let ps_route = crate::domain::unborn_first_commit_route(&ps_check);
                            lines.push(format!(
                                "- Recommended first command (PowerShell): this repository has \
                                 no commits yet, so `ripr check` has no base to diff; {ps_route}{}",
                                explore(&powershell)
                            ));
                        }
                        lines.extend(analysis_root_line);
                        lines
                    }
                    Err(error) => Self::recommendation_lines(Err(error)),
                }
            }
            // Without a recorded step no base is established.
            Self::NoDefaultBase => self.no_default_base_lines(&NoDefaultBaseStep::Unknown, root),
            Self::SavedDiff | Self::Worktree | Self::DefaultCheck => {
                let mut lines = Self::recommendation_lines(self.command_line_for_root(root));
                if root != Path::new(".") {
                    lines.extend(enclosed_root_line(root));
                }
                lines
            }
        }
    }

    /// Render the selected recommendation: the Bash line, then a labeled
    /// PowerShell form only when the shared translator rewrites it (a root
    /// with an apostrophe, which Bash and PowerShell escape differently).
    pub(crate) fn recommendation_lines(command: Result<String, String>) -> Vec<String> {
        let line = match command {
            Ok(line) => line,
            Err(error) => return vec![format!("- Recommended first command unavailable: {error}")],
        };
        let mut lines = vec![format!("- Recommended first command: {line}")];
        if let crate::output::markdown::PowershellForm::Translated(powershell) =
            crate::output::markdown::powershell_form(&line)
        {
            lines.push(format!(
                "- Recommended first command (PowerShell): {powershell}"
            ));
        }
        lines
    }
}

/// Fail closed: only an explicit passing `tool_git` check means git can run.
pub(crate) fn git_tool_can_run(report: &DoctorReport) -> bool {
    report
        .checks
        .iter()
        .any(|check| check.name == "tool_git" && check.status == DoctorCheckStatus::Pass)
}

/// The single source of truth for which tools doctor probes for availability.
/// Both the evaluation (which actually spawns each tool to check it) and the
/// human-readable projection (which reads the resulting checks back out of
/// the report) iterate this list, so there is exactly one place that names
/// the probed tools.
pub(crate) const DOCTOR_TOOLS: [&str; 3] = ["git", "cargo", "rustc"];

/// The subset of [`DOCTOR_TOOLS`] that only a Rust root needs. `git` is
/// required for every root because diff scoping reads Git history.
const RUST_TOOLCHAIN_TOOLS: [&str; 2] = ["cargo", "rustc"];

const MINIMUM_RUSTC_VERSION: &str = env!("CARGO_PKG_RUST_VERSION");

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct RustcVersion {
    major: u32,
    minor: u32,
    patch: u32,
}

impl std::fmt::Display for RustcVersion {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn parse_rustc_version(output: &str) -> Option<RustcVersion> {
    let version_token = output
        .trim_start()
        .strip_prefix("rustc ")?
        .split_whitespace()
        .next()?;
    let (core, suffix) = match version_token.find(['-', '+']) {
        Some(index) => (&version_token[..index], &version_token[index..]),
        None => (version_token, ""),
    };
    if !suffix.is_empty() && !valid_rustc_version_suffix(suffix) {
        return None;
    }
    let mut components = core.split('.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components.next()?.parse().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some(RustcVersion {
        major,
        minor,
        patch,
    })
}

fn valid_rustc_version_suffix(suffix: &str) -> bool {
    if suffix.is_empty() {
        return false;
    }
    let (prerelease, build, has_prerelease) = if let Some(remainder) = suffix.strip_prefix('-') {
        match remainder.split_once('+') {
            Some((prerelease, build)) => (prerelease, Some(build), true),
            None => (remainder, None, true),
        }
    } else if let Some(build) = suffix.strip_prefix('+') {
        ("", Some(build), false)
    } else {
        return false;
    };
    if prerelease.is_empty() && (has_prerelease || build.is_none())
        || (!prerelease.is_empty() && !prerelease.split('.').all(valid_prerelease_identifier))
    {
        return false;
    }
    build.is_none_or(|build| {
        !build.is_empty()
            && build
                .split('.')
                .all(|identifier| valid_semver_identifier(identifier, false))
    })
}

fn valid_prerelease_identifier(identifier: &str) -> bool {
    valid_semver_identifier(identifier, true)
        && !identifier.starts_with('-')
        && !identifier.ends_with('-')
}

fn valid_semver_identifier(identifier: &str, reject_numeric_leading_zero: bool) -> bool {
    !identifier.is_empty()
        && identifier
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
        && !(reject_numeric_leading_zero
            && identifier.len() > 1
            && identifier.starts_with('0')
            && identifier
                .chars()
                .all(|character| character.is_ascii_digit()))
}

fn minimum_rustc_version() -> Option<RustcVersion> {
    let mut components = MINIMUM_RUSTC_VERSION.split('.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components
        .next()
        .unwrap_or("0")
        .split(['-', '+'])
        .next()?
        .parse()
        .ok()?;
    Some(RustcVersion {
        major,
        minor,
        patch,
    })
}

/// Why the local `rustc` is worth a word, split from whether the check passed.
///
/// `MINIMUM_RUSTC_VERSION` is ripr's own `rust-version`: what it takes to
/// **build** or install ripr from source. The already-running ripr binary's
/// built-in static analysis does not directly run `rustc`. Configured external
/// producers have their own prerequisites; this advisory does not establish
/// their compatibility.
///
/// A version below the minimum fails the source-build prerequisite; the
/// analysis profile projects that failure as advisory. An unreadable version
/// is also not evidence that source builds work.
enum RustcVersionVerdict {
    /// Parsed and at or above ripr's build minimum.
    Current,
    /// Parsed and below ripr's build minimum, with the line to disclose.
    BelowBuildMinimum(String),
    /// Not parseable, with the failure to report.
    Unreadable(String),
}

/// The below-minimum rustc note already states what that means for the
/// running binary's analysis; the analysis-profile advisory must not say it a
/// second time (clean-install walk, 0.11).
const RUSTC_ANALYSIS_SCOPE: &str = "The already-running ripr binary's built-in static analysis does not directly run rustc; configured external producers have their own prerequisites.";

fn validate_rustc_version(output: &str) -> RustcVersionVerdict {
    let Some(minimum) = minimum_rustc_version() else {
        return RustcVersionVerdict::Unreadable(format!(
            "declared package rust-version `{MINIMUM_RUSTC_VERSION}` could not be parsed; update Cargo.toml"
        ));
    };
    let Some(version) = parse_rustc_version(output) else {
        return RustcVersionVerdict::Unreadable(format!(
            "rustc version could not be parsed from `{}`; install Rust {minimum}+",
            output.trim()
        ));
    };
    if version < minimum {
        return RustcVersionVerdict::BelowBuildMinimum(format!(
            "{}; below ripr's build minimum {minimum}. That minimum is what building or installing ripr from source requires. {RUSTC_ANALYSIS_SCOPE} Run `rustup update stable` before building ripr from source.",
            output.trim()
        ));
    }
    RustcVersionVerdict::Current
}

/// How long a tool probe may run before it is terminated (#2183 review): a
/// broken or malicious shim must not hang `ripr doctor` forever.
///
/// Residual, documented (#2183 review): the deadline terminates the spawned
/// process itself, not a whole process tree. A shim that *detaches*
/// (double-fork/setsid) work can leave that work running after the probe
/// returns. Process-group termination needs either `unsafe` (forbidden in
/// this crate) or a new dependency, and doctor returns bounded regardless —
/// so the bounded-probe contract is honored while the detached-descendant
/// case is accepted here rather than hidden.
pub(crate) const DOCTOR_TOOL_TIMEOUT: Duration = Duration::from_secs(5);

/// The top-level doctor status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DoctorStatus {
    /// All top-level checks passed.
    Pass,
    /// One or more top-level checks failed.
    Fail,
}

/// The status of one top-level doctor check.
///
/// `Skipped` marks a check that does not apply to the selected root (for
/// example the Cargo/Rust toolchain checks on a Python- or TypeScript-only
/// root). It never fails the report, and its evidence says why the check was
/// not run, so a skipped check never reads as a verified pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DoctorCheckStatus {
    /// The check ran and passed.
    Pass,
    /// The check ran and failed; the report fails in the selected profile.
    Fail,
    /// The observed capability is unavailable, but is not required by this profile.
    Advisory,
    /// The check does not apply to this root and was not run.
    Skipped,
}

/// The requested doctor capability. An installed binary can analyze a Rust
/// workspace without compiling RIPR or running the project's verification.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DoctorProfile {
    #[default]
    Analysis,
    SourceBuild,
}

impl From<DoctorStatus> for DoctorCheckStatus {
    fn from(status: DoctorStatus) -> Self {
        match status {
            DoctorStatus::Pass => Self::Pass,
            DoctorStatus::Fail => Self::Fail,
        }
    }
}

/// A single typed doctor check (root, Cargo.toml, tool availability).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorCheck {
    /// The check name (e.g. "root_directory", "cargo_toml", "tool_git").
    pub(crate) name: String,
    /// The check status.
    pub(crate) status: DoctorCheckStatus,
    /// Human-readable evidence (e.g. "Cargo.toml found at /workspace").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) evidence: Option<String>,
    /// Structured semantic validation coordinates when the `config` check fails
    /// on a typed `ConfigDiagnostic` (#2624). Omitted for structural parse
    /// failures and for non-config checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) validation: Option<ConfigValidationMachine>,
    /// How long the check's own computation took, in milliseconds
    /// (additive, #8540). Measured at the production site; `None` for
    /// skipped checks and for checks produced without a timer, so an absent
    /// value never reads as a zero measurement. Volatile: omitted from the
    /// default `--json` document (#9807); `--timings` restores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
}

/// One language the marker scan found in the selected root.
///
/// This is what the root *contains*, not what the configuration enables: the
/// enabled set is the top-level `languages` array. A language detected here with
/// `enabled: false` is the state the human screen's enablement tip exists to
/// warn about (#5214), and conflating the two would tell a consumer that a
/// `pyproject.toml` project is analyzed when `ripr check` skips it.
/// `enabled: null` means the configuration could not be loaded, so enablement
/// is unknown rather than disabled.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorDetectedLanguage {
    /// The `LanguageId` wire string for the detected language.
    pub(crate) language: String,
    /// The capability tier `ripr check` treats this language as.
    pub(crate) status: LanguageStatus,
    /// Whether the adapter for this language was compiled into this binary. A
    /// detected language whose adapter is absent cannot be enabled at all.
    pub(crate) adapter_available: bool,
    /// Whether the effective configuration enables this language, `None` when
    /// the configuration could not be loaded.
    pub(crate) enabled: Option<bool>,
    /// The shared availability state (`LanguageAvailabilityReport`, #2961):
    /// closed vocabulary such as `detected_compiled_disabled` or
    /// `detected_not_compiled`. It states whether the language is available
    /// for analysis, never that an adapter ran or that the support tier moved.
    /// `null` when the configuration could not be loaded: enablement is then
    /// unknown (`enabled: null`), and a definite state would contradict it.
    pub(crate) availability_state: Option<&'static str>,
    /// Ordered remediation steps for that state from the same report; empty
    /// when none applies.
    pub(crate) remediation: Vec<String>,
}

/// Source in a language no ripr adapter reads, counted per language.
///
/// Doctor names these so a Go or Java repository learns why `ripr check` finds
/// nothing instead of reading an empty result as "no gaps". This is a
/// non-coverage disclosure, never a finding.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorUnanalyzedLanguage {
    /// The language name the discovery walk reports.
    pub(crate) language: String,
    /// How many source files of that language the walk found.
    pub(crate) file_count: usize,
}

/// A detected preview language that `ripr check` will skip until it is enabled.
///
/// `config_entry` is what a user writes in `[languages] enabled` and is not
/// always the detected source: a JavaScript-only workspace is analyzed by the
/// `typescript` entry, so the pair differs there.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorPreviewLanguageGap {
    /// The `[languages] enabled` entry that turns on analysis.
    pub(crate) config_entry: String,
    /// The detected source language that entry analyzes.
    pub(crate) detected_language: String,
}

/// The effective configuration defaults the human screen reports.
///
/// `None` when the configuration could not be loaded at all: the field then
/// carries no default rather than an unverified one. The `config` check owns
/// the loaded/invalid state and its (redacted, RIPR-SPEC-0007) evidence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorConfigDefaults {
    /// The `ripr.toml` this configuration was read from, in the human path
    /// spelling, or `None` when the built-in defaults apply.
    pub(crate) source_path: Option<String>,
    /// The `[analysis] mode` default (`draft` when unset).
    pub(crate) analysis_mode: String,
    /// The `[lsp] seam_diagnostics` default (`true` when unset).
    pub(crate) lsp_seam_diagnostics: bool,
    /// The suppressions path the configuration points at.
    pub(crate) suppressions_path: String,
    /// Whether `[profiles.bun_ub]` is configured.
    pub(crate) bun_ub_profile_configured: bool,
    /// `[profiles.bun_ub].test_roots`, empty when the profile is absent.
    pub(crate) bun_ub_test_roots: Vec<String>,
    /// `[profiles.bun_ub].bridge_hints` in the portable display spelling,
    /// or `None` when the profile is absent. The human screen prints the
    /// same value, so automation keeps the actionable path (#5283 review).
    pub(crate) bun_ub_bridge_hints: Option<String>,
}

/// Where the seam cache lives for this root and how big it is.
///
/// `size_bytes` is `0` when the directory does not exist or cannot be read,
/// which is a legitimate state, not a failed measurement: doctor's contract is
/// that a missing cache never fails the report.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorCacheStatus {
    /// The resolved cache base directory, in the human path spelling.
    pub(crate) cache_dir: String,
    /// Whether `RIPR_CACHE_DIR` relocated the cache for this run.
    pub(crate) relocated_by_env: bool,
    /// Total bytes under the cache directory.
    pub(crate) size_bytes: u64,
    /// The size walk stopped at its entry budget, so `size_bytes` is a
    /// lower bound (#16387). Absent from the JSON document when complete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) size_partial: bool,
    /// The human display of `size_bytes` (`B`, `KB`, `MB`, or `GB`).
    pub(crate) size_display: String,
    /// Whether git ignore rules cover ripr's own artifact root
    /// (`target/ripr`) under this root (#7663). The human screen prints the
    /// same evidence; the typed field keeps `doctor --json` as complete as
    /// the human report (#8257 review).
    pub(crate) artifact_ignore: DoctorArtifactIgnore,
    /// Whether git already tracks files under the artifact root (#8276).
    /// Separate from `artifact_ignore`: an ignore rule does not untrack
    /// files committed earlier, so `git add -A` keeps refreshing them.
    pub(crate) artifact_tracking: DoctorArtifactTracking,
}

/// Whether git ignore rules cover ripr's own artifact root (`target/ripr`)
/// under the doctor root (#7663).
///
/// Standard Python `.gitignore` templates never list Rust-conventional
/// `target/`, so `git add -A` can commit ripr's reports into the user's
/// history; doctor names that before it happens. The verdict is decided by
/// `git check-ignore` (the full ignore semantics, not a line-by-line
/// reimplementation) and is fail-closed: only a positive "not ignored"
/// answer produces the warning.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DoctorArtifactIgnore {
    /// None of ripr's artifact roots (the default `target/ripr` or a
    /// relocated in-repository base) exists under the root: there is
    /// nothing to cover yet.
    NoArtifacts,
    /// Git ignore rules cover the artifact root.
    Ignored,
    /// Git positively reports the artifact root as not ignored. On a first
    /// run in a non-Cargo project the root may not exist yet; the warning
    /// wording then says ripr *will write* there (#9858). `warning` is the
    /// exact line the human screen prints.
    Unignored {
        /// The actionable warning, including the exact `.gitignore` entry.
        warning: String,
    },
    /// Coverage could not be established: the root is not a git repository,
    /// git is unavailable, or the probe hit its deadline. Doctor stays quiet
    /// rather than claiming a checked fact it could not establish.
    NotChecked,
}

/// Whether git's index tracks files under ripr's artifact roots — the
/// default `target/ripr` plus any in-repository relocated writer base
/// (`RIPR_CACHE_DIR`, `[perl].cache_dir`) (#7663 / #8276, relocated bases
/// #8751).
///
/// Orthogonal to [`DoctorArtifactIgnore`]: a repository can ignore
/// `/target/ripr/` while earlier reports stay tracked, so the reports keep
/// being refreshed by `git add -A` and diffed by `ripr check`. Fail-closed:
/// only a positive non-empty `git ls-files --cached` answer warns.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DoctorArtifactTracking {
    /// The index holds no entries under the artifact root.
    Untracked,
    /// The index holds entries under the artifact root. `warning` is the
    /// exact line the human screen prints, naming the remediation.
    Tracked {
        /// The actionable warning, including the exact untrack command.
        warning: String,
    },
    /// The index could not be read: not a git repository, git unavailable,
    /// or the probe hit its deadline or output cap. Doctor stays quiet.
    NotChecked,
}

/// The test surface detected for one language.
///
/// `framework` is the detected framework name, or `None` when no framework
/// marker was confirmed — doctor never claims a framework it cannot confirm.
/// `evidence` is the exact `<language>: …` fragment the human screen prints,
/// so a consumer reading the typed field reads the same words a user does.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorTestSurface {
    /// The detected language this surface belongs to.
    pub(crate) language: String,
    /// The detected test framework name, when one was confirmed.
    pub(crate) framework: Option<String>,
    /// The exact fragment the human screen prints for this surface.
    pub(crate) evidence: String,
}

/// Whether the configured `[perl].producer` accepts the managed argv.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DoctorPerlExporterState {
    /// Answers `--version` and accepts the managed `ripr-facts` subcommand.
    Compatible,
    /// Answers `--version` but rejects `ripr-facts`, so managed mode would fail.
    Incompatible,
    /// No candidate answered `--version`.
    NotFound,
    /// A PATH hit resolved inside the analyzed checkout and was not run
    /// (#5349): doctor does not execute code from the checkout it diagnoses
    /// unless the user sets the repo-Perl opt-in.
    Refused,
}

/// The Perl fact exporter doctor probed for.
///
/// This is a capability probe, not an end-to-end proof: only `ripr check`
/// validates an actual packet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorPerlExporter {
    pub(crate) state: DoctorPerlExporterState,
    /// The probed binary, or `None` when nothing was found on PATH.
    pub(crate) executable: Option<String>,
    /// The probed binary's first `--version` line, when one answered.
    pub(crate) version: Option<String>,
}

/// The Perl preview state for a root whose marker scan found Perl.
///
/// Every field is what the static layer can determine. Nothing here claims the
/// producer works end to end.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorPerlPreview {
    pub(crate) pm_files: usize,
    pub(crate) pl_files: usize,
    pub(crate) t_files: usize,
    /// The file-count walk stopped at its entry budget, so the counts are a
    /// lower bound (#16387). Absent from the JSON document when complete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) counts_partial: bool,
    /// Whether this binary was built with `lang-perl`.
    pub(crate) adapter_compiled: bool,
    /// The configured `[perl].producer` name, or `None` when managed mode is
    /// off.
    pub(crate) producer: Option<String>,
    /// A configured `[perl].executable` doctor refused to run because the
    /// opt-in environment variable was not set. Reported so a user can see
    /// why the configured path was not probed.
    pub(crate) ignored_configured_executable: Option<String>,
    /// Whether the canonical `perl-ripr-facts` exporter resolves on PATH. A
    /// PATH-only fact: it says nothing about compatibility (see `exporter`).
    pub(crate) canonical_exporter_on_path: bool,
    pub(crate) exporter: DoctorPerlExporter,
    /// The Perl fact packet schema this build consumes.
    pub(crate) expected_schema: String,
    /// Which of `t/` and `t2/` exist.
    pub(crate) test_roots: Vec<&'static str>,
    /// Test frameworks named by the `.t` sources, empty when none were found.
    pub(crate) frameworks: Vec<&'static str>,
    /// Perl test runners found on PATH, empty when none were found.
    pub(crate) runners: Vec<&'static str>,
    /// The exact next command for this state.
    pub(crate) next_command: String,
}

/// The result of a language runtime probe. Primary runtimes for enabled
/// languages are required; detected preview runtimes that are not enabled,
/// and optional test/package runners, remain visible but advisory.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorRuntimeProbe {
    pub(crate) language: String,
    pub(crate) tool: String,
    pub(crate) status: DoctorStatus,
    pub(crate) evidence: String,
    pub(crate) required: bool,
    pub(crate) hint: String,
    /// How long the probe took, in milliseconds (additive, #8540). Volatile:
    /// omitted from the default `--json` document (#9807); `--timings`
    /// restores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
}

/// One named segment of doctor work that is not a check or a runtime probe
/// (#8540 follow-up). The report total covers computations such as language
/// detection and the environment probe; naming their segments lets the
/// slowest attribution explain the total instead of only checks and probes
/// competing for it. Segments never change a check status or the exit code.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorSegmentTiming {
    /// The computation name, in `snake_case` after the computation it times.
    pub(crate) name: String,
    /// How long that computation took, in milliseconds, measured at its
    /// production site.
    pub(crate) elapsed_ms: u64,
}

/// Every environment fact both doctor surfaces report, computed once per run.
///
/// The human printers and the JSON document read these same values, so a fact
/// cannot be printed for a user and missing from the machine document. Nothing
/// here can change a check's status or the exit code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DoctorEnvironmentFacts {
    /// What doctor found in the selected tree, whether or not the configuration
    /// enables it.
    pub(crate) detected_languages: Vec<DoctorDetectedLanguage>,
    /// Source languages no adapter reads.
    pub(crate) unanalyzed_source_languages: Vec<DoctorUnanalyzedLanguage>,
    /// Detected preview languages `ripr check` skips until they are enabled.
    pub(crate) preview_language_gaps: Vec<DoctorPreviewLanguageGap>,
    /// The effective configuration defaults, `None` when it could not load.
    pub(crate) config_defaults: Option<DoctorConfigDefaults>,
    /// Where the seam cache is and how large it is.
    pub(crate) cache: DoctorCacheStatus,
    /// The detected test surface per language.
    pub(crate) test_surfaces: Vec<DoctorTestSurface>,
    /// The Perl preview state, `None` when no Perl project was detected.
    pub(crate) perl_preview: Option<DoctorPerlPreview>,
    /// Named segment timings measured where each computation runs
    /// (#8540 follow-up), carried here so `apply_environment` moves them
    /// onto the report both surfaces render.
    pub(crate) segments: Vec<DoctorSegmentTiming>,
}

/// The full doctor report.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DoctorReport {
    pub(crate) schema_version: &'static str,
    pub(crate) tool: &'static str,
    pub(crate) ripr_version: &'static str,
    pub(crate) ripr_build_msrv: &'static str,
    pub(crate) root: String,
    /// Which capability the top-level status evaluates.
    pub(crate) profile: DoctorProfile,
    pub(crate) status: DoctorStatus,
    pub(crate) checks: Vec<DoctorCheck>,
    pub(crate) runtime_probes: Vec<DoctorRuntimeProbe>,
    /// Enabled language wire strings from the effective config (#2072):
    /// the typed surface the generated CI consumes instead of parsing the
    /// human "Enabled languages:" line.
    pub(crate) languages: Vec<String>,
    /// The running binary and the `ripr` on PATH (additive in schema `0.2`).
    /// The command adapter fills it; core evaluation leaves it unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) binary: Option<super::doctor_binary::DoctorBinaryIdentity>,
    /// What doctor found in the selected tree, whether or not the configuration
    /// enables it (additive in schema `0.4`). Distinct from `languages`, which
    /// is what `ripr.toml` enables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) detected_languages: Vec<DoctorDetectedLanguage>,
    /// Source languages no adapter reads (additive in schema `0.4`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unanalyzed_source_languages: Vec<DoctorUnanalyzedLanguage>,
    /// Detected preview languages `ripr check` skips until they are enabled
    /// (additive in schema `0.4`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) preview_language_gaps: Vec<DoctorPreviewLanguageGap>,
    /// The effective configuration defaults (additive in schema `0.4`).
    /// `None` when the configuration could not be loaded.
    #[serde(default)]
    pub(crate) config_defaults: Option<DoctorConfigDefaults>,
    /// Where the seam cache is and how large it is (additive in schema `0.4`).
    /// The command adapter always fills it, so a released document never carries
    /// `null` here and the published schema forbids it. `None` is only the
    /// pre-adapter state of a report core evaluation produced; it serializes as
    /// an absent key rather than a null, so no caller can read "not measured" as
    /// a measurement, and a producer that stopped reporting the cache fails the
    /// contract's `required` list instead of passing it (#5214 review).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cache: Option<DoctorCacheStatus>,
    /// One or more test-surface entries per detected language (additive in
    /// schema `0.4`). Perl carries adapter, runner, and first-command status
    /// lines as additional entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) test_surfaces: Vec<DoctorTestSurface>,
    /// The Perl preview state, `None` when the marker scan found no Perl
    /// project (additive in schema `0.4`).
    #[serde(default)]
    pub(crate) perl_preview: Option<DoctorPerlPreview>,
    /// The canonical next action for a precise recovery (additive, no
    /// `schema_version` bump, #6986). Produced by
    /// [`canonical_next_action_for_doctor`], the same decision the human
    /// `- Safe next action:` line follows; omitted when the first-command
    /// state names a runnable command rather than a recovery, and for a
    /// non-analysis profile. The command adapter fills it, so core evaluation
    /// leaves it unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) canonical_next_action: Option<CanonicalNextActionV1>,
    /// How long the whole doctor run took, in milliseconds (additive,
    /// #8540). Measured by the command adapter around the same computation
    /// both surfaces render, so the human screen and the JSON document
    /// report one number. Core evaluation leaves it unset. Volatile: omitted
    /// from the default `--json` document (#9807); `--timings` restores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
    /// Named segment timings for work the total covers that is neither a
    /// check nor a runtime probe (additive, #8540 follow-up). Omitted when
    /// no segment was measured, so an un-timed report serializes exactly as
    /// before. Volatile: omitted from the default `--json` document (#9807);
    /// `--timings` restores it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) segments: Vec<DoctorSegmentTiming>,
    /// Set when the `config` check failed only because detection found a
    /// language this binary was built without, with no `ripr.toml` (#20845).
    /// The `config` check evidence carries the words; this picks the recovery.
    #[serde(skip)]
    pub(crate) uncompiled_detected_language: Option<LanguageId>,
    /// The next step when no default base exists, probed once by the command
    /// adapter for the human screen. In memory only; never serialized.
    #[serde(skip)]
    pub(crate) no_default_base: Option<NoDefaultBaseStep>,
}

impl DoctorReport {
    pub(crate) const SCHEMA_VERSION: &'static str = "0.4";

    pub(crate) fn new(root: &str) -> Self {
        Self {
            schema_version: Self::SCHEMA_VERSION,
            tool: "ripr",
            ripr_version: env!("CARGO_PKG_VERSION"),
            ripr_build_msrv: MINIMUM_RUSTC_VERSION,
            root: root.to_string(),
            profile: DoctorProfile::Analysis,
            status: DoctorStatus::Pass,
            checks: Vec::new(),
            runtime_probes: Vec::new(),
            languages: Vec::new(),
            binary: None,
            detected_languages: Vec::new(),
            unanalyzed_source_languages: Vec::new(),
            preview_language_gaps: Vec::new(),
            config_defaults: None,
            cache: None,
            test_surfaces: Vec::new(),
            perl_preview: None,
            canonical_next_action: None,
            elapsed_ms: None,
            segments: Vec::new(),
            uncompiled_detected_language: None,
            no_default_base: None,
        }
    }

    /// Attach the canonical doctor decision for the analysis profile, so the
    /// machine document carries the decision the human Safe-next-action line
    /// already follows instead of a second inference. A recovery-free state, a
    /// non-analysis profile, or a projection that cannot be built leaves the
    /// field absent. Recovery states never depend on the dirty-worktree probe,
    /// which only chooses between two runnable commands.
    pub(crate) fn attach_canonical_next_action(&mut self, root: &Path) {
        self.canonical_next_action = None;
        if self.profile != DoctorProfile::Analysis {
            return;
        }
        let first = DoctorFirstCommand::resolve_for_report(self, || false);
        if let Ok(action) = canonical_next_action_for_doctor(self, first, root) {
            self.canonical_next_action = action;
        }
    }

    /// Attach the environment facts the human screen reports, so both surfaces
    /// read one computation (#5214).
    pub(crate) fn apply_environment(&mut self, facts: DoctorEnvironmentFacts) {
        self.detected_languages = facts.detected_languages;
        self.unanalyzed_source_languages = facts.unanalyzed_source_languages;
        self.preview_language_gaps = facts.preview_language_gaps;
        self.config_defaults = facts.config_defaults;
        self.cache = Some(facts.cache);
        self.test_surfaces = facts.test_surfaces;
        self.perl_preview = facts.perl_preview;
        self.segments = facts.segments;
    }

    /// Add a typed check and update the overall status.
    pub(crate) fn add_check(&mut self, name: &str, status: DoctorStatus, evidence: Option<String>) {
        if status == DoctorStatus::Fail {
            self.status = DoctorStatus::Fail;
        }
        self.checks.push(DoctorCheck {
            name: name.to_string(),
            status: status.into(),
            evidence,
            validation: None,
            elapsed_ms: None,
        });
    }

    pub(crate) fn attach_check_validation(
        &mut self,
        name: &str,
        validation: ConfigValidationMachine,
    ) {
        if let Some(check) = self
            .checks
            .iter_mut()
            .rev()
            .find(|check| check.name == name)
        {
            check.validation = Some(validation);
        }
    }

    /// Record how long the most recently added check with `name` took.
    /// Called by the producer that timed the check's computation (#8540).
    /// A skipped check keeps no measurement: it did no work to time.
    pub(crate) fn mark_check_elapsed(&mut self, name: &str, elapsed: std::time::Duration) {
        if let Some(check) = self
            .checks
            .iter_mut()
            .rev()
            .find(|check| check.name == name && check.status != DoctorCheckStatus::Skipped)
        {
            check.elapsed_ms = Some(elapsed.as_millis() as u64);
        }
    }

    /// The slowest measured check, runtime probe, or named segment, by name
    /// and elapsed milliseconds. `None` when nothing was timed.
    pub(crate) fn slowest_measured(&self) -> Option<(String, u64)> {
        let from_checks = self
            .checks
            .iter()
            .filter_map(|check| check.elapsed_ms.map(|ms| (check.name.clone(), ms)));
        let from_probes = self
            .runtime_probes
            .iter()
            .filter_map(|probe| probe.elapsed_ms.map(|ms| (probe.tool.clone(), ms)));
        let from_segments = self
            .segments
            .iter()
            .map(|segment| (segment.name.clone(), segment.elapsed_ms));
        from_checks
            .chain(from_probes)
            .chain(from_segments)
            .max_by_key(|(_, ms)| *ms)
    }

    /// Record a check that does not apply to this root. It never changes the
    /// overall status; `evidence` must say why the check was skipped.
    pub(crate) fn add_skipped_check(&mut self, name: &str, evidence: String) {
        self.checks.push(DoctorCheck {
            name: name.to_string(),
            status: DoctorCheckStatus::Skipped,
            evidence: Some(evidence),
            validation: None,
            elapsed_ms: None,
        });
    }

    pub(crate) fn add_advisory_check(&mut self, name: &str, evidence: String) {
        self.checks.push(DoctorCheck {
            name: name.to_string(),
            status: DoctorCheckStatus::Advisory,
            evidence: Some(evidence),
            validation: None,
            elapsed_ms: None,
        });
    }

    /// Record the `.mcp.json` verdict (#10347): `pass` when the `ripr` server
    /// entry matches what `ripr init --mcp` writes, `advisory` otherwise. It
    /// never changes the overall status.
    pub(crate) fn add_mcp_config_check(&mut self, ok: bool, evidence: String) {
        self.checks.push(DoctorCheck {
            name: "mcp_config".to_string(),
            status: if ok {
                DoctorCheckStatus::Pass
            } else {
                DoctorCheckStatus::Advisory
            },
            evidence: Some(evidence),
            validation: None,
            elapsed_ms: None,
        });
    }

    /// Add a runtime probe and fail the report only when a required probe
    /// fails. Optional preview/tooling probes remain visible in JSON without
    /// turning a Rust-only or otherwise advisory setup into a false failure.
    pub(crate) fn add_runtime_probe(
        &mut self,
        language: &str,
        tool: &str,
        status: DoctorStatus,
        evidence: &str,
        required: bool,
        hint: &str,
    ) {
        if required && status == DoctorStatus::Fail {
            self.status = DoctorStatus::Fail;
        }
        self.runtime_probes.push(DoctorRuntimeProbe {
            language: language.to_string(),
            tool: tool.to_string(),
            status,
            evidence: evidence.to_string(),
            required,
            hint: hint.to_string(),
            elapsed_ms: None,
        });
    }

    /// Render the report as human-readable text.
    ///
    /// Test-only. The released human screen prints from the same typed values
    /// this report serializes, through the command adapter's printers; this
    /// renderer exists only so the report struct itself is readable in a unit
    /// test. Schema `0.4` removed the sibling `sections` text array rather than
    /// giving it a producer: it was structurally incapable of carrying
    /// information (#5214).
    #[cfg(test)]
    pub(crate) fn render_text(&self) -> String {
        let mut out = String::new();
        out.push_str("ripr doctor\n");
        out.push_str(&format!("- root: {}\n", self.root));
        out.push_str(&format!(
            "- RIPR {} (source build requires Rust {})\n",
            self.ripr_version, self.ripr_build_msrv
        ));
        for check in &self.checks {
            let icon = match check.status {
                DoctorCheckStatus::Pass => "✓",
                DoctorCheckStatus::Fail => "!",
                DoctorCheckStatus::Advisory => "~",
                DoctorCheckStatus::Skipped => "-",
            };
            if let Some(evidence) = &check.evidence {
                out.push_str(&format!("{icon} {evidence}\n"));
            } else {
                out.push_str(&format!("{icon} {}\n", check.name));
            }
        }
        match self.status {
            DoctorStatus::Pass => out.push_str("✓ doctor checks passed\n"),
            DoctorStatus::Fail => {
                out.push_str(&doctor_failed_line(""));
                out.push('\n');
            }
        }
        out
    }

    /// Render the report as JSON, including every measured timing field.
    /// This is the projection `ripr doctor --json --timings` prints (#9807):
    /// no two runs measure the same durations, so these bytes are not stable.
    pub(crate) fn render_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map_err(|error| format!("failed to serialize doctor report: {error}"))
    }

    /// Render the report as JSON without the volatile timing fields, so a
    /// machine consumer can diff or snapshot the document across runs that
    /// changed nothing (#9807). Every omitted field is one the published
    /// schema already treats as optional, so a timed document stays legal;
    /// `--timings` restores the full projection.
    pub(crate) fn render_json_stable(&self) -> Result<String, String> {
        self.without_volatile_timings().render_json()
    }

    /// A copy of the report with every volatile timing field cleared: the
    /// run total (`elapsed_ms`), the named `segments`, and each check and
    /// runtime-probe `elapsed_ms`. Clearing uses the existing
    /// `skip_serializing_if` attributes, so the stable document carries no
    /// zero-valued placeholder and key order matches the full projection.
    /// The human screen never reads this copy: it renders the original
    /// report, whose in-memory timings still drive the ` in …` suffix.
    pub(crate) fn without_volatile_timings(&self) -> Self {
        let mut report = self.clone();
        report.elapsed_ms = None;
        report.segments = Vec::new();
        for check in &mut report.checks {
            check.elapsed_ms = None;
        }
        for probe in &mut report.runtime_probes {
            probe.elapsed_ms = None;
        }
        report
    }
}

/// Result of evaluating the doctor core checks, plus the raw config load
/// result for the human-readable projection (which prints the full local
/// error to the user's own terminal — not a machine-readable output surface,
/// so it is not subject to the RIPR-SPEC-0007 redaction above).
pub(crate) struct DoctorCoreEvaluation {
    pub(crate) report: DoctorReport,
    pub(crate) config: Result<RiprConfig, String>,
    /// The `cargo_toml` locator found the manifest below the selected root
    /// (a `rust/` or `safetensors/` crate), where the shallow language scan
    /// does not look (#17341).
    pub(crate) nested_cargo_manifest: bool,
}

/// How `--root` addresses the filesystem for doctor core checks.
///
/// `Path::is_dir()` is false both when the path is missing and when it
/// exists as a non-directory. Classify once and reuse the result for the
/// `root_directory` evidence, skip reasons, and MissingRoot guidance (#5101).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DoctorRootPath {
    Directory,
    Missing,
    NotADirectory,
    Unreadable,
}

impl DoctorRootPath {
    fn classify(root: &Path) -> Self {
        match std::fs::metadata(root) {
            Ok(metadata) if metadata.is_dir() => Self::Directory,
            Ok(_) => Self::NotADirectory,
            // `metadata` follows symlinks. A dangling symlink is `NotFound`
            // after follow, but the typed name still exists on disk.
            Err(error) => match std::fs::symlink_metadata(root) {
                Ok(_) => {
                    // A dangling symlink is `NotFound` after follow. Any other
                    // follow error with a live name (PermissionDenied on the
                    // target) is unreadability, not "exists but is not a
                    // directory".
                    if error.kind() == std::io::ErrorKind::NotFound {
                        Self::NotADirectory
                    } else {
                        Self::Unreadable
                    }
                }
                Err(symlink_error) => {
                    let missing = error.kind() == std::io::ErrorKind::NotFound
                        && symlink_error.kind() == std::io::ErrorKind::NotFound;
                    if missing {
                        Self::Missing
                    } else {
                        Self::Unreadable
                    }
                }
            },
        }
    }

    fn unusable_skip_reason(self) -> Option<&'static str> {
        match self {
            Self::Directory => None,
            Self::Missing => Some("the root directory does not exist"),
            Self::NotADirectory => Some("the root is not a directory"),
            Self::Unreadable => Some("the root directory cannot be read"),
        }
    }

    fn root_directory_evidence(self, root: &Path) -> (DoctorStatus, String) {
        match self {
            Self::Directory => (
                DoctorStatus::Pass,
                format!("root directory exists at {}", human_path(root)),
            ),
            Self::Missing => (
                DoctorStatus::Fail,
                format!(
                    "root directory does not exist at {}; create the directory or pass an existing path with `--root`",
                    human_path(root)
                ),
            ),
            Self::NotADirectory => (
                DoctorStatus::Fail,
                format!(
                    "root is not a directory at {}; pass the workspace directory",
                    human_path(root)
                ),
            ),
            Self::Unreadable => (
                DoctorStatus::Fail,
                format!(
                    "cannot determine whether {} is a directory; check permissions or pass `--root` naming an accessible directory",
                    human_path(root)
                ),
            ),
        }
    }

    fn recovery_guidance(self) -> &'static str {
        match self {
            Self::NotADirectory => {
                "- The selected root exists but is not a directory; rerun with `--root <path>` \
                 naming the repository directory, not a file inside it"
            }
            Self::Unreadable => {
                "- The selected root could not be read; check permissions and rerun with \
                 `--root <path>` naming an accessible repository directory"
            }
            Self::Missing => {
                "- The selected root does not exist; rerun with `--root <path>` naming an \
                 existing repository directory"
            }
            // MissingRoot re-classifies at render time. If the path became a
            // directory after evaluation, do not claim it is absent.
            Self::Directory => "- Rerun with `--root <path>` naming the repository directory",
        }
    }
}

/// The precise doctor recovery for a first-command state, when the state is
/// one: the failing check and its exact recovery route. Runnable states and
/// the git-environment states recommend a command instead, so they bind no
/// recovery (the selector never invents one). Pure and infallible: the
/// canonical projection and the renderer's defensive fallback share it, so
/// the two can never disagree on the mapping. `root` only binds the bare
/// repository's work-tree route to that repository (#15297 review).
pub(crate) fn doctor_recovery_for_first_command(
    first: DoctorFirstCommand,
    report: &DoctorReport,
    root: &Path,
) -> Option<NextActionDoctorRecovery> {
    let (check_name, recovery_route) = match first {
        DoctorFirstCommand::MissingRoot => (
            "root_directory".to_string(),
            "fix the selected root, then rerun `ripr doctor`".to_string(),
        ),
        DoctorFirstCommand::InvalidConfig => (
            "config".to_string(),
            "correct `ripr.toml` so it loads, then rerun `ripr doctor`".to_string(),
        ),
        DoctorFirstCommand::LanguageNotInBuild(language) => (
            "config".to_string(),
            format!(
                "use a ripr binary built with Cargo feature `{}`, then rerun `ripr doctor`",
                language.required_feature()
            ),
        ),
        DoctorFirstCommand::DamagedRefs => (
            "git_head".to_string(),
            "correct or restore the ref metadata and its read access using the Git check, then rerun `ripr doctor`".to_string(),
        ),
        DoctorFirstCommand::FailedPrerequisites => {
            let failed_check = report
                .checks
                .iter()
                .find(|check| {
                    (check.name == "cargo_toml" || check.name == OUTPUT_LOCATION_CHECK)
                        && check.status == DoctorCheckStatus::Fail
                })
                .map(|check| check.name.to_string());
            let failed_runtime = || {
                report
                    .runtime_probes
                    .iter()
                    .find(|probe| probe.required && probe.status == DoctorStatus::Fail)
                    .map(|probe| probe.tool.clone())
            };
            (
                failed_check
                    .or_else(failed_runtime)
                    .unwrap_or_else(|| "prerequisites".to_string()),
                "fix the failing checks above, then rerun `ripr doctor`".to_string(),
            )
        }
        // #15297: a bare repository has no source for any command to read,
        // so the only next step is the work-tree recovery.
        DoctorFirstCommand::BareRepository => (
            "git_repository".to_string(),
            format!(
                "{}, then rerun `ripr doctor --root <path>`",
                bare_root_work_tree_route_or_plain(root)
            ),
        ),
        // #9365: outside Git the only route is pilot; where its reports are
        // refused there is no command left, so the state is a recovery. That
        // location is the smaller fix: pilot then runs without Git.
        DoctorFirstCommand::OutsideGit
            if report
                .checks
                .iter()
                .any(|check| check.name == PILOT_OUTPUT_LOCATION_CHECK) =>
        {
            (
                PILOT_OUTPUT_LOCATION_CHECK.to_string(),
                "fix the `ripr pilot` report location above to explore without Git history, or fix the Git check, then rerun `ripr doctor`"
                    .to_string(),
            )
        }
        DoctorFirstCommand::OutsideGit
        | DoctorFirstCommand::UnbornHead
        | DoctorFirstCommand::NoDefaultBase
        | DoctorFirstCommand::SavedDiff
        | DoctorFirstCommand::Worktree
        | DoctorFirstCommand::DefaultCheck
        | DoctorFirstCommand::NoAnalyzableSource => return None,
    };
    Some(NextActionDoctorRecovery {
        check_name,
        recovery_route,
    })
}

/// Project doctor's canonical action from its first-command state. `None`
/// when the state names a command to run rather than a precise recovery; the
/// check-name and recovery binding come from
/// [`doctor_recovery_for_first_command`]. Doctor reads no diff, so the bound
/// source is the fixed no-base committed mode, never a live-tree claim.
pub(crate) fn canonical_next_action_for_doctor(
    report: &DoctorReport,
    first: DoctorFirstCommand,
    root: &Path,
) -> Result<Option<CanonicalNextActionV1>, String> {
    let Some(recovery) = doctor_recovery_for_first_command(first, report, root) else {
        return Ok(None);
    };
    let root_display = absolute_doctor_root_display(root)?;
    let input = NextActionInput {
        producer: NextActionProducer::Doctor,
        root: root_display,
        diff_source: NextActionDiffSource::Committed {
            base: None,
            head: None,
        },
        item_id: recovery.check_name.clone(),
        check_item: None,
        card_item: None,
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts: Vec::new(),
        currentness: NextActionCurrentness {
            head_expected: None,
            head_observed: None,
            config_expected: None,
            config_observed: None,
        },
        offered_command: None,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: current_command_platform(),
        limitation: None,
        limitation_route: None,
        detail_route: recovery.recovery_route.clone(),
        transition_from: "doctor_check_failed".to_string(),
        transition_to: None,
        restart_route: "ripr doctor".to_string(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: Some(recovery),
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    };
    select_canonical_next_action(&input).map(Some)
}

/// The safe-next-action line for a root with no source ripr analyzes
/// (#17269): there is no first command to run, so the run-first line would
/// contradict the recommendation below it.
pub(crate) const SAFE_NEXT_ACTION_NO_ANALYZABLE_SOURCE_LINE: &str = "- Safe next action: none at this root; it holds no source ripr analyzes (see the recommendation below)";

/// The safe-next-action line when no default base exists and there is no
/// command to run until the base is repaired.
pub(crate) const SAFE_NEXT_ACTION_REPAIR_BASE_LINE: &str =
    "- Safe next action: repair the comparison base first (see the recommendation below)";

/// The `- Safe next action:` line when the first command is runnable.
pub(crate) const SAFE_NEXT_ACTION_RUN_FIRST_LINE: &str = "- Safe next action: run the recommended first command below; it produces the evidence the packet is composed from";

/// The `- Safe next action:` line for a precise doctor recovery, or `None`
/// when a runnable first command follows. The canonical decision picks the
/// line family: a doctor-recovery stop renders that check's recovery prose.
/// A projection that cannot be built (a producer bug, never a doctor state)
/// falls back to the shared recovery mapping, which renders the same family
/// the projection would, so the render stays total.
pub(crate) fn safe_next_action_recovery_line(
    report: &DoctorReport,
    first: DoctorFirstCommand,
    root: &Path,
) -> Option<&'static str> {
    let check_name = match canonical_next_action_for_doctor(report, first, root) {
        Ok(Some(action)) => match action.stop() {
            Some(NextActionStop::DoctorRecovery { check_name, .. }) => check_name.clone(),
            _ => return None,
        },
        Ok(None) => return None,
        Err(_) => doctor_recovery_for_first_command(first, report, root)?.check_name,
    };
    Some(match check_name.as_str() {
        PILOT_OUTPUT_LOCATION_CHECK => {
            "- Safe next action: fix the `ripr pilot` report location (see below) to explore without Git history, or fix the Git check"
        }
        "root_directory" => {
            "- Safe next action: fix the selected root first (see below); no check command can run until it exists"
        }
        "config" if report.uncompiled_detected_language.is_some() => {
            "- Safe next action: follow the `! Config` fix above; no check command can run at this root until then"
        }
        "config" => {
            "- Safe next action: correct `ripr.toml` so it loads; no check command can run until it does"
        }
        _ => {
            "- Safe next action: fix the `!` checks above; no check command can run until they pass"
        }
    })
}

/// Why a root-dependent check is skipped, or `None` for a usable directory.
/// Shares the typed classification so human lines agree with `root_directory`.
pub(crate) fn root_unusable_skip_reason(root: &Path) -> Option<&'static str> {
    DoctorRootPath::classify(root).unusable_skip_reason()
}

/// Evaluate the doctor core checks (root, Cargo.toml, config, tool
/// availability) and return just the typed report.
#[cfg(test)]
pub(crate) fn evaluate_doctor_core(root: &Path, detected: &[LanguageId]) -> DoctorReport {
    evaluate_doctor_core_with_config(root, detected).report
}

/// Whether the Rust toolchain checks (`Cargo.toml`, `cargo`, `rustc`) apply
/// to a doctor root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RustToolchainScope {
    /// Rust is in scope: a missing `Cargo.toml` or toolchain fails doctor.
    Required,
    /// Rust is not in scope for this root; the checks are reported as
    /// skipped with this reason instead of failing.
    NotInScope(String),
}

/// Decide whether the Rust toolchain checks apply to a root.
///
/// `detected` is doctor's shallow marker scan of the root (`Cargo.toml` or
/// `.rs` files at that root mark Rust). `cargo_manifest_found` is the
/// cargo-only locator result (selected-root, git-bounded ancestor, or nested
/// `Cargo.toml`). `config` is the effective configuration, whose enabled set
/// already includes Python auto-enablement from `config::load_for_root`. The
/// rule stays fail-closed for Rust:
///
/// - an unloadable config falls back to detection (#16957): Rust stays
///   required when Rust is detected, a manifest is found, or nothing is
///   detected; a root detected only as another language puts Rust out of
///   scope, so the config failure is the first problem reported;
/// - Rust absent from the effective enabled set puts it out of scope;
/// - detected Rust markers keep the checks required, so a Rust root without
///   `Cargo.toml` still fails;
/// - a nested or ancestor Cargo.toml found by the locator also keeps the
///   checks required, so a polyglot git root with `package.json` and
///   `rust/Cargo.toml` does not skip `cargo_toml` (#7506);
/// - otherwise Rust is enabled only by default or by an explicit list that
///   also names another language. When another language is detected or
///   enabled, the root is that language's project and Rust is out of scope;
///   with no other language at all (an empty or wrong root) the checks stay
///   required, so the missing `Cargo.toml` is still reported as a failure.
///
/// `enabled = ["rust", "<language>"]` is what doctor's own enablement tip
/// and the preview docs tell users to write, so an explicit `rust` entry
/// alone cannot mean the root is a Rust project. Nested-manifest discovery
/// stays on the cargo locator; it is not folded into `detect_languages`.
pub(crate) fn rust_toolchain_scope(
    config: &Result<RiprConfig, String>,
    detected: &[LanguageId],
    cargo_manifest_found: bool,
) -> RustToolchainScope {
    let Ok(config) = config else {
        // #16957: the config could not be read, so enablement is unknown, but
        // detection still speaks. Markers for another language with no Rust
        // marker and no Cargo.toml mean the root is that language's project;
        // demanding `cargo init` there would bury the config error. With
        // nothing detected, or Rust detected, nothing proves Rust out of scope.
        if cargo_manifest_found || detected.is_empty() || detected.contains(&LanguageId::Rust) {
            return RustToolchainScope::Required;
        }
        let names: Vec<&str> = detected.iter().map(|language| language.as_str()).collect();
        return RustToolchainScope::NotInScope(format!(
            "{CONFIG_UNREAD_SKIP_PREFIX}Rust is not detected at this root (no Cargo.toml or .rs files); detected: {}",
            names.join(", ")
        ));
    };
    let enabled = config.languages().enabled();
    if !enabled.contains(&LanguageId::Rust) {
        return RustToolchainScope::NotInScope("Rust is not enabled in [languages]".to_string());
    }
    if detected.contains(&LanguageId::Rust) || cargo_manifest_found {
        return RustToolchainScope::Required;
    }
    let mut others: Vec<&'static str> = Vec::new();
    for language in detected.iter().chain(enabled) {
        // The `typescript` entry enables a detected JavaScript project; it is
        // not a second language in scope (#17787).
        let covered_javascript = *language == LanguageId::TypeScript
            && others.contains(&LanguageId::JavaScript.as_str());
        if *language != LanguageId::Rust
            && !covered_javascript
            && !others.contains(&language.as_str())
        {
            others.push(language.as_str());
        }
    }
    if others.is_empty() {
        return RustToolchainScope::Required;
    }
    RustToolchainScope::NotInScope(format!(
        "Rust not detected at this root (no Cargo.toml or .rs files); in scope: {}",
        others.join(", ")
    ))
}

/// A root with no `Cargo.toml`, no detected language and only source in
/// languages ripr does not analyze (a Go or Java repository) is not a Rust
/// project. Demanding `cargo init` there, and saying no check can run, is
/// false: `ripr check` runs and reports that source as not analyzed (#17269).
/// The walk runs only on that narrow path, so other roots pay nothing. A
/// `ripr.toml` whose `[languages] enabled` names Rust is the user's stated
/// intent, so the Cargo requirement stays.
fn only_unanalyzed_source_scope(
    root: &Path,
    config: &Result<RiprConfig, String>,
    detected: &[LanguageId],
    cargo_manifest_found: bool,
    scope: RustToolchainScope,
) -> RustToolchainScope {
    if scope != RustToolchainScope::Required || cargo_manifest_found || !detected.is_empty() {
        return scope;
    }
    if config.as_ref().is_ok_and(|config| {
        config.languages_enabled_explicit
            && config.languages().enabled().contains(&LanguageId::Rust)
    }) {
        return scope;
    }
    // Language detection reads shallow markers; a Rust or preview-language
    // file deeper in the tree is still analyzed, so it keeps the scope.
    if crate::analysis::workspace_has_rust_source(root)
        || !crate::analysis::workspace_preview_language_files(root).is_empty()
    {
        return scope;
    }
    let unanalyzed = crate::analysis::workspace_unanalyzed_source_languages(root);
    if unanalyzed.is_empty() {
        return scope;
    }
    let found = unanalyzed
        .iter()
        .map(|(language, count)| format!("{language} ({count} file(s))"))
        .collect::<Vec<_>>()
        .join(", ");
    RustToolchainScope::NotInScope(format!(
        "Rust not detected at this root (no Cargo.toml or .rs files); {ONLY_UNANALYZED_SOURCE_MARK}: {found}"
    ))
}

/// Whether `root` is inside a Git work tree, or `None` when the probe could
/// not run at all.
///
/// A probe that never ran may not assert that a directory is not a
/// repository: git missing from `PATH`, or a spawn that times out, is a
/// different state from git running and reporting no work tree, and only the
/// second one has a repair the user can act on. `rev-parse` exiting nonzero
/// is git answering, so that arm reports `false` rather than the unknown.
/// Shared with `init`, whose non-repo warning needs the same three-way
/// verdict (#5252 item 7).
pub(crate) enum WorkTreeProbe {
    Inside,
    Outside,
    /// Git refused the repository for its owner (#4530); carries the repair.
    Refused(String),
    /// A bare repository: it is a repository, but has no checked-out source,
    /// so its next action is a work tree, not `git init` (#15297).
    Bare,
    /// `git` is not on `PATH`: a different repair from a directory that is
    /// not a repository (install Git, not `git init`) (#15297).
    GitMissing,
}

pub(crate) fn work_tree_probe(root: &Path) -> Option<WorkTreeProbe> {
    let output = match crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--is-inside-work-tree"],
        Some(DOCTOR_TOOL_TIMEOUT),
    ) {
        Ok(output) => output,
        Err(error) if crate::git::is_git_not_found_on_path(&error.to_string()) => {
            return Some(WorkTreeProbe::GitMissing);
        }
        Err(_) => return None,
    };
    if !output.status.success() {
        return Some(
            crate::git::dubious_ownership_message(root, &output.stderr, "")
                .map_or(WorkTreeProbe::Outside, WorkTreeProbe::Refused),
        );
    }
    if String::from_utf8_lossy(&output.stdout).trim() == "true" {
        return Some(WorkTreeProbe::Inside);
    }
    // `--is-inside-work-tree` prints `false` for a bare repository and for
    // the inside of a `.git` directory; only the bare answer changes the
    // repair, so any other reply stays `Outside`.
    let bare = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--is-bare-repository"],
        Some(DOCTOR_TOOL_TIMEOUT),
    )
    .ok()
    .is_some_and(|output| {
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
    });
    Some(if bare {
        WorkTreeProbe::Bare
    } else {
        WorkTreeProbe::Outside
    })
}

/// Evaluate the doctor core checks and also return the raw config load
/// result, so the human-readable projection can print full local detail
/// without going through the redacted JSON evidence. `detected` is the
/// caller's shallow marker scan of the root; [`rust_toolchain_scope`] also
/// consults the cargo-only locator so a nested `Cargo.toml` keeps the
/// toolchain checks required (#7506).
#[cfg(test)]
pub(crate) fn evaluate_doctor_core_with_config(
    root: &Path,
    detected: &[LanguageId],
) -> DoctorCoreEvaluation {
    evaluate_doctor_core_with_config_for_profile(root, detected, DoctorProfile::Analysis)
}

#[cfg(test)]
pub(crate) fn evaluate_doctor_core_with_config_for_profile(
    root: &Path,
    detected: &[LanguageId],
    profile: DoctorProfile,
) -> DoctorCoreEvaluation {
    evaluate_doctor_core_for_detection(root, detected, false, profile)
}

/// [`evaluate_doctor_core_with_config_for_profile`] for a marker scan that may
/// have stopped at its entry budget: `detection_partial` keeps a missing
/// `Cargo.toml` from being reported as a Rust requirement the scan could not
/// establish (#17168 review).
pub(crate) fn evaluate_doctor_core_for_detection(
    root: &Path,
    detected: &[LanguageId],
    detection_partial: bool,
    profile: DoctorProfile,
) -> DoctorCoreEvaluation {
    evaluate_doctor_core_with_probe_for_detection(
        root,
        detected,
        detection_partial,
        profile,
        |tool, root| doctor_tool_check_for_root(tool, root, profile),
    )
}

/// The Rust scope after accounting for a marker scan that stopped at its
/// entry budget. A `Required` verdict that rests only on the absence of
/// other-language markers is not established when the scan was partial: no
/// Cargo manifest was found anywhere and no Rust marker was seen, so "run
/// `cargo init`" would be advice the evidence does not support (for example
/// a large Perl checkout whose `.pm` files exhausted the budget). Positive
/// Rust evidence keeps `Required` (#17168 review).
pub(crate) fn rust_scope_after_partial_detection(
    scope: RustToolchainScope,
    detection_partial: bool,
    detected: &[LanguageId],
    cargo_manifest_found: bool,
) -> RustToolchainScope {
    if detection_partial
        && scope == RustToolchainScope::Required
        && !cargo_manifest_found
        && !detected.contains(&LanguageId::Rust)
    {
        return RustToolchainScope::NotInScope(
            "Rust is not established at this root: no Cargo.toml was found and language detection stopped at its entry budget before finding Rust markers; pass `--root <dir>` for a crate or configure `[languages] enabled` in ripr.toml".to_string(),
        );
    }
    scope
}

#[cfg(test)]
fn evaluate_doctor_core_with_probe(
    root: &Path,
    detected: &[LanguageId],
    probe_tool: impl FnMut(&str, &Path) -> (DoctorStatus, String),
) -> DoctorCoreEvaluation {
    evaluate_doctor_core_with_probe_for_profile(root, detected, DoctorProfile::Analysis, probe_tool)
}

/// Directories a nested Cargo.toml walk never enters. These are never a
/// project root; walking them would credit `target/` scratch with a false
/// manifest or stall doctor on a diagnostic command.
const NESTED_CARGO_TOML_SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".direnv",
    ".venv",
    "vendor",
    "fixtures",
    ".ripr",
];
const NESTED_CARGO_TOML_MAX_DEPTH: usize = 8;
/// Cap on directories visited during the nested walk so doctor cannot stall
/// from `$HOME` or a large tree that has no Cargo.toml.
const NESTED_CARGO_TOML_MAX_DIRS: usize = 512;

/// Why the recommended command names another root than the selected one
/// (#20825), and which `ripr.toml` that command leaves behind.
fn enclosed_root_line(root: &Path) -> Option<String> {
    let found = crate::analysis::rust_subdirectory_of_cargo_package(root)?;
    let mut line = format!(
        "- Analysis root: the selected root is inside the {} at {}, so the command names \
         the root that analyzes it",
        found.noun(),
        human_path(&found.package_root)
    );
    let selected = std::fs::canonicalize(root).ok()?.join(CONFIG_FILE_NAME);
    if selected.is_file() {
        line.push_str(&format!(
            "; that command does not load {}, so move its settings to {}",
            human_path(&selected),
            human_path(&found.analysis_root.join(CONFIG_FILE_NAME))
        ));
    }
    // The checks above (base, config, cache) describe the selected root, not
    // the one the command runs at.
    line.push_str(&format!(
        ". The checks in this report describe the selected root; `ripr doctor --root {}` checks the root that command runs at",
        crate::agent::loop_commands::shell_arg(&human_path(&found.analysis_root))
    ));
    Some(line)
}

/// Where doctor found a Cargo.toml for the `cargo_toml` check (#7466).
enum CargoTomlFound {
    AtSelectedRoot(PathBuf),
    /// Ancestor of the selected root, bounded by `.git`, preferring
    /// `[workspace]` the way `resolve_project_root` prefers a workspace
    /// manifest when walking up.
    Ancestor {
        manifest: PathBuf,
        workspace: bool,
    },
    /// Nested under the selected root. Prefers a `[workspace]` manifest over
    /// a package-only one; check's `resolve_project_root` does not walk down,
    /// so this arm is doctor-only.
    Nested {
        manifest: PathBuf,
        workspace: bool,
    },
}

fn manifest_declares_workspace(manifest: &Path) -> bool {
    crate::bounded_input::read_metadata_toml(manifest)
        .ok()
        .is_some_and(|text| text_declares_workspace(&text))
}

fn text_declares_workspace(text: &str) -> bool {
    toml::from_str::<toml::Value>(text)
        .is_ok_and(|document| document.get("workspace").is_some_and(toml::Value::is_table))
}

/// Whether a nested manifest builds no crate root that `ripr check` analyzes
/// as changed production code (#17341). A cargo-fuzz harness is the case
/// that motivated it: `cargo fuzz init` writes a standalone `[workspace]`
/// into `fuzz/Cargo.toml`, so the nested walk ranked it as the shallowest
/// workspace and credited it over the crate it fuzzes, while check treats
/// its `fuzz/fuzz_targets` roots as test-like surface (#11293).
///
/// The judgment is check's own: the manifest's crate roots (the Cargo layout
/// `src/lib.rs` and `src/main.rs`, plus every declared target `path`) that
/// exist on disk, classified by the source-role authority the diff loop seeds
/// probes from (`seeds_diff_probes`). A manifest with no such root on disk
/// (a virtual workspace, an unreadable manifest) is not judged here and keeps
/// its ordinary rank.
fn manifest_builds_no_check_subject(root: &Path, manifest: &Path, text: &str) -> bool {
    let Some(manifest_dir) = manifest.parent() else {
        return false;
    };
    let Ok(relative_dir) = manifest_dir.strip_prefix(root) else {
        return false;
    };
    let mut crate_roots: Vec<PathBuf> = ["src/lib.rs", "src/main.rs"]
        .into_iter()
        .map(PathBuf::from)
        .chain(crate::analysis::declared_crate_root_paths_from_manifest(
            text,
            manifest_dir,
        ))
        .chain(auto_discovered_bin_roots(manifest_dir, text))
        .filter(|crate_root| manifest_dir.join(crate_root).is_file())
        .map(|crate_root| relative_dir.join(crate_root))
        .collect();
    crate_roots.sort();
    crate_roots.dedup();
    if crate_roots.is_empty() {
        return false;
    }
    let context =
        crate::analysis::context_for_files(root, crate_roots.iter().map(PathBuf::as_path));
    !crate_roots
        .iter()
        .any(|crate_root| crate::analysis::seeds_diff_probes(crate_root, &context))
}

/// Cargo also builds binaries it auto-discovers under `src/bin` (`*.rs` and
/// `*/main.rs`) unless `[package] autobins = false`. The manifest's explicit
/// `path` entries miss them, so without this a package whose only production
/// code is an auto-discovered binary would be demoted as having no check
/// subject. An unreadable `src/bin` yields nothing here; the other roots still
/// decide, and an empty root list never demotes.
fn auto_discovered_bin_roots(manifest_dir: &Path, text: &str) -> Vec<PathBuf> {
    let autobins_off = toml::from_str::<toml::Value>(text).ok().and_then(|value| {
        value
            .get("package")
            .and_then(|package| package.get("autobins"))
            .and_then(toml::Value::as_bool)
    }) == Some(false);
    if autobins_off {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(manifest_dir.join("src/bin")) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = entry.path();
        if path.is_dir() {
            roots.push(Path::new("src/bin").join(&name).join("main.rs"));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            roots.push(Path::new("src/bin").join(&name));
        }
    }
    roots
}

/// Locate the Cargo.toml the `cargo_toml` check should credit.
///
/// `resolve_project_root` is not this check: it walks up and can return a git
/// top level or a JS/Python workspace marker that is not a Cargo.toml. Doctor
/// keeps the selected-root `exists()` test, then the cargo-relevant ancestor
/// walk (bounded by `.git`), then a breadth-first nested walk (depth 8, 512
/// directories, skip list) for `rust/`-style git-root layouts. It does not
/// rebind doctor's `--root` (#7468).
fn locate_cargo_toml(root: &Path) -> Option<CargoTomlFound> {
    let at_root = root.join("Cargo.toml");
    if at_root.exists() {
        return Some(CargoTomlFound::AtSelectedRoot(at_root));
    }
    ancestor_cargo_toml(root).or_else(|| nested_cargo_toml(root))
}

fn git_top_level(start: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(start).ok()?;
    start
        .ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .map(Path::to_path_buf)
}

fn ancestor_cargo_toml(root: &Path) -> Option<CargoTomlFound> {
    let bound = git_top_level(root)?;
    let start = std::fs::canonicalize(root).ok()?;
    let mut package: Option<PathBuf> = None;
    for ancestor in start.ancestors() {
        if ancestor != start.as_path() {
            let manifest = ancestor.join("Cargo.toml");
            if manifest.is_file() {
                if manifest_declares_workspace(&manifest) {
                    return Some(CargoTomlFound::Ancestor {
                        manifest,
                        workspace: true,
                    });
                }
                if package.is_none() {
                    package = Some(manifest);
                }
            }
        }
        if ancestor == bound.as_path() {
            break;
        }
    }
    package.map(|manifest| CargoTomlFound::Ancestor {
        manifest,
        workspace: false,
    })
}

fn nested_cargo_toml(root: &Path) -> Option<CargoTomlFound> {
    let mut workspaces = Vec::new();
    let mut packages = Vec::new();
    let mut non_subject = Vec::new();
    collect_nested_cargo_tomls(root, &mut workspaces, &mut packages, &mut non_subject);
    pick_shallowest_manifest(root, workspaces)
        .map(|manifest| CargoTomlFound::Nested {
            manifest,
            workspace: true,
        })
        .or_else(|| {
            pick_shallowest_manifest(root, packages).map(|manifest| CargoTomlFound::Nested {
                manifest,
                workspace: false,
            })
        })
        // A tree whose only manifests build no check subject (a lone fuzz
        // harness) still holds Rust a Cargo build reads; credit it last
        // rather than report no Cargo.toml.
        .or_else(|| {
            pick_shallowest_manifest(root, non_subject).map(|manifest| {
                let workspace = manifest_declares_workspace(&manifest);
                CargoTomlFound::Nested {
                    manifest,
                    workspace,
                }
            })
        })
}

fn pick_shallowest_manifest(root: &Path, mut manifests: Vec<PathBuf>) -> Option<PathBuf> {
    manifests.sort_by(|left, right| {
        nested_manifest_depth(root, left)
            .cmp(&nested_manifest_depth(root, right))
            .then_with(|| left.cmp(right))
    });
    manifests.into_iter().next()
}

fn nested_manifest_depth(root: &Path, manifest: &Path) -> usize {
    manifest
        .strip_prefix(root)
        .map(|relative| relative.components().count())
        .unwrap_or(usize::MAX)
}

fn collect_nested_cargo_tomls(
    root: &Path,
    workspaces: &mut Vec<PathBuf>,
    packages: &mut Vec<PathBuf>,
    non_subject: &mut Vec<PathBuf>,
) {
    let mut current = vec![root.to_path_buf()];
    let mut depth = 0;
    let mut dirs_visited = 0;
    while depth < NESTED_CARGO_TOML_MAX_DEPTH && !current.is_empty() {
        let mut next = Vec::new();
        for dir in current {
            if dirs_visited >= NESTED_CARGO_TOML_MAX_DIRS {
                break;
            }
            dirs_visited += 1;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            // `read_dir` order is filesystem-defined (hash order on ext4,
            // creation order on tmpfs). Sort each level by name so which
            // directories fit under the cap, and so which manifests are
            // seen, is a function of the tree, not of how it was written
            // (#14230).
            let mut entries: Vec<std::fs::DirEntry> = entries.flatten().collect();
            entries.sort_by_cached_key(std::fs::DirEntry::file_name);
            for entry in entries {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                // Skip every symlink: directory links can hang (#4457) or
                // credit a tree outside the selected root, and a file link
                // named Cargo.toml has the same outside-tree risk. Fail-closed.
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("");
                    if NESTED_CARGO_TOML_SKIP_DIRS.contains(&name) {
                        continue;
                    }
                    next.push(path);
                    continue;
                }
                if file_type.is_file() && path.file_name().is_some_and(|name| name == "Cargo.toml")
                {
                    let text = crate::bounded_input::read_metadata_toml(&path).ok();
                    if text
                        .as_deref()
                        .is_some_and(|text| manifest_builds_no_check_subject(root, &path, text))
                    {
                        // Such a manifest never stops the walk: the crate a
                        // fuzz harness fuzzes may sit at this depth or deeper.
                        non_subject.push(path);
                    } else if text.as_deref().is_some_and(text_declares_workspace) {
                        workspaces.push(path);
                    } else {
                        packages.push(path);
                    }
                }
            }
        }
        // A workspace at this depth beats any deeper workspace; finish the
        // level for path-stable sibling pick, then stop.
        if !workspaces.is_empty() {
            return;
        }
        current = next;
        depth += 1;
    }
}

fn path_under_root(root: &Path, path: &Path) -> PathBuf {
    let Ok(root) = std::fs::canonicalize(root) else {
        return path.to_path_buf();
    };
    let Ok(path) = std::fs::canonicalize(path) else {
        return path.to_path_buf();
    };
    path.strip_prefix(&root)
        .map(Path::to_path_buf)
        .unwrap_or(path)
}

/// The located manifest's path, whichever way doctor found it.
fn cargo_toml_manifest(found: &CargoTomlFound) -> &Path {
    match found {
        CargoTomlFound::AtSelectedRoot(manifest)
        | CargoTomlFound::Ancestor { manifest, .. }
        | CargoTomlFound::Nested { manifest, .. } => manifest,
    }
}

/// Fail evidence for a located Cargo.toml that cannot be read or is not valid
/// TOML (#17036), or `None` when it parses. Reads through the same bounded
/// metadata reader as the workspace probe.
fn cargo_toml_parse_failure(root: &Path, found: &CargoTomlFound) -> Option<String> {
    let manifest = cargo_toml_manifest(found);
    // The same "found at ... via ... root" wording the passing check uses.
    let found_at = cargo_toml_evidence(root, found);
    let contents = match crate::bounded_input::read_metadata_toml(manifest) {
        Ok(contents) => contents,
        Err(error) => {
            return Some(format!(
                "{found_at} but it could not be read: {error}; make it a readable UTF-8 file (check permissions, encoding and size), then run `ripr doctor` again"
            ));
        }
    };
    let error = toml::from_str::<toml::Value>(&contents).err()?;
    let cause = error.message().trim().replace('\n', " ");
    let line = error.span().map(|span| {
        contents
            .bytes()
            .take(span.start)
            .filter(|byte| *byte == b'\n')
            .count()
            + 1
    });
    // Bound to the located manifest: from the selected root, a bare
    // `cargo metadata` does not look down into a nested manifest. The path is
    // made absolute like every other printed command root, so it still names
    // this manifest when pasted from another directory.
    let metadata = format!(
        "cargo metadata --no-deps --manifest-path {}",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
            &manifest.to_string_lossy()
        ))
    );
    let (location, target) = match line {
        Some(line) => (format!(" (line {line})"), "at that line"),
        None => (String::new(), "in that file"),
    };
    Some(format!(
        "{found_at} but it is not valid TOML{location}: {cause}; correct the TOML {target} (run `{metadata}` for Cargo's own error), then run `ripr doctor` again"
    ))
}

fn cargo_toml_evidence(root: &Path, found: &CargoTomlFound) -> String {
    match found {
        CargoTomlFound::AtSelectedRoot(manifest) => {
            format!("Cargo.toml found at {}", human_path(manifest))
        }
        CargoTomlFound::Ancestor {
            manifest,
            workspace,
        }
        | CargoTomlFound::Nested {
            manifest,
            workspace,
        } => {
            let kind = if *workspace { "workspace" } else { "package" };
            let project = manifest.parent().unwrap_or(root);
            format!(
                "Cargo.toml found at {} via {kind} root {}",
                human_path(&path_under_root(root, manifest)),
                human_path(&path_under_root(root, project))
            )
        }
    }
}

#[cfg(test)]
fn evaluate_doctor_core_with_probe_for_profile(
    root: &Path,
    detected: &[LanguageId],
    profile: DoctorProfile,
    probe_tool: impl FnMut(&str, &Path) -> (DoctorStatus, String),
) -> DoctorCoreEvaluation {
    evaluate_doctor_core_with_probe_for_detection(root, detected, false, profile, probe_tool)
}

fn evaluate_doctor_core_with_probe_for_detection(
    root: &Path,
    detected: &[LanguageId],
    detection_partial: bool,
    profile: DoctorProfile,
    mut probe_tool: impl FnMut(&str, &Path) -> (DoctorStatus, String),
) -> DoctorCoreEvaluation {
    let mut report = DoctorReport::new(&root.display().to_string());
    report.profile = profile;
    // #8540: time each check's own computation where it runs, so the
    // first-run cost is attributable. Skipped checks keep no measurement.
    let config_started = std::time::Instant::now();
    let config = load_for_root_failure(root);
    let config_elapsed = config_started.elapsed();
    let located_started = std::time::Instant::now();
    let located = locate_cargo_toml(root);
    let located_elapsed = located_started.elapsed();
    let nested_cargo_manifest = matches!(located, Some(CargoTomlFound::Nested { .. }));
    let config_human: Result<RiprConfig, String> = match &config {
        Ok(loaded) => Ok(loaded.clone()),
        Err(failure) => Err(failure.human_display(root, cfg!(windows))),
    };
    report.uncompiled_detected_language = match &config {
        Err(ConfigLoadFailure::DetectedLanguageUnavailable { language, .. }) => Some(*language),
        _ => None,
    };
    let rust_scope = rust_scope_after_partial_detection(
        rust_toolchain_scope(&config_human, detected, located.is_some()),
        detection_partial,
        detected,
        located.is_some(),
    );
    let rust_scope =
        only_unanalyzed_source_scope(root, &config_human, detected, located.is_some(), rust_scope);
    // With no `ripr.toml`, the skip reason must not say one could not be read.
    // Only that reason is replaced: the unanalyzed-source and partial-detection
    // reasons carry their own facts and stay as they are.
    let rust_scope = match rust_scope {
        RustToolchainScope::NotInScope(reason)
            if report.uncompiled_detected_language.is_some()
                && reason.starts_with(CONFIG_UNREAD_SKIP_PREFIX) =>
        {
            let names: Vec<&str> = detected.iter().map(|language| language.as_str()).collect();
            RustToolchainScope::NotInScope(format!(
                "Rust not detected at this root (no Cargo.toml or .rs files); detected: {}",
                names.join(", ")
            ))
        }
        scope => scope,
    };
    let root_started = std::time::Instant::now();
    let root_path = DoctorRootPath::classify(root);
    let (root_status, root_evidence) = root_path.root_directory_evidence(root);
    // #14114: decided once, before the Git checks, so the outside-work-tree
    // evidence does not offer a pilot command the same guard refuses.
    let output_refusal = (root_status == DoctorStatus::Pass)
        .then(|| output_location_refusal(root, std::env::var("RIPR_CACHE_DIR").ok().as_deref()))
        .flatten();
    let pilot_refusal = (root_status == DoctorStatus::Pass && output_refusal.is_none())
        .then(|| pilot_location_refusal(root))
        .flatten();
    report.add_check("root_directory", root_status, Some(root_evidence));
    report.mark_check_elapsed("root_directory", root_started.elapsed());
    if let RustToolchainScope::NotInScope(reason) = &rust_scope {
        report.add_skipped_check("cargo_toml", format!("Cargo.toml check skipped: {reason}"));
    } else if let Some(reason) = root_path.unusable_skip_reason() {
        // #5252 item 3: a root that is not there cannot have a manifest;
        // fail only `root_directory` and skip here like the tool checks.
        report.add_skipped_check("cargo_toml", format!("Cargo.toml check skipped: {reason}"));
    } else if let Some(found) = located {
        // #17036: finding the file is not enough. `check`, `pilot` and
        // `repair` all stop on a manifest that does not parse, so doctor must
        // not report it as a passing setup.
        match cargo_toml_parse_failure(root, &found) {
            Some(evidence) => report.add_check("cargo_toml", DoctorStatus::Fail, Some(evidence)),
            None => report.add_check(
                "cargo_toml",
                DoctorStatus::Pass,
                Some(cargo_toml_evidence(root, &found)),
            ),
        }
    } else {
        report.add_check(
            "cargo_toml",
            DoctorStatus::Fail,
            Some(format!(
                "no Cargo.toml found at {}; pass `--root <dir>` to target a crate or run `cargo init` in the selected root to create a package",
                human_path(root)
            )),
        );
    }
    report.mark_check_elapsed("cargo_toml", located_elapsed);
    let git_started = std::time::Instant::now();
    match root_path.unusable_skip_reason() {
        Some(reason) => report.add_skipped_check(
            "git_repository",
            format!("Git work tree check skipped: {reason}"),
        ),
        None => match work_tree_probe(root) {
            Some(WorkTreeProbe::Inside) => {
                report.add_check(
                    "git_repository",
                    DoctorStatus::Pass,
                    Some(format!("inside a Git work tree at {}", human_path(root))),
                );
                // The shared discriminator keeps damaged refs distinct from
                // a genuine unborn branch, even after a successful root probe.
                match crate::analysis::probe_head_ref_state(root, Some(DOCTOR_TOOL_TIMEOUT)) {
                    crate::analysis::HeadRefState::Unborn => report.add_advisory_check(
                        "git_head",
                        format!(
                            "this repository has no commits yet (unborn HEAD); `ripr check` has \
                             no base to diff — {}",
                            doctor_unborn_first_commit_route(root)
                        ),
                    ),
                    crate::analysis::HeadRefState::Unreadable(message) => {
                        report.add_check("git_head", DoctorStatus::Fail, Some(message));
                    }
                    // HEAD resolves, so Git answers for this root; a bare
                    // `ripr check` still stops when no default base does (a
                    // shallow CI checkout is the common case). Say so here,
                    // in the loader's own words, instead of recommending it.
                    crate::analysis::HeadRefState::Resolved => {
                        let timeout = Some(DOCTOR_TOOL_TIMEOUT);
                        match crate::analysis::resolve_effective_base(root, None, timeout) {
                            Err(message) => report.add_advisory_check(
                                "git_default_base",
                                format!(
                                    "`ripr check` has no default base here: {}",
                                    joined_onto_one_line(&message)
                                ),
                            ),
                            Ok(base) => {
                                // `analysis.base_ref` (#17771) governs the base; origin/HEAD no longer
                                // influences it, so the advisory would mislead.
                                let base_configured =
                                    matches!(crate::config::configured_base_ref(root), Ok(Some(_)));
                                if !base_configured
                                    && crate::analysis::origin_lacks_head_pointer(root, timeout)
                                {
                                    report.add_advisory_check("git_origin_head", "origin/HEAD is missing or stale. Fetch the remote default branch, then run `git remote set-head origin --auto`. This can change the base used by `ripr check`.".to_string());
                                }

                                match crate::analysis::doctor_base_history(root, &base, timeout) {
                                    Ok(()) => report.add_check(
                                        "git_base",
                                        DoctorStatus::Pass,
                                        Some(format!(
                                            "Default base `{base}` has a merge base with HEAD."
                                        )),
                                    ),
                                    Err(error) => {
                                        report.add_advisory_check("git_base", error.to_string())
                                    }
                                }
                            }
                        }
                    }
                    crate::analysis::HeadRefState::Unknown => {}
                }
                // An interrupted merge/rebase can leave conflict regions that
                // `ripr check` refuses to read as changes (exit 2); name the
                // operation and its finish/abort step next to the recommendation.
                if let Some(message) =
                    crate::analysis::git_operation_advisory(root, Some(DOCTOR_TOOL_TIMEOUT))
                {
                    report.add_advisory_check("git_operation", message);
                }
            }
            Some(WorkTreeProbe::Refused(message)) => {
                report.add_check("git_repository", DoctorStatus::Fail, Some(message));
            }
            Some(WorkTreeProbe::Outside) => report.add_check(
                "git_repository",
                DoctorStatus::Fail,
                Some(outside_work_tree_evidence(
                    root,
                    output_refusal.is_some() || pilot_refusal.is_some(),
                    matches!(
                        &rust_scope,
                        RustToolchainScope::NotInScope(reason)
                            if reason.contains(ONLY_UNANALYZED_SOURCE_MARK)
                    ),
                )),
            ),
            Some(WorkTreeProbe::Bare) => report.add_check(
                "git_repository",
                DoctorStatus::Fail,
                Some(bare_repository_evidence(root)),
            ),
            Some(WorkTreeProbe::GitMissing) | None => report.add_check(
                "git_repository",
                DoctorStatus::Fail,
                Some(format!(
                    "could not determine whether {} is inside a Git work tree; the git tool check \
                     below carries the reason",
                    human_path(root)
                )),
            ),
        },
    }
    report.mark_check_elapsed("git_repository", git_started.elapsed());
    if let Some(refusal) = &output_refusal {
        record_output_location_refusal(&mut report, refusal);
    }
    if let Some(refusal) = &pilot_refusal {
        record_pilot_location_refusal(&mut report, refusal);
    }
    let empty_languages = config
        .as_ref()
        .ok()
        .and_then(|config| crate::config::empty_enabled_languages_advisory(config, root));
    match &config {
        Ok(config) if !config.load_warnings.is_empty() || empty_languages.is_some() => {
            let warnings: Vec<&str> = config
                .load_warnings
                .iter()
                .chain(&empty_languages)
                .map(String::as_str)
                .collect();
            report.add_advisory_check("config", warnings.join("; "))
        }
        Ok(config) => report.add_check(
            "config",
            DoctorStatus::Pass,
            Some(match config.source_path() {
                Some(path) => format!("loaded {} at {}", CONFIG_FILE_NAME, human_path(path)),
                None => format!("{CONFIG_FILE_NAME} not found; using built-in defaults"),
            }),
        ),
        Err(failure) => {
            report.add_check(
                "config",
                DoctorStatus::Fail,
                Some(failure.human_summary_for_machine()),
            );
            if let Some(validation) = failure.semantic_validation() {
                report.attach_check_validation("config", validation);
            }
        }
    }
    report.mark_check_elapsed("config", config_elapsed);
    for tool in DOCTOR_TOOLS {
        let name = format!("tool_{tool}");
        if let RustToolchainScope::NotInScope(reason) = &rust_scope
            && RUST_TOOLCHAIN_TOOLS.contains(&tool)
            && profile == DoctorProfile::Analysis
        {
            report.add_skipped_check(&name, format!("{tool} check skipped: {reason}"));
            continue;
        }
        // The toolchain is probed in the selected root; an unusable root
        // fails the spawn and would read as a missing tool (#4531, #5101).
        if RUST_TOOLCHAIN_TOOLS.contains(&tool)
            && let Some(reason) = root_path.unusable_skip_reason()
        {
            report.add_skipped_check(&name, format!("{tool} check skipped: {reason}"));
            continue;
        }
        let tool_started = std::time::Instant::now();
        let (status, evidence) = probe_tool(tool, root);
        let tool_elapsed = tool_started.elapsed();
        if RUST_TOOLCHAIN_TOOLS.contains(&tool)
            && profile == DoctorProfile::Analysis
            && status == DoctorStatus::Fail
        {
            report.add_advisory_check(&name, analysis_advisory_toolchain_evidence(tool, &evidence));
        } else if RUST_TOOLCHAIN_TOOLS.contains(&tool)
            && profile == DoctorProfile::SourceBuild
            && status == DoctorStatus::Fail
        {
            report.add_check(
                &name,
                status,
                Some(source_build_toolchain_failure_evidence(tool, &evidence)),
            );
        } else {
            report.add_check(&name, status, Some(evidence));
        }
        report.mark_check_elapsed(&name, tool_elapsed);
    }
    // Typed language surface for generated CI (#2072): mirror exactly the
    // effective enabled set the human projection prints.
    if let Ok(config) = &config {
        report.languages = config
            .languages()
            .enabled()
            .iter()
            .map(|language| language.as_str().to_string())
            .collect();
    }
    DoctorCoreEvaluation {
        report,
        config: config_human,
        nested_cargo_manifest,
    }
}

/// Probe a single tool's availability via `<tool> --version`.
/// Probe a tool that must NOT load project configuration (#2183 review,
/// CWE-829): `yarn --version` run in a repository checkout executes
/// repo-controlled code when the repo pins `.yarnrc.yml`/`yarnPath`, so
/// merely running `ripr doctor` in a hostile checkout would execute it.
/// The probe runs from the OS temp dir with config resolution disabled.
pub(crate) fn doctor_tool_check_isolated(tool: &str) -> (DoctorStatus, String) {
    let mut command = doctor_tool_command(tool);
    command
        .current_dir(std::env::temp_dir())
        .env("YARN_IGNORE_PATH", "1");
    doctor_tool_check_with_command(tool, command, DOCTOR_TOOL_TIMEOUT, None).into_public()
}

/// Argv (after the program) of the pytest importability probe. The probe
/// runs from a private empty directory with `PYTHONSAFEPATH=1`, so neither the
/// cwd nor a script directory reaches `sys.path`; user-site installs
/// (`pip install --user`) stay visible, as they are for the verify command
/// (#13617). `-P` is not used because it is rejected before Python 3.11.
/// `PYTHONPATH` is removed so a checkout listed there cannot supply a
/// `pytest.py` that doctor would execute; a pytest reachable only through
/// `PYTHONPATH` is then reported as missing (advisory, exit code unchanged).
///
/// The probe only imports pytest; it never starts pytest itself. Running
/// `python -m pytest --version` would let pytest search the ancestors of the
/// probe directory for an ini file (for example a `/tmp/pytest.ini` planted by
/// another local user), adopt that directory as rootdir and load its
/// `conftest.py` or `-p` plugins. A bare import executes no project or temp
/// directory code. The harness appends `--version`, which becomes an ignored
/// `sys.argv[1]` of the `-c` script.
const DOCTOR_PYTEST_PROBE_ARGS: [&str; 2] = [
    "-c",
    "import sys, pytest; sys.stdout.write('pytest ' + pytest.__version__)",
];

/// The probe command: PATH `python` importing pytest in `dir` with safe-path
/// env and no `PYTHONPATH`.
fn doctor_pytest_probe_command(dir: &Path) -> std::process::Command {
    let mut command = doctor_tool_command("python");
    command
        .args(DOCTOR_PYTEST_PROBE_ARGS)
        .env("PYTHONSAFEPATH", "1")
        .env_remove("PYTHONPATH")
        .current_dir(dir);
    command
}

/// Create a fresh, unpredictable, owner-only directory with an exclusive
/// `create_dir` (never `create_dir_all`), retrying on collision, so a
/// pre-planted directory or symlink cannot supply a `conftest.py`.
fn create_private_probe_dir() -> std::io::Result<std::path::PathBuf> {
    use std::hash::{BuildHasher, Hasher};
    let mut last = std::io::Error::other("no private probe directory");
    for attempt in 0..16u32 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(attempt);
        hasher.write_u32(std::process::id());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        hasher.write_u128(nanos);
        let dir = std::env::temp_dir().join(format!("ripr-doctor-pytest-{:016x}", hasher.finish()));
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
        };
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

/// Probe `python -m pytest --version` on the PATH `python`: the command the
/// printed verify command runs (#13617), not a standalone `pytest` binary.
pub(crate) fn doctor_python_pytest_check_isolated() -> (DoctorStatus, String) {
    let Ok(dir) = create_private_probe_dir() else {
        return (
            DoctorStatus::Fail,
            "python -m pytest could not be probed: no private probe directory".to_string(),
        );
    };
    let command = doctor_pytest_probe_command(&dir);
    let (status, evidence) =
        doctor_tool_check_with_command("python -m pytest", command, DOCTOR_TOOL_TIMEOUT, None)
            .into_public();
    let _removed = std::fs::remove_dir(&dir);
    match (status, evidence.is_empty()) {
        (DoctorStatus::Pass, true) => (status, "pytest importable by `python -m pytest`".into()),
        (DoctorStatus::Fail, _) => (status, pytest_probe_failure_evidence(evidence)),
        _ => (status, evidence),
    }
}

/// Plain evidence for a failed pytest probe. The probe imports pytest rather
/// than running `--version`, so the shared "`--version` failed" wording
/// misleads; a missing module is the common first-run case and is named as
/// such. Other failures keep the producer evidence.
fn pytest_probe_failure_evidence(evidence: String) -> String {
    if evidence.contains("No module named 'pytest'") || evidence.contains("No module named pytest")
    {
        "pytest is not installed for PATH `python`, so the printed verify command \
         (`python -m pytest ...`) cannot run (No module named 'pytest')"
            .to_string()
    } else {
        evidence
    }
}

fn doctor_tool_command(tool: impl AsRef<OsStr>) -> std::process::Command {
    // Windows: std's program lookup for a bare `pnpm` only resolves
    // `pnpm.exe` on PATH, so a tool installed as a batch shim (npm/corepack
    // install `pnpm.cmd` and `yarn.cmd`) would be misreported as not
    // installed. When no `.exe` exists, run the resolved shim by full path;
    // std launches `.cmd`/`.bat` through cmd.exe with its batch-argument
    // escaping. Other platforms keep the plain tool name unchanged.
    let tool = tool.as_ref();
    let mut program = tool.to_os_string();
    if cfg!(windows)
        && let Some(tool) = tool.to_str()
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let pathext = std::env::var("PATHEXT").ok();
        // A relative entry would name a shim inside the analyzed checkout.
        let dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .collect();
        if let Some(shim) =
            resolve_windows_batch_shim(tool, &dirs, pathext.as_deref(), &|p| p.is_file())
        {
            program = shim.into_os_string();
        }
    }
    let mut command = std::process::Command::new(program);
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
    command
}

/// Resolve a Windows batch shim (`<tool>.cmd`/`<tool>.bat`) on PATH for a bare
/// tool name that has no `<tool>.exe` anywhere on PATH. Returns `None` when the
/// native lookup should be used: the name already carries a path or
/// extension, a `.exe` exists (it wins, matching `Command`'s own lookup), or no
/// shim exists. Pure over its inputs so the policy is testable on any host.
fn resolve_windows_batch_shim(
    tool: &str,
    path_dirs: &[std::path::PathBuf],
    pathext: Option<&str>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<std::path::PathBuf> {
    if tool.is_empty() || tool.contains(['/', '\\', '.']) {
        return None;
    }
    if path_dirs
        .iter()
        .any(|dir| is_file(&dir.join(format!("{tool}.exe"))))
    {
        return None;
    }
    // Only batch extensions, in PATHEXT order; PATHEXT's other entries
    // (`.com`, `.vbs`, `.js`, ...) are not run by the doctor.
    let batch_exts: Vec<String> = pathext
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .map(str::to_ascii_lowercase)
        .filter(|ext| ext == ".cmd" || ext == ".bat")
        .collect();
    path_dirs.iter().find_map(|dir| {
        batch_exts
            .iter()
            .map(|ext| dir.join(format!("{tool}{ext}")))
            .find(|candidate| is_file(candidate))
    })
}

#[cfg(test)]
pub(crate) fn doctor_tool_check(tool: &str) -> (DoctorStatus, String) {
    doctor_tool_check_with_timeout(tool, DOCTOR_TOOL_TIMEOUT)
}

fn doctor_tool_check_for_root(
    tool: &str,
    root: &Path,
    profile: DoctorProfile,
) -> (DoctorStatus, String) {
    if RUST_TOOLCHAIN_TOOLS.contains(&tool)
        && let Some(file) = crate::config::repository_toolchain_path_pin(root)
    {
        return (
            DoctorStatus::Fail,
            crate::config::toolchain_path_pin_refusal(&file),
        );
    }
    if tool == "rustc" && profile == DoctorProfile::SourceBuild {
        let rustc = std::env::var_os("RUSTC");
        let cargo_build_rustc = std::env::var_os("CARGO_BUILD_RUSTC");
        let (command, selector) = match source_build_rustc_command(
            root,
            rustc.as_deref(),
            cargo_build_rustc.as_deref(),
        ) {
            Ok(command) => command,
            Err(evidence) => return (DoctorStatus::Fail, evidence),
        };
        let mut result =
            doctor_tool_check_with_command(tool, command, DOCTOR_TOOL_TIMEOUT, Some(root));
        if let Some(selector) = selector {
            if result.evidence == rust_toolchain_missing_with_install_fix(tool) {
                result.evidence = rust_toolchain_missing_state(tool);
            }
            result.evidence = format!("{selector} compiler: {}", result.evidence);
            if result.status == DoctorStatus::Fail {
                result
                    .evidence
                    .push_str(&format!("; fix or unset {selector}"));
            }
        }
        return result.into_public();
    }
    doctor_tool_check_with_timeout_result_at(
        tool,
        DOCTOR_TOOL_TIMEOUT,
        doctor_tool_probe_dir(tool, root),
    )
    .into_public()
}

/// Cargo's explicit compiler precedence is `RUSTC`, then `CARGO_BUILD_RUSTC`.
/// Resolve a relative path against the selected build root before the child
/// changes directory. A bare executable name keeps `PATH` lookup. These are
/// literal program names, never shell commands; Cargo config and wrappers
/// remain outside this prerequisite check.
fn source_build_rustc_command(
    root: &Path,
    rustc: Option<&OsStr>,
    cargo_build_rustc: Option<&OsStr>,
) -> Result<(std::process::Command, Option<&'static str>), String> {
    let selected = rustc
        .map(|program| ("RUSTC", program))
        .or_else(|| cargo_build_rustc.map(|program| ("CARGO_BUILD_RUSTC", program)));
    let Some((selector, program)) = selected else {
        return Ok((doctor_tool_command("rustc"), None));
    };
    let program = program
        .to_str()
        .filter(|program| !program.is_empty())
        .ok_or_else(|| {
            format!("{selector} must name one nonempty Unicode executable; fix or unset {selector}")
        })?;
    let program = if program.contains(['/', '\\']) {
        std::path::absolute(root.join(program)).map_err(|error| {
            format!(
                "cannot resolve {selector} from the selected root: {error}; fix or unset {selector}"
            )
        })?
    } else {
        PathBuf::from(program)
    };
    Ok((doctor_tool_command(program), Some(selector)))
}

/// The directory a core tool probe runs in. `cargo` and `rustc` resolve
/// through rustup's per-directory toolchain selection (`rust-toolchain.toml`,
/// overrides), so both are probed in the selected root: that is the toolchain
/// a source build there uses and the `cargo` the analyzer's `cargo metadata`
/// probe runs. Other tools keep the caller's directory.
fn doctor_tool_probe_dir<'a>(tool: &str, root: &'a Path) -> Option<&'a Path> {
    RUST_TOOLCHAIN_TOOLS.contains(&tool).then_some(root)
}

/// Bare missing-tool state shared by spawn-not-found and wait/pipe-reader
/// failure. The source-build profile appends an install route only for
/// spawn-not-found and this exact sentence; wait stays this sentence without
/// the install suffix. Analysis keeps this state so its advisory wrapping
/// does not change.
fn rust_toolchain_missing_state(tool: &str) -> String {
    format!("{tool} not available")
}

/// Install route named on a source-build `!` line when cargo or rustc is
/// missing. Distinct from the below-minimum path, which already names
/// `rustup update stable`.
fn rust_toolchain_install_fix() -> String {
    format!(
        "install Rust via rustup (https://rustup.rs) or your OS package manager; the source build requires Rust {MINIMUM_RUSTC_VERSION}+"
    )
}

fn rust_toolchain_missing_with_install_fix(tool: &str) -> String {
    format!(
        "{}; {}",
        rust_toolchain_missing_state(tool),
        rust_toolchain_install_fix()
    )
}

/// Evidence for a tool that never launched. Cargo and rustc name the
/// source-build install route; git keeps its own PATH/saved-diff message at
/// the spawn site, and other tools stay a bare "not available".
fn doctor_tool_unavailable_evidence(tool: &str) -> String {
    if RUST_TOOLCHAIN_TOOLS.contains(&tool) {
        rust_toolchain_missing_with_install_fix(tool)
    } else {
        rust_toolchain_missing_state(tool)
    }
}

/// Wait/pipe-reader failure after the probe started. Cargo and rustc must not
/// reuse the missing-tool sentence: source-build projection would then name
/// an install route for a tool that may already be running. Git keeps the
/// pre-existing `{tool} not available` message.
fn doctor_wait_failure_evidence(tool: &str) -> String {
    if RUST_TOOLCHAIN_TOOLS.contains(&tool) {
        format!("{tool} could not be waited on")
    } else {
        rust_toolchain_missing_state(tool)
    }
}

/// Source-build projection of a failed cargo/rustc check. Only the missing-tool
/// state gets the install route; timeout, below-minimum, path-pin, wait, and
/// launch-failure evidence already name their own fix.
fn source_build_toolchain_failure_evidence(tool: &str, evidence: &str) -> String {
    if evidence == rust_toolchain_missing_state(tool) {
        rust_toolchain_missing_with_install_fix(tool)
    } else {
        evidence.to_string()
    }
}

/// Evidence for an unavailable Cargo/rustc capability under the analysis
/// profile. The installed binary's static analysis does not compile the
/// workspace, but it does read `cargo metadata` for the custom test-harness
/// target inventory, so a missing `cargo` withholds that evidence (the
/// harness verdict fails closed as `manifest_unavailable`). Doctor names that
/// degradation instead of implying analysis is unaffected.
///
/// A source-build install suffix on the same missing-tool state is stripped
/// here so the analysis profile's advisory text stays the analysis effect,
/// not a build-from-source install walk.
fn analysis_advisory_toolchain_evidence(tool: &str, evidence: &str) -> String {
    if evidence.contains(RUSTC_ANALYSIS_SCOPE) {
        return evidence.to_string();
    }
    let missing_state = rust_toolchain_missing_state(tool);
    let evidence = if evidence == rust_toolchain_missing_with_install_fix(tool)
        || evidence == doctor_wait_failure_evidence(tool)
    {
        missing_state.as_str()
    } else {
        evidence
    };
    let analysis_effect = if tool == "cargo" {
        "static analysis continues, but evidence that reads `cargo metadata` in the selected root (custom test-harness target inventory) is withheld"
    } else {
        "the installed binary's static analysis does not run rustc"
    };
    format!(
        "{evidence}; {analysis_effect}; project verification and source builds require their own toolchain"
    )
}

#[cfg(test)]
fn doctor_tool_check_with_timeout(tool: &str, timeout: Duration) -> (DoctorStatus, String) {
    doctor_tool_check_with_timeout_result(tool, timeout).into_public()
}

#[cfg(test)]
fn doctor_tool_check_with_timeout_result(tool: &str, timeout: Duration) -> DoctorToolCheckResult {
    doctor_tool_check_with_timeout_result_at(tool, timeout, None)
}

fn doctor_tool_check_with_timeout_result_at(
    tool: &str,
    timeout: Duration,
    root: Option<&Path>,
) -> DoctorToolCheckResult {
    doctor_tool_check_with_command(tool, doctor_tool_command(tool), timeout, root)
}

fn doctor_tool_check_with_command(
    tool: &str,
    mut command: std::process::Command,
    timeout: Duration,
    root: Option<&Path>,
) -> DoctorToolCheckResult {
    command.arg("--version");
    crate::process_owner::forbid_rustup_auto_install(&mut command);
    if let Some(root) = root {
        command.current_dir(root);
    }
    doctor_tool_run_result(tool, timeout, run_doctor_tool(command, timeout))
}

fn doctor_tool_run_result(
    tool: &str,
    timeout: Duration,
    run: Result<std::process::Output, DoctorToolRunError>,
) -> DoctorToolCheckResult {
    match run {
        Ok(output) if output.status.success() => doctor_tool_check_success(tool, &output.stdout),
        Ok(output) => DoctorToolCheckResult::failure(doctor_exit_failure_evidence(tool, &output)),
        Err(DoctorToolRunError::TimedOut) => {
            DoctorToolCheckResult::failure(doctor_timeout_evidence(tool, timeout))
        }
        Err(DoctorToolRunError::CleanupFailed(end, cleanup)) => {
            let event = match end {
                DoctorProbeEnd::Exited => format!("{tool} exited"),
                DoctorProbeEnd::TimedOut => doctor_timeout_evidence(tool, timeout),
                DoctorProbeEnd::WaitFailed => format!("{tool} could not be waited on"),
            };
            DoctorToolCheckResult::failure(format!(
                "{event}; ripr could not confirm the probe's processes stopped and some may still be running: {cleanup}"
            ))
        }
        Err(DoctorToolRunError::Spawn(kind)) => doctor_spawn_failure(tool, kind),
        Err(DoctorToolRunError::Wait) => {
            DoctorToolCheckResult::failure(doctor_wait_failure_evidence(tool))
        }
    }
}

/// Evidence for a probe that ran and exited non-zero. The tool exists, so
/// "not available" would be false; its stderr carries the real cause, such
/// as rustup's "toolchain ... is not installed" (#4734). The first `error:`
/// line wins, because rustup can print a `warn:` line first (duplicate
/// toolchain files); otherwise the first nonempty line.
fn doctor_exit_failure_evidence(tool: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut lines = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let first = lines.clone().next();
    // A Python traceback's first line says nothing; its last line names the
    // exception (`ModuleNotFoundError: No module named 'pytest'`).
    let cause = if first.is_some_and(|line| line.starts_with("Traceback (most recent call last)")) {
        lines.clone().next_back()
    } else {
        lines.find(|line| line.starts_with("error:")).or(first)
    };
    match cause {
        Some(line) => format!("{tool} --version failed ({}): {line}", output.status),
        None => format!("{tool} --version failed ({})", output.status),
    }
}

fn doctor_tool_check_success(tool: &str, stdout: &[u8]) -> DoctorToolCheckResult {
    let evidence = String::from_utf8_lossy(stdout).trim().to_string();
    if tool != "rustc" {
        return DoctorToolCheckResult::pass(evidence);
    }
    match validate_rustc_version(&evidence) {
        RustcVersionVerdict::Current => DoctorToolCheckResult::pass(evidence),
        RustcVersionVerdict::BelowBuildMinimum(note) => DoctorToolCheckResult::failure(note),
        RustcVersionVerdict::Unreadable(error) => DoctorToolCheckResult::failure(error),
    }
}

#[derive(Debug, Eq, PartialEq)]
struct DoctorToolCheckResult {
    status: DoctorStatus,
    evidence: String,
    retryable_launch_failure: bool,
}

impl DoctorToolCheckResult {
    fn pass(evidence: String) -> Self {
        Self {
            status: DoctorStatus::Pass,
            evidence,
            retryable_launch_failure: false,
        }
    }

    fn failure(evidence: String) -> Self {
        Self {
            status: DoctorStatus::Fail,
            evidence,
            retryable_launch_failure: false,
        }
    }

    fn into_public(self) -> (DoctorStatus, String) {
        (self.status, self.evidence)
    }
}

fn doctor_spawn_failure(tool: &str, kind: std::io::ErrorKind) -> DoctorToolCheckResult {
    DoctorToolCheckResult {
        status: DoctorStatus::Fail,
        evidence: if kind == std::io::ErrorKind::NotFound && tool == "git" {
            crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.to_string()
        } else if kind == std::io::ErrorKind::NotFound {
            doctor_tool_unavailable_evidence(tool)
        } else {
            format!("{tool} could not be launched: {kind:?}")
        },
        retryable_launch_failure: doctor_spawn_failure_is_retryable(kind),
    }
}

fn doctor_spawn_failure_is_retryable(kind: std::io::ErrorKind) -> bool {
    // The transient launch-failure class (#2242): resource exhaustion or
    // exec races under load. Observed in the wild as both WouldBlock and
    // ExecutableFileBusy under full-suite parallelism. NotFound (missing
    // tool) and PermissionDenied (not executable) are persistent and must
    // fail immediately.
    matches!(
        kind,
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::ExecutableFileBusy
            | std::io::ErrorKind::OutOfMemory
    )
}

fn doctor_timeout_evidence(tool: &str, timeout: Duration) -> String {
    let milliseconds = timeout.as_millis();
    if milliseconds < 1_000 || !milliseconds.is_multiple_of(1_000) {
        format!("{tool} timed out after {milliseconds}ms")
    } else {
        format!("{tool} timed out after {}s", timeout.as_secs())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DoctorToolRunError {
    Spawn(std::io::ErrorKind),
    Wait,
    TimedOut,
    /// The owner could not confirm the probe tree was stopped after the
    /// named event; part of it may still be running.
    CleanupFailed(DoctorProbeEnd, String),
}

/// What ended a probe before its tree cleanup, so a cleanup failure names
/// the real event instead of always reading as a timeout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DoctorProbeEnd {
    Exited,
    TimedOut,
    WaitFailed,
}

/// Run one doctor probe under the shared owned-subprocess authority
/// (#3803) so a timeout ends the whole tree, not only the direct child. On
/// Windows a `.cmd`/`.bat` shim (pnpm, yarn) runs as `cmd.exe /c`, and
/// killing `cmd.exe` alone left a hung node grandchild running after doctor
/// reported the timeout; the owner's Job Object takes the grandchild with
/// it. Other platforms keep the direct-child kill.
///
/// Both pipes drain on reader threads while the probe runs, so a verbose
/// tool cannot fill the pipe buffer and read as a false timeout.
fn run_doctor_tool(
    mut command: std::process::Command,
    timeout: Duration,
) -> Result<std::process::Output, DoctorToolRunError> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child =
        OwnedProcess::spawn(command).map_err(|err| DoctorToolRunError::Spawn(err.kind()))?;
    let stdout = child.stdout_pipe().take().map(spawn_doctor_pipe_reader);
    let stderr = child.stderr_pipe().take().map(spawn_doctor_pipe_reader);
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // Ending the tree before the joins takes down any
                // descendant still holding a pipe on Windows, so the readers
                // reach EOF instead of waiting on it. A failed termination
                // returns here: joining behind a live descendant could block
                // doctor indefinitely.
                if let Err(cleanup) = child.terminate_tree() {
                    return Err(DoctorToolRunError::CleanupFailed(
                        DoctorProbeEnd::Exited,
                        cleanup,
                    ));
                }
                drop(child);
                return Ok(std::process::Output {
                    status,
                    stdout: join_doctor_pipe_reader(stdout)?,
                    stderr: join_doctor_pipe_reader(stderr)?,
                });
            }
            Ok(None) if started.elapsed() >= timeout => {
                // Readers are detached: terminating the tree closes every
                // write end, so they finish on their own.
                return Err(match child.terminate_tree() {
                    Ok(()) => DoctorToolRunError::TimedOut,
                    Err(cleanup) => {
                        DoctorToolRunError::CleanupFailed(DoctorProbeEnd::TimedOut, cleanup)
                    }
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                return Err(match child.terminate_tree() {
                    Ok(()) => DoctorToolRunError::Wait,
                    Err(cleanup) => {
                        DoctorToolRunError::CleanupFailed(DoctorProbeEnd::WaitFailed, cleanup)
                    }
                });
            }
        }
    }
}

type DoctorPipeReader = std::thread::JoinHandle<std::io::Result<Vec<u8>>>;

/// Bytes kept per probe stream. A `--version` line is far shorter; the rest
/// is drained and dropped so a tool that floods its pipe cannot grow
/// doctor's memory until the deadline.
const DOCTOR_PIPE_RETAIN_BYTES: usize = 64 * 1024;

fn spawn_doctor_pipe_reader(pipe: impl std::io::Read + Send + 'static) -> DoctorPipeReader {
    std::thread::spawn(move || drain_doctor_pipe(pipe, DOCTOR_PIPE_RETAIN_BYTES))
}

/// Read `pipe` to EOF, keeping at most `retain` bytes.
fn drain_doctor_pipe(mut pipe: impl std::io::Read, retain: usize) -> std::io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = match pipe.read(&mut chunk) {
            Ok(0) => return Ok(kept),
            Ok(read) => read,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        let room = retain.saturating_sub(kept.len());
        kept.extend_from_slice(chunk.get(..read.min(room)).unwrap_or_default());
    }
}

fn join_doctor_pipe_reader(
    reader: Option<DoctorPipeReader>,
) -> Result<Vec<u8>, DoctorToolRunError> {
    match reader {
        None => Ok(Vec::new()),
        Some(handle) => match handle.join() {
            Ok(Ok(buffer)) => Ok(buffer),
            Ok(Err(_)) | Err(_) => Err(DoctorToolRunError::Wait),
        },
    }
}

/// Translate the report's overall status into the doctor command's exit
/// result. The CLI adapter maps the failure onto
/// `CommandError::Decision` (exit 3, #5102): the report was rendered, so
/// failed checks are a completed typed answer, not could-not-complete.
pub(crate) fn doctor_report_result(report: &DoctorReport) -> Result<(), String> {
    match report.status {
        DoctorStatus::Pass => Ok(()),
        DoctorStatus::Fail => Err("doctor found issues".to_string()),
    }
}

#[cfg(test)]
mod tests;
