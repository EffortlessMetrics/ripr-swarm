pub(crate) mod agent_brief;
pub(crate) mod agent_gap_packet;
pub(crate) mod agent_receipt;
pub(crate) mod agent_review_summary;
pub(crate) mod agent_status;
pub(crate) mod agent_workflow;
pub(crate) mod analysis_outcome_artifact;
pub(crate) mod analysis_subject;
pub(crate) mod annotations;
pub(crate) mod causal_projection;
mod check;
pub(crate) mod check_artifact;
pub(crate) mod check_verification;
mod context;
pub(crate) mod diff_source;
mod explain;
pub(crate) mod gap_bound_repair;
pub(crate) mod impacted_evidence;
pub(crate) mod kani_import;
mod navigation;
pub(crate) mod pr_causal_delta;
pub mod pr_evidence;
pub(crate) mod printed_names;
mod progress;
pub(crate) use progress::WorkspaceIndexReadyBoundary;
pub(crate) mod verbose_trace;
pub use pr_evidence::reject_pr_evidence_error_packet;
pub(crate) mod feedback;
/// Shared PR-evidence summary projection used by the `ripr` binary and the
/// compatibility `xtask` route.
pub mod pr_summary;
pub(crate) mod provider_receipt_projection;
pub use provider_receipt_projection::{
    ProductionProviderBindings, ProductionRiprAnalysisDisposition, ProductionRiprAnalysisResult,
    project_production_ripr_analysis_receipt,
};
pub(crate) mod ambiguous_revision;
pub(crate) mod python_repair_binding;
pub(crate) mod python_repair_verification;
pub(crate) mod receipt;
pub(crate) mod repair_attempt;
pub(crate) mod repair_attempt_closeout_matrix;
pub(crate) mod repair_card;
/// Production handoff producer that assembles a `RepairCardV1` for one seam
/// entry (#4667: card-first bounded agent handoff; canonical packet stays
/// behind the explicit `ripr agent packet` route).
pub(crate) mod repair_card_handoff;
/// Measurement and ratification producer for the RepairCard default budget
/// (#4669; RIPR-SPEC-0196): synthetic wire-size measurement and governed
/// real-opportunity accounting that back the versioned decision receipt.
pub mod repair_card_usability;
pub(crate) mod review_comments_receipt;
pub(crate) mod review_config_scope;
pub(crate) mod ripr_plus;
mod running_binary;
pub(crate) mod subcommand;
/// Task-first repair selection services behind `ripr repair` and
/// `ripr continue` (#6305). The CLI adapter parses and renders; the
/// decisions here reuse the inventory, eligibility, selector, and attempt
/// authorities.
pub(crate) mod task_first;

/// Shared final qualification boundary for legacy RIPR+ receipt composition.
/// Exposure summaries and gap ledgers preserve useful observed counts, but
/// cannot establish complete test-quality evidence bound to the current candidate.
/// The compatibility xtask uses this same boundary before writing a receipt.
pub fn qualify_legacy_ripr_plus_receipt(
    receipt: serde_json::Value,
) -> Result<serde_json::Value, String> {
    ripr_plus::qualify_legacy_receipt(receipt)
}
pub(crate) mod focused_run;
mod selector;
pub(crate) use selector::selector_matches_location;
pub(crate) mod temp_diff;
pub(crate) mod test_stub;
pub(crate) mod timeout_refusal;
pub(crate) mod verification_execution;

pub use crate::output::format::OutputFormat;
pub use check::{check_workspace, check_workspace_repo, repo_seam_inventory_input};

/// The `ripr-perl-facts-v1` packet schema this ripr build consumes (Campaign 31
/// item 5). Canonical, always-compiled declaration; the lang-perl-gated perl
/// module (`app::check`, `analysis::language::perl`) and the doctor
/// (`cli::commands`) reference this single source of truth via
/// `crate::app::PERL_FACT_PACKET_SCHEMA`.
pub(crate) const PERL_FACT_PACKET_SCHEMA: &str = "ripr-perl-facts-v1";
/// Consumer-side v2 wire schema accepted alongside v1 during the #3216 train.
/// Only the lang-perl packet reader (and unit tests) consult it (#14796).
#[cfg(any(test, feature = "lang-perl"))]
pub(crate) const PERL_FACT_PACKET_V2_SCHEMA: &str = "ripr-perl-facts-v2";

#[cfg(any(test, feature = "lang-perl"))]
pub(crate) fn is_supported_perl_fact_packet_schema(schema: &str) -> bool {
    matches!(schema, PERL_FACT_PACKET_SCHEMA | PERL_FACT_PACKET_V2_SCHEMA)
}

/// The versioned envelope consumed by the producer-owned agent verification
/// route and emitted by the agent seam packet renderer.
///
/// `0.5` adds the seam packet's edit-cage fields (`allowed_edit_surface`,
/// `forbidden_files`, `must_not_change`, #4330): the packet now states the
/// cage its repair will enforce, derived from the same recommended target the
/// cage authority consumes, so the disclosure cannot drift from enforcement.
/// `0.5` also adds the optional envelope-level `repair_attempt` continuation
/// block carried by the `ripr agent repair --phase before --json` success
/// stdout (#4329); every other projection keeps the `0.4` shape and only the
/// version string moves.
pub(crate) const AGENT_SEAM_PACKET_SCHEMA_VERSION: &str = "0.5";
pub(crate) use crate::analysis::repair_route::repair_route_readiness;
pub(crate) use check::check_with_progress_core;
#[cfg(test)]
pub(crate) use check::check_workspace_repo_with_origins;
pub(crate) use check::check_workspace_with_config_typed;
pub(crate) use check::check_workspace_worktree_with_config_typed;
#[cfg(test)]
pub(crate) use check::check_workspace_worktree_with_origins;
pub(crate) use check::check_workspace_worktree_with_sources_open_rust_paths_and_progress;
pub(crate) use check::is_managed_perl_producer;
pub use check::{
    check_workspace_repo_with_config, check_workspace_with_config,
    check_workspace_worktree_with_config, try_check_workspace, try_check_workspace_with_config,
};
pub(crate) use context::collect_context_from_artifact;
pub use context::collect_context_with_config;
pub(crate) use context::collect_context_with_config_worktree_and_progress;
pub use context::{collect_context, collect_context_with_input};
#[cfg(test)]
pub(crate) use explain::explain_finding_from_artifact;
pub use explain::explain_finding_with_config;
pub(crate) use explain::{
    ExplainFormat, ExplainRun, explain_finding_from_artifact_with_navigation_mode,
    explain_finding_with_config_navigation_mode_and_progress,
};
pub use explain::{explain_finding, explain_finding_with_input};
pub(crate) use navigation::{
    CheckDiffProvenance, CheckRepairRoute, FindingDrillIn, FindingNavigation, GapRepairRoute,
    PathCommitUnsafe, RepairRoute, RepairRouteRefusal, SeamStartPremise,
    commit_prerequisite_command, commit_step_subject, finding_navigation,
    finding_navigation_with_worktree, path_commit_unsafe, seam_start_premise, stub_was_args,
};
pub(crate) use progress::{
    AnalysisProgressEvent, AnalysisProgressScope, AnalysisProgressSink, AnalysisProgressStage,
    ProgressRun, repo_inventory_with_progress,
};

use crate::analysis::{AnalysisMode, PreviewLanguageAdvisory};
use crate::config::RiprConfig;
use crate::domain::{self, Finding, Summary};
use crate::output;
use std::path::PathBuf;

pub(crate) const CHECK_OUTPUT_SCHEMA_VERSION: &str = "0.2";

/// Schema generation of the standalone `cli_refusal` document (#11584): the
/// shared refusal block for argv usage errors and selector misses under an
/// explicit JSON request. Independent of every command's own generation.
pub(crate) const CLI_REFUSAL_SCHEMA_VERSION: &str = "0.1";

/// Refusal-envelope schema generation for the `analysis_timeout`
/// input-context amendment (#10796, RIPR-SPEC-0241): generation `0.3` adds
/// the `input_context` key, required (and present only) on `analysis_timeout`
/// refusals of `ripr check`. Every other refusal identity and every sibling
/// command keeps its existing generation.
pub(crate) const CHECK_REFUSAL_SCHEMA_VERSION: &str = "0.3";

/// Input contract for [`check_workspace`].
///
/// This structure mirrors the user-facing CLI switches but is exposed for
/// library consumers that embed `ripr` checks in their own tooling.
#[derive(Clone, Debug)]
pub struct CheckInput {
    /// Workspace root used for discovery and analysis.
    pub root: PathBuf,
    /// Git base revision used when collecting a diff automatically.
    /// `None` resolves the repository's real default branch
    /// (RIPR-SPEC-0084); the library default is `None` so every consumer
    /// inherits resolution instead of a hardcoded branch.
    pub base: Option<String>,
    /// Optional path to a unified diff file. When set, `base` is ignored.
    pub diff_file: Option<PathBuf>,
    /// Analysis effort profile.
    pub mode: Mode,
    /// Preferred renderer for programmatic wrappers.
    pub format: OutputFormat,
    /// Whether unchanged tests may still be used as static evidence.
    pub include_unchanged_tests: bool,
    /// Path to a `ripr-perl-facts-v1` packet for the Perl adapter
    /// (Campaign 31, #1429). When `None`, the Perl adapter returns a named
    /// limitation (no analysis). When `Some`, the adapter reads the packet
    /// and produces Findings + limitations from it.
    pub perl_facts_path: Option<PathBuf>,
    /// Optional explicit suppression-policy file for this check run (#1441).
    /// Relative paths resolve against `root`. When `Some`, exposure-gap
    /// entries (by `finding_id` or `path` glob) mark matching findings as
    /// suppressed in the output; a missing or malformed file fails the run.
    /// When `None`, check output is unchanged.
    pub suppression_policy: Option<PathBuf>,
    /// Cooperative per-invocation git deadline for the diff-load path
    /// (#2303). When `None`, git invocations are unbounded. The CLI check
    /// adapter populates this from the `--git-timeout` flag or
    /// `RIPR_GIT_TIMEOUT` env var (default: 5 minutes); the LSP refresh path
    /// populates it from the `gitTimeoutMs` session option.
    pub git_timeout: Option<std::time::Duration>,
    /// Immutable Git candidate subject (#3237 / #3276 R1). When `Some`, the
    /// run must consume base and candidate bytes from the named Git tree
    /// objects — never the worktree or live index. Mutually exclusive with
    /// `diff_file` and `base`. The object producer (#3277) executes the
    /// subject in diff mode; worktree and repo modes fail closed with a
    /// named error rather than falling back to worktree analysis.
    pub git_candidate: Option<crate::domain::GitCandidateSubject>,
    /// Caller-chosen narrowing of the changed files to analyze (#9277). The
    /// default admits every file. A restricted scope is applied before the
    /// diff-size guards; files outside it are reported as a
    /// `language_scope_unsupported` limitation, never as clean, and a scope
    /// that leaves no changed file is an error. Diff-scoped runs only.
    pub scope: crate::analysis::DiffScopeFilter,
}

impl Default for CheckInput {
    fn default() -> Self {
        Self {
            root: PathBuf::from("."),
            // #3952 / RIPR-SPEC-0084: no hardcoded branch. `None` sends
            // every consumer through default-branch resolution instead of
            // `origin/main`, which need not exist in the analyzed repo.
            base: None,
            diff_file: None,
            mode: Mode::Draft,
            format: OutputFormat::Human,
            include_unchanged_tests: true,
            perl_facts_path: None,
            suppression_policy: None,
            git_timeout: None,
            git_candidate: None,
            scope: crate::analysis::DiffScopeFilter::default(),
        }
    }
}

/// Default cooperative git deadline for the CLI path (#2613).
///
/// 5 minutes — long enough for large repos, short enough to surface a hang
/// that would otherwise block indefinitely. Override with `--git-timeout`
/// or `RIPR_GIT_TIMEOUT` (seconds; `0` disables the deadline).
pub(crate) const DEFAULT_CLI_GIT_TIMEOUT_SECS: u64 = 300;

pub(crate) fn default_cli_git_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(DEFAULT_CLI_GIT_TIMEOUT_SECS)
}

/// Parse one git-deadline value in whole seconds, `0` disabling the
/// deadline (#2613). `source` names the flag or env var in the refusal, so a
/// typo never runs with a silently different bound. Shared by the CLI
/// `--git-timeout` flag and every `RIPR_GIT_TIMEOUT` reader (#14386).
pub(crate) fn parse_git_timeout_seconds(
    source: &str,
    value: &str,
) -> Result<Option<std::time::Duration>, String> {
    let secs: u64 = value.parse().map_err(|_parse_err| {
        format!("{source} requires a non-negative integer (seconds); got {value:?}")
    })?;
    let timeout = std::time::Duration::from_secs(secs);
    if std::time::Instant::now().checked_add(timeout).is_none() {
        return Err(format!(
            "{source} is too large for the platform deadline; got {secs} seconds; pass a smaller number of seconds"
        ));
    }
    Ok((secs > 0).then_some(timeout))
}

/// Read one `RIPR_GIT_TIMEOUT` value (#2613, #14386). `Ok(None)` means the
/// variable is unset, so the caller keeps its own default; `Ok(Some(None))`
/// disables the deadline. A present but unreadable or invalid value is a
/// misconfiguration and refuses (#4374).
pub(crate) fn git_timeout_from_env_value(
    env_value: Result<String, std::env::VarError>,
) -> Result<Option<Option<std::time::Duration>>, String> {
    match env_value {
        Ok(value) => parse_git_timeout_seconds("RIPR_GIT_TIMEOUT", &value).map(Some),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("RIPR_GIT_TIMEOUT must be valid UTF-8; set it to a whole number of seconds (0 disables the deadline), or unset it to use the default".to_string())
        }
    }
}

/// The git deadline a long-lived adapter without a `--git-timeout` flag
/// (`ripr mcp`) runs with: `RIPR_GIT_TIMEOUT` when set, else the CLI default
/// (#14386). Same parser and default as `ripr check`.
pub(crate) fn env_or_default_git_timeout(
    env_value: Result<String, std::env::VarError>,
) -> Result<Option<std::time::Duration>, String> {
    Ok(git_timeout_from_env_value(env_value)?.unwrap_or(Some(default_cli_git_timeout())))
}

/// The deadline for the working-tree change probe of a command without a
/// `--git-timeout` flag (`doctor`, `explain`; #20785): `RIPR_GIT_TIMEOUT`
/// when set (`0` disables it), else the probe's one-minute default. The
/// probe is a disclosure side channel, so an invalid value keeps the default
/// here; `ripr check` is the command that refuses it.
pub(crate) fn working_tree_probe_deadline(
    env_value: Result<String, std::env::VarError>,
) -> Option<std::time::Duration> {
    match git_timeout_from_env_value(env_value) {
        Ok(Some(deadline)) => deadline,
        Ok(None) | Err(_) => Some(crate::analysis::WORKING_TREE_PROBE_DEADLINE),
    }
}

/// Public analysis effort profile used by both CLI flags and library
/// integrations.
///
/// Modes tune static evidence collection cost versus depth, while keeping
/// result language in terms of exposure estimates (`exposed`,
/// `weakly_exposed`, unknown classes) rather than runtime mutation outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Minimal-latency local feedback.
    Instant,
    /// Default developer draft mode.
    Draft,
    /// Faster-than-deep with broader evidence than draft.
    Fast,
    /// Higher-effort local review mode.
    Deep,
    /// Review-ready mode used before sharing results.
    Ready,
}

impl Mode {
    /// Returns the stable CLI/programmatic label for this mode.
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Instant => "instant",
            Mode::Draft => "draft",
            Mode::Fast => "fast",
            Mode::Deep => "deep",
            Mode::Ready => "ready",
        }
    }

    /// Maps a public mode to the internal analysis profile.
    pub fn analysis_mode(&self) -> AnalysisMode {
        match self {
            Mode::Instant => AnalysisMode::Instant,
            Mode::Draft => AnalysisMode::Draft,
            Mode::Fast => AnalysisMode::Fast,
            Mode::Deep => AnalysisMode::Deep,
            Mode::Ready => AnalysisMode::Ready,
        }
    }
}

/// Result payload produced by [`check_workspace`].
#[derive(Clone, Debug)]
pub struct CheckOutput {
    pub(crate) value_origins: crate::value_origins::ValueOrigins,
    /// Output schema version for machine consumers.
    pub schema_version: String,
    /// Test-harness registry projections (#3532): what each exact
    /// registration established for this run. Empty when the repository
    /// has no registrations, so every existing consumer output is
    /// unchanged.
    pub harness_projections: Vec<crate::analysis::harness_projection::TestHarnessProjection>,
    /// Tool identifier.
    pub tool: String,
    /// Mode used for this analysis.
    pub mode: Mode,
    /// Analyzed workspace root.
    pub root: PathBuf,
    /// Base revision used to build the diff when applicable.
    pub base: Option<String>,
    /// Typed producer-owned completeness and limitation facts for diff and
    /// worktree analysis. `None` is reserved for repo-scope projections that
    /// have no diff denominator.
    pub(crate) analysis_outcome: Option<crate::analysis_outcome::AnalysisOutcome>,
    /// Summary counts and high-level evidence status.
    pub summary: Summary,
    /// Probe-level findings.
    pub findings: Vec<Finding>,
    /// Advisory records for preview-language files in the analyzed scope.
    ///
    /// Non-empty only when TypeScript, JavaScript, or Python files were
    /// present in the diff or repo. An empty result with non-empty advisories
    /// is NOT a clean Rust-grade result — it means the preview adapter
    /// analyzed the scope but found nothing actionable at this time.
    /// See RIPR-SPEC-0082.
    pub preview_language_advisories: Vec<PreviewLanguageAdvisory>,
    /// Per-language run-status records for languages that did NOT complete
    /// successfully. Empty when every enabled language ran to completion.
    /// Non-abort contract (Campaign 31 PR 10, #1403): a failure here does not
    /// abort the report.
    pub language_runs: Vec<crate::analysis::LanguageRun>,
    /// When `true`, no analysis scope was provided by the caller (no `--diff`,
    /// `--base`, `--files`, or full-repo mode flag). An empty result in this
    /// state does NOT mean the changed behavior is covered — it means nothing
    /// was analyzed. See RIPR-SPEC-0083.
    pub no_scope_provided: bool,
    /// When `true`, the run analyzed committed history (an explicit `--base`
    /// or the resolved default base) while source or test files had
    /// uncommitted changes. The run read those files as committed at `HEAD`,
    /// so the changes were NOT analyzed, neither in the diff nor as test
    /// evidence. An empty result in this state does NOT mean they are
    /// covered. See RIPR-SPEC-0112.
    pub unanalyzed_working_tree: bool,
    /// The untracked subset of the unanalyzed working-tree state (#5258):
    /// routed source/test files that are neither committed nor staged, so
    /// neither the committed diff nor `--worktree` analyzes them. Lets the
    /// human/GitHub notes name the real repair (staging) instead of offering
    /// `--worktree` for files it cannot see. Cleared together with
    /// `unanalyzed_working_tree` for every non-committed-history mode.
    pub(crate) untracked_working_tree_source_paths: Vec<String>,
    /// The gitignored subset of the excluded working-tree state (#7467):
    /// routed source/test files ignored by `.gitignore`, plus routed files
    /// under ignored directories. Neither the committed-history diff nor the
    /// working-tree diff analyzes them, so the human/GitHub/JSON notes name
    /// them with the force intent-to-add repair (`git add -N` refuses
    /// ignored paths) instead of letting a result read as covering them.
    /// The exclusion itself is unchanged. Cleared together with
    /// `unanalyzed_working_tree` for every mode that is neither
    /// committed-history nor a working-tree read.
    pub(crate) ignored_working_tree_source_paths: Vec<String>,
    /// Python test files in the repository, set only when a changed Rust file
    /// has a `no_static_path` finding (#6340). Human-output context only: ripr
    /// does not link Python tests to Rust changes. Never serialized; no
    /// verdict, class or gate reads it.
    pub(crate) unlinked_python_tests: Option<crate::analysis::UnlinkedPythonTests>,
    /// Repository changes outside an empty nested analysis root (#16956),
    /// computed once by the check use case. Human-output and stderr context
    /// only: never serialized; no verdict, class or gate reads it.
    pub(crate) outside_root_changes: Option<crate::git::OutsideRootChanges>,
    /// Findings withheld because their changed owner opted out (#13819):
    /// `#[mutants::skip]` on the owner function, directly or through
    /// `cfg_attr`. Like suppressed findings, they stay in `findings` (marked
    /// by renderers) while the per-class `summary` buckets count only
    /// findings that are neither suppressed nor withheld. A finding already
    /// suppressed by `--suppression-policy` is not listed again. Empty when
    /// no owner opted out.
    pub(crate) owner_opt_outs: Vec<crate::analysis::owner_opt_out::OwnerOptOut>,
    /// Suppression-policy application outcome (#1441). `Some` only when the
    /// caller passed `--suppression-policy`; findings named here stay in
    /// `findings` (visible, marked suppressed by renderers) while the
    /// per-class `summary` buckets count unsuppressed findings only.
    pub suppression: Option<crate::output::suppressions::CheckSuppressionOutcome>,
    /// Partial diff-scope run state (RIPR-PROP-0019, #1999). `Some` only when
    /// the diff exceeded the partial-selection budget and the run analyzed a
    /// deterministic bounded partition instead of the full diff
    /// (`limited_partial_scope`). In that state `summary`/`findings` cover the
    /// selected partition only, the uninspected accounting on the record is a
    /// lower bound, and the result is never a gate, baseline, badge, or RIPR
    /// Zero input (`gate_eligibility: ineligible`).
    pub partial_scope: Option<crate::analysis::PartialDiffScope>,
    /// The base and head a live-repository diff analyzed (ref and commits,
    /// and whether the diff ended at `HEAD` or at the working tree), named in
    /// every diff-scoped check header. `None` when the input was a diff file,
    /// stdin, a candidate tree, or a repo-scope run.
    pub(crate) analyzed_revisions: Option<crate::analysis::AnalyzedRevisions>,
    /// Producer-owned Rust file-fact cache stats for this check run (#4975).
    /// `None` when the Rust index path did not observe cache work (repo-scope
    /// stub output, or no Rust analysis). Verbose JSON and `-v` stderr project
    /// this; default JSON omits it.
    pub(crate) file_fact_cache: Option<crate::analysis::seam_cache::FileFactCacheStats>,
    /// Preview-language labels the sealed completeness view reports as
    /// boundary-complete (`complete`/`complete_zero`) for this run. Positive
    /// completion evidence for [`PreviewLanguageAdvisory::analyzed`]: an
    /// enabled advisory reads `analyzed` only when its language completed
    /// here, never from the mere absence of a non-success run. Never
    /// serialized; renderers read it beside `language_runs`.
    pub(crate) dispatched_preview_languages: Vec<String>,
}

/// Renders a previously computed [`CheckOutput`] in the requested format.
///
/// Missing auxiliary inputs for badge rendering produce neutral badge output
/// when that is safe for badge generators. Malformed auxiliary inputs still
/// return `Err` so callers do not publish misleading measured badges.
pub fn render_check(output: &CheckOutput, format: &OutputFormat) -> Result<String, String> {
    render_check_with_config(output, format, &RiprConfig::default())
}

pub(crate) fn render_check_with_config(
    output: &CheckOutput,
    format: &OutputFormat,
    config: &RiprConfig,
) -> Result<String, String> {
    output::render::render_check_with_config(output, format, config)
}

/// Unbounded JSON render for in-process consumers (#5203): the internal
/// `pr-evidence` input carries the full finding set regardless of
/// `RIPR_CHECK_FINDINGS_BYTES`. Infallible: no budget parsing, no failure.
pub(crate) fn render_check_json_unbounded(output: &CheckOutput) -> String {
    output::render::render_check_json_unbounded(output, &RiprConfig::default())
}

/// Renders with navigation while reporting repo-scope progress boundaries to
/// `progress` for the full-repo audit-path formats (#4945).
pub(crate) fn render_check_with_config_and_navigation_and_progress(
    output: &CheckOutput,
    format: &OutputFormat,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    progress: Option<&dyn AnalysisProgressSink>,
    provenance: CheckDiffProvenance,
) -> Result<String, String> {
    output::render::render_check_with_config_and_navigation_and_progress(
        output, format, config, drill_in, progress, provenance,
    )
}

#[cfg(test)]
mod tests;

impl CheckOutput {
    /// Producer-recorded test files for the ordered source values of `finding`.
    /// Returns `None` for findings with no matching producer receipt, changed probes/value payloads, or
    /// ambiguous provenance. Unknown individual origins stay `None`.
    pub fn source_value_files(&self, finding: &Finding) -> Option<&[Option<PathBuf>]> {
        self.value_origins.files(finding)
    }

    /// Ids of every finding withheld from actionable output: those an
    /// explicit `--suppression-policy` suppressed (#1441) and those whose
    /// changed owner opted out (#13819). The one set every findings-based
    /// renderer filters on, so the two sources cannot drift apart.
    pub(crate) fn withheld_finding_ids(&self) -> std::collections::BTreeSet<&str> {
        self.suppression
            .iter()
            .flat_map(|outcome| {
                outcome
                    .suppressed
                    .iter()
                    .map(|entry| entry.finding_id.as_str())
            })
            .chain(
                self.owner_opt_outs
                    .iter()
                    .map(|opt_out| opt_out.finding_id.as_str()),
            )
            .collect()
    }
}
