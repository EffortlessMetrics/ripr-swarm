use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::policy::CoverageEnumeration;
use crate::run::{COMMAND_DIAGNOSTIC_DISCLOSURE, CommandDiagnostic};
use crate::run::{ProcessErrorKind, capture_output_without_timeout, capture_process_output};

#[cfg(test)]
use crate::run::run_process_status;

const REPORT_JSON: &str = "target/ripr/reports/precommit-v2.json";
const REPORT_MARKDOWN: &str = "target/ripr/reports/precommit-v2.md";

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum PrecommitFailureKind {
    SourceOrPolicy,
    Infrastructure,
    IncompleteEvidence,
}

impl PrecommitFailureKind {
    fn status(self) -> &'static str {
        match self {
            Self::SourceOrPolicy => "source_or_policy_failure",
            Self::Infrastructure => "infrastructure_failure",
            Self::IncompleteEvidence => "incomplete_evidence",
        }
    }
}

#[derive(Debug)]
struct PrecommitError {
    kind: PrecommitFailureKind,
    message: String,
    diagnostic: Option<Box<CommandDiagnostic>>,
}

impl PrecommitError {
    fn new(kind: PrecommitFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            diagnostic: None,
        }
    }

    fn with_diagnostic(mut self, diagnostic: CommandDiagnostic) -> Self {
        self.diagnostic = Some(Box::new(diagnostic));
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ChangedPath {
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
    pub(crate) origins: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ChangeSet {
    pub(crate) changes: Vec<ChangedPath>,
    pub(crate) complete: bool,
    pub(crate) limitations: Vec<String>,
}

impl ChangeSet {
    fn empty() -> Self {
        Self {
            changes: Vec::new(),
            complete: false,
            limitations: Vec::new(),
        }
    }

    fn paths(&self) -> Vec<String> {
        let mut paths = BTreeSet::new();
        for change in &self.changes {
            paths.insert(change.path.clone());
            if let Some(old_path) = &change.old_path {
                paths.insert(old_path.clone());
            }
        }
        paths.into_iter().collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ImpactPlan {
    pub(crate) impacted_packages: Vec<String>,
    pub(crate) workspace_clippy: bool,
    pub(crate) workspace_widening_reason: Option<String>,
    pub(crate) skipped_reason: Option<String>,
}

impl ImpactPlan {
    fn empty() -> Self {
        Self {
            impacted_packages: Vec::new(),
            workspace_clippy: false,
            workspace_widening_reason: None,
            skipped_reason: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct CommandResult {
    command: String,
    outcome: String,
    detail: Option<String>,
    diagnostic: Option<CommandDiagnostic>,
}

#[derive(Debug, Clone, Serialize)]
struct PrecommitReport {
    schema_version: &'static str,
    composition: &'static str,
    status: String,
    failure_kind: Option<PrecommitFailureKind>,
    repository_root: String,
    head_sha: Option<String>,
    merge_base_ref: Option<String>,
    merge_base_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qualification_scope: Option<serde_json::Value>,
    change_set: ChangeSet,
    impact_plan: ImpactPlan,
    commands: Vec<CommandResult>,
    skipped: Vec<String>,
    limitations: Vec<String>,
    /// Present only when the run ends `hosted_lint_pending`.
    #[serde(skip_serializing_if = "Option::is_none")]
    hosted_lint: Option<HostedLint>,
    /// Lint steps the opt-in has left out so far, by name. A run that ends
    /// any other way lists them as not run (`disclaim_hosted_lint`).
    #[serde(skip)]
    hosted_lint_left: Vec<String>,
    report_digest: String,
}

/// What a `hosted_lint_pending` report still needs (RIPR-SPEC-0280 Rule 13).
#[derive(Debug, Clone, Serialize)]
struct HostedLint {
    left_to_hosted_job: Vec<String>,
    required_job: &'static str,
    dispatch_command: String,
    uncommitted_changes: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoMetadata {
    packages: Vec<CargoPackage>,
    workspace_members: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoPackage {
    id: String,
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<CargoDependency>,
    targets: Vec<CargoTarget>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoDependency {
    name: String,
    package: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoTarget {
    kind: Vec<String>,
}

const TEST_SHARD_SELECTORS_DISCLOSURE: &str = "test-valued covered_by selectors left to the test shards; `verify-test-shards --check-covered-by` must check them against the tests that ran.";

#[derive(Debug, Clone)]
pub(crate) struct PackageRoot {
    pub(crate) name: String,
    pub(crate) relative_root: String,
    pub(crate) dependencies: Vec<String>,
    pub(crate) proc_macro: bool,
}

pub(super) fn run() -> Result<(), String> {
    run_composition(false, None)
}

pub(super) fn run_policy() -> Result<(), String> {
    run_composition(true, None)
}

/// `ci-policy` in a workflow whose test shards list and run the same tests.
pub(super) fn run_policy_beside_test_shards() -> Result<(), String> {
    run_composition(true, Some(CoverageEnumeration::LeaveToTestShards))
}

pub(super) fn run_native_gate(coverage: CoverageEnumeration) -> Result<(), String> {
    if !matches!(coverage, CoverageEnumeration::HostedGate(_)) {
        return Err("packed policy requires a pending native inventory".to_string());
    }
    run_composition(true, Some(coverage))
}

fn run_composition(
    ci_policy: bool,
    native_gate: Option<CoverageEnumeration>,
) -> Result<(), String> {
    let root = repository_root().map_err(|error| error.message)?;
    let hosted_lint = hosted_lint_mode(
        std::env::var_os(HOSTED_LINT_VARIABLE).as_deref(),
        composition_name(ci_policy, native_gate.as_ref()),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let staged = if stages_ripr_clippy(ci_policy, hosted_lint) {
        crate::staged_clippy::host_plan(&root)
    } else {
        None
    };
    run_composition_with(
        root,
        ci_policy,
        native_gate,
        staged.as_ref(),
        hosted_lint,
        &mut |ci_policy, coverage| {
            if ci_policy {
                crate::precommit_policy(true, coverage)
            } else {
                crate::precommit(coverage)
            }
        },
        &mut |program, args| {
            // Hosted `ci-policy` keeps Cargo's own job count (#13705).
            if ci_policy {
                run_status(program, args)
            } else {
                run_status_with_envs(program, args, crate::cargo_job_cap::local_precommit_envs())
            }
        },
    )
}

type StatusRunner<'a> =
    dyn FnMut(&str, &[String]) -> Result<CommandDiagnostic, PrecommitError> + 'a;

/// The composition with its two process-spawning dependencies injected: the
/// existing repository policy gate and the command runner used for the diff
/// checks and Clippy. Production passes the real ones (#8939).
#[cfg(test)]
fn run_composition_in(
    root: PathBuf,
    ci_policy: bool,
    native_gate: Option<CoverageEnumeration>,
    policy: &mut dyn FnMut(bool, CoverageEnumeration) -> Result<(), String>,
    status: &mut StatusRunner<'_>,
) -> Result<(), String> {
    run_composition_with(
        root,
        ci_policy,
        native_gate,
        None,
        HostedLintMode::Off,
        policy,
        status,
    )
}

/// [`run_composition_in`] with the host's staged `ripr` Clippy plan, if any
/// (`staged_clippy`, #14201), and the hosted-lint opt-in (Rule 13), which
/// only the `local_precommit` composition honours.
fn run_composition_with(
    root: PathBuf,
    ci_policy: bool,
    native_gate: Option<CoverageEnumeration>,
    staged: Option<&crate::staged_clippy::Plan>,
    hosted_lint: HostedLintMode,
    policy: &mut dyn FnMut(bool, CoverageEnumeration) -> Result<(), String>,
    status: &mut StatusRunner<'_>,
) -> Result<(), String> {
    let mut report = PrecommitReport {
        schema_version: "0.2",
        composition: composition_name(ci_policy, native_gate.as_ref()),
        status: "running".to_string(),
        failure_kind: None,
        repository_root: "$REPO".to_string(),
        head_sha: None,
        merge_base_ref: None,
        merge_base_sha: None,
        qualification_scope: None,
        change_set: ChangeSet::empty(),
        impact_plan: ImpactPlan::empty(),
        commands: Vec::new(),
        skipped: Vec::new(),
        limitations: Vec::new(),
        hosted_lint: None,
        hosted_lint_left: Vec::new(),
        report_digest: String::new(),
    };
    let local = report.composition == "local_precommit";
    if local && hosted_lint == HostedLintMode::IgnoredOnThisHost {
        eprintln!("{HOSTED_LINT_IGNORED_NOTICE}");
    }
    let hosted_lint = local && hosted_lint == HostedLintMode::On;

    let head_sha = match git_text(&root, &["rev-parse", "HEAD"], "read HEAD") {
        Ok(value) if is_sha(value.trim()) => value.trim().to_string(),
        Ok(value) => {
            return fail_with_report(
                &root,
                &mut report,
                PrecommitFailureKind::IncompleteEvidence,
                "read HEAD",
                format!("git returned a non-SHA HEAD value `{}`", value.trim()),
            );
        }
        Err(error) => {
            return fail_with_report(&root, &mut report, error.kind, "read HEAD", error.message);
        }
    };
    report.head_sha = Some(head_sha);

    let scope = match repo_policy::qualification_scope::load_from_env(&root) {
        Ok(scope) => scope,
        Err(error) => {
            return fail_with_report(
                &root,
                &mut report,
                PrecommitFailureKind::IncompleteEvidence,
                "verify frozen docs qualification inventory",
                error,
            );
        }
    };
    let resolved_base = if let Some(scope) = &scope {
        report.qualification_scope = Some(serde_json::json!({
            "kind": "native_docs_cohort",
            "protected_main": scope.protected_main,
            "accepted_base": scope.accepted_base,
            "event_base": scope.event_base,
            "head": scope.head,
            "inventory_sha256": format!("{:x}", Sha256::digest(scope.bytes())),
            "entries": scope.entries.iter().map(|entry| serde_json::json!({
                "base": entry.base,
                "head": entry.head,
                "paths": entry.changes.len(),
            })).collect::<Vec<_>>(),
        }));
        Ok((
            "frozen_protected_main".to_owned(),
            scope.accepted_base.clone(),
        ))
    } else {
        resolve_merge_base(&root)
    };
    let (merge_base_ref, merge_base_sha) = match resolved_base {
        Ok(value) => value,
        Err(error) => {
            return fail_with_report(
                &root,
                &mut report,
                error.kind,
                "resolve accepted merge base",
                error.message,
            );
        }
    };
    report.merge_base_ref = Some(merge_base_ref);
    report.merge_base_sha = Some(merge_base_sha.clone());

    let discovered = if let Some(scope) = &scope {
        Ok(cohort_change_set(scope))
    } else {
        discover_change_set(&root, &merge_base_sha)
    };
    let change_set = match discovered {
        Ok(value) => value,
        Err(error) => {
            return fail_with_report(
                &root,
                &mut report,
                error.kind,
                "discover complete change set",
                error.message,
            );
        }
    };
    if !change_set.complete {
        return fail_with_report(
            &root,
            &mut report,
            PrecommitFailureKind::IncompleteEvidence,
            "discover complete change set",
            change_set.limitations.join("; "),
        );
    }
    report.change_set = change_set;

    let package_roots = if report
        .change_set
        .paths()
        .iter()
        .any(|path| is_rust_relevant(path))
    {
        let metadata_args = cargo_metadata_args(&root);
        let metadata_command = format_command(
            "cargo",
            &metadata_args.iter().map(String::as_str).collect::<Vec<_>>(),
            &root,
        );
        match load_package_roots(&root) {
            Ok(value) => {
                record_pass(&mut report, &metadata_command);
                value
            }
            Err(error) => {
                return fail_with_report(
                    &root,
                    &mut report,
                    error.kind,
                    metadata_command,
                    error.message,
                );
            }
        }
    } else {
        Vec::new()
    };
    report.impact_plan = build_impact_plan(&report.change_set, &package_roots);

    let mut coverage = keep_skip_only_for_utf8_text(
        coverage_enumeration(ci_policy, &report.change_set, &report.impact_plan),
        &report.change_set,
        |path| std::fs::read(root.join(path)).ok(),
    );
    if coverage == CoverageEnumeration::SkipUnaffectedChangeSet {
        report
            .skipped
            .push(COVERAGE_ENUMERATION_SKIPPED.to_string());
    }
    if coverage == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource {
        let unreached = unreached_coverage_packages(
            &root,
            report.merge_base_sha.as_deref(),
            &report.change_set,
            &report.impact_plan,
            &package_roots,
        );
        if !unreached.is_empty() {
            report
                .skipped
                .push(coverage_packages_unreached_disclosure(&unreached));
            coverage = CoverageEnumeration::EnumerateReachedPackages { unreached };
        }
    }
    if let Some(gate) = native_gate {
        if !ci_policy
            || coverage != CoverageEnumeration::Enumerate
            || !matches!(
                gate,
                CoverageEnumeration::HostedGate(_) | CoverageEnumeration::LeaveToTestShards
            )
        {
            return Err("packed policy requires full hosted qualification".to_string());
        }
        report.skipped.push(
            if gate == CoverageEnumeration::LeaveToTestShards {
                TEST_SHARD_SELECTORS_DISCLOSURE
            } else {
                "full_proof_pending; the packed producer must provide the remaining RIPR declarations."
            }
            .to_string(),
        );
        coverage = gate;
    }
    let policy_result = policy(ci_policy, coverage);
    // #8793: a file-policy instrument failure (cargo lock wait or timeout)
    // alone is infrastructure state, not a source failure. The outer checks
    // still run; the failure is recorded now so any later report keeps it, and
    // the run still fails at the end.
    let mut deferred_instrument = None;
    match policy_result {
        Ok(()) => record_pass(&mut report, "existing repository policy precommit"),
        Err(error) if error.starts_with(crate::PRECOMMIT_INSTRUMENT_PREFIX) => {
            report.limitations.push(error.clone());
            record_failure(&mut report, "existing repository policy precommit", &error);
            deferred_instrument = Some(error);
        }
        Err(error) => {
            return fail_with_report(
                &root,
                &mut report,
                PrecommitFailureKind::SourceOrPolicy,
                "existing repository policy precommit",
                error,
            );
        }
    }

    let committed_diff = format!("{}...HEAD", merge_base_sha);
    let diff_checks = [
        vec!["diff".to_string(), "--check".to_string(), committed_diff],
        vec![
            "diff".to_string(),
            "--cached".to_string(),
            "--check".to_string(),
        ],
        vec!["diff".to_string(), "--check".to_string()],
    ];
    for args in diff_checks {
        let arg_refs = args.iter().map(String::as_str).collect::<Vec<_>>();
        let command = format_command("git", &arg_refs, &root);
        match status("git", &git_args_owned(&root, &args)) {
            Ok(diagnostic) => record_diagnostic_pass(&mut report, &command, diagnostic, &root),
            Err(error) => {
                return fail_with_diagnostic_report(
                    &root,
                    &mut report,
                    error.kind,
                    command,
                    error.message,
                    error.diagnostic,
                );
            }
        }
    }

    if let Some(notice) = hosted_lint_start_notice(hosted_lint, &report.impact_plan) {
        eprintln!("{notice}");
    }
    if ci_policy {
        report.skipped.push(
            "formatting is outside ci-policy; CI must run its explicit cargo fmt --check obligation".to_string(),
        );
        report.skipped.push(
            "local selected Clippy is outside ci-policy; CI must run its explicit cargo clippy --workspace --all-targets -- -D warnings obligation".to_string(),
        );
    } else if hosted_lint && report.impact_plan.workspace_clippy {
        report
            .hosted_lint_left
            .push(WORKSPACE_CLIPPY_STEP.to_string());
    } else if report.impact_plan.workspace_clippy {
        let args = workspace_clippy_args(&root);
        run_clippy(&root, &mut report, status, args, &[])?;
    } else if report.impact_plan.impacted_packages.is_empty() {
        let reason = report
            .impact_plan
            .skipped_reason
            .clone()
            .unwrap_or_else(|| "no impacted package".to_string());
        report.skipped.push(reason);
    } else {
        let packages = report.impact_plan.impacted_packages.clone();
        for (index, package) in packages.iter().enumerate() {
            if hosted_lint && package == "ripr" {
                report.hosted_lint_left.push(package_clippy_step(package));
                continue;
            }
            match staged.filter(|_| package == "ripr") {
                Some(plan) => run_staged_ripr_clippy(
                    &root,
                    &mut report,
                    status,
                    plan,
                    &packages[index + 1..],
                )?,
                None => run_clippy(
                    &root,
                    &mut report,
                    status,
                    package_clippy_args(&root, package),
                    &packages[index + 1..],
                )?,
            }
        }
    }
    if hosted_lint && plan_lints_rust_only_ripr(&report.impact_plan) {
        report
            .hosted_lint_left
            .push(RUST_ONLY_RIPR_CLIPPY_STEP.to_string());
    } else if !ci_policy && plan_lints_rust_only_ripr(&report.impact_plan) {
        run_clippy(
            &root,
            &mut report,
            status,
            rust_only_ripr_lib_clippy_args(&root),
            &[],
        )?;
    }
    if !ci_policy {
        run_ripr_contract_tests(&root, &mut report, status, scope.is_some())?;
    }

    if let Some(error) = deferred_instrument {
        report.status = PrecommitFailureKind::Infrastructure.status().to_string();
        report.failure_kind = Some(PrecommitFailureKind::Infrastructure);
        disclaim_hosted_lint(&mut report);
        return match write_report(&root, &report) {
            Ok(()) => Err(error),
            Err(report_error) => Err(format!(
                "{error}; failed to publish current report: {report_error}"
            )),
        };
    }
    let left = std::mem::take(&mut report.hosted_lint_left);
    if !left.is_empty() {
        // The steps were not run here, so the run is not a pass.
        for step in &left {
            report
                .skipped
                .push(format!("{step} {HOSTED_LINT_SKIPPED_REASON}"));
        }
        // The full name: a short one reads `heads/x` beside a tag `x`.
        let head_ref = git_text(
            &root,
            &["symbolic-ref", "--quiet", "HEAD"],
            "read current branch",
        )
        .ok();
        let pending = HostedLint {
            left_to_hosted_job: left,
            required_job: HOSTED_LINT_JOB,
            dispatch_command: hosted_lint_dispatch_command(head_ref.as_deref()),
            uncommitted_changes: has_uncommitted_changes(&report.change_set),
        };
        report.status = HOSTED_LINT_PENDING_STATUS.to_string();
        let notice = hosted_lint_notice(&pending);
        report.hosted_lint = Some(pending);
        write_report(&root, &report)?;
        eprintln!("precommit: {notice}");
        return Ok(());
    }
    report.status = if report.composition == "ci_policy_native_gate" {
        "full_proof_pending".to_string()
    } else {
        "pass".to_string()
    };
    write_report(&root, &report)
}

/// Opt-in switch of RIPR-SPEC-0280 Rule 13: exactly `1` leaves the lint the
/// hosted `Focused checks` job repeats unit for unit to that job.
const HOSTED_LINT_VARIABLE: &str = "RIPR_PRECOMMIT_HOSTED_LINT";
const HOSTED_LINT_PENDING_STATUS: &str = "hosted_lint_pending";
/// The job of `.github/workflows/focused-tests.yml` that runs the lint.
const HOSTED_LINT_JOB: &str = "Focused checks (format, Clippy, goldens)";
const HOSTED_LINT_SKIPPED_REASON: &str = "left to the hosted Focused checks job";
const HOSTED_LINT_START_NOTICE: &str = "precommit: RIPR_PRECOMMIT_HOSTED_LINT=1: this plan's workspace, ripr and Rust-only ripr library Clippy steps are not run here; they are left to the hosted Focused checks job and this run will not report pass";
const HOSTED_LINT_IGNORED_NOTICE: &str = "precommit: RIPR_PRECOMMIT_HOSTED_LINT=1 is ignored on this host: the hosted Focused checks job runs on x86_64 Linux and does not lint code built only for another system or processor, so the full local lint runs";
const WORKSPACE_CLIPPY_STEP: &str = "workspace Clippy";
const RUST_ONLY_RIPR_CLIPPY_STEP: &str =
    "Rust-only ripr library Clippy (--no-default-features --features lang-rust)";

fn package_clippy_step(package: &str) -> String {
    format!("Clippy for {package}")
}

/// What the opt-in does in one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostedLintMode {
    Off,
    On,
    /// Asked for on a host the hosted job does not stand in for: any host
    /// that is not x86_64 Linux.
    IgnoredOnThisHost,
}

fn composition_name(ci_policy: bool, native_gate: Option<&CoverageEnumeration>) -> &'static str {
    if matches!(native_gate, Some(CoverageEnumeration::HostedGate(_))) {
        "ci_policy_native_gate"
    } else if ci_policy {
        "ci_policy"
    } else {
        "local_precommit"
    }
}

/// The opt-in is the variable set to exactly `1`, in the `local_precommit`
/// composition. The hosted job runs on x86_64 Linux only, so on another
/// system or processor it would not repeat the lint of code built only there
/// (`cfg(target_arch = "aarch64")` blocks, for one): the variable is then
/// ignored and the full local lint runs. `host_os` and `host_arch` are
/// `std::env::consts::OS` and `ARCH`.
fn hosted_lint_mode(
    value: Option<&std::ffi::OsStr>,
    composition: &str,
    host_os: &str,
    host_arch: &str,
) -> HostedLintMode {
    if composition != "local_precommit" || !value.is_some_and(|value| value == "1") {
        HostedLintMode::Off
    } else if host_os == "linux" && host_arch == "x86_64" {
        HostedLintMode::On
    } else {
        HostedLintMode::IgnoredOnThisHost
    }
}

/// Hosted `ci-policy` runs no Clippy, so it never stages one. Neither does a
/// run that leaves the `ripr` lint to the hosted job.
fn stages_ripr_clippy(ci_policy: bool, hosted_lint: HostedLintMode) -> bool {
    !ci_policy && hosted_lint != HostedLintMode::On
}

/// The line printed before the lint stage, only when the plan has a step the
/// opt-in leaves out.
fn hosted_lint_start_notice(hosted_lint: bool, plan: &ImpactPlan) -> Option<&'static str> {
    (hosted_lint && plan_lints_rust_only_ripr(plan)).then_some(HOSTED_LINT_START_NOTICE)
}

/// Whether the run read anything that is not in a commit. The hosted job
/// lints only what is pushed.
fn has_uncommitted_changes(change_set: &ChangeSet) -> bool {
    change_set
        .changes
        .iter()
        .any(|change| change.origins.iter().any(|origin| origin != "committed"))
}

/// A run that did not end `hosted_lint_pending` makes no claim about the
/// hosted job: the steps the opt-in left out are listed as not run.
fn disclaim_hosted_lint(report: &mut PrecommitReport) {
    for step in std::mem::take(&mut report.hosted_lint_left) {
        report.skipped.push(format!("{step} was not run"));
    }
}

/// The dispatch that starts the hosted job. `head_ref` is the full symbolic
/// name of `HEAD`. The branch is filled in only when that is a branch with a
/// plain name; a detached `HEAD` or anything else keeps the placeholder.
fn hosted_lint_dispatch_command(head_ref: Option<&str>) -> String {
    let branch = head_ref
        .and_then(|name| name.trim().strip_prefix("refs/heads/"))
        .filter(|name| {
            !name.is_empty()
                && !name.starts_with('-')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
        });
    format!(
        "gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref={}",
        branch.unwrap_or("<branch>")
    )
}

/// The closing text of a pending run, for stderr and the markdown report.
fn hosted_lint_notice(pending: &HostedLint) -> String {
    format!(
        "{HOSTED_LINT_PENDING_STATUS}: not run here and not passed: {}. {}Commit and push these changes first, then start the hosted job with `{}` (the ref is the branch name on the remote) and wait for `{}` to succeed on the commit that holds them before applying `merge-ready`.",
        pending.left_to_hosted_job.join("; "),
        if pending.uncommitted_changes {
            "This run included uncommitted changes; the hosted job lints only what is pushed. "
        } else {
            ""
        },
        pending.dispatch_command,
        pending.required_job
    )
}

fn fail_with_report(
    root: &Path,
    report: &mut PrecommitReport,
    kind: PrecommitFailureKind,
    command: impl Into<String>,
    detail: impl Into<String>,
) -> Result<(), String> {
    fail_with_diagnostic_report(root, report, kind, command, detail, None)
}

fn fail_with_diagnostic_report(
    root: &Path,
    report: &mut PrecommitReport,
    kind: PrecommitFailureKind,
    command: impl Into<String>,
    detail: impl Into<String>,
    diagnostic: Option<Box<CommandDiagnostic>>,
) -> Result<(), String> {
    let detail = detail.into();
    let command = command.into();
    report.status = kind.status().to_string();
    report.failure_kind = Some(kind);
    report.limitations.push(detail.clone());
    disclaim_hosted_lint(report);
    // The ripr contract tests run after every Clippy step, so their own
    // failure adds no unrun Clippy row here. A step the hosted-lint opt-in
    // left out is unrun whatever failed; `disclaim_hosted_lint` lists it.
    let after_clippy = is_ripr_contract_tests(&command);
    let before_clippy = !after_clippy && !command.contains("clippy");
    if before_clippy && report.impact_plan.workspace_clippy {
        report
            .skipped
            .push("workspace Clippy was not run".to_string());
    } else if before_clippy {
        for package in &report.impact_plan.impacted_packages {
            report
                .skipped
                .push(format!("Clippy for {package} was not run"));
        }
    }
    // #19956: the Rust-only ripr library Clippy runs after the selected
    // Clippy, so any earlier failure, including a default-feature Clippy
    // failure, leaves it unrun.
    if !after_clippy
        && plan_lints_rust_only_ripr(&report.impact_plan)
        && !is_rust_only_ripr_clippy(&command)
    {
        report
            .skipped
            .push(RUST_ONLY_RIPR_CLIPPY_SKIPPED.to_string());
    }
    // #19956: the ripr contract tests run last. A ci-policy run never selects
    // them, so it does not list them as unrun either.
    if !after_clippy
        && report.composition == "local_precommit"
        && report.qualification_scope.is_none()
        && ripr_contract_tests_trigger(&report.change_set.paths()).is_some()
    {
        report.skipped.push(RIPR_CONTRACT_TESTS_NOT_RUN.to_string());
    }
    record_failure(report, &command, &detail);
    if let Some(entry) = report.commands.last_mut() {
        entry.diagnostic = diagnostic.map(|value| redact_diagnostic(*value, root));
    }
    let report_error = write_report(root, report).err();
    match report_error {
        Some(error) => Err(format!(
            "{detail}; failed to publish current report: {error}"
        )),
        None => Err(detail),
    }
}

fn run_clippy(
    root: &Path,
    report: &mut PrecommitReport,
    status: &mut StatusRunner<'_>,
    args: Vec<String>,
    remaining_packages: &[String],
) -> Result<(), String> {
    let command = format_command(
        "cargo",
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
    );
    match status("cargo", &args) {
        Ok(diagnostic) => {
            record_diagnostic_pass(report, &command, diagnostic, root);
            Ok(())
        }
        Err(error) => {
            for package in remaining_packages {
                report
                    .skipped
                    .push(format!("Clippy for {package} was not run"));
            }
            fail_with_diagnostic_report(
                root,
                report,
                error.kind,
                command,
                error.message,
                error.diagnostic,
            )
        }
    }
}

/// `clippy -p ripr --all-targets` in stages that fit a memory-constrained
/// host: every other target first, then the lib-test unit once per area
/// group (`staged_clippy`). A finding the whole unit would report fails the
/// run; so does a finding or a pass that cannot be judged.
fn run_staged_ripr_clippy(
    root: &Path,
    report: &mut PrecommitReport,
    status: &mut StatusRunner<'_>,
    plan: &crate::staged_clippy::Plan,
    remaining_packages: &[String],
) -> Result<(), String> {
    use crate::staged_clippy::{Pass, compiled_since, failing_findings, pass_findings};

    eprintln!(
        "precommit: host memory is below 24 GiB; linting the ripr lib tests in {} passes that together cover every test (set {}=1 to lint them as one unit)",
        plan.groups.len(),
        crate::staged_clippy::WHOLE_UNIT_VARIABLE
    );
    for args in crate::staged_clippy::other_target_args(root, plan) {
        run_clippy(root, report, status, args, remaining_packages)?;
    }
    let mut passes = Vec::new();
    let mut unreadable = Vec::new();
    let mut unlisted = Vec::new();
    let mut failed_commands = Vec::new();
    let mut last = None;
    for group in 0..plan.groups.len() {
        let args = crate::staged_clippy::lib_test_pass_args(root, plan, group);
        let command = format_command(
            "cargo",
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
            root,
        );
        let started = crate::staged_clippy::pass_start(&plan.target_dir);
        let outcome = status("cargo", &args);
        let compiled = started.and_then(|started| compiled_since(plan, group, started));
        let findings = match outcome {
            Ok(diagnostic) => {
                record_diagnostic_pass(report, &command, diagnostic, root);
                None
            }
            Err(error) if matches!(error.kind, PrecommitFailureKind::SourceOrPolicy) => {
                let findings = pass_findings(&error.message).unwrap_or_else(|reason| {
                    unreadable.push(format!(
                        "lib-test pass {} of {}: {reason}",
                        group + 1,
                        plan.groups.len()
                    ));
                    Default::default()
                });
                failed_commands.push(command.clone());
                last = Some((command.clone(), error));
                Some(findings)
            }
            Err(error) => {
                for package in remaining_packages {
                    report
                        .skipped
                        .push(format!("Clippy for {package} was not run"));
                }
                return fail_with_diagnostic_report(
                    root,
                    report,
                    error.kind,
                    command,
                    error.message,
                    error.diagnostic,
                );
            }
        };
        if let Err(reason) = &compiled {
            unlisted.push(format!(
                "lib-test pass {} of {}: {reason}",
                group + 1,
                plan.groups.len()
            ));
        }
        passes.push(Pass {
            findings,
            compiled: compiled.ok(),
        });
    }
    let Some((command, error)) = last else {
        return Ok(());
    };
    // A pass's file list matters only when some finding is judged across
    // passes; then one unknown list, of a passing pass too, settles nothing.
    if passes.iter().any(|pass| {
        pass.findings
            .as_ref()
            .is_some_and(|findings| findings.has_usage_findings())
    }) {
        unreadable.append(&mut unlisted);
    }
    // The findings that were read are shown beside what could not be judged.
    let mut failing = failing_findings(&passes, &|file| {
        std::fs::read_to_string(root.join(file)).ok()
    });
    failing.extend(unreadable.into_iter().map(|reason| {
        format!(
            "staged Clippy could not judge its findings ({reason}); set {}=1 to lint the unit whole",
            crate::staged_clippy::WHOLE_UNIT_VARIABLE
        )
    }));
    if failing.is_empty() {
        // Every finding was one a pass reports only because it leaves the
        // other groups' tests out; the whole unit does not report it.
        for command in &failed_commands {
            record_pass(report, command);
        }
        return Ok(());
    }
    for package in remaining_packages {
        report
            .skipped
            .push(format!("Clippy for {package} was not run"));
    }
    fail_with_diagnostic_report(
        root,
        report,
        PrecommitFailureKind::SourceOrPolicy,
        command,
        format!(
            "staged cargo clippy -p ripr (lib tests) failed with {} finding(s):\n{}",
            failing.len(),
            failing.join("\n\n")
        ),
        error.diagnostic,
    )
}

fn repository_root() -> Result<PathBuf, PrecommitError> {
    let args = vec!["rev-parse".to_string(), "--show-toplevel".to_string()];
    let output = capture_process_output("git", &args, &[]).map_err(|error| {
        PrecommitError::new(
            match error.kind {
                ProcessErrorKind::Launch => PrecommitFailureKind::Infrastructure,
                ProcessErrorKind::Exit => PrecommitFailureKind::IncompleteEvidence,
            },
            format!("git could not resolve repository root: {}", error.message),
        )
    })?;
    let root = String::from_utf8_lossy(&output).trim().to_string();
    if root.is_empty() {
        return Err(PrecommitError::new(
            PrecommitFailureKind::IncompleteEvidence,
            "git returned an empty repository root",
        ));
    }
    fs::canonicalize(&root).map_err(|error| {
        PrecommitError::new(
            PrecommitFailureKind::Infrastructure,
            format!("canonicalize repository root `{root}`: {error}"),
        )
    })
}

const MERGE_BASE_RECOVERY_FETCH: &str = "git fetch origin main:refs/remotes/origin/main";

fn merge_base_unavailable_message(failure_details: &str) -> String {
    format!(
        "no accepted merge base was available: {failure_details}. \
Precommit needs a locally available `origin/main` or `main` commit that shares Git history with HEAD. \
Repository policy checks and Clippy did not run. \
If `origin` tracks the default branch, you can recover with: `{MERGE_BASE_RECOVERY_FETCH}` \
(only when you are authorized to fetch; precommit does not run fetch for you)."
    )
}

fn resolve_merge_base(root: &Path) -> Result<(String, String), PrecommitError> {
    let mut failures = Vec::new();
    let mut infrastructure_failures = 0;
    for base in ["origin/main", "main"] {
        match git_text(root, &["merge-base", base, "HEAD"], "resolve merge base") {
            Ok(value) if is_sha(value.trim()) => {
                return Ok((base.to_string(), value.trim().to_string()));
            }
            Ok(value) => failures.push(format!("{base}: malformed output `{}`", value.trim())),
            Err(error) => {
                if matches!(error.kind, PrecommitFailureKind::Infrastructure) {
                    infrastructure_failures += 1;
                    failures.push(format!("{base}: {}", error.message));
                } else {
                    failures.push(format!(
                        "{base}: unavailable or incomplete ({})",
                        error.message
                    ));
                }
            }
        }
    }
    Err(PrecommitError::new(
        if infrastructure_failures == 2 {
            PrecommitFailureKind::Infrastructure
        } else {
            PrecommitFailureKind::IncompleteEvidence
        },
        merge_base_unavailable_message(&failures.join("; ")),
    ))
}

fn cohort_change_set(scope: &repo_policy::qualification_scope::Scope) -> ChangeSet {
    let mut changes = Vec::new();
    for entry in &scope.entries {
        for change in &entry.changes {
            let kind = match change.status.as_str() {
                "A" => "added",
                "D" => "deleted",
                _ => "modified",
            };
            changes.push(ChangedPath {
                kind: kind.to_owned(),
                path: change.path.clone(),
                old_path: None,
                origins: vec![format!("native_entry:{}..{}", entry.base, entry.head)],
            });
        }
    }
    ChangeSet {
        changes: deduplicate_changes(changes),
        complete: true,
        limitations: Vec::new(),
    }
}

fn discover_change_set(root: &Path, merge_base: &str) -> Result<ChangeSet, PrecommitError> {
    let committed_range = format!("{merge_base}...HEAD");
    let commands = [
        (
            "committed",
            vec![
                "diff",
                "--name-status",
                "-z",
                "--find-renames",
                committed_range.as_str(),
            ],
        ),
        (
            "staged",
            vec!["diff", "--cached", "--name-status", "-z", "--find-renames"],
        ),
        (
            "unstaged",
            vec!["diff", "--name-status", "-z", "--find-renames"],
        ),
    ];
    let mut changes = Vec::new();
    for (origin, args) in commands {
        let bytes = git_bytes(root, &args, "discover git change set")?;
        changes.extend(parse_name_status_z(&bytes, origin)?);
    }
    let untracked = git_bytes(
        root,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        "discover untracked files",
    )?;
    for path in split_nul(&untracked) {
        if !path.is_empty() {
            changes.push(ChangedPath {
                kind: "untracked".to_string(),
                path: normalize_repo_path(path),
                old_path: None,
                origins: vec!["untracked".to_string()],
            });
        }
    }
    Ok(ChangeSet {
        changes: deduplicate_changes(changes),
        complete: true,
        limitations: Vec::new(),
    })
}

fn parse_name_status_z(bytes: &[u8], origin: &str) -> Result<Vec<ChangedPath>, PrecommitError> {
    let fields = split_nul(bytes);
    let mut changes = Vec::new();
    let mut index = 0;
    while index < fields.len() {
        let status = fields[index];
        index += 1;
        if status.is_empty() {
            continue;
        }
        let status_text = String::from_utf8_lossy(status);
        let code = status_text.chars().next().unwrap_or(' ');
        let kind = match code {
            'A' => "added",
            'M' => "modified",
            'D' => "deleted",
            'R' => "renamed",
            'C' => "copied",
            _ => {
                return Err(PrecommitError::new(
                    PrecommitFailureKind::IncompleteEvidence,
                    format!("malformed Git name-status code `{status_text}`"),
                ));
            }
        };
        if matches!(code, 'R' | 'C') {
            let old = fields.get(index).copied().unwrap_or_default();
            let new = fields.get(index + 1).copied().unwrap_or_default();
            index += 2;
            if old.is_empty() || new.is_empty() {
                return Err(PrecommitError::new(
                    PrecommitFailureKind::IncompleteEvidence,
                    format!("Git {kind} record omitted one side of a path identity"),
                ));
            }
            changes.push(ChangedPath {
                kind: kind.to_string(),
                path: normalize_repo_path(new),
                old_path: Some(normalize_repo_path(old)),
                origins: vec![origin.to_string()],
            });
        } else {
            let path = fields.get(index).copied().unwrap_or_default();
            index += 1;
            if path.is_empty() {
                return Err(PrecommitError::new(
                    PrecommitFailureKind::IncompleteEvidence,
                    format!("Git {kind} record omitted its path"),
                ));
            }
            changes.push(ChangedPath {
                kind: kind.to_string(),
                path: normalize_repo_path(path),
                old_path: None,
                origins: vec![origin.to_string()],
            });
        }
    }
    Ok(changes)
}

fn split_nul(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect()
}

fn deduplicate_changes(changes: Vec<ChangedPath>) -> Vec<ChangedPath> {
    let mut merged: BTreeMap<(String, String, Option<String>), BTreeSet<String>> = BTreeMap::new();
    for change in changes {
        merged
            .entry((change.kind, change.path, change.old_path))
            .or_default()
            .extend(change.origins);
    }
    merged
        .into_iter()
        .map(|((kind, path, old_path), origins)| ChangedPath {
            kind,
            path,
            old_path,
            origins: origins.into_iter().collect(),
        })
        .collect()
}

fn load_package_roots(root: &Path) -> Result<Vec<PackageRoot>, PrecommitError> {
    let args = cargo_metadata_args(root);
    let output = cargo_bytes(&args, "load cargo metadata")?;
    let metadata: CargoMetadata = serde_json::from_slice(&output).map_err(|error| {
        PrecommitError::new(
            PrecommitFailureKind::IncompleteEvidence,
            format!("cargo metadata returned malformed JSON: {error}"),
        )
    })?;
    package_roots_from_metadata(metadata, root)
}

fn package_roots_from_metadata(
    metadata: CargoMetadata,
    root: &Path,
) -> Result<Vec<PackageRoot>, PrecommitError> {
    let mut roots = Vec::new();
    let workspace_members = metadata
        .workspace_members
        .into_iter()
        .collect::<BTreeSet<_>>();
    let package_names = metadata
        .packages
        .iter()
        .map(|package| (package.id.clone(), package.name.clone()))
        .collect::<BTreeMap<_, _>>();
    for package in metadata
        .packages
        .into_iter()
        .filter(|package| workspace_members.contains(&package.id))
    {
        let Some(parent) = package.manifest_path.parent() else {
            return Err(PrecommitError::new(
                PrecommitFailureKind::IncompleteEvidence,
                format!("package `{}` manifest has no parent", package.name),
            ));
        };
        let canonical_parent = fs::canonicalize(parent).map_err(|error| {
            PrecommitError::new(
                PrecommitFailureKind::IncompleteEvidence,
                format!("canonicalize package `{}` path: {error}", package.name),
            )
        })?;
        let relative = canonical_parent.strip_prefix(root).map_err(|error| {
            PrecommitError::new(
                PrecommitFailureKind::IncompleteEvidence,
                format!("package `{}` is outside repository: {error}", package.name),
            )
        })?;
        let dependencies = package
            .dependencies
            .into_iter()
            .map(|dependency| {
                dependency
                    .package
                    .and_then(|id| package_names.get(&id).cloned())
                    .unwrap_or(dependency.name)
            })
            .collect();
        let proc_macro = package
            .targets
            .iter()
            .any(|target| target.kind.iter().any(|kind| kind == "proc-macro"));
        roots.push(PackageRoot {
            name: package.name,
            relative_root: normalize_path(relative),
            dependencies,
            proc_macro,
        });
    }
    roots.sort_by(|left, right| {
        right
            .relative_root
            .len()
            .cmp(&left.relative_root.len())
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(roots)
}

fn cargo_metadata_args(root: &Path) -> Vec<String> {
    vec![
        "metadata".to_string(),
        "--format-version".to_string(),
        "1".to_string(),
        // The planner consumes only workspace-member packages and their
        // declared dependencies (#8233); the resolved external graph is
        // never read, so do not pay to serialize it.
        "--no-deps".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
    ]
}

pub(crate) fn build_impact_plan(change_set: &ChangeSet, roots: &[PackageRoot]) -> ImpactPlan {
    // Fail closed (#14644 D): an incomplete inventory cannot establish that a
    // narrower package set covers the change, so widen rather than claim
    // an impacted pass. `run_composition` already rejects incomplete sets
    // before this point; this keeps the planner itself safe for reuse.
    if !change_set.complete {
        return ImpactPlan {
            impacted_packages: Vec::new(),
            workspace_clippy: true,
            workspace_widening_reason: Some(
                "incomplete change set: cannot establish impacted scope".to_string(),
            ),
            skipped_reason: None,
        };
    }
    let paths = change_set.paths();
    if let Some(reason) = workspace_widening_reason(&paths) {
        return ImpactPlan {
            impacted_packages: Vec::new(),
            workspace_clippy: true,
            workspace_widening_reason: Some(reason),
            skipped_reason: None,
        };
    }
    let mut packages = BTreeSet::new();
    let mut widen_dependents = BTreeSet::new();
    for path in &paths {
        if !is_rust_relevant(path) {
            continue;
        }
        if let Some(owner) = nearest_package(path, roots) {
            packages.insert(owner.name.clone());
            if path.ends_with(".rs")
                || path.ends_with("Cargo.toml")
                || path.ends_with("build.rs")
                || owner.proc_macro
            {
                widen_dependents.insert(owner.name.clone());
            }
        } else if !roots.is_empty() {
            // Fail closed (#14644 D): with a known package graph, a
            // Rust-relevant path with no owner cannot be established as covered
            // by any impacted set. The empty-roots case keeps its pinned
            // explicit skip (#8233); `check-fast` refuses that skip when
            // a Rust surface changed (see `check_fast_gates`).
            return ImpactPlan {
                impacted_packages: Vec::new(),
                workspace_clippy: true,
                workspace_widening_reason: Some(format!(
                    "unknown package owner for Rust path: {path}"
                )),
                skipped_reason: None,
            };
        }
    }
    for package in widen_dependents {
        packages.extend(reverse_dependents(&package, roots));
    }
    let skipped_reason = if packages.is_empty() {
        Some("Clippy skipped: no Rust package or workspace-wide Rust surface changed.".to_string())
    } else {
        None
    };
    ImpactPlan {
        impacted_packages: packages.into_iter().collect(),
        workspace_clippy: false,
        workspace_widening_reason: None,
        skipped_reason,
    }
}

/// Impact plan for `check-fast`'s committed file inventory (#14644 D).
/// The selector has already failed closed on any Git error, so its
/// inventory is complete; the planner's own incomplete/unknown fallbacks
/// above still widen rather than claim a narrower pass.
pub(crate) fn impact_plan_for_files(files: &[String], roots: &[PackageRoot]) -> ImpactPlan {
    let change_set = ChangeSet {
        changes: files
            .iter()
            .map(|path| ChangedPath {
                kind: "modified".to_string(),
                path: path.clone(),
                old_path: None,
                origins: vec!["committed".to_string()],
            })
            .collect(),
        complete: true,
        limitations: Vec::new(),
    };
    build_impact_plan(&change_set, roots)
}

/// Load package roots and plan for `check-fast`; any metadata failure is
/// returned as a plain error so the caller fails closed instead of
/// falling back to (or claiming) a narrower selection.
pub(crate) fn check_fast_impact_plan(root: &Path, files: &[String]) -> Result<ImpactPlan, String> {
    // `package_roots_from_metadata` strips canonical package parents from
    // this root, so a relative (`.`) or `..`-carrying root must be
    // canonicalized first; `precommit` already passes a canonical root,
    // while `check-fast` passes `.` (#14644 D).
    let root = fs::canonicalize(root)
        .map_err(|error| format!("canonicalize repository root `{}`: {error}", root.display()))?;
    let roots = load_package_roots(&root).map_err(|error| error.message)?;
    Ok(impact_plan_for_files(files, &roots))
}

/// One Clippy invocation per element: the workspace invocation when the
/// plan widened, otherwise one `-p` invocation per impacted package.
/// An empty plan yields no invocation (the caller discloses the skip).
pub(crate) fn clippy_invocations(root: &Path, plan: &ImpactPlan) -> Vec<Vec<String>> {
    if plan.workspace_clippy {
        vec![workspace_clippy_args(root)]
    } else if plan.impacted_packages.is_empty() {
        Vec::new()
    } else {
        plan.impacted_packages
            .iter()
            .map(|package| package_clippy_args(root, package))
            .collect()
    }
}

/// Human-readable disclosure of what the plan will and will not establish.
pub(crate) fn impact_plan_disclosure(plan: &ImpactPlan) -> String {
    if plan.workspace_clippy {
        format!(
            "Impact plan: workspace Clippy ({})",
            plan.workspace_widening_reason
                .as_deref()
                .unwrap_or("workspace-wide surface changed")
        )
    } else if plan.impacted_packages.is_empty() {
        format!(
            "Impact plan: no impacted package; {}",
            plan.skipped_reason
                .as_deref()
                .unwrap_or("Clippy skipped: no impacted package.")
        )
    } else {
        format!(
            "Impact plan: Clippy scoped to impacted package(s): {} (reverse dependents included; not a full-workspace pass)",
            plan.impacted_packages.join(", ")
        )
    }
}

/// Skipped-row text for a local run that built no `covered_by` test binary.
const COVERAGE_ENUMERATION_SKIPPED: &str = "check-file-policy did not build or list test-valued covered_by selectors: only readable UTF-8 text changed, no Rust source, manifest, workspace-wide Rust control file or policy/ path changed, and no path was deleted or renamed. This run supplies no fresh listing.";

/// Whether this run must build test binaries to enumerate the test-valued
/// `covered_by` selectors (#13705).
///
/// A selector's listing depends on Rust sources, manifests, the workspace-wide
/// Rust control files, the policy declarations and the existence of every
/// tracked file a Rust source names with `include_str!`. When the complete
/// local change set touches none of them and deletes or renames no path, the
/// listing equals the merge base's, which
/// hosted qualification already enumerated, so the build is skipped. This is
/// the same premise that skips local Clippy. Any other local run enumerates,
/// resolving library unit-test selectors in source where it can, because the
/// `ripr` library test build does not fit a 15 GB container. Every `ci-policy`
/// run enumerates in full: hosted qualification never skips or substitutes.
fn coverage_enumeration(
    ci_policy: bool,
    change_set: &ChangeSet,
    plan: &ImpactPlan,
) -> CoverageEnumeration {
    let rust_or_policy_changed = change_set
        .paths()
        .iter()
        .any(|path| is_rust_relevant(path) || path_is_under(path, "policy"));
    if ci_policy {
        CoverageEnumeration::Enumerate
    } else if !change_set.complete
        || plan.workspace_clippy
        || !plan.impacted_packages.is_empty()
        || rust_or_policy_changed
        || removes_a_tracked_path(change_set)
    {
        // Local runs do not build a library test target for a selector that
        // resolves in source; hosted qualification lists it.
        CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource
    } else {
        CoverageEnumeration::SkipUnaffectedChangeSet
    }
}

/// Whether the change set deletes or renames away any path.
///
/// Rust sources read tracked non-Rust files at compile time
/// (`include_str!("../../docs/PR_AUTOMATION.md")` and many more), so deleting
/// or renaming a document can break a test binary's compilation and therefore
/// its listing without touching any Rust path (#17698 review). Editing,
/// adding or copying a file keeps every path a build could name, so only a
/// removal forfeits the unaffected-change-set skip. Merge-queue cohorts list
/// changes with `--no-renames`, so a queued rename arrives as a deletion.
fn removes_a_tracked_path(change_set: &ChangeSet) -> bool {
    change_set
        .changes
        .iter()
        .any(|change| matches!(change.kind.as_str(), "deleted" | "renamed"))
}

/// Keeps an unaffected-change-set skip only when every changed path that still
/// exists is valid UTF-8.
///
/// `include_str!` compiles only valid UTF-8, so an edit that leaves a tracked
/// document's path in place but adds an invalid byte can still break a test
/// binary that embeds it (#17698 review). `check-text-encoding` rejects only a
/// BOM, so the decision reads the changed files itself. A file it cannot read
/// counts as not valid. Any other decision passes through unchanged.
fn keep_skip_only_for_utf8_text(
    decided: CoverageEnumeration,
    change_set: &ChangeSet,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> CoverageEnumeration {
    if decided != CoverageEnumeration::SkipUnaffectedChangeSet {
        return decided;
    }
    let all_text = change_set
        .changes
        .iter()
        .filter(|change| change.kind != "deleted")
        .all(|change| read(&change.path).is_some_and(|bytes| std::str::from_utf8(&bytes).is_ok()));
    if all_text {
        decided
    } else {
        CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource
    }
}

/// Workspace packages whose test-valued `covered_by` listings the local
/// change set cannot reach (RIPR-SPEC-0280 Rule 9, #14201). Empty, so every
/// selector is enumerated, unless the change set is complete, no workspace-wide
/// Rust control file changed, no `policy/` path changed and the package graph
/// is known. A package is reached by a changed path under its own directory or
/// under a directory it compiles a file from (`#[path]`, `include!`).
fn unreached_coverage_packages(
    root: &Path,
    merge_base: Option<&str>,
    change_set: &ChangeSet,
    plan: &ImpactPlan,
    roots: &[PackageRoot],
) -> Vec<String> {
    let paths = change_set.paths();
    // Each changed path costs a read and up to two `git` spawns below; past
    // this many, skipping nothing is cheaper.
    const MAX_REACH_PATHS: usize = 512;
    if !change_set.complete
        || paths.len() > MAX_REACH_PATHS
        || plan.workspace_clippy
        || roots.is_empty()
        || workspace_widening_reason(&paths).is_some()
        || paths.iter().any(|path| path_is_under(path, "policy"))
        || paths
            .iter()
            .any(|path| path == "Cargo.toml" || path.ends_with("/Cargo.toml"))
        || roots.iter().any(|package| package.proc_macro)
        || paths
            .iter()
            .any(|path| may_change_exported_macro(root, merge_base, path))
    {
        return Vec::new();
    }
    let packages = roots
        .iter()
        .map(|package| crate::covered_by_reach::ReachPackage {
            name: &package.name,
            relative_root: &package.relative_root,
        })
        .collect::<Vec<_>>();
    crate::covered_by_reach::unreached_packages(root, &paths, &packages)
}

/// Whether the changed file `path` defines an exported macro now or at the
/// merge base, so removing one counts too. Any file is read, since `include!`
/// can splice in any extension. A `.rs` file readable in neither place, or
/// present at the merge base but unreadable there, may have, so it counts as
/// well.
fn may_change_exported_macro(root: &Path, merge_base: Option<&str>, path: &str) -> bool {
    let rust = path.ends_with(".rs");
    let current = fs::read_to_string(root.join(path)).ok();
    let mut base = None;
    if let Some(merge_base) = merge_base {
        let spec = format!("{merge_base}:{path}");
        match git_text(root, &["show", &spec], "read merge-base file") {
            Ok(text) => base = Some(text),
            Err(_) => {
                // Absent at the merge base (an added file) is fine; a Rust
                // file that existed there but could not be read may have
                // exported a macro.
                let listed = git_text(
                    root,
                    &["ls-tree", "--name-only", merge_base, "--", path],
                    "list merge-base file",
                );
                if rust && !listed.is_ok_and(|listing| listing.trim().is_empty()) {
                    return true;
                }
            }
        }
    }
    if current.is_none() && base.is_none() {
        return rust;
    }
    [current, base]
        .iter()
        .flatten()
        .any(|text| crate::covered_by_reach::defines_exported_macro(text))
}

/// Skipped-row text naming the packages whose selectors were not enumerated.
fn coverage_packages_unreached_disclosure(unreached: &[String]) -> String {
    format!(
        "check-file-policy did not build or list the test-valued covered_by selectors of {}: the local change set touches no file those packages compile. Hosted qualification enumerates them.",
        unreached.join(", ")
    )
}

fn nearest_package<'a>(path: &str, roots: &'a [PackageRoot]) -> Option<&'a PackageRoot> {
    roots
        .iter()
        .find(|root| path_is_under(path, &root.relative_root))
}

fn reverse_dependents(package: &str, roots: &[PackageRoot]) -> BTreeSet<String> {
    let mut affected = BTreeSet::from([package.to_string()]);
    loop {
        let before = affected.len();
        for root in roots {
            if root
                .dependencies
                .iter()
                .any(|dependency| affected.contains(dependency))
            {
                affected.insert(root.name.clone());
            }
        }
        if affected.len() == before {
            return affected;
        }
    }
}

pub(crate) fn workspace_widening_reason(paths: &[String]) -> Option<String> {
    paths.iter().find_map(|path| {
        if matches!(
            path.as_str(),
            "Cargo.toml"
                | "Cargo.lock"
                | "rust-toolchain"
                | "rust-toolchain.toml"
                | "clippy.toml"
                | ".clippy.toml"
                | "rustfmt.toml"
                | ".rustfmt.toml"
        ) {
            Some(format!(
                "workspace-wide Rust control surface changed: {path}"
            ))
        } else if path.starts_with(".cargo/")
            || path.starts_with("policy/clippy")
            || path.starts_with("policy/lint")
        {
            Some(format!("workspace-wide Rust policy changed: {path}"))
        } else if matches!(
            path.as_str(),
            "xtask/src/dispatch.rs" | "xtask/src/precommit_v2.rs"
        ) {
            Some(format!("precommit implementation surface changed: {path}"))
        } else {
            None
        }
    })
}

fn path_is_under(path: &str, root: &str) -> bool {
    root.is_empty() || path == format!("{root}/Cargo.toml") || path.starts_with(&format!("{root}/"))
}

fn is_rust_relevant(path: &str) -> bool {
    path.ends_with(".rs") || path.ends_with("Cargo.toml") || path.ends_with("build.rs")
}

pub(crate) fn package_clippy_args(root: &Path, package: &str) -> Vec<String> {
    vec![
        "clippy".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "-p".to_string(),
        package.to_string(),
        "--all-targets".to_string(),
        "--".to_string(),
        "-D".to_string(),
        "warnings".to_string(),
    ]
}

/// The merge queue's test shard lints the Rust-only build of the `ripr`
/// library (`--no-default-features --features lang-rust`, #14263), where
/// preview-only items warn as dead code. The default-feature `--all-targets`
/// pass above cannot see that, so a plan that lints `ripr` runs it too
/// (#19956).
pub(crate) fn plan_lints_rust_only_ripr(plan: &ImpactPlan) -> bool {
    plan.workspace_clippy
        || plan
            .impacted_packages
            .iter()
            .any(|package| package == "ripr")
}

/// Skipped-row text when an earlier failure stopped the run before the
/// Rust-only ripr library Clippy.
const RUST_ONLY_RIPR_CLIPPY_SKIPPED: &str =
    "Rust-only ripr library Clippy (--no-default-features --features lang-rust) was not run";

// The staged command also names integration targets. A name may contain
// "--no-default-features", but it cannot start with a dash or contain spaces.
fn is_rust_only_ripr_clippy(command: &str) -> bool {
    command.starts_with("cargo clippy ")
        && command
            .split_ascii_whitespace()
            .any(|arg| arg == "--no-default-features")
}

/// The queue shard's exact Rust-only library Clippy command.
pub(crate) fn rust_only_ripr_lib_clippy_args(root: &Path) -> Vec<String> {
    vec![
        "clippy".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "-p".to_string(),
        "ripr".to_string(),
        "--lib".to_string(),
        "--locked".to_string(),
        "--no-default-features".to_string(),
        "--features".to_string(),
        "lang-rust".to_string(),
        "--".to_string(),
        "-D".to_string(),
        "warnings".to_string(),
    ]
}

/// Paths that can change the result of the two cheap `ripr` contract tests
/// the merge queue runs (#19956):
///
/// - `refusal_next_step` scans the facade source tree and its lowered
///   `ripr-contract` owner against `policy/refusal-next-step.d/`, and runs the
///   built binary's refusals;
/// - `cli_reference_doc` compares `docs/CLI_REFERENCE.md` with the built
///   binary's help text.
///
/// Both read the built binary, so any production source of `ripr` or of the
/// `ripr-contract` crate it re-exports selects both.
const RIPR_CONTRACT_TEST_PREFIXES: &[&str] = &[
    "crates/ripr/src/",
    "crates/ripr-contract/src/",
    "policy/refusal-next-step.d/",
];
const RIPR_CONTRACT_TEST_FILES: &[&str] = &[
    "crates/ripr/Cargo.toml",
    "crates/ripr/tests/cli_reference_doc.rs",
    "crates/ripr/tests/refusal_next_step.rs",
    "docs/CLI_REFERENCE.md",
];

/// The first changed path that selects the ripr contract tests, if any.
pub(crate) fn ripr_contract_tests_trigger(paths: &[String]) -> Option<&str> {
    paths.iter().map(String::as_str).find(|path| {
        RIPR_CONTRACT_TEST_FILES.contains(path)
            || RIPR_CONTRACT_TEST_PREFIXES
                .iter()
                .any(|prefix| path.starts_with(prefix))
    })
}

/// Skipped-row text when the change set selects no ripr contract test.
const RIPR_CONTRACT_TESTS_UNSELECTED: &str = "ripr contract tests (refusal_next_step, cli_reference_doc) skipped: the change set has no path under crates/ripr/src/, crates/ripr-contract/src/ or policy/refusal-next-step.d/, and none of crates/ripr/Cargo.toml, docs/CLI_REFERENCE.md or the two test files";

/// Skipped-row text for the hosted docs cohort, whose workflow runs its own
/// markdown contract test step after `precommit`.
const RIPR_CONTRACT_TESTS_DOCS_COHORT: &str = "ripr contract tests (refusal_next_step, cli_reference_doc) skipped: the frozen docs qualification route runs its own markdown contract test step";

/// Skipped-row text when an earlier failure stopped the run before the ripr
/// contract tests.
const RIPR_CONTRACT_TESTS_NOT_RUN: &str =
    "ripr contract tests (refusal_next_step, cli_reference_doc) were not run";

/// What to do about a failure, appended to the failing command's detail.
const RIPR_CONTRACT_TESTS_REMEDY: &str = "Rerun: cargo test -p ripr --locked --no-fail-fast --test refusal_next_step --test cli_reference_doc. \
     refusal_next_step: give each new error message a next step (a command, a flag or an imperative clause such as \"pass ...\"), \
     or delete baseline lines that no longer offend with RIPR_PRUNE_REFUSAL_BASELINE=1 cargo test -p ripr --test refusal_next_step. \
     cli_reference_doc: regenerate docs/CLI_REFERENCE.md with RIPR_BLESS_CLI_REFERENCE=1 cargo test -p ripr --test cli_reference_doc";

/// Environment switches that turn the two tests into writers: the first
/// rewrites `docs/CLI_REFERENCE.md` when set to any value, the second deletes
/// baseline lines when set to `1`. `precommit` does not write source files, so
/// it refuses to run the tests under an active switch instead of passing
/// after a rewrite.
const RIPR_CONTRACT_TEST_WRITE_SWITCHES: &[&str] =
    &["RIPR_BLESS_CLI_REFERENCE", "RIPR_PRUNE_REFUSAL_BASELINE"];

/// The first write switch that is active in the environment, if any. The
/// tests' own readings are mirrored: the bless switch acts on any value, the
/// prune switch only on `1`.
fn ripr_contract_tests_write_switch(
    value: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<&'static str> {
    RIPR_CONTRACT_TEST_WRITE_SWITCHES
        .iter()
        .copied()
        .find(|name| match value(name) {
            Some(value) => *name != "RIPR_PRUNE_REFUSAL_BASELINE" || value == "1",
            None => false,
        })
}

fn is_ripr_contract_tests(command: &str) -> bool {
    command.starts_with("cargo test ")
        && command
            .split_ascii_whitespace()
            .any(|arg| arg == "refusal_next_step")
}

/// One Cargo invocation for both tests, so the `ripr` build is shared.
pub(crate) fn ripr_contract_tests_args(root: &Path) -> Vec<String> {
    vec![
        "test".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "-p".to_string(),
        "ripr".to_string(),
        "--locked".to_string(),
        // Report both tests in one run when both fail.
        "--no-fail-fast".to_string(),
        "--test".to_string(),
        "refusal_next_step".to_string(),
        "--test".to_string(),
        "cli_reference_doc".to_string(),
    ]
}

/// #19956: run the queue's cheap `ripr` contract tests when the local change
/// set can change their result; otherwise record why they were skipped.
fn run_ripr_contract_tests(
    root: &Path,
    report: &mut PrecommitReport,
    status: &mut StatusRunner<'_>,
    docs_cohort: bool,
) -> Result<(), String> {
    if docs_cohort {
        report
            .skipped
            .push(RIPR_CONTRACT_TESTS_DOCS_COHORT.to_string());
        return Ok(());
    }
    let Some(trigger) = ripr_contract_tests_trigger(&report.change_set.paths()).map(str::to_owned)
    else {
        report
            .skipped
            .push(RIPR_CONTRACT_TESTS_UNSELECTED.to_string());
        return Ok(());
    };
    let args = ripr_contract_tests_args(root);
    let command = format_command(
        "cargo",
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
    );
    if let Some(switch) = ripr_contract_tests_write_switch(|name| std::env::var_os(name)) {
        report.skipped.push(RIPR_CONTRACT_TESTS_NOT_RUN.to_string());
        return fail_with_report(
            root,
            report,
            PrecommitFailureKind::IncompleteEvidence,
            command,
            format!(
                "the ripr contract tests were not run: {switch} is set, and under it the tests rewrite files instead of checking them. Unset {switch} and run cargo xtask precommit again"
            ),
        );
    }
    println!("ripr contract tests: running because `{trigger}` is in the selected change set");
    match status("cargo", &args) {
        Ok(diagnostic) => {
            record_diagnostic_pass(report, &command, diagnostic, root);
            Ok(())
        }
        Err(error) => {
            let message = match error.kind {
                PrecommitFailureKind::SourceOrPolicy => {
                    format!("{}. {RIPR_CONTRACT_TESTS_REMEDY}", error.message)
                }
                _ => error.message,
            };
            fail_with_diagnostic_report(
                root,
                report,
                error.kind,
                command,
                message,
                error.diagnostic,
            )
        }
    }
}

pub(crate) fn workspace_clippy_args(root: &Path) -> Vec<String> {
    vec![
        "clippy".to_string(),
        "--manifest-path".to_string(),
        root.join("Cargo.toml").display().to_string(),
        "--workspace".to_string(),
        "--all-targets".to_string(),
        "--".to_string(),
        "-D".to_string(),
        "warnings".to_string(),
    ]
}

fn git_args(root: &Path, args: &[&str]) -> Vec<String> {
    let mut owned = vec!["-C".to_string(), root.display().to_string()];
    owned.extend(args.iter().map(|arg| (*arg).to_string()));
    owned
}

fn git_args_owned(root: &Path, args: &[String]) -> Vec<String> {
    let mut owned = vec!["-C".to_string(), root.display().to_string()];
    owned.extend(args.iter().cloned());
    owned
}

fn git_text(root: &Path, args: &[&str], context: &str) -> Result<String, PrecommitError> {
    let bytes = git_bytes(root, args, context)?;
    String::from_utf8(bytes).map_err(|error| {
        PrecommitError::new(
            PrecommitFailureKind::IncompleteEvidence,
            format!("{context} returned non-UTF-8 output: {error}"),
        )
    })
}

fn git_bytes(root: &Path, args: &[&str], context: &str) -> Result<Vec<u8>, PrecommitError> {
    let owned = git_args(root, args);
    capture_process_output("git", &owned, &[]).map_err(|error| {
        PrecommitError::new(
            match error.kind {
                ProcessErrorKind::Launch => PrecommitFailureKind::Infrastructure,
                ProcessErrorKind::Exit => PrecommitFailureKind::IncompleteEvidence,
            },
            format!("{context}: {}", error.message),
        )
    })
}

fn cargo_bytes(args: &[String], context: &str) -> Result<Vec<u8>, PrecommitError> {
    // No per-step wall-clock cap (#4150): a cold Cargo build may legitimately
    // run longer than any fixed host-dependent cutoff.  The shared runner
    // still owns the child process tree and keeps the post-exit pipe drain
    // bounded, so a completed child with a lingering pipe-holding descendant
    // cannot hang the run.
    let output = capture_output_without_timeout("cargo", args, &[], context).map_err(|error| {
        PrecommitError::new(
            PrecommitFailureKind::Infrastructure,
            format!("{context} could not run cargo: {error}"),
        )
    })?;
    let Some(status) = output.status else {
        return Err(PrecommitError::new(
            PrecommitFailureKind::Infrastructure,
            format!("{context} produced no process status"),
        ));
    };
    if status.success() {
        return Ok(output.stdout.into_bytes());
    }
    let detail = [output.stdout.trim(), output.stderr.trim()]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    Err(PrecommitError::new(
        PrecommitFailureKind::IncompleteEvidence,
        format!("{context} failed with {status}: {detail}"),
    ))
}

fn run_status(program: &str, args: &[String]) -> Result<CommandDiagnostic, PrecommitError> {
    run_status_with_envs(program, args, &[])
}

fn run_status_with_envs(
    program: &str,
    args: &[String],
    envs: &[(&str, &str)],
) -> Result<CommandDiagnostic, PrecommitError> {
    // Same no-cap shared-runner path as `cargo_bytes` (#4150).
    let captured = capture_output_without_timeout(program, args, envs, "precommit command");
    let diagnostic = CommandDiagnostic::captured(program, args, &captured);
    let output = captured.map_err(|error| {
        PrecommitError::new(
            PrecommitFailureKind::Infrastructure,
            format!("{program} {} could not run: {error}", args.join(" ")),
        )
        .with_diagnostic(diagnostic.clone())
    })?;
    let Some(status) = output.status else {
        return Err(PrecommitError::new(
            PrecommitFailureKind::Infrastructure,
            format!("{program} {} produced no process status", args.join(" ")),
        )
        .with_diagnostic(diagnostic));
    };
    if status.success() {
        return Ok(diagnostic);
    }
    let detail = [output.stdout.trim(), output.stderr.trim()]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    Err(PrecommitError::new(
        PrecommitFailureKind::SourceOrPolicy,
        format!(
            "{program} {} failed with {status}{}",
            args.join(" "),
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        ),
    )
    .with_diagnostic(diagnostic))
}

fn redact_diagnostic(mut diagnostic: CommandDiagnostic, root: &Path) -> CommandDiagnostic {
    let root_text = root.to_string_lossy().replace('\\', "/");
    for arg in &mut diagnostic.argv {
        *arg = arg.replace('\\', "/").replace(&root_text, "$REPO");
    }
    diagnostic
}

fn record_diagnostic_pass(
    report: &mut PrecommitReport,
    command: &str,
    diagnostic: CommandDiagnostic,
    root: &Path,
) {
    record_pass(report, command);
    if let Some(entry) = report.commands.last_mut() {
        entry.diagnostic = Some(redact_diagnostic(diagnostic, root));
    }
}

fn record_pass(report: &mut PrecommitReport, command: &str) {
    report.commands.push(CommandResult {
        command: command.to_string(),
        outcome: "pass".to_string(),
        detail: None,
        diagnostic: None,
    });
}

fn record_failure(report: &mut PrecommitReport, command: &str, detail: &str) {
    report.commands.push(CommandResult {
        command: command.to_string(),
        outcome: "failed".to_string(),
        detail: Some(detail.to_string()),
        diagnostic: None,
    });
}

fn write_report(root: &Path, report: &PrecommitReport) -> Result<(), String> {
    let mut canonical = report.clone();
    canonical.report_digest.clear();
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|error| format!("serialize report digest input: {error}"))?;
    let digest = Sha256::digest(bytes);
    canonical.report_digest = format!(
        "sha256:{}",
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let json = serde_json::to_string_pretty(&canonical)
        .map_err(|error| format!("serialize precommit JSON: {error}"))?
        + "\n";
    let markdown = report_markdown(&canonical);
    let (json_path, markdown_path) = if report.composition == "ci_policy_native_gate" {
        (
            "target/ripr/reports/ci-policy-native-gate.json",
            "target/ripr/reports/ci-policy-native-gate.md",
        )
    } else if report.composition == "ci_policy" {
        (
            "target/ripr/reports/ci-policy.json",
            "target/ripr/reports/ci-policy.md",
        )
    } else {
        (REPORT_JSON, REPORT_MARKDOWN)
    };
    atomic_write(&root.join(json_path), &json)?;
    atomic_write(&root.join(markdown_path), &markdown)
}

fn atomic_write(path: &Path, contents: &str) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!("report path has no parent: {}", path.display()));
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("create report directory {}: {error}", parent.display()))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let temp = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("report"),
        nonce
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("create temporary report {}: {error}", temp.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| format!("write temporary report {}: {error}", temp.display()))?;
        file.sync_all()
            .map_err(|error| format!("flush temporary report {}: {error}", temp.display()))?;
        #[cfg(windows)]
        if path.exists() {
            fs::remove_file(path)
                .map_err(|error| format!("replace existing report {}: {error}", path.display()))?;
        }
        fs::rename(&temp, path)
            .map_err(|error| format!("publish report {}: {error}", path.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn report_markdown(report: &PrecommitReport) -> String {
    let mut out = format!(
        "# ripr precommit v2\n\n- Status: `{}`\n- Failure kind: `{}`\n- Head: `{}`\n- Merge base: `{}`\n- Changed records: `{}`\n- Report digest: `{}`\n\n",
        report.status,
        report
            .failure_kind
            .map(|kind| kind.status())
            .unwrap_or("none"),
        report.head_sha.as_deref().unwrap_or("unknown"),
        report.merge_base_sha.as_deref().unwrap_or("unknown"),
        report.change_set.changes.len(),
        report.report_digest
    );
    out.push_str(&format!("- Composition: `{}`\n\n", report.composition));
    out.push_str("## Changed files\n\n");
    if report.change_set.changes.is_empty() {
        out.push_str("- none\n");
    } else {
        for change in &report.change_set.changes {
            let old = change.old_path.as_deref().unwrap_or("-");
            out.push_str(&format!(
                "- `{}` `{}` -> `{}` ({})\n",
                change.kind,
                old,
                change.path,
                change.origins.join(", ")
            ));
        }
    }
    out.push_str("\n## Impact plan\n\n");
    if report.impact_plan.workspace_clippy {
        out.push_str("- workspace Clippy: `true`\n");
        if let Some(reason) = &report.impact_plan.workspace_widening_reason {
            out.push_str(&format!("- reason: {reason}\n"));
        }
    } else if report.impact_plan.impacted_packages.is_empty() {
        out.push_str("- packages: none\n");
    } else {
        for package in &report.impact_plan.impacted_packages {
            out.push_str(&format!("- package: `{package}`\n"));
        }
    }
    out.push_str("\n## Commands\n\n");
    for command in &report.commands {
        out.push_str(&format!("- `{}`: `{}`\n", command.command, command.outcome));
    }
    out.push_str(&format!("\n## Child command diagnostics\n\n{COMMAND_DIAGNOSTIC_DISCLOSURE}\n\nCapture scope: diff checks and selected Clippy children only. Metadata, aggregate policy gates and their children have unavailable diagnostics here. Argv retains argument boundaries with repository-root substitution `$REPO`. HEAD/base and changed paths are context, not an immutable digest of dirty source.\n\n"));
    for command in &report.commands {
        if let Some(diagnostic) = &command.diagnostic {
            out.push_str(&format!("- {}\n", diagnostic.render()));
        }
    }
    if matches!(
        report.failure_kind,
        Some(PrecommitFailureKind::Infrastructure)
    ) {
        out.push_str("\nThe run stopped for an infrastructure reason; completed commands above passed, and no policy violation was established by the interrupted command. See Skipped for named work not run.\n");
    }
    if let Some(pending) = &report.hosted_lint {
        out.push_str(&format!(
            "\n## Hosted lint pending\n\n{}\n",
            hosted_lint_notice(pending)
        ));
    }
    out.push_str("\n## Skipped\n\n");
    if report.skipped.is_empty() {
        out.push_str("- none recorded\n");
    } else {
        for reason in &report.skipped {
            out.push_str(&format!("- {reason}\n"));
        }
    }
    out.push_str("\n## Limitations\n\n");
    if report.limitations.is_empty() {
        out.push_str("- none\n");
    } else {
        for limitation in &report.limitations {
            out.push_str(&format!("- {limitation}\n"));
        }
    }
    out
}

fn format_command(program: &str, args: &[&str], root: &Path) -> String {
    let root_text = root.to_string_lossy().replace('\\', "/");
    let rendered = args
        .iter()
        .map(|arg| arg.replace('\\', "/").replace(&root_text, "$REPO"))
        .collect::<Vec<_>>()
        .join(" ");
    format!("{program} {rendered}")
}

fn normalize_repo_path(value: &[u8]) -> String {
    String::from_utf8_lossy(value).replace('\\', "/")
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn is_sha(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|character| character.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_instrument_failure_is_infrastructure_alone_and_never_hides_a_real_failure() {
        let instrument = "policy.toml:1 enumeration did not finish".to_string();
        // Alone: classified as infrastructure by its prefix, never a pass.
        let alone = crate::finish_precommit_policy(Some(instrument.clone()), Ok(()), false);
        assert!(
            matches!(&alone, Err(error) if error.starts_with(crate::PRECOMMIT_INSTRUMENT_PREFIX)),
            "{alone:?}"
        );
        // With a real later failure: both are reported and it is not infrastructure.
        let both = crate::finish_precommit_policy(
            Some(instrument.clone()),
            Err("check-spec-format failed".to_string()),
            false,
        );
        assert!(
            matches!(&both, Err(error)
                if !error.starts_with(crate::PRECOMMIT_INSTRUMENT_PREFIX)
                    && error.contains("check-spec-format failed")
                    && error.contains(&instrument)),
            "{both:?}"
        );
        // No instrument failure: a later failure passes through unchanged.
        let plain = crate::finish_precommit_policy(None, Err("plain".to_string()), false);
        assert_eq!(plain, Err("plain".to_string()));
    }
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_REPO_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn require(condition: bool, message: impl Into<String>) -> Result<(), String> {
        condition.then_some(()).ok_or_else(|| message.into())
    }

    fn sample_report(status: &str) -> PrecommitReport {
        PrecommitReport {
            schema_version: "0.2",
            composition: "local_precommit",
            status: status.to_string(),
            failure_kind: None,
            repository_root: "$REPO".to_string(),
            head_sha: Some("0123456789012345678901234567890123456789".to_string()),
            merge_base_ref: Some("origin/main".to_string()),
            merge_base_sha: Some("0123456789012345678901234567890123456789".to_string()),
            qualification_scope: None,
            change_set: ChangeSet::empty(),
            impact_plan: ImpactPlan::empty(),
            commands: Vec::new(),
            skipped: Vec::new(),
            limitations: Vec::new(),
            hosted_lint: None,
            hosted_lint_left: Vec::new(),
            report_digest: String::new(),
        }
    }

    #[test]
    fn successful_child_retains_command_diagnostics() -> Result<(), String> {
        let args = vec!["--version".to_string()];
        let observation = run_status("git", &args).map_err(|error| error.message)?;
        let json = serde_json::to_value(observation).map_err(|error| error.to_string())?;
        require(
            json["program"] == "git" && json["argv"] == serde_json::json!(args),
            format!("successful child lost actual argv: {json}"),
        )?;
        require(
            json["outcome"] == "pass",
            "successful child outcome missing",
        )?;
        require(
            json["elapsed_ms"].is_number() && json["status"].is_string() && json["exit_code"] == 0,
            "successful child lost measured duration or native status",
        )?;
        require(
            json["cargo_progress"].is_null(),
            "non-Cargo child gained Cargo evidence",
        )
    }

    fn staged_clippy_fixture() -> Result<TestRepo, String> {
        let fixture = TestRepo::new()?;
        fixture.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/ripr\"]\nresolver = \"2\"\n",
        )?;
        fixture.write(
            "crates/ripr/Cargo.toml",
            r#"
[package]
name = "ripr"
version = "0.1.0"
edition = "2021"
[[test]]
name = "member"
path = "tests/member.rs"
test = false
"#,
        )?;
        fixture.write("crates/ripr/src/lib.rs", "mod a; mod b;\n")?;
        for area in ["a", "b"] {
            fixture.write(
                &format!("crates/ripr/src/{area}.rs"),
                &format!("#![cfg(not(ripr_lib_test_skip = \"{area}\"))]\n"),
            )?;
        }
        fixture.write("crates/ripr/src/main.rs", "fn main() {}\n")?;
        fixture.write("crates/ripr/examples/show.rs", "fn main() {}\n")?;
        fixture.write("crates/ripr/tests/member.rs", "#[test] fn included() {}\n")?;
        fixture.write("crates/ripr/tests/suite_one.rs", "mod member;\n")?;
        fixture.write(
            "crates/ripr/tests/ordinary.rs",
            "#[test] fn ordinary() {}\n",
        )?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-q", "-m", "base"])?;
        Ok(fixture)
    }

    /// RIPR-SPEC-0280 Rule 11. Cargo metadata drives both staged selection and its
    /// whole-unit fallback. Capture the actual composition's Clippy arguments.
    #[test]
    fn staged_clippy_selects_suite_roots_and_falls_back_for_a_bench() -> Result<(), String> {
        let fixture = staged_clippy_fixture()?;
        fixture.write("crates/ripr/tests/ordinary.rs", "#[test] fn changed() {}\n")?;
        let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
        for bench in [false, true] {
            if bench {
                fixture.write("crates/ripr/benches/extra.rs", "#[test] fn extra() {}\n")?;
            }
            let plan = match crate::staged_clippy::tree_plan(&root) {
                Ok(mut plan) if !bench => {
                    // Keep pass marks out of the enclosing test run's target.
                    plan.target_dir = root.join("target");
                    Some(plan)
                }
                Err(reason) if bench && reason.contains("target staging does not cover") => None,
                other => return Err(format!("unexpected plan with bench={bench}: {other:?}")),
            };
            let mut calls = Vec::new();
            run_composition_with(
                root.clone(),
                false,
                None,
                plan.as_ref(),
                HostedLintMode::Off,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if program == "cargo" {
                        calls.push(args.to_vec());
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            )?;
            let rust_only = rust_only_ripr_lib_clippy_args(&root);
            if bench {
                assert_eq!(calls, [package_clippy_args(&root, "ripr"), rust_only]);
            } else {
                assert_eq!(calls.len(), 5, "{calls:?}");
                // Joined text cannot tell two tokens from a single "--test NAME".
                let manifest = root.join("Cargo.toml").display().to_string();
                assert_eq!(
                    calls[0],
                    [
                        "clippy",
                        "--manifest-path",
                        manifest.as_str(),
                        "-p",
                        "ripr",
                        "--lib",
                        "--bins",
                        "--examples",
                        "--test",
                        "ordinary",
                        "--test",
                        "suite_one",
                        "--",
                        "-D",
                        "warnings"
                    ]
                );
                assert!(
                    calls[1]
                        .join(" ")
                        .ends_with("-p ripr --bins --profile test -- -D warnings")
                );
                for (call, excluded) in calls[2..4].iter().zip(["b", "a"]) {
                    assert!(call.join(" ").ends_with(&format!(
                        r#"-p ripr --lib --profile test --message-format=json -- -D warnings --cfg ripr_lib_test_skip="{excluded}""#
                    )), "{call:?}");
                }
                assert_eq!(calls[4], rust_only);
            }
        }
        Ok(())
    }

    /// A literal test name on the first staged call can resemble a later
    /// step. Its failure still leaves both #19956 obligations unrun.
    #[test]
    fn staged_test_names_cannot_hide_skipped_checks() -> Result<(), String> {
        let mut missing = Vec::new();
        for name in ["refusal_next_step_regression", "case--no-default-features"] {
            let fixture = staged_clippy_fixture()?;
            fixture.write(
                "crates/ripr/src/lib.rs",
                "mod a; mod b;\npub fn changed() {}\n",
            )?;
            fixture.write(
                &format!("crates/ripr/tests/{name}.rs"),
                "#[test] fn extra() {}\n",
            )?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let mut plan = crate::staged_clippy::tree_plan(&root)?;
            plan.target_dir = root.join("target");
            let mut calls = Vec::new();
            let result = run_composition_with(
                root.clone(),
                false,
                None,
                Some(&plan),
                HostedLintMode::Off,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if program == "cargo" {
                        calls.push(args.to_vec());
                        return run_status("git", &["no-such-subcommand".to_string()]);
                    }
                    run_status(program, args)
                },
            );
            assert!(result.is_err());
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0][0], "clippy");
            assert!(calls[0].windows(2).any(|args| args == ["--test", name]));
            let report: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join(REPORT_JSON)).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            assert_eq!(report["status"], "source_or_policy_failure");
            let skipped = report["skipped"].as_array().ok_or("missing skipped rows")?;
            for check in [RUST_ONLY_RIPR_CLIPPY_SKIPPED, RIPR_CONTRACT_TESTS_NOT_RUN] {
                if !skipped.iter().any(|row| row == check) {
                    missing.push((name, check));
                }
            }
        }
        assert!(missing.is_empty(), "missing skipped checks: {missing:?}");
        Ok(())
    }

    /// RIPR-SPEC-0280 Rule 11 (#14201): with a staged plan the `ripr` lint is
    /// the two other-target calls plus one lib-test pass per group. A usage
    /// finding only one pass reports is dropped, one every compiling pass
    /// reports fails the run, and a pass that cannot be judged fails it.
    #[test]
    fn staged_ripr_clippy_judges_lib_test_passes_together() -> Result<(), String> {
        const SHARED: &str = "crates/ripr/src/lib.rs";
        let dead = serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "level": "error",
                "message": "function `helper` is never used",
                "code": { "code": "dead_code" },
                "rendered": "error: function `helper` is never used",
                "spans": [{ "file_name": SHARED, "byte_start": 3, "byte_end": 9, "is_primary": true }],
            },
        })
        .to_string();
        let finished = format!(
            "{dead}\n{{\"reason\":\"build-finished\",\"success\":false}}; error: could not compile `ripr` (lib test) due to 1 previous error"
        );
        let stopped = format!(
            "{dead}\n{{\"reason\":\"build-finished\",\"success\":false}}; error: could not compile `ripr` (lib test) due to 1 previous error\n\nCaused by:\n  process didn't exit successfully: `clippy-driver` (signal: 9, SIGKILL: kill)"
        );
        let (finished, stopped) = (finished.as_str(), stopped.as_str());
        // (case, pass outputs: None passes, Some(text) fails with that
        //  output, whether each pass leaves its dependency file, expect Ok,
        //  whether the error shows the finding, whether it names the opt-out)
        type Case<'a> = (&'a str, [Option<&'a str>; 2], [bool; 2], bool, bool, bool);
        let cases: [Case<'_>; 9] = [
            ("clean", [None, None], [true, true], true, false, false),
            (
                "one pass only",
                [Some(finished), None],
                [true, true],
                true,
                false,
                false,
            ),
            (
                "every pass",
                [Some(finished), Some(finished)],
                [true, true],
                false,
                true,
                false,
            ),
            (
                "stopped pass",
                [Some("signal: 9"), None],
                [true, true],
                false,
                false,
                true,
            ),
            // A compiler stopped after printing a finding has not printed
            // its whole list, so what it printed settles nothing.
            (
                "stopped after a finding",
                [Some(stopped), None],
                [true, true],
                false,
                false,
                true,
            ),
            // Cargo's closing count is the evidence that the list is whole.
            (
                "no closing count",
                [Some(dead.as_str()), None],
                [true, true],
                false,
                false,
                true,
            ),
            (
                "no file list",
                [Some(finished), None],
                [false, false],
                false,
                true,
                true,
            ),
            // The passing pass is the one that would show the item in use.
            (
                "passing pass without a file list",
                [Some(finished), None],
                [true, false],
                false,
                true,
                true,
            ),
            (
                "clean without file lists",
                [None, None],
                [false, false],
                true,
                false,
                false,
            ),
        ];
        for (case, outputs, write_dep_info, expect_ok, shows_finding, shows_opt_out) in cases {
            let fixture = TestRepo::new()?;
            fixture.write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/ripr\"]\nresolver = \"2\"\n",
            )?;
            fixture.write(
                "crates/ripr/Cargo.toml",
                "[package]\nname = \"ripr\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f() {}\n")?;
            fixture.git(&["add", "."])?;
            fixture.git(&["commit", "-q", "-m", "base"])?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let target_dir = root.with_extension("staged-target");
            let deps = target_dir.join("debug").join("deps");
            fs::create_dir_all(&deps).map_err(|error| error.to_string())?;
            let plan = crate::staged_clippy::Plan {
                integration_tests: vec!["suite_one".to_string()],
                groups: vec![vec!["lsp".to_string()], vec!["output".to_string()]],
                gates: std::collections::BTreeMap::new(),
                target_dir: target_dir.clone(),
            };
            let pass_args = [
                crate::staged_clippy::lib_test_pass_args(&root, &plan, 0),
                crate::staged_clippy::lib_test_pass_args(&root, &plan, 1),
            ];
            let mut clippy_calls = Vec::new();
            let result = run_composition_with(
                root.clone(),
                false,
                None,
                Some(&plan),
                HostedLintMode::Off,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    // The contract-test step (#19956) would run Cargo inside
                    // this small fixture repository; answer it as passing.
                    if program == "cargo" && args.first().map(String::as_str) == Some("test") {
                        return run_status("git", &["--version".to_string()]);
                    }
                    if program != "cargo" || args.first().map(String::as_str) != Some("clippy") {
                        return run_status(program, args);
                    }
                    clippy_calls.push(args.to_vec());
                    let Some(pass) = pass_args.iter().position(|pass| pass.as_slice() == args)
                    else {
                        return run_status("git", &["--version".to_string()]);
                    };
                    let dep_info = deps.join("ripr-0000.d");
                    if write_dep_info[pass] {
                        fs::write(&dep_info, format!("out.rmeta: {SHARED}\n")).map_err(
                            |error| {
                                PrecommitError::new(
                                    PrecommitFailureKind::Infrastructure,
                                    error.to_string(),
                                )
                            },
                        )?;
                    } else {
                        let _ = fs::remove_file(&dep_info);
                    }
                    match outputs[pass] {
                        None => run_status("git", &["--version".to_string()]),
                        Some(output) => Err(PrecommitError::new(
                            PrecommitFailureKind::SourceOrPolicy,
                            format!("cargo clippy failed with exit status: 101: {output}"),
                        )),
                    }
                },
            );
            let _ = fs::remove_dir_all(&target_dir);
            require(
                result.is_ok() == expect_ok,
                format!("{case}: result {result:?}"),
            )?;
            let [built, bin_tests] = crate::staged_clippy::other_target_args(&root, &plan);
            let mut expected = vec![built, bin_tests];
            expected.extend(pass_args.iter().cloned());
            if expect_ok {
                expected.push(rust_only_ripr_lib_clippy_args(&root));
            }
            require(
                clippy_calls == expected,
                format!("{case}: Clippy calls {clippy_calls:?}"),
            )?;
            require(
                !clippy_calls.contains(&package_clippy_args(&root, "ripr")),
                format!("{case}: the whole-unit call also ran"),
            )?;
            let report = fs::read_to_string(root.join(REPORT_JSON))
                .map_err(|error| format!("{case}: read report: {error}"))?;
            require(
                report.contains("\"status\": \"pass\"") == expect_ok,
                format!("{case}: report {report}"),
            )?;
            if !expect_ok {
                let error = result.err().unwrap_or_default();
                let names_finding = error.contains("function `helper` is never used");
                let names_opt_out = error.contains(crate::staged_clippy::WHOLE_UNIT_VARIABLE);
                require(
                    names_finding == shows_finding && names_opt_out == shows_opt_out,
                    format!("{case}: error {error}"),
                )?;
                require(
                    report.contains(RUST_ONLY_RIPR_CLIPPY_SKIPPED),
                    format!("{case}: report {report}"),
                )?;
            }
        }
        Ok(())
    }

    #[test]
    fn failed_child_retains_native_diagnostics_and_report_binding() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        let args = vec!["--definitely-not-a-git-option".to_string()];
        let error = run_status("git", &args)
            .err()
            .ok_or("invalid git option passed")?;
        require(
            matches!(error.kind, PrecommitFailureKind::SourceOrPolicy),
            "gate classification changed",
        )?;
        let diagnostic = error
            .diagnostic
            .as_ref()
            .ok_or("failed child diagnostic missing")?;
        require(
            diagnostic.outcome == "failed"
                && diagnostic.elapsed_ms.is_some()
                && diagnostic.status.is_some()
                && diagnostic.exit_code.is_some_and(|code| code != 0),
            "failed child evidence missing",
        )?;
        require(diagnostic.argv == args, "failed child argv changed")?;
        let mut report = sample_report("running");
        let original = error.message.clone();
        let result = fail_with_diagnostic_report(
            &fixture.path,
            &mut report,
            error.kind,
            "git invalid",
            error.message,
            error.diagnostic,
        );
        require(
            result == Err(original),
            "diagnostics changed the gate error",
        )?;
        let json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(fixture.path.join(REPORT_JSON)).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        require(
            json["commands"][0]["diagnostic"]["outcome"] == "failed"
                && json["commands"][0]["diagnostic"]["exit_code"]
                    .as_i64()
                    .is_some_and(|code| code != 0),
            "published report lost failed row",
        )?;
        let mut canonical = report.clone();
        canonical.report_digest.clear();
        let digest = Sha256::digest(serde_json::to_vec(&canonical).map_err(|e| e.to_string())?);
        require(
            json["report_digest"] == format!("sha256:{digest:x}"),
            "diagnostics were not digest-bound",
        )?;
        require(
            report_markdown(&report).contains("outcome=failed"),
            "Markdown diagnostic missing",
        )
    }

    #[test]
    fn diagnostic_report_io_failure_preserves_execution_and_original_failure() -> Result<(), String>
    {
        let fixture = TestRepo::new()?;
        // A regular file at the directory path fails deterministically, even
        // when privileged hosts could bypass read-only permission bits.
        fixture.write("target/ripr", "not a report directory")?;
        let mut report = sample_report("pass");
        let observation = run_status("git", &["--version".to_string()]).map_err(|e| e.message)?;
        record_diagnostic_pass(&mut report, "git --version", observation, &fixture.path);
        require(
            write_report(&fixture.path, &report).is_err(),
            "successful execution falsely published diagnostics",
        )?;
        require(
            report.commands.len() == 1 && report.commands[0].outcome == "pass",
            "I/O changed executed commands",
        )?;
        let error = run_status("git", &["--definitely-not-a-git-option".to_string()])
            .err()
            .ok_or("invalid git passed")?;
        let original = error.message.clone();
        let failure = fail_with_diagnostic_report(
            &fixture.path,
            &mut report,
            error.kind,
            "git invalid",
            error.message,
            error.diagnostic,
        )
        .err()
        .ok_or("failed execution passed after I/O error")?;
        require(
            failure.contains(&original) && failure.contains("failed to publish current report"),
            "original failure or I/O failure hidden",
        )?;
        require(
            matches!(
                report.failure_kind,
                Some(PrecommitFailureKind::SourceOrPolicy)
            ) && report.commands.len() == 2,
            "I/O changed native failure classification or child count",
        )?;
        require(
            !fixture.path.join(REPORT_JSON).exists(),
            "missing report masqueraded as current proof",
        )
    }

    #[test]
    fn capture_failure_retains_unavailable_evidence() -> Result<(), String> {
        let error = run_status("ripr-5090-missing-child", &[])
            .err()
            .ok_or("missing child succeeded")?;
        require(
            matches!(error.kind, PrecommitFailureKind::Infrastructure),
            "capture error changed classification",
        )?;
        let diagnostic = error.diagnostic.ok_or("unavailable row missing")?;
        require(
            diagnostic.outcome == "capture_unavailable"
                && diagnostic.elapsed_ms.is_none()
                && diagnostic.status.is_none(),
            "capture error gained execution evidence",
        )
    }

    #[test]
    fn precommit_report_distinguishes_policy_failure_from_unavailable_command() -> Result<(), String>
    {
        let mut report = sample_report("running");
        record_pass(&mut report, "earlier gate");
        record_failure(&mut report, "cargo clippy", "could not start");
        report.failure_kind = Some(PrecommitFailureKind::Infrastructure);
        report.status = PrecommitFailureKind::Infrastructure.status().to_string();
        report
            .skipped
            .push("later package Clippy not run".to_string());
        let markdown = report_markdown(&report);
        require(
            markdown.contains("`cargo clippy`: `failed`")
                && markdown.contains("no policy violation was established"),
            "infrastructure summary could be read as a policy violation",
        )?;
        require(
            markdown.contains("later package Clippy not run"),
            "skipped step was hidden",
        )?;

        let failure = run_status("git", &["--definitely-not-a-git-option".to_string()])
            .err()
            .ok_or_else(|| "invalid git option was accepted".to_string())?;
        require(
            matches!(failure.kind, PrecommitFailureKind::SourceOrPolicy),
            "real nonzero exit was not a gate failure",
        )?;
        record_failure(&mut report, "actual gate", &failure.message);
        require(
            report
                .commands
                .last()
                .is_some_and(|entry| entry.outcome == "failed"),
            "real gate failure changed the command outcome vocabulary",
        )
    }

    #[cfg(unix)]
    #[test]
    fn precommit_step_waits_for_slow_success_without_a_wall_clock_cap() -> Result<(), String> {
        let args = vec!["-c".to_string(), "sleep 1; exit 0".to_string()];
        run_status("sh", &args)
            .map(|_| ())
            .map_err(|error| error.message)
    }

    #[test]
    fn nul_name_status_keeps_both_rename_paths() -> Result<(), String> {
        let bytes = b"R100\0crates/a/src/lib.rs\0crates/b/src/lib.rs\0";
        let changes = parse_name_status_z(bytes, "committed").map_err(|error| error.message)?;
        require(changes.len() == 1, "rename record count changed")?;
        require(changes[0].kind == "renamed", "rename kind missing")?;
        require(
            changes[0].old_path.as_deref() == Some("crates/a/src/lib.rs"),
            "old rename path missing",
        )?;
        require(
            changes[0].path == "crates/b/src/lib.rs",
            "new rename path missing",
        )
    }

    #[test]
    fn malformed_nul_name_status_is_incomplete_evidence() -> Result<(), String> {
        let error = parse_name_status_z(b"R100\0only-one-side\0", "staged")
            .err()
            .ok_or_else(|| "malformed rename was accepted".to_string())?;
        require(
            matches!(error.kind, PrecommitFailureKind::IncompleteEvidence),
            "wrong failure kind",
        )
    }

    #[test]
    fn paths_with_spaces_and_non_ascii_are_preserved() -> Result<(), String> {
        let bytes = "M\0crates/a/src/ name-é.rs\0".as_bytes();
        let changes = parse_name_status_z(bytes, "unstaged").map_err(|error| error.message)?;
        require(
            changes[0].path == "crates/a/src/ name-é.rs",
            "path normalization changed a valid path",
        )
    }

    #[test]
    fn impact_plan_widens_reverse_dependents_for_build_and_proc_macro() -> Result<(), String> {
        let roots = vec![
            PackageRoot {
                name: "app".to_string(),
                relative_root: "crates/app".to_string(),
                dependencies: vec!["macro".to_string()],
                proc_macro: false,
            },
            PackageRoot {
                name: "macro".to_string(),
                relative_root: "crates/macro".to_string(),
                dependencies: Vec::new(),
                proc_macro: true,
            },
        ];
        let changes = ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "crates/macro/src/lib.rs".to_string(),
                old_path: None,
                origins: vec!["unstaged".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let plan = build_impact_plan(&changes, &roots);
        require(
            plan.impacted_packages == vec!["app".to_string(), "macro".to_string()],
            "reverse dependent closure missing",
        )
    }

    #[test]
    fn ordinary_library_source_widens_reverse_dependents() -> Result<(), String> {
        let roots = vec![
            PackageRoot {
                name: "app".to_string(),
                relative_root: "crates/app".to_string(),
                dependencies: vec!["lib".to_string()],
                proc_macro: false,
            },
            PackageRoot {
                name: "lib".to_string(),
                relative_root: "crates/lib".to_string(),
                dependencies: Vec::new(),
                proc_macro: false,
            },
        ];
        let changes = ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "crates/lib/src/lib.rs".to_string(),
                old_path: None,
                origins: vec!["unstaged".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let plan = build_impact_plan(&changes, &roots);
        require(
            plan.impacted_packages == vec!["app".to_string(), "lib".to_string()],
            "ordinary library source did not include reverse dependents",
        )
    }

    #[test]
    fn cross_package_rename_impacts_both_package_owners() -> Result<(), String> {
        let roots = vec![
            PackageRoot {
                name: "a".to_string(),
                relative_root: "crates/a".to_string(),
                dependencies: Vec::new(),
                proc_macro: false,
            },
            PackageRoot {
                name: "b".to_string(),
                relative_root: "crates/b".to_string(),
                dependencies: Vec::new(),
                proc_macro: false,
            },
        ];
        let changes = ChangeSet {
            changes: vec![ChangedPath {
                kind: "renamed".to_string(),
                path: "crates/b/src/lib.rs".to_string(),
                old_path: Some("crates/a/src/lib.rs".to_string()),
                origins: vec!["staged".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let plan = build_impact_plan(&changes, &roots);
        require(
            plan.impacted_packages == vec!["a".to_string(), "b".to_string()],
            "cross-package rename did not retain both owners",
        )
    }

    #[test]
    fn docs_skip_and_workspace_controls_widen_clippy() -> Result<(), String> {
        let docs = ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "docs/guide.md".to_string(),
                old_path: None,
                origins: vec!["unstaged".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let docs_plan = build_impact_plan(&docs, &[]);
        require(
            docs_plan.impacted_packages.is_empty()
                && docs_plan.skipped_reason.is_some()
                && !docs_plan.workspace_clippy,
            "docs-only change did not skip Clippy explicitly",
        )?;
        let workspace = ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "Cargo.lock".to_string(),
                old_path: None,
                origins: vec!["committed".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let workspace_plan = build_impact_plan(&workspace, &[]);
        require(
            workspace_plan.workspace_clippy && workspace_plan.workspace_widening_reason.is_some(),
            "workspace control change did not widen Clippy",
        )
    }

    fn contract_roots() -> Vec<PackageRoot> {
        vec![
            PackageRoot {
                name: "ripr".to_string(),
                relative_root: "crates/ripr".to_string(),
                dependencies: vec!["ripr-contract".to_string()],
                proc_macro: false,
            },
            PackageRoot {
                name: "ripr-contract".to_string(),
                relative_root: "crates/ripr-contract".to_string(),
                dependencies: Vec::new(),
                proc_macro: false,
            },
        ]
    }

    #[test]
    fn contract_edit_pulls_reverse_dependent_ripr() -> Result<(), String> {
        let roots = contract_roots();
        for path in [
            "crates/ripr-contract/src/lib.rs",
            "crates/ripr-contract/Cargo.toml",
        ] {
            let plan = build_impact_plan(&single_path_change_set(path, None, true), &roots);
            require(
                plan.impacted_packages == vec!["ripr".to_string(), "ripr-contract".to_string()],
                format!("{path} did not pull reverse-dependent ripr: {plan:?}"),
            )?;
            require(
                !plan.workspace_clippy,
                format!("{path} widened to workspace"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn shared_surfaces_widen_to_workspace() -> Result<(), String> {
        let roots = contract_roots();
        for path in [
            "Cargo.lock",
            "Cargo.toml",
            "rust-toolchain.toml",
            "rust-toolchain",
            "clippy.toml",
            ".clippy.toml",
        ] {
            let plan = build_impact_plan(&single_path_change_set(path, None, true), &roots);
            require(
                plan.workspace_clippy && plan.workspace_widening_reason.is_some(),
                format!("{path} did not widen to workspace: {plan:?}"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn unknown_owner_and_incomplete_diff_widen_to_workspace() -> Result<(), String> {
        let roots = contract_roots();
        let unknown = build_impact_plan(
            &single_path_change_set("crates/unknown/src/lib.rs", None, true),
            &roots,
        );
        require(
            unknown.workspace_clippy && unknown.workspace_widening_reason.is_some(),
            format!("unknown owner claimed an impacted pass: {unknown:?}"),
        )?;
        let incomplete = build_impact_plan(
            &single_path_change_set("crates/ripr-contract/src/lib.rs", None, false),
            &roots,
        );
        require(
            incomplete.workspace_clippy && incomplete.workspace_widening_reason.is_some(),
            format!("incomplete diff claimed an impacted pass: {incomplete:?}"),
        )?;
        Ok(())
    }

    #[test]
    fn empty_plan_skips_with_stated_reason() -> Result<(), String> {
        let plan = build_impact_plan(&single_path_change_set("docs/guide.md", None, true), &[]);
        require(
            plan.impacted_packages.is_empty()
                && !plan.workspace_clippy
                && plan
                    .skipped_reason
                    .as_deref()
                    .is_some_and(|reason| !reason.trim().is_empty()),
            format!("empty plan lacked a stated skip reason: {plan:?}"),
        )
    }

    #[test]
    fn check_fast_files_plan_maps_to_per_package_or_workspace_clippy() -> Result<(), String> {
        let roots = contract_roots();
        let root = Path::new(".");
        let scoped =
            impact_plan_for_files(&["crates/ripr-contract/src/lib.rs".to_string()], &roots);
        let invocations = clippy_invocations(root, &scoped);
        require(
            invocations.len() == 2,
            format!("scoped invocations: {invocations:?}"),
        )?;
        require(
            invocations.iter().any(|args| {
                args.windows(2)
                    .any(|pair| pair[0] == "-p" && pair[1] == "ripr")
            }) && invocations.iter().any(|args| {
                args.windows(2)
                    .any(|pair| pair[0] == "-p" && pair[1] == "ripr-contract")
            }),
            format!("reverse dependent missing from Clippy args: {invocations:?}"),
        )?;
        for shared in [
            "Cargo.lock",
            "rust-toolchain.toml",
            "clippy.toml",
            ".clippy.toml",
        ] {
            let widened = impact_plan_for_files(&[shared.to_string()], &roots);
            let invocations = clippy_invocations(root, &widened);
            require(
                invocations.len() == 1 && invocations[0].iter().any(|arg| arg == "--workspace"),
                format!("shared surface {shared} did not map to workspace Clippy: {invocations:?}"),
            )?;
        }
        let empty = impact_plan_for_files(&["docs/guide.md".to_string()], &roots);
        require(
            clippy_invocations(root, &empty).is_empty()
                && impact_plan_disclosure(&empty).contains("no impacted package"),
            format!("empty plan was not an explicit skip: {empty:?}"),
        )
    }

    #[test]
    fn check_fast_impact_plan_accepts_noncanonical_root() -> Result<(), String> {
        let _cwd_guard = crate::acquire_test_cwd_read_guard();
        // Regression (#14644 D): `check-fast` passes `.` as its root, while
        // package-root loading strips canonical parents from it.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let plan = check_fast_impact_plan(&root, &["crates/ripr-contract/src/lib.rs".to_string()])?;
        require(
            plan.impacted_packages
                == vec![
                    "ripr".to_string(),
                    "ripr-contract".to_string(),
                    "xtask".to_string(),
                ],
            format!("noncanonical root plan changed: {plan:?}"),
        )
    }

    fn single_path_change_set(path: &str, old_path: Option<&str>, complete: bool) -> ChangeSet {
        ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: path.to_string(),
                old_path: old_path.map(str::to_string),
                origins: vec!["unstaged".to_string()],
            }],
            complete,
            limitations: Vec::new(),
        }
    }

    #[test]
    fn cohort_changes_preserve_prefix_coverage_and_clippy_selection() {
        use repo_policy::qualification_scope::{Change, Entry, Scope};
        let entry = |base: &str, head: &str, status: &str, path: &str| Entry {
            base: base.repeat(40),
            head: head.repeat(40),
            changes: vec![Change {
                status: status.to_owned(),
                path: path.to_owned(),
            }],
        };
        let scope = Scope {
            protected_main: "a".repeat(40),
            accepted_base: "a".repeat(40),
            event_base: "c".repeat(40),
            head: "d".repeat(40),
            entries: vec![
                entry("a", "b", "A", "crates/a/src/provisional.rs"),
                entry("b", "c", "D", "crates/a/src/provisional.rs"),
                entry("c", "d", "A", "docs/tip.md"),
            ],
        };
        let changes = cohort_change_set(&scope);
        assert!(changes.complete);
        assert_eq!(
            changes.paths(),
            ["crates/a/src/provisional.rs", "docs/tip.md"]
        );
        assert_eq!(
            changes.changes.len(),
            3,
            "retain the removal and its entry identity"
        );
        let roots = [PackageRoot {
            name: "a".to_owned(),
            relative_root: "crates/a".to_owned(),
            dependencies: Vec::new(),
            proc_macro: false,
        }];
        let plan = build_impact_plan(&changes, &roots);
        assert_eq!(plan.impacted_packages, ["a"]);
        assert_eq!(
            coverage_enumeration(false, &changes, &plan),
            CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource
        );
        let mut tip_only = scope;
        tip_only.entries = tip_only.entries.split_off(2);
        let changed = cohort_change_set(&tip_only);
        let plan = build_impact_plan(&changed, &roots);
        assert!(plan.impacted_packages.is_empty());
        assert_eq!(
            coverage_enumeration(false, &changed, &plan),
            CoverageEnumeration::SkipUnaffectedChangeSet,
            "tip-only selection would incorrectly omit the provisional prefix"
        );
        let renamed_doc = Scope {
            protected_main: "a".repeat(40),
            accepted_base: "a".repeat(40),
            event_base: "a".repeat(40),
            head: "b".repeat(40),
            entries: vec![Entry {
                base: "a".repeat(40),
                head: "b".repeat(40),
                changes: vec![
                    Change {
                        status: "D".to_owned(),
                        path: "docs/PR_AUTOMATION.md".to_owned(),
                    },
                    Change {
                        status: "A".to_owned(),
                        path: "docs/PR_AUTOMATION_RENAMED.md".to_owned(),
                    },
                ],
            }],
        };
        let changed = cohort_change_set(&renamed_doc);
        let plan = build_impact_plan(&changed, &roots);
        assert_eq!(
            coverage_enumeration(false, &changed, &plan),
            CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
            "a queued docs rename arrives as a deletion and must enumerate"
        );
    }

    /// #13705: the test-binary builds behind `covered_by` enumeration are
    /// skipped only for a complete local change set that cannot change any
    /// listing. Every other shape, and every `ci-policy` run, enumerates.
    #[test]
    fn coverage_enumeration_is_skipped_only_for_an_unaffected_local_change_set()
    -> Result<(), String> {
        let roots = [PackageRoot {
            name: "a".to_string(),
            relative_root: "crates/a".to_string(),
            dependencies: Vec::new(),
            proc_macro: false,
        }];
        let decide = |ci_policy: bool, change_set: &ChangeSet| {
            coverage_enumeration(
                ci_policy,
                change_set,
                &build_impact_plan(change_set, &roots),
            )
        };
        for path in [
            "docs/guide.md",
            ".github/workflows/ci.yml",
            "editors/vscode/src/extension.ts",
            "crates/a/tests/fixtures/input.json",
        ] {
            let change_set = single_path_change_set(path, None, true);
            require(
                decide(false, &change_set) == CoverageEnumeration::SkipUnaffectedChangeSet,
                format!("{path} alone must not build covered_by test binaries"),
            )?;
            require(
                decide(true, &change_set) == CoverageEnumeration::Enumerate,
                format!("ci-policy must enumerate even for {path}"),
            )?;
            require(
                decide(false, &single_path_change_set(path, None, false))
                    == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
                format!("an incomplete change set must enumerate even for {path}"),
            )?;
        }
        for path in [
            "crates/a/src/lib.rs",
            "crates/a/Cargo.toml",
            "crates/a/build.rs",
            "scratch/outside_any_package.rs",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "policy/non-rust-allowlist.toml",
            "policy/clippy-exceptions.toml",
        ] {
            require(
                decide(false, &single_path_change_set(path, None, true))
                    == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
                format!("{path} can change a covered_by listing and must enumerate"),
            )?;
            require(
                decide(true, &single_path_change_set(path, None, true))
                    == CoverageEnumeration::Enumerate,
                format!("ci-policy must list in full for {path}"),
            )?;
        }
        // A rename away from a Rust or policy path still removes that input.
        for old_path in ["crates/a/src/gone.rs", "policy/non-rust-allowlist.toml"] {
            require(
                decide(
                    false,
                    &single_path_change_set("docs/moved.md", Some(old_path), true),
                ) == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
                format!("a rename from {old_path} must enumerate"),
            )?;
        }
        // A document that Rust reads with `include_str!` can be deleted or
        // renamed without any Rust or policy path changing; the removal alone
        // can break a test binary's compilation, so it must enumerate.
        for (kind, path, old_path) in [
            ("deleted", "docs/PR_AUTOMATION.md", None),
            (
                "renamed",
                "docs/PR_AUTOMATION_RENAMED.md",
                Some("docs/PR_AUTOMATION.md"),
            ),
        ] {
            let mut change_set = single_path_change_set(path, old_path, true);
            change_set.changes[0].kind = kind.to_string();
            require(
                decide(false, &change_set)
                    == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
                format!("a {kind} document can break an include_str! build and must enumerate"),
            )?;
        }
        // Edits, additions and copies keep every path a build could name.
        for kind in ["modified", "added", "copied"] {
            let mut change_set = single_path_change_set("docs/PR_AUTOMATION.md", None, true);
            change_set.changes[0].kind = kind.to_string();
            require(
                decide(false, &change_set) == CoverageEnumeration::SkipUnaffectedChangeSet,
                format!("a {kind} document removes no path and keeps the skip"),
            )?;
        }
        // An edit that keeps the path but adds an invalid UTF-8 byte can break
        // `include_str!`, so the skip survives only for valid UTF-8 text.
        let edited = single_path_change_set("docs/PR_AUTOMATION.md", None, true);
        let skip = decide(false, &edited);
        require(
            keep_skip_only_for_utf8_text(skip.clone(), &edited, |_| Some(b"prose\n".to_vec()))
                == CoverageEnumeration::SkipUnaffectedChangeSet,
            "a valid UTF-8 edit keeps the skip",
        )?;
        for bytes in [Some(b"prose\xff\n".to_vec()), None] {
            require(
                keep_skip_only_for_utf8_text(skip.clone(), &edited, |_| bytes.clone())
                    == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
                format!("{bytes:?} is not provably UTF-8 text and must enumerate"),
            )?;
        }
        require(
            keep_skip_only_for_utf8_text(CoverageEnumeration::Enumerate, &edited, |_| None)
                == CoverageEnumeration::Enumerate,
            "a decision other than the skip passes through",
        )?;
        // The decision does not rest on the impact plan alone.
        require(
            coverage_enumeration(
                false,
                &single_path_change_set("docs/guide.md", None, true),
                &ImpactPlan {
                    impacted_packages: vec!["a".to_string()],
                    ..ImpactPlan::empty()
                },
            ) == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource
                && coverage_enumeration(
                    false,
                    &single_path_change_set("docs/guide.md", None, true),
                    &ImpactPlan {
                        workspace_clippy: true,
                        ..ImpactPlan::empty()
                    },
                ) == CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
            "an impacted package or workspace widening must enumerate",
        )
    }

    /// A stale #17438 H environment must never suppress G's native listing.
    #[test]
    fn ci_policy_ignores_the_retired_h_listing_switch() -> Result<(), String> {
        const CHILD: &str = "RIPR_TEST_RETIRED_H_LISTING_SWITCH";
        const OBSERVED: &str = "ci-policy requested a complete native inventory";
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(
                std::env::var("RIPR_CI_POLICY_COVERAGE").as_deref(),
                Ok("deferred-to-merge-queue")
            );
            let fixture = composition_fixture()?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let mut observed = Vec::new();
            run_composition_in(
                root,
                true,
                None,
                &mut |_, coverage| {
                    observed.push(coverage);
                    Ok(())
                },
                &mut run_status,
            )?;
            assert_eq!(observed, [CoverageEnumeration::Enumerate]);
            println!("{OBSERVED}");
            return Ok(());
        }
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let output = crate::run::capture_bytes_in_dir_with_timeout(
            &executable,
            &[
                "ci_policy_ignores_the_retired_h_listing_switch",
                "--nocapture",
            ]
            .map(str::to_string),
            std::path::Path::new("."),
            &[
                (CHILD, "1"),
                ("RIPR_CI_POLICY_COVERAGE", "deferred-to-merge-queue"),
            ],
            &[repo_policy::qualification_scope::FILE_ENV],
            std::time::Duration::from_secs(60),
            "precommit coverage override control",
        )?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !output.timed_out && output.status.is_some_and(|s| s.success()),
            "{}\n{}",
            stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains(OBSERVED), "{stdout}");
        Ok(())
    }

    /// The composition hands the decision to the policy leg and discloses a
    /// skipped enumeration in the published report; a Rust change does neither.
    #[test]
    fn composition_passes_the_coverage_decision_to_policy_and_discloses_a_skip()
    -> Result<(), String> {
        for (changed, contents, expected) in [
            (
                "docs/guide.md",
                "changed\n",
                CoverageEnumeration::SkipUnaffectedChangeSet,
            ),
            (
                "crates/a/src/lib.rs",
                "pub fn a_changed() {}\n",
                CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource,
            ),
        ] {
            let fixture = TestRepo::new()?;
            fixture.write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
            )?;
            fixture.write(
                "crates/a/Cargo.toml",
                "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            fixture.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
            fixture.write("docs/guide.md", "base\n")?;
            fixture.git(&["add", "."])?;
            fixture.git(&["commit", "-q", "-m", "base"])?;
            fixture.write(changed, contents)?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let mut observed = Vec::new();
            run_composition_in(
                root,
                false,
                None,
                &mut |_, coverage| {
                    observed.push(coverage);
                    Ok(())
                },
                &mut |program, args| {
                    if program == "cargo" && args.first().map(String::as_str) == Some("clippy") {
                        // Stand in for Clippy without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            )?;
            require(
                observed == [expected.clone()],
                format!("{changed}: policy received {observed:?}, expected {expected:?}"),
            )?;
            let report: serde_json::Value = serde_json::from_slice(
                &fs::read(fixture.path.join(REPORT_JSON)).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            let disclosed = report
                .get("skipped")
                .and_then(serde_json::Value::as_array)
                .ok_or("skipped obligations missing")?
                .iter()
                .any(|item| item.as_str() == Some(COVERAGE_ENUMERATION_SKIPPED));
            require(
                disclosed == (expected == CoverageEnumeration::SkipUnaffectedChangeSet),
                format!("{changed}: wrong skipped-enumeration disclosure: {report}"),
            )?;
        }
        Ok(())
    }

    /// #19956: a plan that lints `ripr` also runs the queue shard's Rust-only
    /// library Clippy; a plan that does not lint `ripr` does not pay for it.
    #[test]
    fn composition_lints_the_rust_only_ripr_library_only_when_ripr_is_linted() -> Result<(), String>
    {
        for (changed, expect_rust_only) in [
            ("crates/ripr/src/lib.rs", true),
            ("crates/a/src/lib.rs", false),
            // A workspace-wide control file widens to workspace Clippy.
            ("clippy.toml", true),
        ] {
            let fixture = TestRepo::new()?;
            fixture.write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/a\", \"crates/ripr\"]\nresolver = \"2\"\n",
            )?;
            for name in ["a", "ripr"] {
                fixture.write(
                    &format!("crates/{name}/Cargo.toml"),
                    &format!(
                        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                    ),
                )?;
                fixture.write(&format!("crates/{name}/src/lib.rs"), "pub fn f() {}\n")?;
            }
            fixture.git(&["add", "."])?;
            fixture.git(&["commit", "-q", "-m", "base"])?;
            fixture.write(changed, "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let rust_only = rust_only_ripr_lib_clippy_args(&root);
            let mut clippy_calls = Vec::new();
            run_composition_in(
                root,
                false,
                None,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if program == "cargo" && args.first().map(String::as_str) == Some("clippy") {
                        clippy_calls.push(args.to_vec());
                        // Stand in for Clippy without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    if program == "cargo" && args.first().map(String::as_str) == Some("test") {
                        // The ripr contract tests have their own composition test.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            )?;
            require(
                clippy_calls.contains(&rust_only) == expect_rust_only,
                format!("{changed}: Clippy calls {clippy_calls:?}"),
            )?;
            require(
                !clippy_calls.is_empty(),
                format!("{changed}: the default package Clippy did not run"),
            )?;
        }
        Ok(())
    }

    /// #19956: when an earlier Clippy fails, the report discloses that the
    /// Rust-only ripr library Clippy did not run; when that step itself
    /// fails, it is not listed as skipped; ci-policy never runs it.
    #[test]
    fn rust_only_ripr_clippy_is_disclosed_when_unrun_and_never_runs_in_ci_policy()
    -> Result<(), String> {
        // (ci_policy, fail the default Clippy, fail the Rust-only Clippy,
        //  expect a Rust-only call, expect the skipped row)
        for (ci_policy, fail_default, fail_rust_only, expect_call, expect_skipped) in [
            (false, true, false, false, true),
            (false, false, true, true, false),
            (true, false, false, false, false),
        ] {
            let fixture = TestRepo::new()?;
            fixture.write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/ripr\"]\nresolver = \"2\"\n",
            )?;
            fixture.write(
                "crates/ripr/Cargo.toml",
                "[package]\nname = \"ripr\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f() {}\n")?;
            fixture.git(&["add", "."])?;
            fixture.git(&["commit", "-q", "-m", "base"])?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let rust_only = rust_only_ripr_lib_clippy_args(&root);
            let mut clippy_calls = Vec::new();
            let result = run_composition_in(
                root.clone(),
                ci_policy,
                None,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if program == "cargo" && args.first().map(String::as_str) == Some("clippy") {
                        clippy_calls.push(args.to_vec());
                        let is_rust_only = args == rust_only.as_slice();
                        if (is_rust_only && fail_rust_only) || (!is_rust_only && fail_default) {
                            return run_status("git", &["no-such-subcommand".to_string()]);
                        }
                        // Stand in for Clippy without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            );
            let case = format!(
                "ci_policy={ci_policy} fail_default={fail_default} fail_rust_only={fail_rust_only}"
            );
            require(
                result.is_err() == (fail_default || fail_rust_only),
                format!("{case}: result {result:?}"),
            )?;
            require(
                clippy_calls.contains(&rust_only) == expect_call,
                format!("{case}: Clippy calls {clippy_calls:?}"),
            )?;
            if ci_policy {
                // ci-policy writes no local report on success.
                require(
                    clippy_calls.is_empty(),
                    format!("{case}: ci-policy ran Clippy {clippy_calls:?}"),
                )?;
                continue;
            }
            let report = fs::read_to_string(root.join(REPORT_JSON))
                .map_err(|error| format!("{case}: read report: {error}"))?;
            require(
                report.contains(RUST_ONLY_RIPR_CLIPPY_SKIPPED) == expect_skipped,
                format!("{case}: report {report}"),
            )?;
        }
        Ok(())
    }

    /// A two-package fixture (`a` and `ripr`) with a docs file, a generated
    /// CLI reference and a refusal baseline fragment committed as the base.
    fn ripr_contract_fixture() -> Result<TestRepo, String> {
        let fixture = TestRepo::new()?;
        fixture.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\", \"crates/ripr\"]\nresolver = \"2\"\n",
        )?;
        for name in ["a", "ripr"] {
            fixture.write(
                &format!("crates/{name}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            )?;
            fixture.write(&format!("crates/{name}/src/lib.rs"), "pub fn f() {}\n")?;
        }
        fixture.write("docs/guide.md", "base\n")?;
        fixture.write("docs/CLI_REFERENCE.md", "base\n")?;
        fixture.write("policy/refusal-next-step.d/lib.rs.txt", "base\n")?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-q", "-m", "base"])?;
        Ok(fixture)
    }

    fn is_cargo(program: &str, args: &[String], subcommand: &str) -> bool {
        program == "cargo" && args.first().map(String::as_str) == Some(subcommand)
    }

    /// A workspace of `ripr` and `xtask` with a docs file, committed as the
    /// base on `main`, then moved to the branch `topic/hosted-lint`.
    fn hosted_lint_fixture() -> Result<TestRepo, String> {
        let fixture = TestRepo::new()?;
        fixture.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/ripr\", \"xtask\"]\nresolver = \"2\"\n",
        )?;
        for (name, dir) in [("ripr", "crates/ripr"), ("xtask", "xtask")] {
            fixture.write(
                &format!("{dir}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            )?;
            fixture.write(&format!("{dir}/src/lib.rs"), "pub fn f() {}\n")?;
        }
        fixture.write("docs/guide.md", "base\n")?;
        fixture.write("rustfmt.toml", "edition = \"2021\"\n")?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-q", "-m", "base"])?;
        fixture.git(&["checkout", "-q", "-b", "topic/hosted-lint"])?;
        Ok(fixture)
    }

    /// One composition run and what it left behind.
    struct HostedLintRun {
        result: Result<(), String>,
        clippy_calls: Vec<Vec<String>>,
        report: serde_json::Value,
        markdown: String,
    }

    impl HostedLintRun {
        fn skipped(&self) -> Vec<&str> {
            self.report["skipped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .collect()
        }

        fn clippy_rows(&self) -> Vec<&str> {
            self.report["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| entry["command"].as_str())
                .filter(|command| command.contains("clippy"))
                .collect()
        }

        fn claims_hosted_job(&self) -> bool {
            self.skipped()
                .iter()
                .any(|row| row.contains(HOSTED_LINT_SKIPPED_REASON))
                || !self.report["hosted_lint"].is_null()
                || self.markdown.contains("Hosted lint pending")
                || self.markdown.contains("focused-tests.yml")
                || self.markdown.contains("hosted")
        }
    }

    /// Drive the composition over `changed` with the opt-in given as the
    /// parameter production derives from the environment. `commit` commits
    /// the change first. `fail` names the step to fail: `policy`,
    /// `instrument` (a deferred instrument failure), `contract` (the ripr
    /// contract tests) or a Clippy package.
    fn drive_hosted_lint(
        changed: &[&str],
        hosted_lint: HostedLintMode,
        ci_policy: bool,
        commit: bool,
        fail: Option<&str>,
    ) -> Result<HostedLintRun, String> {
        let fixture = hosted_lint_fixture()?;
        for path in changed {
            fixture.write(path, "pub fn changed() {}\n")?;
        }
        if commit {
            fixture.git(&["commit", "-q", "-a", "-m", "change"])?;
        }
        let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
        let mut clippy_calls = Vec::new();
        let result = run_composition_with(
            root.clone(),
            ci_policy,
            None,
            None,
            hosted_lint,
            &mut |_, _| match fail {
                Some("policy") => Err("policy gate failed".to_string()),
                Some("instrument") => Err(format!(
                    "{}lock wait did not end",
                    crate::PRECOMMIT_INSTRUMENT_PREFIX
                )),
                _ => Ok(()),
            },
            &mut |program, args| {
                if is_cargo(program, args, "clippy") {
                    clippy_calls.push(args.to_vec());
                    let failing = fail
                        .is_some_and(|package| args.windows(2).any(|pair| pair == ["-p", package]));
                    if failing {
                        return run_status("git", &["no-such-subcommand".to_string()]);
                    }
                    return run_status("git", &["--version".to_string()]);
                }
                if is_cargo(program, args, "test") {
                    if fail == Some("contract") {
                        return run_status("git", &["no-such-subcommand".to_string()]);
                    }
                    return run_status("git", &["--version".to_string()]);
                }
                run_status(program, args)
            },
        );
        let stem = if ci_policy {
            "target/ripr/reports/ci-policy"
        } else {
            "target/ripr/reports/precommit-v2"
        };
        let report = serde_json::from_slice(
            &fs::read(root.join(format!("{stem}.json"))).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let markdown = fs::read_to_string(root.join(format!("{stem}.md")))
            .map_err(|error| error.to_string())?;
        Ok(HostedLintRun {
            result,
            clippy_calls,
            report,
            markdown,
        })
    }

    const HOSTED_LINT_RUST_CHANGE: &[&str] = &["crates/ripr/src/lib.rs", "xtask/src/lib.rs"];

    /// RIPR-SPEC-0280 Rule 13: the decision `run_composition` takes from the
    /// environment. Only `RIPR_PRECOMMIT_HOSTED_LINT=1` in the local
    /// composition on x86_64 Linux turns the opt-in on; on another system or
    /// processor it is ignored, and no other composition reads it.
    #[test]
    fn hosted_lint_mode_needs_the_exact_value_the_local_composition_and_linux() {
        use std::ffi::OsStr;
        assert_eq!(HOSTED_LINT_VARIABLE, "RIPR_PRECOMMIT_HOSTED_LINT");
        let one = Some(OsStr::new("1"));
        assert_eq!(
            hosted_lint_mode(one, "local_precommit", "linux", "x86_64"),
            HostedLintMode::On
        );
        // An aarch64 Linux host builds code the x86_64 hosted job never sees.
        for host_arch in ["aarch64", "riscv64", ""] {
            assert_eq!(
                hosted_lint_mode(one, "local_precommit", "linux", host_arch),
                HostedLintMode::IgnoredOnThisHost,
                "linux on {host_arch}"
            );
        }
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("11"),
            Some(" 1"),
        ] {
            for host_os in ["linux", "windows"] {
                assert_eq!(
                    hosted_lint_mode(value.map(OsStr::new), "local_precommit", host_os, "x86_64"),
                    HostedLintMode::Off,
                    "{value:?} on {host_os}"
                );
            }
        }
        for host_os in ["windows", "macos", "freebsd", ""] {
            assert_eq!(
                hosted_lint_mode(one, "local_precommit", host_os, "x86_64"),
                HostedLintMode::IgnoredOnThisHost,
                "{host_os}"
            );
        }
        let gate = CoverageEnumeration::LeaveToTestShards;
        assert_eq!(composition_name(false, None), "local_precommit");
        assert_eq!(composition_name(true, None), "ci_policy");
        assert_eq!(composition_name(true, Some(&gate)), "ci_policy");
        for composition in ["ci_policy", "ci_policy_native_gate", ""] {
            for host_os in ["linux", "windows"] {
                assert_eq!(
                    hosted_lint_mode(one, composition, host_os, "x86_64"),
                    HostedLintMode::Off,
                    "{composition} on {host_os}"
                );
            }
        }
        // The staged plan is read unless ci-policy runs or the lint is left out.
        assert!(stages_ripr_clippy(false, HostedLintMode::Off));
        assert!(stages_ripr_clippy(false, HostedLintMode::IgnoredOnThisHost));
        assert!(!stages_ripr_clippy(false, HostedLintMode::On));
        assert!(!stages_ripr_clippy(true, HostedLintMode::Off));
    }

    /// RIPR-SPEC-0280 Rule 13: with the opt-in off, or ignored because the
    /// host is not x86_64 Linux, the composition makes every Clippy call and reports
    /// as it did before the opt-in existed.
    #[test]
    fn hosted_lint_off_or_ignored_runs_the_full_local_lint() -> Result<(), String> {
        for mode in [HostedLintMode::Off, HostedLintMode::IgnoredOnThisHost] {
            let run = drive_hosted_lint(HOSTED_LINT_RUST_CHANGE, mode, false, false, None)?;
            let root = PathBuf::from("$ROOT");
            // Index 2 is the fixture's manifest path.
            let manifest_free = |calls: &[Vec<String>]| {
                calls
                    .iter()
                    .map(|call| {
                        call.iter()
                            .enumerate()
                            .filter(|(index, _)| *index != 2)
                            .map(|(_, arg)| arg.clone())
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                manifest_free(&run.clippy_calls),
                manifest_free(&[
                    package_clippy_args(&root, "ripr"),
                    package_clippy_args(&root, "xtask"),
                    rust_only_ripr_lib_clippy_args(&root),
                ]),
                "{mode:?}"
            );
            run.result.clone()?;
            assert_eq!(run.report["status"], "pass", "{mode:?}");
            assert_eq!(run.clippy_rows().len(), 3, "{mode:?}");
            assert_eq!(run.skipped(), HOSTED_LINT_DEFAULT_SKIPPED, "{mode:?}");
            require(
                !run.claims_hosted_job(),
                format!("{mode:?}: the run names the hosted job: {}", run.markdown),
            )?;
        }
        Ok(())
    }

    /// The `skipped` rows of the fixture's Rust change without the opt-in.
    const HOSTED_LINT_DEFAULT_SKIPPED: [&str; 0] = [];

    /// RIPR-SPEC-0280 Rule 13: with the opt-in, the `ripr` package Clippy and
    /// the Rust-only library Clippy are not called and not recorded as
    /// commands, `xtask` is still linted here, and the report says
    /// `hosted_lint_pending` with the dispatch command for the branch.
    #[test]
    fn hosted_lint_leaves_the_ripr_lint_out_and_reports_pending() -> Result<(), String> {
        let run = drive_hosted_lint(
            HOSTED_LINT_RUST_CHANGE,
            HostedLintMode::On,
            false,
            false,
            None,
        )?;
        run.result.clone()?;
        let names_ripr = |text: &str| text.contains("-p ripr ");
        require(
            !run.clippy_calls
                .iter()
                .any(|call| names_ripr(&call.join(" "))),
            format!("a ripr Clippy call was made: {:?}", run.clippy_calls),
        )?;
        require(
            run.clippy_calls.len() == 1
                && run.clippy_calls[0]
                    .windows(2)
                    .any(|pair| pair == ["-p", "xtask"])
                && run.clippy_calls[0].iter().any(|arg| arg == "--all-targets"),
            format!("xtask was not linted locally: {:?}", run.clippy_calls),
        )?;
        let rows = run.clippy_rows();
        require(
            rows.len() == 1 && !names_ripr(rows[0]),
            format!("a command that was not run is listed: {rows:?}"),
        )?;
        assert_eq!(run.report["status"], HOSTED_LINT_PENDING_STATUS);
        assert!(run.report["failure_kind"].is_null());
        let left = [
            format!("Clippy for ripr {HOSTED_LINT_SKIPPED_REASON}"),
            format!("{RUST_ONLY_RIPR_CLIPPY_STEP} {HOSTED_LINT_SKIPPED_REASON}"),
        ];
        let skipped = run.skipped();
        for row in &left {
            require(
                skipped.contains(&row.as_str()),
                format!("missing skipped row `{row}`: {skipped:?}"),
            )?;
        }
        require(
            !skipped.iter().any(|row| row.contains("xtask")),
            format!("xtask is listed as skipped: {skipped:?}"),
        )?;
        let command = "gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref=topic/hosted-lint";
        assert_eq!(run.report["hosted_lint"]["dispatch_command"], command);
        assert_eq!(run.report["hosted_lint"]["uncommitted_changes"], true);
        assert_eq!(
            run.report["hosted_lint"]["left_to_hosted_job"],
            serde_json::json!(["Clippy for ripr", RUST_ONLY_RIPR_CLIPPY_STEP])
        );
        for text in [
            "- Status: `hosted_lint_pending`",
            "## Hosted lint pending",
            command,
            "not run here and not passed: Clippy for ripr; Rust-only ripr library Clippy",
            "This run included uncommitted changes; the hosted job lints only what is pushed.",
            "Commit and push these changes first",
            "(the ref is the branch name on the remote)",
            "wait for `Focused checks (format, Clippy, goldens)` to succeed on the commit that holds them before applying `merge-ready`",
        ] {
            require(
                run.markdown.contains(text),
                format!("markdown lacks `{text}`: {}", run.markdown),
            )?;
        }

        // The same change in a commit: no uncommitted-changes sentence.
        let committed = drive_hosted_lint(
            HOSTED_LINT_RUST_CHANGE,
            HostedLintMode::On,
            false,
            true,
            None,
        )?;
        committed.result.clone()?;
        assert_eq!(committed.report["status"], HOSTED_LINT_PENDING_STATUS);
        assert_eq!(
            committed.report["hosted_lint"]["uncommitted_changes"],
            false
        );
        require(
            !committed.markdown.contains("uncommitted")
                && committed
                    .markdown
                    .contains("Commit and push these changes first"),
            format!("committed run: {}", committed.markdown),
        )
    }

    /// RIPR-SPEC-0280 Rule 13: the closing text, as printed and as written to
    /// the markdown report, and the line before the lint stage, which is
    /// printed only for a plan that has a step to leave out.
    #[test]
    fn hosted_lint_notices_say_what_is_pending_and_only_when_something_is() {
        let mut pending = HostedLint {
            left_to_hosted_job: vec![WORKSPACE_CLIPPY_STEP.to_string()],
            required_job: HOSTED_LINT_JOB,
            dispatch_command: hosted_lint_dispatch_command(Some("refs/heads/x")),
            uncommitted_changes: false,
        };
        assert_eq!(
            hosted_lint_notice(&pending),
            "hosted_lint_pending: not run here and not passed: workspace Clippy. Commit and push these changes first, then start the hosted job with `gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref=x` (the ref is the branch name on the remote) and wait for `Focused checks (format, Clippy, goldens)` to succeed on the commit that holds them before applying `merge-ready`."
        );
        pending.uncommitted_changes = true;
        assert!(hosted_lint_notice(&pending).contains(
            "workspace Clippy. This run included uncommitted changes; the hosted job lints only what is pushed. Commit and push"
        ));

        let plan = |workspace_clippy: bool, packages: &[&str]| ImpactPlan {
            impacted_packages: packages.iter().map(|name| (*name).to_string()).collect(),
            workspace_clippy,
            workspace_widening_reason: None,
            skipped_reason: None,
        };
        for (on, plan, expected) in [
            (true, plan(true, &[]), true),
            (true, plan(false, &["ripr", "xtask"]), true),
            (true, plan(false, &["xtask"]), false),
            (true, plan(false, &[]), false),
            (false, plan(true, &[]), false),
            (false, plan(false, &["ripr"]), false),
        ] {
            assert_eq!(
                hosted_lint_start_notice(on, &plan),
                expected.then_some(HOSTED_LINT_START_NOTICE),
                "on={on} {plan:?}"
            );
        }
        assert!(HOSTED_LINT_START_NOTICE.contains("will not report pass"));
        assert!(HOSTED_LINT_IGNORED_NOTICE.contains("ignored on this host"));

        let change = |origins: &[&str]| ChangedPath {
            kind: "modified".to_string(),
            path: "a.rs".to_string(),
            old_path: None,
            origins: origins.iter().map(|origin| (*origin).to_string()).collect(),
        };
        for (origins, expected) in [
            (&["committed"][..], false),
            (&["committed", "staged"][..], true),
            (&["unstaged"][..], true),
            (&["untracked"][..], true),
        ] {
            let mut change_set = ChangeSet::empty();
            change_set.changes.push(change(origins));
            assert_eq!(
                has_uncommitted_changes(&change_set),
                expected,
                "{origins:?}"
            );
        }
        assert!(!has_uncommitted_changes(&ChangeSet::empty()));
    }

    /// RIPR-SPEC-0280 Rule 13: a workspace plan makes no Clippy call with the
    /// opt-in and is pending; a plan without Rust lint stays `pass` and names
    /// no hosted job; `ci-policy` ignores the opt-in.
    #[test]
    fn hosted_lint_is_pending_only_for_a_lint_it_left_out() -> Result<(), String> {
        let on = HostedLintMode::On;
        let workspace = drive_hosted_lint(&["rustfmt.toml"], on, false, false, None)?;
        workspace.result.clone()?;
        require(
            workspace.clippy_calls.is_empty() && workspace.clippy_rows().is_empty(),
            format!(
                "workspace plan ran or listed Clippy: {:?} {:?}",
                workspace.clippy_calls,
                workspace.clippy_rows()
            ),
        )?;
        assert_eq!(workspace.report["impact_plan"]["workspace_clippy"], true);
        assert_eq!(workspace.report["status"], HOSTED_LINT_PENDING_STATUS);
        assert_eq!(
            workspace.report["hosted_lint"]["left_to_hosted_job"],
            serde_json::json!([WORKSPACE_CLIPPY_STEP, RUST_ONLY_RIPR_CLIPPY_STEP])
        );
        let skipped = workspace.skipped();
        require(
            skipped.contains(&format!("workspace Clippy {HOSTED_LINT_SKIPPED_REASON}").as_str()),
            format!("workspace row missing: {skipped:?}"),
        )?;

        let docs = drive_hosted_lint(&["docs/guide.md"], on, false, false, None)?;
        docs.result.clone()?;
        assert_eq!(docs.report["status"], "pass");
        require(
            docs.clippy_calls.is_empty() && !docs.claims_hosted_job(),
            format!("docs-only run names the hosted job: {}", docs.markdown),
        )?;

        // A plan that lints only `xtask` leaves nothing out either.
        let xtask_only = drive_hosted_lint(&["xtask/src/lib.rs"], on, false, false, None)?;
        xtask_only.result.clone()?;
        assert_eq!(xtask_only.report["status"], "pass");
        require(
            xtask_only.clippy_calls.len() == 1 && !xtask_only.claims_hosted_job(),
            format!("xtask-only run: {:?}", xtask_only.clippy_calls),
        )?;

        let policy = drive_hosted_lint(HOSTED_LINT_RUST_CHANGE, on, true, false, None)?;
        policy.result.clone()?;
        assert_eq!(policy.report["composition"], "ci_policy");
        assert_eq!(policy.report["status"], "pass");
        require(
            policy.clippy_calls.is_empty()
                && !policy
                    .report
                    .as_object()
                    .is_some_and(|o| o.contains_key("hosted_lint"))
                && !policy.markdown.contains("Hosted lint pending")
                && !policy
                    .skipped()
                    .iter()
                    .any(|row| row.contains(HOSTED_LINT_SKIPPED_REASON)),
            format!("ci-policy honoured the opt-in: {}", policy.markdown),
        )
    }

    /// RIPR-SPEC-0280 Rule 13: a run that fails is not pending and makes no
    /// claim about the hosted job, whether it failed before the lint stage,
    /// after a step was left out, in the contract tests that run last, or
    /// through a deferred instrument failure. The left-out steps are listed
    /// as not run, once.
    #[test]
    fn hosted_lint_failure_keeps_the_failure_status_and_names_no_hosted_job() -> Result<(), String>
    {
        for (fail, status) in [
            ("policy", "source_or_policy_failure"),
            ("xtask", "source_or_policy_failure"),
            ("contract", "source_or_policy_failure"),
            ("instrument", "infrastructure_failure"),
        ] {
            let run = drive_hosted_lint(
                HOSTED_LINT_RUST_CHANGE,
                HostedLintMode::On,
                false,
                false,
                Some(fail),
            )?;
            require(run.result.is_err(), format!("{fail}: the run passed"))?;
            assert_eq!(run.report["status"], status, "{fail}");
            require(
                !run.claims_hosted_job(),
                format!(
                    "{fail}: a failed run names the hosted job: {}",
                    run.markdown
                ),
            )?;
            let skipped = run.skipped();
            for row in ["Clippy for ripr was not run", RUST_ONLY_RIPR_CLIPPY_SKIPPED] {
                require(
                    skipped.iter().filter(|skipped| **skipped == row).count() == 1,
                    format!("{fail}: `{row}` is not listed once: {skipped:?}"),
                )?;
            }
            require(
                !run.clippy_calls
                    .iter()
                    .any(|call| call.join(" ").contains("-p ripr ")),
                format!("{fail}: ripr was linted: {:?}", run.clippy_calls),
            )?;
        }
        assert_eq!(
            RUST_ONLY_RIPR_CLIPPY_SKIPPED,
            format!("{RUST_ONLY_RIPR_CLIPPY_STEP} was not run")
        );
        Ok(())
    }

    /// The dispatch command names the branch only when `HEAD` is a branch
    /// with a plain name. A tag of the same name does not change it.
    #[test]
    fn hosted_lint_dispatch_command_fills_in_only_a_plain_branch_name() -> Result<(), String> {
        let prefix = "gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref=";
        for (head_ref, expected) in [
            (Some("refs/heads/claude/fix-1.2_x\n"), "claude/fix-1.2_x"),
            (Some("refs/heads/heads/x"), "heads/x"),
            (None, "<branch>"),
            (Some(""), "<branch>"),
            (Some("HEAD"), "<branch>"),
            (Some("main"), "<branch>"),
            (Some("refs/tags/v1"), "<branch>"),
            (Some("refs/heads/"), "<branch>"),
            (Some("refs/heads/-f"), "<branch>"),
            (Some("refs/heads/a b"), "<branch>"),
            (Some("refs/heads/a;rm"), "<branch>"),
            (Some("refs/heads/a$(b)"), "<branch>"),
        ] {
            assert_eq!(
                hosted_lint_dispatch_command(head_ref),
                format!("{prefix}{expected}"),
                "{head_ref:?}"
            );
        }
        // Read from a real repository whose branch shares a tag's name.
        let fixture = hosted_lint_fixture()?;
        fixture.git(&["tag", "topic/hosted-lint"])?;
        let head_ref = git_text(&fixture.path, &["symbolic-ref", "--quiet", "HEAD"], "read")
            .map_err(|error| error.message)?;
        assert_eq!(
            hosted_lint_dispatch_command(Some(&head_ref)),
            format!("{prefix}topic/hosted-lint")
        );
        Ok(())
    }

    /// #19956: the selector follows what the two tests read. Other `ripr`
    /// integration tests, other packages and other docs do not select them.
    #[test]
    fn ripr_contract_tests_are_selected_by_the_paths_the_tests_read() -> Result<(), String> {
        for (path, expected) in [
            ("crates/ripr/src/cli/help.rs", true),
            ("crates/ripr/src/analysis/diff.rs", true),
            ("crates/ripr-contract/src/cache_integrity.rs", true),
            ("policy/refusal-next-step.d/cli.rs.txt", true),
            ("docs/CLI_REFERENCE.md", true),
            ("crates/ripr/Cargo.toml", true),
            ("crates/ripr/tests/refusal_next_step.rs", true),
            ("crates/ripr/tests/cli_reference_doc.rs", true),
            ("crates/ripr/tests/user_journeys.rs", false),
            ("crates/ripr/srcs/lib.rs", false),
            ("docs/CLI_REFERENCE.md.bak", false),
            ("docs/guide.md", false),
            ("xtask/src/precommit_v2.rs", false),
            ("policy/refusal-next-step.txt", false),
        ] {
            let paths = vec!["a/first.md".to_string(), path.to_string()];
            let trigger = ripr_contract_tests_trigger(&paths);
            require(
                trigger == expected.then_some(path),
                format!("{path}: trigger {trigger:?}, expected selected={expected}"),
            )?;
        }
        Ok(())
    }

    /// #19956: a change set the two ripr contract tests can read runs them in
    /// one Cargo invocation after Clippy and records the pass; any other
    /// change set records why they were skipped and does not pay for them.
    #[test]
    fn composition_runs_the_ripr_contract_tests_only_for_a_change_set_they_read()
    -> Result<(), String> {
        for (changed, expect_run) in [
            ("crates/ripr/src/lib.rs", true),
            ("docs/CLI_REFERENCE.md", true),
            ("policy/refusal-next-step.d/lib.rs.txt", true),
            ("crates/a/src/lib.rs", false),
            ("docs/guide.md", false),
        ] {
            let fixture = ripr_contract_fixture()?;
            fixture.write(changed, "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let contract = ripr_contract_tests_args(&root);
            let mut cargo_calls = Vec::new();
            run_composition_in(
                root.clone(),
                false,
                None,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if is_cargo(program, args, "clippy") || is_cargo(program, args, "test") {
                        cargo_calls.push(args.to_vec());
                        // Stand in for Cargo without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            )?;
            let test_calls = cargo_calls
                .iter()
                .filter(|args| args.first().map(String::as_str) == Some("test"))
                .collect::<Vec<_>>();
            require(
                test_calls
                    == if expect_run {
                        vec![&contract]
                    } else {
                        Vec::new()
                    },
                format!("{changed}: cargo test calls {test_calls:?}"),
            )?;
            require(
                !expect_run || cargo_calls.last() == Some(&contract),
                format!("{changed}: the contract tests did not run last: {cargo_calls:?}"),
            )?;
            let report: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join(REPORT_JSON)).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            let recorded_pass = report
                .get("commands")
                .and_then(serde_json::Value::as_array)
                .ok_or("commands missing")?
                .iter()
                .any(|entry| {
                    entry
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(is_ripr_contract_tests)
                        && entry.get("outcome").and_then(serde_json::Value::as_str) == Some("pass")
                });
            let skipped = report
                .get("skipped")
                .and_then(serde_json::Value::as_array)
                .ok_or("skipped obligations missing")?
                .iter()
                .any(|item| item.as_str() == Some(RIPR_CONTRACT_TESTS_UNSELECTED));
            require(
                recorded_pass == expect_run && skipped != expect_run,
                format!("{changed}: pass row {recorded_pass}, skipped row {skipped}: {report}"),
            )?;
            require(
                report.get("status").and_then(serde_json::Value::as_str) == Some("pass"),
                format!("{changed}: report status: {report}"),
            )?;
        }
        Ok(())
    }

    /// #19956: a failing ripr contract test fails precommit with the rerun and
    /// regeneration commands and lists no Clippy as unrun; an earlier Clippy or
    /// policy failure records the contract tests as not run; ci-policy never
    /// runs or lists them.
    #[test]
    fn ripr_contract_test_failure_fails_precommit_and_an_earlier_failure_discloses_them()
    -> Result<(), String> {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Fail {
            Nothing,
            Policy,
            Clippy,
            ContractTests,
        }
        for (ci_policy, fail, expect_call, expect_not_run_row) in [
            (false, Fail::ContractTests, true, false),
            (false, Fail::Clippy, false, true),
            (false, Fail::Policy, false, true),
            (false, Fail::Nothing, true, false),
            (true, Fail::Policy, false, false),
            (true, Fail::Nothing, false, false),
        ] {
            let fixture = ripr_contract_fixture()?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let contract = ripr_contract_tests_args(&root);
            let mut cargo_calls = Vec::new();
            let result = run_composition_in(
                root.clone(),
                ci_policy,
                None,
                &mut |_, _| match fail {
                    Fail::Policy => Err("fixture policy failure".to_string()),
                    _ => Ok(()),
                },
                &mut |program, args| {
                    let clippy = is_cargo(program, args, "clippy");
                    let test = is_cargo(program, args, "test");
                    if !clippy && !test {
                        return run_status(program, args);
                    }
                    cargo_calls.push(args.to_vec());
                    if (clippy && fail == Fail::Clippy) || (test && fail == Fail::ContractTests) {
                        return run_status("git", &["no-such-subcommand".to_string()]);
                    }
                    // Stand in for Cargo without compiling the fixture.
                    run_status("git", &["--version".to_string()])
                },
            );
            let case = format!("ci_policy={ci_policy} fail={fail:?}");
            require(
                result.is_err() == (fail != Fail::Nothing),
                format!("{case}: result {result:?}"),
            )?;
            require(
                cargo_calls.contains(&contract) == expect_call,
                format!("{case}: cargo calls {cargo_calls:?}"),
            )?;
            if ci_policy {
                // ci-policy runs no Cargo step here; its failure report is
                // its own file and never lists the contract tests.
                require(
                    cargo_calls.is_empty(),
                    format!("{case}: ci-policy ran {cargo_calls:?}"),
                )?;
                if fail == Fail::Policy {
                    let report =
                        fs::read_to_string(root.join("target/ripr/reports/ci-policy.json"))
                            .map_err(|error| format!("{case}: read report: {error}"))?;
                    require(
                        !report.contains(RIPR_CONTRACT_TESTS_NOT_RUN),
                        format!("{case}: report {report}"),
                    )?;
                }
                continue;
            }
            let report = fs::read_to_string(root.join(REPORT_JSON))
                .map_err(|error| format!("{case}: read report: {error}"))?;
            require(
                report.contains(RIPR_CONTRACT_TESTS_NOT_RUN) == expect_not_run_row,
                format!("{case}: report {report}"),
            )?;
            if fail != Fail::ContractTests {
                continue;
            }
            let message = result.err().unwrap_or_default();
            for needle in [
                "cargo test -p ripr --locked --no-fail-fast --test refusal_next_step --test cli_reference_doc",
                "RIPR_BLESS_CLI_REFERENCE=1 cargo test -p ripr --test cli_reference_doc",
                "RIPR_PRUNE_REFUSAL_BASELINE=1 cargo test -p ripr --test refusal_next_step",
            ] {
                require(
                    message.contains(needle),
                    format!("{case}: failure does not name `{needle}`: {message}"),
                )?;
            }
            let parsed: serde_json::Value =
                serde_json::from_str(&report).map_err(|error| error.to_string())?;
            require(
                parsed.get("status").and_then(serde_json::Value::as_str)
                    == Some("source_or_policy_failure"),
                format!("{case}: report status: {report}"),
            )?;
            let last = parsed
                .get("commands")
                .and_then(serde_json::Value::as_array)
                .and_then(|commands| commands.last())
                .ok_or("commands missing")?;
            require(
                last.get("command")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(is_ripr_contract_tests)
                    && last.get("outcome").and_then(serde_json::Value::as_str) == Some("failed"),
                format!("{case}: last command row {last}"),
            )?;
            // Every Clippy step ran before the failing tests.
            require(
                !report.contains("was not run"),
                format!("{case}: a step that ran is listed as unrun: {report}"),
            )?;
        }
        Ok(())
    }

    /// #19956: under the frozen docs qualification inventory, a cohort that
    /// changes `docs/CLI_REFERENCE.md` (a path that selects the contract tests
    /// in an ordinary local run) records the docs-route skip row and runs no
    /// `cargo test`; an earlier failure there does not list the tests as
    /// unrun. The inventory is read from the environment, so each case runs
    /// the composition in a child of this test binary.
    #[test]
    fn docs_cohort_skips_the_ripr_contract_tests_and_never_lists_them_as_unrun()
    -> Result<(), String> {
        const CHILD_ROOT: &str = "RIPR_TEST_DOCS_COHORT_CONTRACT_ROOT";
        const CHILD_POLICY: &str = "RIPR_TEST_DOCS_COHORT_CONTRACT_POLICY";
        const OBSERVED: &str = "docs cohort contract-test rows observed";
        const NAME: &str =
            "docs_cohort_skips_the_ripr_contract_tests_and_never_lists_them_as_unrun";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = PathBuf::from(root);
            let policy_fails = std::env::var(CHILD_POLICY).as_deref() == Ok("fail");
            let mut cargo_calls = Vec::new();
            let result = run_composition_in(
                root.clone(),
                false,
                None,
                &mut |_, _| {
                    if policy_fails {
                        Err("fixture policy failure".to_string())
                    } else {
                        Ok(())
                    }
                },
                &mut |program, args| {
                    if program == "cargo" {
                        cargo_calls.push(args.to_vec());
                        // Stand in for Cargo without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            );
            require(
                result.is_err() == policy_fails,
                format!("policy_fails={policy_fails}: result {result:?}"),
            )?;
            require(
                !cargo_calls
                    .iter()
                    .any(|args| is_cargo("cargo", args, "test")),
                format!("docs cohort ran cargo test: {cargo_calls:?}"),
            )?;
            let report = fs::read_to_string(root.join(REPORT_JSON))
                .map_err(|error| format!("read report: {error}"))?;
            let parsed: serde_json::Value =
                serde_json::from_str(&report).map_err(|error| error.to_string())?;
            require(
                parsed
                    .pointer("/qualification_scope/kind")
                    .and_then(serde_json::Value::as_str)
                    == Some("native_docs_cohort"),
                format!("the run did not load the docs inventory: {report}"),
            )?;
            require(
                ripr_contract_tests_trigger(
                    &parsed
                        .pointer("/change_set/changes")
                        .and_then(serde_json::Value::as_array)
                        .ok_or("change set missing")?
                        .iter()
                        .filter_map(|change| change.get("path")?.as_str().map(str::to_owned))
                        .collect::<Vec<_>>(),
                ) == Some("docs/CLI_REFERENCE.md"),
                format!("the cohort does not select the contract tests: {report}"),
            )?;
            let skipped = parsed
                .get("skipped")
                .and_then(serde_json::Value::as_array)
                .ok_or("skipped obligations missing")?
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>();
            require(
                skipped.contains(&RIPR_CONTRACT_TESTS_DOCS_COHORT) != policy_fails
                    && !skipped.contains(&RIPR_CONTRACT_TESTS_UNSELECTED)
                    && !skipped.contains(&RIPR_CONTRACT_TESTS_NOT_RUN),
                format!("policy_fails={policy_fails}: skipped rows {skipped:?}"),
            )?;
            println!("{OBSERVED}");
            return Ok(());
        }
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        for policy in ["pass", "fail"] {
            let fixture = ripr_contract_fixture()?;
            let base = fixture.git_text(&["rev-parse", "HEAD"])?;
            fixture.write("docs/CLI_REFERENCE.md", "changed\n")?;
            fixture.git(&["commit", "-q", "-am", "cohort"])?;
            let head = fixture.git_text(&["rev-parse", "HEAD"])?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let scope = repo_policy::qualification_scope::capture(&root, &base, &base, &head)?;
            // Outside the fixture: the inventory refuses untracked source.
            let inventory = PathBuf::from(format!("{}.docs-scope.nul", root.display()));
            fs::write(&inventory, scope.bytes()).map_err(|error| error.to_string())?;
            let output = crate::run::capture_bytes_in_dir_with_timeout(
                &executable,
                &[NAME, "--nocapture"].map(str::to_string),
                Path::new("."),
                &[
                    (CHILD_ROOT, &root.display().to_string()),
                    (CHILD_POLICY, policy),
                    (
                        repo_policy::qualification_scope::FILE_ENV,
                        &inventory.display().to_string(),
                    ),
                    ("RIPR_DOCS_PROTECTED_MAIN", &base),
                    ("RIPR_DOCS_EVENT_BASE", &base),
                    ("RIPR_DOCS_EVENT_HEAD", &head),
                ],
                &[],
                std::time::Duration::from_secs(120),
                "precommit docs cohort contract-test control",
            );
            match fs::remove_file(&inventory) {
                Ok(()) | Err(_) => {}
            }
            let output = output?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            require(
                !output.timed_out
                    && output.status.is_some_and(|status| status.success())
                    && stdout.contains(OBSERVED),
                format!(
                    "policy={policy}: child failed\n{stdout}\n{}",
                    String::from_utf8_lossy(&output.stderr)
                ),
            )?;
        }
        Ok(())
    }

    /// #19956: under an exported bless or prune switch the two tests rewrite
    /// files and pass, so the step refuses to run and names the variable.
    /// The switch is read from the environment, so the composition runs in a
    /// child of this test binary.
    #[test]
    fn ripr_contract_tests_refuse_to_run_under_a_bless_or_prune_switch() -> Result<(), String> {
        const CHILD_ROOT: &str = "RIPR_TEST_CONTRACT_WRITE_SWITCH_ROOT";
        const OBSERVED: &str = "contract-test write switch refusal observed";
        const NAME: &str = "ripr_contract_tests_refuse_to_run_under_a_bless_or_prune_switch";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = PathBuf::from(root);
            let switch = ripr_contract_tests_write_switch(|name| std::env::var_os(name))
                .ok_or("the child has no write switch set")?;
            let mut cargo_tests = 0_usize;
            let result = run_composition_in(
                root.clone(),
                false,
                None,
                &mut |_, _| Ok(()),
                &mut |program, args| {
                    if is_cargo(program, args, "test") {
                        cargo_tests += 1;
                    }
                    if program == "cargo" {
                        // Stand in for Cargo without compiling the fixture.
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            );
            let message = result.err().ok_or("the run passed under a write switch")?;
            require(
                cargo_tests == 0
                    && message.contains(&format!("Unset {switch} and run cargo xtask precommit")),
                format!("{switch}: cargo test calls {cargo_tests}, message {message}"),
            )?;
            let report = fs::read_to_string(root.join(REPORT_JSON))
                .map_err(|error| format!("read report: {error}"))?;
            require(
                report.contains(RIPR_CONTRACT_TESTS_NOT_RUN),
                format!("{switch}: the report does not list the tests as unrun: {report}"),
            )?;
            require(
                report.contains("\"status\": \"incomplete_evidence\"")
                    || report.contains("\"status\":\"incomplete_evidence\""),
                format!("{switch}: report status: {report}"),
            )?;
            println!("{OBSERVED}");
            return Ok(());
        }
        require(
            ripr_contract_tests_write_switch(|_| None).is_none()
                // The prune switch rewrites only under `1`; the bless switch
                // under any value, including an empty one.
                && ripr_contract_tests_write_switch(|name| {
                    (name == "RIPR_PRUNE_REFUSAL_BASELINE").then(|| "0".into())
                })
                .is_none()
                && ripr_contract_tests_write_switch(|name| {
                    (name == "RIPR_PRUNE_REFUSAL_BASELINE").then(|| "1".into())
                }) == Some("RIPR_PRUNE_REFUSAL_BASELINE")
                && ripr_contract_tests_write_switch(|name| {
                    (name == "RIPR_BLESS_CLI_REFERENCE").then(Default::default)
                }) == Some("RIPR_BLESS_CLI_REFERENCE"),
            "write switch detection".to_string(),
        )?;
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        for switch in RIPR_CONTRACT_TEST_WRITE_SWITCHES {
            let fixture = ripr_contract_fixture()?;
            fixture.write("crates/ripr/src/lib.rs", "pub fn f_changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let other = RIPR_CONTRACT_TEST_WRITE_SWITCHES
                .iter()
                .copied()
                .filter(|name| name != switch)
                .chain([repo_policy::qualification_scope::FILE_ENV])
                .collect::<Vec<_>>();
            let output = crate::run::capture_bytes_in_dir_with_timeout(
                &executable,
                &[NAME, "--nocapture"].map(str::to_string),
                Path::new("."),
                &[
                    (CHILD_ROOT, &root.display().to_string()),
                    // The value each test acts on: any for bless, `1` for prune.
                    (
                        switch,
                        if *switch == "RIPR_PRUNE_REFUSAL_BASELINE" {
                            "1"
                        } else {
                            "0"
                        },
                    ),
                ],
                &other,
                std::time::Duration::from_secs(120),
                "precommit contract-test write switch control",
            )?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            require(
                !output.timed_out
                    && output.status.is_some_and(|status| status.success())
                    && stdout.contains(OBSERVED),
                format!(
                    "{switch}: child failed\n{stdout}\n{}",
                    String::from_utf8_lossy(&output.stderr)
                ),
            )?;
        }
        Ok(())
    }

    /// RIPR-SPEC-0280 Rule 9 (#14201): a package the local change set cannot
    /// reach is handed to the policy leg as unreached and disclosed; nothing
    /// is unreached for an incomplete change set, a workspace-wide control
    /// file, a `policy/` path, a widened plan or an unknown package graph.
    #[test]
    fn unreached_packages_are_computed_only_for_a_bounded_local_change_set() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        fixture.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
        fixture.write("crates/b/src/lib.rs", "pub fn b() {}\n")?;
        for name in ["a", "b"] {
            fixture.write(
                &format!("crates/{name}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\n"),
            )?;
        }
        let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
        let roots = ["a", "b"].map(|name| PackageRoot {
            name: name.to_string(),
            relative_root: format!("crates/{name}"),
            dependencies: Vec::new(),
            proc_macro: false,
        });
        let unreached = |change_set: &ChangeSet, roots: &[PackageRoot]| {
            unreached_coverage_packages(
                &root,
                None,
                change_set,
                &build_impact_plan(change_set, roots),
                roots,
            )
        };
        let a_only = single_path_change_set("crates/a/src/lib.rs", None, true);
        require(
            unreached(&a_only, &roots) == ["b"],
            "a change inside `a` leaves `b` unreached",
        )?;
        require(
            unreached(
                &single_path_change_set("crates/a/src/lib.rs", Some("crates/b/src/old.rs"), true),
                &roots,
            )
            .is_empty(),
            "the old path of a rename reaches its package",
        )?;
        // `macros.inc` is compiled by no package, so only the changed-file
        // guard sees it; the package scan sees `macros.rs`.
        fixture.write(
            "crates/a/macros.inc",
            "#[macro_export]\nmacro_rules! spliced { () => {} }\n",
        )?;
        fixture.write(
            "crates/a/macros.rs",
            "#[macro_export]\nmacro_rules! cases { () => {} }\n",
        )?;
        for (label, change_set) in [
            (
                "incomplete",
                single_path_change_set("crates/a/src/lib.rs", None, false),
            ),
            ("lockfile", single_path_change_set("Cargo.lock", None, true)),
            (
                "member manifest",
                single_path_change_set("crates/a/Cargo.toml", None, true),
            ),
            (
                "exported macro",
                single_path_change_set("crates/a/macros.rs", None, true),
            ),
            (
                "spliced non-Rust file",
                single_path_change_set("crates/a/macros.inc", None, true),
            ),
            (
                "deleted Rust file",
                single_path_change_set("crates/a/src/gone.rs", None, true),
            ),
            (
                "policy",
                single_path_change_set("policy/non-rust-allowlist.toml", None, true),
            ),
            (
                "unknown owner",
                single_path_change_set("scratch/outside_any_package.rs", None, true),
            ),
        ] {
            let observed = unreached(&change_set, &roots);
            require(
                observed.is_empty(),
                format!("{label}: expected nothing unreached, got {observed:?}"),
            )?;
        }
        require(
            unreached(&a_only, &[]).is_empty(),
            "an unknown package graph leaves nothing unreached",
        )?;
        fs::remove_file(fixture.path.join("crates/a/macros.rs"))
            .map_err(|error| error.to_string())?;
        // A macro removed since the merge base still counts.
        fixture.write(
            "crates/a/src/removed.rs",
            "#[macro_export]\nmacro_rules! gone { () => {} }\n",
        )?;
        fixture.git(&["add", "-A"])?;
        fixture.git(&["commit", "-q", "-m", "base"])?;
        let base = fixture.git_text(&["rev-parse", "HEAD"])?;
        fixture.write("crates/a/src/removed.rs", "pub fn kept() {}\n")?;
        let removed = single_path_change_set("crates/a/src/removed.rs", None, true);
        let with_base = |base: Option<&str>| {
            unreached_coverage_packages(
                &root,
                base,
                &removed,
                &build_impact_plan(&removed, &roots),
                &roots,
            )
        };
        require(
            with_base(None) == ["b"] && with_base(Some(base.trim())).is_empty(),
            "a macro removed since the merge base leaves nothing unreached",
        )?;
        let mut many = single_path_change_set("crates/a/src/lib.rs", None, true);
        let template = many.changes[0].clone();
        for index in 0..512 {
            let mut change = template.clone();
            change.path = format!("crates/a/data/generated_{index}.txt");
            many.changes.push(change);
        }
        require(
            unreached(&many, &roots).is_empty(),
            "a change set over the path cap leaves nothing unreached",
        )?;
        let mut with_proc_macro = roots.to_vec();
        with_proc_macro[0].proc_macro = true;
        require(
            unreached(&a_only, &with_proc_macro).is_empty(),
            "a workspace procedural-macro package leaves nothing unreached",
        )?;
        let disclosure = coverage_packages_unreached_disclosure(&["b".to_string()]);
        require(
            disclosure.contains("selectors of b:") && disclosure.contains("Hosted qualification"),
            format!("disclosure does not name the package: {disclosure}"),
        )
    }

    /// The composition hands an unreached package to the policy leg and
    /// lists it under `skipped`; a change reaching every package does neither.
    #[test]
    fn composition_passes_unreached_packages_to_policy_and_discloses_them() -> Result<(), String> {
        for (changed, expected) in [
            (
                "crates/a/src/lib.rs",
                CoverageEnumeration::EnumerateReachedPackages {
                    unreached: vec!["b".to_string()],
                },
            ),
            (
                "crates/b/src/lib.rs",
                CoverageEnumeration::EnumerateReachedPackages {
                    unreached: vec!["a".to_string()],
                },
            ),
        ] {
            let fixture = TestRepo::new()?;
            fixture.write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
            )?;
            for name in ["a", "b"] {
                fixture.write(
                    &format!("crates/{name}/Cargo.toml"),
                    &format!(
                        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                    ),
                )?;
                fixture.write(&format!("crates/{name}/src/lib.rs"), "pub fn f() {}\n")?;
            }
            fixture.git(&["add", "."])?;
            fixture.git(&["commit", "-q", "-m", "base"])?;
            fixture.write(changed, "pub fn changed() {}\n")?;
            let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
            let mut observed = Vec::new();
            run_composition_in(
                root,
                false,
                None,
                &mut |_, coverage| {
                    observed.push(coverage);
                    Ok(())
                },
                &mut |program, args| {
                    if program == "cargo" && args.first().map(String::as_str) == Some("clippy") {
                        return run_status("git", &["--version".to_string()]);
                    }
                    run_status(program, args)
                },
            )?;
            require(
                observed == [expected.clone()],
                format!("{changed}: policy received {observed:?}, expected {expected:?}"),
            )?;
            let report: serde_json::Value = serde_json::from_slice(
                &fs::read(fixture.path.join(REPORT_JSON)).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            let disclosed = report
                .get("skipped")
                .and_then(serde_json::Value::as_array)
                .ok_or("skipped obligations missing")?
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|item| item.contains("covered_by selectors of"));
            require(
                disclosed,
                format!("{changed}: unreached packages not disclosed: {report}"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn merge_base_falls_back_to_local_main_and_fails_closed_without_one() -> Result<(), String> {
        {
            let fixture = TestRepo::new()?;
            fixture.write("tracked.txt", "base\n")?;
            fixture.git(&["add", "tracked.txt"])?;
            fixture.git(&["commit", "-m", "base"])?;
            let (base_ref, base_sha) =
                resolve_merge_base(&fixture.path).map_err(|error| error.message)?;
            require(base_ref == "main", "local main fallback was not selected")?;
            require(is_sha(&base_sha), "local main fallback was not a SHA")?;
        }

        // Each fixture holds the process-wide read guard. Drop the first one
        // before creating the second so a queued cwd writer cannot block this
        // test's next read acquisition.
        let empty = TestRepo::new()?;
        let error = resolve_merge_base(&empty.path)
            .err()
            .ok_or_else(|| "merge-base unexpectedly succeeded without a base".to_string())?;
        require(
            matches!(error.kind, PrecommitFailureKind::IncompleteEvidence),
            "missing merge base was not incomplete evidence",
        )?;
        require(
            error.message.contains("origin/main")
                && error.message.contains("`main`")
                && error.message.contains("Clippy did not run")
                && error.message.contains(MERGE_BASE_RECOVERY_FETCH),
            format!(
                "missing merge base message was not actionable: {}",
                error.message
            ),
        )
    }

    #[test]
    fn merge_base_unavailable_message_retains_git_detail_and_names_recovery() -> Result<(), String>
    {
        let detail = "origin/main: unavailable or incomplete (resolve merge base: fatal: bad ref)";
        let message = merge_base_unavailable_message(detail);
        require(message.contains(detail), "git detail was dropped")?;
        require(
            message.contains("shares Git history with HEAD")
                && message.contains("policy checks and Clippy did not run")
                && message.contains(MERGE_BASE_RECOVERY_FETCH)
                && message.contains("precommit does not run fetch"),
            format!("message missing guidance: {message}"),
        )
    }

    #[test]
    fn resolve_merge_base_missing_local_base_refs_is_actionable() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        fixture.write("tracked.txt", "one\n")?;
        fixture.git(&["add", "tracked.txt"])?;
        fixture.git(&["commit", "-m", "seed"])?;
        fixture.git(&["checkout", "--orphan", "work"])?;
        fixture.write("work.txt", "two\n")?;
        fixture.git(&["add", "work.txt"])?;
        fixture.git(&["commit", "-m", "work"])?;
        fixture.git(&["update-ref", "-d", "refs/heads/main"])?;

        let error = resolve_merge_base(&fixture.path)
            .err()
            .ok_or("expected merge-base failure without main or origin/main")?;
        require(
            matches!(error.kind, PrecommitFailureKind::IncompleteEvidence),
            "missing refs were not incomplete evidence",
        )?;
        require(
            error.message.contains("origin/main")
                && error.message.contains(MERGE_BASE_RECOVERY_FETCH),
            format!("missing-ref message was not actionable: {}", error.message),
        )
    }

    #[test]
    fn resolve_merge_base_unrelated_histories_is_actionable() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        fixture.write("local.txt", "local\n")?;
        fixture.git(&["add", "local.txt"])?;
        fixture.git(&["commit", "-m", "local"])?;

        let remote = TestRepo::new()?;
        remote.write("remote.txt", "remote\n")?;
        remote.git(&["add", "remote.txt"])?;
        remote.git(&["commit", "-m", "remote"])?;
        let remote_root = remote.path.display().to_string();

        fixture.git(&["remote", "add", "origin", &remote_root])?;
        fixture.git(&["fetch", "origin", "main:refs/remotes/origin/main"])?;
        fixture.git(&["update-ref", "-d", "refs/heads/main"])?;

        let error = resolve_merge_base(&fixture.path)
            .err()
            .ok_or("expected merge-base failure for unrelated histories")?;
        require(
            matches!(error.kind, PrecommitFailureKind::IncompleteEvidence),
            "unrelated histories were not incomplete evidence",
        )?;
        require(
            error
                .message
                .contains("no accepted merge base was available")
                && error.message.contains("origin/main")
                && error.message.contains("Clippy did not run"),
            format!(
                "unrelated-history message was not actionable: {}",
                error.message
            ),
        )
    }

    #[test]
    fn workspace_metadata_maps_dependency_ids_to_reverse_dependents() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        fixture.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
        )?;
        fixture.write(
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        fixture.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
        fixture.write(
            "crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\na = { path = \"../a\" }\n",
        )?;
        fixture.write("crates/b/src/lib.rs", "pub fn b() { a::a(); }\n")?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-m", "workspace"])?;

        let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
        let roots = load_package_roots(&root).map_err(|error| error.message)?;
        let changes = ChangeSet {
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "crates/a/Cargo.toml".to_string(),
                old_path: None,
                origins: vec!["unstaged".to_string()],
            }],
            complete: true,
            limitations: Vec::new(),
        };
        let plan = build_impact_plan(&changes, &roots);
        require(
            plan.impacted_packages == vec!["a".to_string(), "b".to_string()],
            "metadata dependency IDs did not widen to reverse dependents",
        )
    }

    #[test]
    fn process_runner_distinguishes_launch_and_exit_failures() -> Result<(), String> {
        let missing = run_process_status("ripr-precommit-command-that-does-not-exist", &[])
            .err()
            .ok_or_else(|| "missing process unexpectedly launched".to_string())?;
        require(
            matches!(missing.kind, ProcessErrorKind::Launch),
            "missing process was not a launch failure",
        )?;

        #[cfg(windows)]
        let (program, args) = (
            "cmd",
            vec!["/C".to_string(), "exit".to_string(), "7".to_string()],
        );
        #[cfg(not(windows))]
        let (program, args) = ("sh", vec!["-c".to_string(), "exit 7".to_string()]);
        let exited = run_process_status(program, &args)
            .err()
            .ok_or_else(|| "failing process unexpectedly succeeded".to_string())?;
        require(
            matches!(exited.kind, ProcessErrorKind::Exit),
            "non-zero process was not an exit failure",
        )
    }

    #[test]
    fn failed_report_replaces_prior_pass_and_binds_markdown_digest() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        let mut pass = sample_report("pass");
        write_report(&fixture.path, &pass)?;
        let first: serde_json::Value = serde_json::from_slice(
            &fs::read(fixture.path.join(REPORT_JSON)).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        require(
            first["status"] == "pass",
            "initial report was not published",
        )?;

        pass.status = "incomplete_evidence".to_string();
        pass.failure_kind = Some(PrecommitFailureKind::IncompleteEvidence);
        pass.limitations.push("missing accepted base".to_string());
        write_report(&fixture.path, &pass)?;
        let json = fs::read_to_string(fixture.path.join(REPORT_JSON))
            .map_err(|error| error.to_string())?;
        let second: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        require(
            second["status"] == "incomplete_evidence",
            "failed run did not replace the prior pass",
        )?;
        let digest = second["report_digest"]
            .as_str()
            .ok_or_else(|| "report digest missing".to_string())?;
        let markdown = fs::read_to_string(fixture.path.join(REPORT_MARKDOWN))
            .map_err(|error| error.to_string())?;
        require(
            markdown.contains(digest),
            "Markdown was not derived from the canonical report",
        )?;
        let temporary_count = fs::read_dir(fixture.path.join("target/ripr/reports"))
            .map_err(|error| error.to_string())?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .count();
        require(
            temporary_count == 0,
            "report publication left a temporary file",
        )
    }

    #[test]
    fn real_git_fixture_discovers_all_git_change_layers_and_ignored() -> Result<(), String> {
        let fixture = TestRepo::new()?;
        fixture.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
        fixture.write("crates/b/src/lib.rs", "pub fn b() {}\n")?;
        fixture.write("crates/a/src/rename.rs", "pub fn rename() {}\n")?;
        fixture.write("deleted.txt", "delete me\n")?;
        fixture.write(".gitignore", "ignored.txt\n")?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-m", "base"])?;
        let base = fixture.git_text(&["rev-parse", "HEAD"])?;
        fixture.write("committed.txt", "committed\n")?;
        fixture.git(&["add", "committed.txt"])?;
        fixture.git(&["commit", "-m", "committed branch change"])?;
        fixture.write("crates/a/src/lib.rs", "pub fn a_staged() {}\n")?;
        fixture.git(&["add", "crates/a/src/lib.rs"])?;
        fixture.write("crates/a/src/lib.rs", "pub fn a_staged_and_unstaged() {}\n")?;
        fixture.write("crates/b/src/lib.rs", "pub fn b_unstaged() {}\n")?;
        fixture.git(&["mv", "crates/a/src/rename.rs", "crates/b/src/renamed.rs"])?;
        fixture.git(&["rm", "deleted.txt"])?;
        fixture.write("untracked.txt", "untracked\n")?;
        fixture.write("ignored.txt", "ignored\n")?;
        let changes = discover_change_set(&fixture.path, &base).map_err(|error| error.message)?;
        require(changes.complete, "fixture was incomplete")?;
        let paths = changes.paths();
        require(
            paths.iter().any(|path| path == "crates/a/src/lib.rs"),
            "rename old path absent",
        )?;
        require(
            paths.iter().any(|path| path == "crates/b/src/renamed.rs"),
            "rename new path absent",
        )?;
        require(
            paths.iter().any(|path| path == "untracked.txt"),
            "untracked path absent",
        )?;
        require(
            paths.iter().any(|path| path == "committed.txt"),
            "committed branch-only path absent",
        )?;
        require(
            paths.iter().any(|path| path == "deleted.txt"),
            "deleted path absent",
        )?;
        require(
            !paths.iter().any(|path| path == "ignored.txt"),
            "ignored path included",
        )?;
        require(
            paths.iter().any(|path| path == "crates/b/src/lib.rs"),
            "unstaged path absent",
        )?;
        let rename = changes
            .changes
            .iter()
            .find(|change| change.kind == "renamed")
            .ok_or_else(|| "rename record absent".to_string())?;
        require(
            rename.old_path.as_deref() == Some("crates/a/src/rename.rs")
                && rename.path == "crates/b/src/renamed.rs",
            "cross-package rename identity was not retained",
        )?;
        let staged_and_unstaged = changes
            .changes
            .iter()
            .find(|change| change.path == "crates/a/src/lib.rs")
            .ok_or_else(|| "layered path record absent".to_string())?;
        require(
            staged_and_unstaged.origins == vec!["staged".to_string(), "unstaged".to_string()],
            "duplicate staged and unstaged path was not merged deterministically",
        )
    }

    struct TestRepo {
        path: PathBuf,
        // Fixture tests launch cargo/git without an explicit current
        // directory. Keep the process cwd stable while those commands run;
        // a concurrent cwd-writing test can otherwise delete the inherited
        // directory between spawn and cargo metadata initialization.
        _cwd_guard: crate::CwdReadGuard<'static>,
    }

    impl TestRepo {
        fn new() -> Result<Self, String> {
            let cwd_guard = crate::acquire_test_cwd_read_guard();
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos();
            let sequence = NEXT_TEST_REPO_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "ripr-precommit-fixture-{}-{nonce}-{sequence}",
                std::process::id(),
            ));
            fs::create_dir_all(&path).map_err(|error| format!("create fixture: {error}"))?;
            let fixture = Self {
                path,
                _cwd_guard: cwd_guard,
            };
            fixture.git(&["init", "-q", "--initial-branch=main"])?;
            fixture.git(&["config", "user.email", "fixture@example.invalid"])?;
            fixture.git(&["config", "user.name", "fixture"])?;
            Ok(fixture)
        }

        fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("create fixture parent: {error}"))?;
            }
            fs::write(path, contents).map_err(|error| format!("write fixture: {error}"))
        }

        fn git(&self, args: &[&str]) -> Result<(), String> {
            let mut owned = vec!["-C".to_string(), self.path.display().to_string()];
            owned.extend(args.iter().map(|arg| (*arg).to_string()));
            run_process_status("git", &owned)
                .map_err(|error| format!("git fixture failed: {}", error.message))
        }

        fn git_text(&self, args: &[&str]) -> Result<String, String> {
            let mut owned = vec!["-C".to_string(), self.path.display().to_string()];
            owned.extend(args.iter().map(|arg| (*arg).to_string()));
            let bytes = capture_process_output("git", &owned, &[])
                .map_err(|error| format!("git fixture failed: {}", error.message))?;
            Ok(String::from_utf8_lossy(&bytes).trim().to_string())
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            match fs::remove_dir_all(&self.path) {
                Ok(()) | Err(_) => {}
            }
        }
    }

    /// Fixture for driving the real composition end to end (#8939): a one-crate
    /// workspace on `main` with an unstaged Rust change, so the change set,
    /// package roots and impact plan are real and only the policy gate and the
    /// diff/Clippy runner are injected.
    fn composition_fixture() -> Result<TestRepo, String> {
        let fixture = TestRepo::new()?;
        fixture.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
        )?;
        fixture.write(
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        fixture.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
        fixture.git(&["add", "."])?;
        fixture.git(&["commit", "-q", "-m", "base"])?;
        fixture.write("crates/a/src/lib.rs", "pub fn a_changed() {}\n")?;
        Ok(fixture)
    }

    type Driven = (Result<(), String>, Vec<String>, serde_json::Value);

    /// Runs the composition with the given policy outcome. Returns the result,
    /// the runner calls and the published report.
    fn drive_composition(
        fixture: &TestRepo,
        policy_result: Result<(), String>,
    ) -> Result<Driven, String> {
        drive_composition_with_mode(fixture, policy_result, false)
    }

    fn drive_composition_with_mode(
        fixture: &TestRepo,
        policy_result: Result<(), String>,
        ci_policy: bool,
    ) -> Result<Driven, String> {
        let mut calls = Vec::new();
        // Temp dirs may sit behind a symlink (macOS /var -> /private/var) and
        // package roots are canonicalized before prefix stripping.
        let root = fs::canonicalize(&fixture.path).map_err(|error| error.to_string())?;
        let result = run_composition_in(
            root,
            ci_policy,
            None,
            &mut |observed_mode, _coverage| {
                require(observed_mode == ci_policy, "policy received the wrong mode")?;
                policy_result.clone()
            },
            &mut |program, args| {
                calls.push(format!("{program} {}", args.join(" ")));
                if program == "cargo" {
                    // Stand in for Clippy without compiling the fixture.
                    return run_status("git", &["--version".to_string()]);
                }
                run_status(program, args)
            },
        );
        let report_path = if ci_policy {
            "target/ripr/reports/ci-policy.json"
        } else {
            REPORT_JSON
        };
        let report = serde_json::from_slice(
            &fs::read(fixture.path.join(report_path)).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        Ok((result, calls, report))
    }

    #[test]
    fn composition_discloses_external_formatting_only_for_ci_policy() -> Result<(), String> {
        for ci_policy in [false, true] {
            let fixture = composition_fixture()?;
            let (result, calls, report) = drive_composition_with_mode(&fixture, Ok(()), ci_policy)?;
            result?;
            let expected_composition = if ci_policy {
                "ci_policy"
            } else {
                "local_precommit"
            };
            require(
                report
                    .get("composition")
                    .and_then(serde_json::Value::as_str)
                    == Some(expected_composition),
                format!("wrong composition identity: {report}"),
            )?;
            let skipped = report
                .get("skipped")
                .and_then(serde_json::Value::as_array)
                .ok_or("skipped obligations missing")?;
            for obligation in [
                "formatting is outside ci-policy; CI must run its explicit cargo fmt --check obligation",
                "local selected Clippy is outside ci-policy; CI must run its explicit cargo clippy --workspace --all-targets -- -D warnings obligation",
            ] {
                require(
                    skipped.iter().any(|item| item.as_str() == Some(obligation)) == ci_policy,
                    format!("wrong external obligation for {expected_composition}: {skipped:?}"),
                )?;
            }
            require(
                calls.iter().any(|call| call.starts_with("cargo clippy")) != ci_policy,
                format!("wrong selected Clippy execution for {expected_composition}: {calls:?}"),
            )?;
        }
        Ok(())
    }

    #[test]
    fn composition_with_deferred_instrument_failure_is_infrastructure_after_remaining_stages()
    -> Result<(), String> {
        let fixture = composition_fixture()?;
        let instrument = "policy.toml:1 test-valued `covered_by` enumeration did not finish (instrument timeout, not an unresolved pointer)".to_string();
        let deferred = crate::finish_precommit_policy(Some(instrument.clone()), Ok(()), false);
        let (result, calls, report) = drive_composition(&fixture, deferred)?;
        let error = match &result {
            Err(error) if error.starts_with(crate::PRECOMMIT_INSTRUMENT_PREFIX) => error,
            other => {
                return Err(format!(
                    "deferred instrument failure did not fail the run: {other:?}"
                ));
            }
        };
        require(
            report["status"] == "infrastructure_failure"
                && report["failure_kind"] == "infrastructure",
            format!("report was not infrastructure: {report}"),
        )?;
        let diff_checks = calls.iter().filter(|call| call.contains(" diff ")).count();
        require(
            diff_checks == 3,
            format!("diff checks did not all run: {calls:?}"),
        )?;
        require(
            calls
                .iter()
                .any(|call| call.starts_with("cargo clippy") && call.contains("-p a ")),
            format!("selected Clippy did not run: {calls:?}"),
        )?;
        let commands = report["commands"].as_array().ok_or("commands missing")?;
        require(
            commands.iter().any(|entry| {
                entry["command"]
                    .as_str()
                    .is_some_and(|command| command.contains("clippy"))
                    && entry["outcome"] == "pass"
            }),
            format!("Clippy pass not recorded: {commands:?}"),
        )?;
        let limitations = report["limitations"]
            .as_array()
            .ok_or("limitations missing")?;
        require(
            limitations.iter().any(|item| item == error.as_str()),
            "instrument failure was not retained in the report",
        )
    }

    #[test]
    fn composition_with_real_policy_failure_and_instrument_failure_is_not_infrastructure()
    -> Result<(), String> {
        let fixture = composition_fixture()?;
        let instrument = "policy.toml:1 enumeration did not finish".to_string();
        let both = crate::finish_precommit_policy(
            Some(instrument.clone()),
            Err("check-spec-format failed".to_string()),
            false,
        );
        let (result, calls, report) = drive_composition(&fixture, both)?;
        require(
            matches!(&result, Err(error)
                if !error.starts_with(crate::PRECOMMIT_INSTRUMENT_PREFIX)
                    && error.contains("check-spec-format failed")
                    && error.contains(&instrument)),
            format!("combined failure was misreported: {result:?}"),
        )?;
        require(
            report["status"] == "source_or_policy_failure"
                && report["failure_kind"] == "source_or_policy",
            format!("real policy failure was classified as infrastructure: {report}"),
        )?;
        require(
            !calls.iter().any(|call| call.starts_with("cargo clippy")),
            format!("later stages ran after a real policy failure: {calls:?}"),
        )
    }

    #[test]
    fn metadata_args_request_workspace_only_packages() {
        let args = cargo_metadata_args(Path::new("repo"));
        assert!(args.iter().any(|arg| arg == "--no-deps"), "{args:?}");
    }

    /// #8233: full and workspace-only metadata must project to identical
    /// package roots and impact plans on a workspace exercising renamed,
    /// inherited, dev, build, and target-specific dependencies.
    #[test]
    fn workspace_only_metadata_projects_identical_roots_and_plan() -> Result<(), String> {
        let sequence = NEXT_TEST_REPO_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap_or_else(|_| std::env::temp_dir())
            .join(format!(
                "ripr-precommit-8233-{}-{sequence}",
                std::process::id()
            ));
        // A path crate OUTSIDE the workspace root and not in `members`:
        // `cargo metadata --no-deps` omits it, full metadata includes it as
        // a non-member package; both must project the same member roots.
        let outside = root.with_file_name(format!(
            "ripr-precommit-8233-outside-{}-{sequence}",
            std::process::id()
        ));
        let write = |rel: &str, body: &str| -> Result<(), String> {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().ok_or("fixture parent")?)
                .map_err(|error| error.to_string())?;
            fs::write(path, body).map_err(|error| error.to_string())
        };
        let result = (|| -> Result<(), String> {
            write(
                "Cargo.toml",
                "[workspace]\nmembers = [\"base\", \"mid\", \"app\", \"unrelated\"]\nresolver = \"2\"\n[workspace.dependencies]\nbase = { path = \"base\" }\n",
            )?;
            write(
                "base/Cargo.toml",
                "[package]\nname = \"base\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            write("base/src/lib.rs", "pub fn base() {}\n")?;
            // mid renames base; app inherits base from the workspace,
            // depends on mid normally, base as dev/build/target deps.
            write(
                "mid/Cargo.toml",
                "[package]\nname = \"mid\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nrenamed_base = { package = \"base\", path = \"../base\" }\n",
            )?;
            write("mid/src/lib.rs", "pub fn mid() {}\n")?;
            write(
                "app/Cargo.toml",
                &"[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nmid = { path = \"../mid\" }\nbase.workspace = true\n[dev-dependencies]\nbase = { path = \"../base\" }\n[build-dependencies]\nbase = { path = \"../base\" }\n[target.'cfg(windows)'.dependencies]\nbase = { path = \"../base\" }\n[dependencies.outside]\npath = \"{outside}\"\n"
                    .replace(
                        "{outside}",
                        // Cargo cannot read a verbatim `\\?\` path from a manifest;
                        // only the rendered text drops it, so `root` stays canonical
                        // for the metadata projection's `strip_prefix` (#9660).
                        &outside
                            .display()
                            .to_string()
                            .trim_start_matches(r"\\?\")
                            .replace('\\', "/"),
                    ),
            )?;
            write("app/src/lib.rs", "pub fn app() {}\n")?;
            write("app/build.rs", "fn main() {}\n")?;
            write(
                "unrelated/Cargo.toml",
                "[package]\nname = \"unrelated\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            write("unrelated/src/lib.rs", "pub fn unrelated() {}\n")?;
            fs::create_dir_all(outside.join("src")).map_err(|error| error.to_string())?;
            fs::write(
                outside.join("Cargo.toml"),
                "[package]\nname = \"outside\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .map_err(|error| error.to_string())?;
            fs::write(outside.join("src/lib.rs"), "pub fn outside() {}\n")
                .map_err(|error| error.to_string())?;

            let metadata = |extra: &[&str]| -> Result<CargoMetadata, String> {
                let mut args: Vec<String> = vec![
                    "metadata".to_string(),
                    "--format-version".to_string(),
                    "1".to_string(),
                ];
                args.extend(extra.iter().map(ToString::to_string));
                args.push("--manifest-path".to_string());
                let manifest = root.join("Cargo.toml").display().to_string();
                args.push(manifest);
                let bytes = capture_process_output("cargo", &args, &[])
                    .map_err(|error| format!("cargo metadata failed: {}", error.message))?;
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())
            };
            let full = package_roots_from_metadata(metadata(&[])?, &root)
                .map_err(|error| error.message)?;
            let workspace_only = package_roots_from_metadata(metadata(&["--no-deps"])?, &root)
                .map_err(|error| error.message)?;
            let project = |roots: &[PackageRoot]| {
                roots
                    .iter()
                    .map(|root| {
                        let mut deps = root.dependencies.clone();
                        deps.sort();
                        (
                            root.name.clone(),
                            root.relative_root.clone(),
                            deps,
                            root.proc_macro,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            require(
                project(&full) == project(&workspace_only),
                "workspace-only metadata changed the package roots",
            )?;
            require(full.len() == 4, "expected four nonempty workspace roots")?;
            require(
                !full
                    .iter()
                    .chain(&workspace_only)
                    .any(|r| r.name == "outside"),
                "non-member path dependency must not be a package root",
            )?;
            let app = full
                .iter()
                .find(|root| root.name == "app")
                .ok_or("app root missing")?;
            require(
                app.dependencies.iter().any(|dep| dep == "mid")
                    && app.dependencies.iter().any(|dep| dep == "base")
                    && app.dependencies.iter().any(|dep| dep == "outside"),
                format!("app edges missing: {:?}", app.dependencies),
            )?;
            let change = ChangeSet {
                complete: true,
                changes: vec![ChangedPath {
                    kind: "modified".to_string(),
                    path: "base/src/lib.rs".to_string(),
                    old_path: None,
                    origins: vec!["test".to_string()],
                }],
                ..ChangeSet::empty()
            };
            let plan = build_impact_plan(&change, &workspace_only);
            require(
                plan.impacted_packages.iter().any(|name| name == "base")
                    && plan.impacted_packages.iter().any(|name| name == "mid")
                    && plan.impacted_packages.iter().any(|name| name == "app")
                    && !plan
                        .impacted_packages
                        .iter()
                        .any(|name| name == "unrelated"),
                format!("reverse closure changed: {:?}", plan.impacted_packages),
            )?;
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
        result
    }

    /// Negative control (#8233): a member id absent from `packages` (or no
    /// members) yields no roots, and the planner reports an explicit
    /// skipped reason (pinned behaviour, unchanged by `--no-deps`) rather than
    /// fabricating impacted packages.
    #[test]
    fn missing_or_empty_members_yield_no_roots_and_explicit_skip() -> Result<(), String> {
        let change = ChangeSet {
            complete: true,
            changes: vec![ChangedPath {
                kind: "modified".to_string(),
                path: "base/src/lib.rs".to_string(),
                old_path: None,
                origins: vec!["test".to_string()],
            }],
            ..ChangeSet::empty()
        };
        for members in [r#"["ghost 0.1.0 (path+file:///nowhere)"]"#, "[]"] {
            let metadata: CargoMetadata = serde_json::from_str(&format!(
                r#"{{"packages":[],"workspace_members":{members}}}"#
            ))
            .map_err(|error| error.to_string())?;
            let roots = package_roots_from_metadata(metadata, Path::new("/repo"))
                .map_err(|error| error.message)?;
            require(roots.is_empty(), format!("expected no roots: {roots:?}"))?;
            let plan = build_impact_plan(&change, &roots);
            require(
                plan.impacted_packages.is_empty()
                    && !plan.workspace_clippy
                    && plan.skipped_reason.is_some(),
                format!("empty roots must yield an explicit skip: {plan:?}"),
            )?;
        }
        Ok(())
    }
}
