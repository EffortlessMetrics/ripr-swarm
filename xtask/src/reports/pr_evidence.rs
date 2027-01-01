use super::pr_causal_delta::{CanonicalDeltaSide, write_canonical_delta};
use super::write_parented_file;
use crate::run::{
    capture_output_with_timeout, capture_process_output, run_output_owned,
    run_output_owned_with_timeout, tool_build_timeout,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

const DEFAULT_ROOT: &str = ".";
const DEFAULT_BASE: &str = "origin/main";
const DEFAULT_HEAD: &str = "HEAD";
const PR_EVIDENCE_JSON: &str = "target/ripr/pr/repo-exposure.json";
const PR_EVIDENCE_MD: &str = "target/ripr/pr/repo-exposure.md";
const PR_CHECK_JSON: &str = "target/ripr/pr/check.json";
const PR_DIFF: &str = "target/ripr/pr/pr.diff";
const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 120;
const PR_EVIDENCE_TIMEOUT_ENV: &str = "RIPR_PR_EVIDENCE_TIMEOUT_SECS";
const DIFF_SCOPE_OVERSIZED_GUARD: &str = "diff_scope_oversized:";
const ANALYSIS_TIMEOUT_GUARD: &str = "analysis_timeout:";
const CHILD_DIAGNOSTIC_MAX_CHARS: usize = 2048;
const CHILD_DIAGNOSTIC_MAX_LINES: usize = 12;
const TOOL_ERROR_MAX_CHARS: usize = 4096;
const TOOL_ERROR_MAX_LINES: usize = 24;
const TRUNCATED_MARKER: &str = "… [truncated]";

#[derive(Clone, Debug, Eq, PartialEq)]
struct PrEvidenceOptions {
    root: String,
    base: String,
    head: String,
    check: bool,
}

impl Default for PrEvidenceOptions {
    fn default() -> Self {
        Self {
            root: DEFAULT_ROOT.to_string(),
            base: DEFAULT_BASE.to_string(),
            head: DEFAULT_HEAD.to_string(),
            check: false,
        }
    }
}

pub(crate) fn ripr_pr(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let options = parse_options(args)?;
    let repo = repo_root()?;
    if options.check {
        check_pr_evidence(&repo, &options)
    } else {
        write_pr_evidence(&repo, &options)
    }
}

fn parse_options(args: &[String]) -> Result<PrEvidenceOptions, String> {
    let mut options = PrEvidenceOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                options.root = non_empty_arg(args, i, "--root")?.to_string();
            }
            "--base" => {
                i += 1;
                options.base = non_empty_arg(args, i, "--base")?.to_string();
            }
            "--head" => {
                i += 1;
                options.head = non_empty_arg(args, i, "--head")?.to_string();
            }
            "--check" => options.check = true,
            other => return Err(format!("unknown ripr-pr argument {other:?}")),
        }
        i += 1;
    }
    Ok(options)
}

fn non_empty_arg<'a>(args: &'a [String], index: usize, flag: &str) -> Result<&'a str, String> {
    let Some(value) = args.get(index) else {
        return Err(format!("missing value for {flag}"));
    };
    if value.trim().is_empty() {
        return Err(format!("ripr-pr {flag} requires a non-empty value"));
    }
    Ok(value)
}

fn print_help() {
    println!("usage: cargo xtask ripr-pr [--base <rev>] [--head <rev>] [--root <path>] [--check]");
}

pub(super) fn timed_phase<T>(
    phase: &str,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let start = Instant::now();
    let result = action();
    eprintln!(
        "{}",
        phase_observation(phase, start.elapsed(), result.is_ok())
    );
    result
}

pub(super) fn phase_observation(phase: &str, elapsed: Duration, success: bool) -> Value {
    json!({"pr_evidence_phase": phase, "elapsed_ms": elapsed.as_millis(),
        "outcome": if success { "success" } else { "error" }})
}

// Relay only the analyzer's existing opt-in telemetry. Ordinary stderr remains
// captured under the existing success/error contract; telemetry cannot spill
// arbitrarily many or arbitrarily long child lines into hosted logs.
pub(super) fn relay_analysis_trace(stderr: &str) {
    for line in retained_analysis_trace(stderr) {
        eprintln!("{line}");
    }
}

const RESOURCE_COST_TRACE_PREFIX: &str = "ripr_resource_cost_receipt ";

/// The trace families the relay forwards to hosted logs.
fn is_relayed_trace_line(line: &str) -> bool {
    line.starts_with("ripr_repo_exposure_latency ") || line.starts_with(RESOURCE_COST_TRACE_PREFIX)
}

/// Every line the analyzer's trace switch adds to stderr. The relay forwards
/// only some of them; none belongs in a child failure reason.
fn is_analyzer_trace_line(line: &str) -> bool {
    is_relayed_trace_line(line)
        || line.starts_with("ripr_work_counts ")
        || line.starts_with("ripr_private_memory ")
        || line
            .split_once(' ')
            .is_some_and(|(kind, _)| kind.starts_with("ripr_") && kind.ends_with("_receipt"))
}

/// Child stderr without analyzer trace lines, so a bounded failure reason
/// keeps the error instead of the telemetry written ahead of it.
pub(super) fn without_analyzer_trace(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|line| !is_analyzer_trace_line(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn retained_analysis_trace(stderr: &str) -> Vec<String> {
    const MAX_TRACE_LINES: usize = 256;
    let mut retained = Vec::new();
    let mut omitted = 0;
    // The analyzer writes its resource receipt last, so the latest one past
    // the cap is still kept.
    let mut late_resource_cost = None;
    for line in stderr.lines().filter(|line| is_relayed_trace_line(line)) {
        if retained.len() < MAX_TRACE_LINES {
            retained.push(bounded_text(line, 4096, 1));
            continue;
        }
        omitted += 1;
        if line.starts_with(RESOURCE_COST_TRACE_PREFIX) {
            late_resource_cost = Some(line);
        }
    }
    if let Some(line) = late_resource_cost {
        retained.push(bounded_text(line, 4096, 1));
        omitted -= 1;
    }
    if omitted > 0 {
        retained.push(json!({"pr_evidence_analysis_trace_omitted_lines": omitted}).to_string());
    }
    retained
}

fn write_pr_evidence(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    write_pr_evidence_with_runner(repo, options, run_ripr_check)
}

fn reject_error_packet(repo: &Path) -> Result<(), String> {
    let packet_path = repo.join(PR_EVIDENCE_JSON);
    let packet_text = fs::read_to_string(&packet_path)
        .map_err(|err| format!("read generated {PR_EVIDENCE_JSON}: {err}"))?;
    let packet: Value = serde_json::from_str(&packet_text)
        .map_err(|err| format!("generated {PR_EVIDENCE_JSON} is not valid JSON: {err}"))?;
    if let Some(error) = ripr::reject_pr_evidence_error_packet(&packet) {
        return Err(error);
    }
    Ok(())
}

fn resolve_ripr_binary(repo: &Path) -> Result<String, String> {
    match env::var("RIPR_BIN") {
        Ok(binary) => {
            if binary.trim().is_empty() {
                return Err("RIPR_BIN is set but empty".to_string());
            }
            Ok(binary)
        }
        Err(_) => {
            let build_args = [
                "build".to_string(),
                "--manifest-path".to_string(),
                repo.join("Cargo.toml").display().to_string(),
                "-p".to_string(),
                "ripr".to_string(),
                "--quiet".to_string(),
            ];
            run_output_owned_with_timeout(
                "cargo",
                &build_args,
                tool_build_timeout()?,
                "cargo build of the ripr binary for PR evidence",
            )?;
            Ok(built_ripr_binary_path(repo)?.display().to_string())
        }
    }
}

fn write_pr_evidence_with_runner(
    repo: &Path,
    options: &PrEvidenceOptions,
    run_check: impl FnOnce(
        &Path,
        &PrEvidenceOptions,
        Result<&str, &str>,
        &[(&str, &str)],
    ) -> Result<String, String>,
) -> Result<(), String> {
    write_pr_evidence_with_preparer(repo, options, resolve_ripr_binary, run_check)
}

fn write_pr_evidence_with_preparer(
    repo: &Path,
    options: &PrEvidenceOptions,
    mut prepare: impl FnMut(&Path) -> Result<String, String>,
    run_check: impl FnOnce(
        &Path,
        &PrEvidenceOptions,
        Result<&str, &str>,
        &[(&str, &str)],
    ) -> Result<String, String>,
) -> Result<(), String> {
    remove_stale_check_artifact(repo)?;
    // Pin both revisions before any inventory or snapshot (#18061): the
    // canonical delta records these commits, so every stage must compare
    // them, not whatever a spelling names by the time it runs.
    let pinned = PrEvidenceOptions {
        base: verify_revision(repo, &options.base)?,
        head: verify_revision(repo, &options.head)?,
        ..options.clone()
    };
    let changed_files = changed_files(repo, &pinned)?;
    write_diff(repo, &pinned)?;
    let default_cache = default_pr_cache_dir(
        repo,
        &options.root,
        env::var("RIPR_CACHE_DIR").ok().as_deref(),
    );
    let child_env = default_cache
        .as_deref()
        .map(|path| vec![("RIPR_CACHE_DIR", path)])
        .unwrap_or_default();
    let binary = timed_phase("binary_build_or_select", || prepare(repo));
    eprintln!(
        "{}",
        json!({"pr_evidence_subject": {"base": options.base, "head": options.head},
        "binary": binary.as_ref().ok(), "binary_source": if env::var("RIPR_BIN").is_ok() { "RIPR_BIN" } else { "cargo_build" }})
    );
    write_canonical_delta(
        repo,
        CanonicalDeltaSide::new(&options.base, &pinned.base),
        CanonicalDeltaSide::new(&options.head, &pinned.head),
        &changed_files,
        &options.root,
        binary.as_deref().map_err(String::as_str),
        &child_env,
    )?;
    // Share successful preparation, but preserve the scoped stage's independent
    // opportunity after a failed canonical preparation. Its snapshots stay unavailable.
    let binary = binary.or_else(|_| timed_phase("scoped_binary_build_or_select", || prepare(repo)));
    let result = match timed_phase("scoped_check", || {
        run_check(
            repo,
            options,
            binary.as_deref().map_err(String::as_str),
            &child_env,
        )
    }) {
        Ok(check_json) => {
            match timed_phase("packet_write_and_validate", || {
                write_pr_evidence_packet(repo, options, &changed_files, &check_json)
            }) {
                Ok(()) => Ok(()),
                Err(err) => timed_phase("error_packet_write_and_validate", || {
                    write_pr_evidence_error_packet(
                        repo,
                        options,
                        &changed_files,
                        &format!(
                            "RIPR check output could not be converted into PR evidence: {err}"
                        ),
                    )
                }),
            }
        }
        Err(err) => timed_phase("error_packet_write_and_validate", || {
            write_pr_evidence_error_packet(repo, options, &changed_files, &err)
        }),
    };
    result?;
    reject_error_packet(repo)
}

#[cfg(test)]
fn write_pr_evidence_from_check_json(
    repo: &Path,
    options: &PrEvidenceOptions,
    check_json: &str,
) -> Result<(), String> {
    verify_revision(repo, &options.base)?;
    verify_revision(repo, &options.head)?;

    let changed_files = changed_files(repo, options)?;
    write_diff(repo, options)?;
    write_pr_evidence_packet(repo, options, &changed_files, check_json)
}

fn write_pr_evidence_packet(
    repo: &Path,
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check_json: &str,
) -> Result<(), String> {
    let check_value: Value = serde_json::from_str(check_json)
        .map_err(|err| format!("ripr check output was not valid JSON: {err}"))?;
    let packet = pr_evidence_packet(options, changed_files, &check_value);
    let json_text = serde_json::to_string_pretty(&packet)
        .map_err(|err| format!("serialize PR evidence packet: {err}"))?;
    let markdown = render_pr_evidence_markdown(&packet);
    let check_json_text = serde_json::to_string_pretty(&check_value)
        .map_err(|err| format!("serialize canonical check output: {err}"))?;

    write_parented_file(
        &repo.join(PR_CHECK_JSON),
        PR_CHECK_JSON,
        format!("{check_json_text}\n"),
    )?;

    write_parented_file(
        &repo.join(PR_EVIDENCE_JSON),
        PR_EVIDENCE_JSON,
        format!("{json_text}\n"),
    )?;
    write_parented_file(&repo.join(PR_EVIDENCE_MD), PR_EVIDENCE_MD, markdown)?;

    let violations = validate_packet_value(&packet, options, changed_files.len(), true);
    if !violations.is_empty() {
        return Err(format!(
            "generated PR evidence failed contract validation:\n{}",
            violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    println!("Wrote {PR_EVIDENCE_JSON}");
    println!("Wrote {PR_EVIDENCE_MD}");
    Ok(())
}

fn remove_stale_check_artifact(repo: &Path) -> Result<(), String> {
    match fs::remove_file(repo.join(PR_CHECK_JSON)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("remove stale {PR_CHECK_JSON} failed: {error}")),
    }
}

fn write_pr_evidence_error_packet(
    repo: &Path,
    options: &PrEvidenceOptions,
    changed_files: &[String],
    error: &str,
) -> Result<(), String> {
    let packet = pr_evidence_error_packet(options, changed_files, error);
    let json_text = serde_json::to_string_pretty(&packet)
        .map_err(|err| format!("serialize PR evidence error packet: {err}"))?;
    let markdown = render_pr_evidence_markdown(&packet);

    write_parented_file(
        &repo.join(PR_EVIDENCE_JSON),
        PR_EVIDENCE_JSON,
        format!("{json_text}\n"),
    )?;
    write_parented_file(&repo.join(PR_EVIDENCE_MD), PR_EVIDENCE_MD, markdown)?;

    let violations = validate_packet_value(&packet, options, changed_files.len(), true);
    if !violations.is_empty() {
        return Err(format!(
            "generated PR evidence error packet failed contract validation:\n{}",
            violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    println!("Wrote {PR_EVIDENCE_JSON}");
    println!("Wrote {PR_EVIDENCE_MD}");
    Ok(())
}

fn check_pr_evidence(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    verify_revision(repo, &options.base)?;
    verify_revision(repo, &options.head)?;
    let changed_files = changed_files(repo, options)?;
    let json_path = repo.join(PR_EVIDENCE_JSON);
    let markdown_path = repo.join(PR_EVIDENCE_MD);
    let text = fs::read_to_string(&json_path)
        .map_err(|err| format!("missing or unreadable {PR_EVIDENCE_JSON}: {err}"))?;
    let packet: Value = serde_json::from_str(&text)
        .map_err(|err| format!("{PR_EVIDENCE_JSON} is not valid JSON: {err}"))?;
    if let Some(error) = ripr::reject_pr_evidence_error_packet(&packet) {
        return Err(error);
    }
    let violations = validate_packet_value(
        &packet,
        options,
        changed_files.len(),
        markdown_path.exists(),
    );
    if violations.is_empty() {
        println!("PR evidence contract ok: {PR_EVIDENCE_JSON}");
        return Ok(());
    }

    Err(format!(
        "PR evidence contract violations:\n{}",
        violations
            .iter()
            .map(|violation| format!("- {violation}"))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

/// Resolve `rev` to the commit it names now, so later stages cannot drift.
fn verify_revision(repo: &Path, rev: &str) -> Result<String, String> {
    let commit = format!("{rev}^{{commit}}");
    run_git_output(repo, &["rev-parse", "--verify", commit.as_str()])
        .map(|stdout| stdout.trim().to_string())
        .map_err(|err| format!("bad base/head revision {rev:?}: {err}"))
}

fn changed_files(repo: &Path, options: &PrEvidenceOptions) -> Result<Vec<String>, String> {
    // Raw NUL-delimited inventory (#4004, #4006): `-z` output is never
    // C-quoted, so exotic names survive byte-exact; parsing rules come from
    // the shared authority below, not from line splitting here. The
    // `--diff-filter=ACMR` scope is the retained packet contract.
    let range = format!("{}...{}", options.base, options.head);
    let git_args = vec![
        "-C".to_string(),
        repo.display().to_string(),
        "diff".to_string(),
        "--name-only".to_string(),
        "-z".to_string(),
        "--diff-filter=ACMR".to_string(),
        range,
    ];
    let output = capture_process_output("git", &git_args, &[])
        .map_err(|error| format!("git diff --name-only -z inventory: {}", error.message))?;
    decode_changed_files(&output)
}

/// Decode raw `--name-only -z` bytes through the shared NUL path-record
/// authority (#4006). Strict: non-UTF-8, empty, or truncated records fail
/// loudly instead of collapsing through lossy conversion.
fn decode_changed_files(output: &[u8]) -> Result<Vec<String>, String> {
    ripr::analysis::parse_git_path_records(output)
        .map_err(|err| format!("PR evidence changed-file inventory: {err}"))
        .and_then(|paths| {
            paths
                .iter()
                .map(|path| {
                    path.to_str().map(str::to_string).ok_or_else(|| {
                        format!(
                            "PR evidence changed-file inventory: decoded path {} is not valid UTF-8",
                            path.display()
                        )
                    })
                })
                .collect()
        })
}

fn write_diff(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    let out = repo.join(PR_DIFF);
    // Route the packet diff through the shared pinned Git assembly (#3930,
    // #4004): ambient textconv, color, external-diff, and context config must
    // not change what the packet analyzes. The assembly pins `-c
    // core.quotePath=true`, `--no-ext-diff`, `--no-textconv`, `--no-color`,
    // `--src-prefix=a/`, `--dst-prefix=b/`, `--binary`, and three-context
    // presentation.
    let diff = ripr::analysis::load_pr_evidence_diff_range(repo, &options.base, &options.head)?;
    write_parented_file(&out, PR_DIFF, diff)
}

fn run_ripr_check(
    repo: &Path,
    options: &PrEvidenceOptions,
    binary: Result<&str, &str>,
    child_env: &[(&str, &str)],
) -> Result<String, String> {
    let diff_path = repo.join(PR_DIFF);
    let diff_arg = diff_path.display().to_string();
    let root_arg = command_root_arg(repo, &options.root);
    let timeout = Duration::from_secs(pr_evidence_timeout_secs()?);
    let ripr_args = ripr_check_command_args(root_arg, options.base.clone(), diff_arg);
    // The caller's preparer owns binary resolution: a failed resolution must
    // reach the evidence packet, not a silent env rebuild.
    let binary = binary.map_err(str::to_string)?;
    run_ripr_check_binary_with_env(binary, ripr_args, options, timeout, child_env)
}

fn ripr_check_command_args(root: String, base: String, diff: String) -> Vec<String> {
    vec![
        "check".to_string(),
        "--root".to_string(),
        root,
        "--base".to_string(),
        base,
        "--diff".to_string(),
        diff,
        "--format".to_string(),
        "json".to_string(),
        // Do not pass the wrapper's timeout to `ripr check`: an explicit CLI
        // timeout suppresses RIPR_CHECK_TIMEOUT, whose earlier deadline must
        // emit its typed refusal before the wrapper kills the process (#14564).
    ]
}

// The production path resolves through the preparer and `_with_env`; this
// plain wrapper stays for direct controlled-binary test invocations.
#[cfg(test)]
fn run_ripr_check_binary(
    binary: &str,
    ripr_args: Vec<String>,
    options: &PrEvidenceOptions,
    timeout: Duration,
) -> Result<String, String> {
    run_ripr_check_binary_with_env(binary, ripr_args, options, timeout, &[])
}

fn run_ripr_check_binary_with_env(
    binary: &str,
    ripr_args: Vec<String>,
    options: &PrEvidenceOptions,
    timeout: Duration,
    child_env: &[(&str, &str)],
) -> Result<String, String> {
    let output = capture_output_with_timeout(
        binary,
        &ripr_args,
        child_env,
        timeout,
        "ripr check for PR evidence",
    )?;
    relay_analysis_trace(&output.stderr);
    if output.timed_out {
        let (shell, label) = native_retry_shell();
        return Err(format!(
            "ripr check for PR evidence timed out after {} seconds; retry command ({label}): {}",
            timeout.as_secs(),
            pr_evidence_retry_command(options, shell)
        ));
    }
    if output.status.is_some_and(|status| status.success()) {
        Ok(output.stdout)
    } else {
        Err(format_ripr_check_child_failure(
            output.status,
            &output.stdout,
            &output.stderr,
        ))
    }
}

fn format_ripr_check_child_failure(
    status: Option<ExitStatus>,
    stdout: &str,
    stderr: &str,
) -> String {
    let status = describe_native_status(status);
    let child = actionable_child_reason(stdout, stderr);
    if child.is_empty() {
        format!("ripr check for PR evidence failed ({status})")
    } else {
        format!("ripr check for PR evidence failed ({status})\n{child}")
    }
}

fn describe_native_status(status: Option<ExitStatus>) -> String {
    let Some(status) = status else {
        return "native status: unknown".to_string();
    };
    if let Some(code) = status.code() {
        return format!("native status: exit {code}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("native status: signal {signal}");
        }
    }
    "native status: unknown".to_string()
}

fn actionable_child_reason(stdout: &str, stderr: &str) -> String {
    let stderr = without_analyzer_trace(stderr);
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        return bounded_text(
            &prefer_named_guard(stderr),
            CHILD_DIAGNOSTIC_MAX_CHARS,
            CHILD_DIAGNOSTIC_MAX_LINES,
        );
    }
    let stdout = stdout.trim();
    if stdout.is_empty() || looks_like_json_payload(stdout) {
        return String::new();
    }
    bounded_text(
        &prefer_named_guard(stdout),
        CHILD_DIAGNOSTIC_MAX_CHARS,
        CHILD_DIAGNOSTIC_MAX_LINES,
    )
}

fn looks_like_json_payload(text: &str) -> bool {
    matches!(text.trim_start().as_bytes().first(), Some(b'{' | b'['))
}

fn prefer_named_guard(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if let Some(index) = lines.iter().position(|line| is_named_guard_line(line)) {
        lines[index..].join("\n")
    } else {
        text.to_string()
    }
}

fn is_named_guard_line(line: &str) -> bool {
    let trimmed = line.trim();
    let without_reporter = trimmed.strip_prefix("ripr: ").unwrap_or(trimmed);
    without_reporter.starts_with(DIFF_SCOPE_OVERSIZED_GUARD)
        || without_reporter.starts_with(ANALYSIS_TIMEOUT_GUARD)
}

fn bounded_text(text: &str, max_chars: usize, max_lines: usize) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut lines = Vec::new();
    let mut truncated = false;
    for (index, line) in trimmed.lines().enumerate() {
        if index >= max_lines {
            truncated = true;
            break;
        }
        lines.push(line);
    }
    let mut joined = lines.join("\n");
    if joined.chars().count() > max_chars {
        truncated = true;
        joined = joined.chars().take(max_chars).collect();
        joined = joined.trim_end().to_string();
    }
    if truncated {
        if joined.is_empty() {
            TRUNCATED_MARKER.to_string()
        } else {
            format!("{joined}{TRUNCATED_MARKER}")
        }
    } else {
        joined
    }
}

fn bounded_tool_error_message(error: &str) -> String {
    let trimmed = error.trim();
    if trimmed.is_empty() {
        return "RIPR PR evidence generation did not complete.".to_string();
    }
    let bounded = bounded_text(trimmed, TOOL_ERROR_MAX_CHARS, TOOL_ERROR_MAX_LINES);
    if bounded.is_empty() {
        "RIPR PR evidence generation did not complete.".to_string()
    } else {
        bounded
    }
}

fn pr_evidence_timeout_secs() -> Result<u64, String> {
    match env::var(PR_EVIDENCE_TIMEOUT_ENV) {
        Ok(value) => parse_positive_timeout_secs(PR_EVIDENCE_TIMEOUT_ENV, &value),
        Err(_) => Ok(DEFAULT_TOOL_TIMEOUT_SECS),
    }
}

fn parse_positive_timeout_secs(name: &str, value: &str) -> Result<u64, String> {
    let parsed = value
        .trim()
        .parse::<u64>()
        .map_err(|err| format!("{name} must be a positive integer: {err}"))?;
    if parsed > 0 {
        Ok(parsed)
    } else {
        Err(format!("{name} must be a positive integer"))
    }
}

#[derive(Clone, Copy)]
enum RetryShell {
    Bash,
    PowerShell,
}

fn native_retry_shell() -> (RetryShell, &'static str) {
    if cfg!(windows) {
        (RetryShell::PowerShell, "PowerShell")
    } else {
        (RetryShell::Bash, "Bash")
    }
}

fn pr_evidence_retry_command(options: &PrEvidenceOptions, shell: RetryShell) -> String {
    let quote = |value: &str| match shell {
        RetryShell::Bash => bash_retry_arg(value),
        RetryShell::PowerShell => powershell_retry_arg(value),
    };
    format!(
        "cargo xtask ripr-pr --base {} --head {} --root {}",
        quote(&options.base),
        quote(&options.head),
        quote(&options.root)
    )
}

// Match the product command renderer's safe bare set; Bash otherwise needs
// close-escape-reopen, while PowerShell doubles quotes inside a literal.
fn retry_arg_is_plain(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
}

fn bash_retry_arg(value: &str) -> String {
    if retry_arg_is_plain(value) {
        value.to_string()
    } else if value.contains('\n') || value.contains('\r') {
        // `first_line` retains only one physical warning line in the packet.
        // ANSI-C quoting keeps valid Unix roots with newlines copyable while
        // still making backslashes and apostrophes literal Bash data.
        let mut escaped = String::new();
        for ch in value.chars() {
            match ch {
                '\\' => escaped.push_str("\\\\"),
                '\'' => escaped.push_str("\\'"),
                '\n' => escaped.push_str("\\n"),
                '\r' => escaped.push_str("\\r"),
                _ => escaped.push(ch),
            }
        }
        format!("$'{escaped}'")
    } else {
        format!("'{}'", value.replace('\'', r"'\''"))
    }
}

fn powershell_retry_arg(value: &str) -> String {
    if retry_arg_is_plain(value) {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "''"))
    }
}

fn ripr_exe_name() -> &'static str {
    if cfg!(windows) { "ripr.exe" } else { "ripr" }
}

fn built_ripr_binary_path(repo: &Path) -> Result<PathBuf, String> {
    let cwd = env::current_dir().map_err(|err| format!("resolve current directory: {err}"))?;
    Ok(built_ripr_binary_path_from_target_dir(
        repo,
        &cwd,
        env::var_os("CARGO_TARGET_DIR").as_deref(),
    ))
}

fn built_ripr_binary_path_from_target_dir(
    repo: &Path,
    cwd: &Path,
    target_dir: Option<&OsStr>,
) -> PathBuf {
    cargo_target_dir(repo, cwd, target_dir)
        .join("debug")
        .join(ripr_exe_name())
}

fn cargo_target_dir(repo: &Path, cwd: &Path, target_dir: Option<&OsStr>) -> PathBuf {
    match target_dir {
        Some(value) if !value.is_empty() => target_dir_from_value(repo, cwd, &PathBuf::from(value)),
        _ => repo.join("target"),
    }
}

fn target_dir_from_value(repo: &Path, cwd: &Path, value: &Path) -> PathBuf {
    if value.is_absolute() {
        value.to_path_buf()
    } else if cwd.is_absolute() {
        cwd.join(value)
    } else {
        repo.join(value)
    }
}

// Match the analyzer's effective override semantics. Preserve any nonempty operator
// value in the inherited environment, including relative paths interpreted at cwd.
// Default children share the invoking analysis root, outside disposable snapshots.
fn default_pr_cache_dir(repo: &Path, root: &str, configured: Option<&str>) -> Option<String> {
    if configured.is_some_and(|value| !value.trim().is_empty()) {
        return None;
    }
    Some(
        Path::new(&command_root_arg(repo, root))
            .join("target/ripr/cache")
            .display()
            .to_string(),
    )
}

fn command_root_arg(repo: &Path, root: &str) -> String {
    let root_path = Path::new(root);
    if root_path.is_absolute() {
        return root.to_string();
    }
    repo.join(root_path).display().to_string()
}

fn run_git_output(repo: &Path, args: &[&str]) -> Result<String, String> {
    let mut git_args = vec!["-C".to_string(), repo.display().to_string()];
    git_args.extend(args.iter().map(|arg| (*arg).to_string()));
    run_output_owned("git", &git_args)
}

const CHANGED_FILES_RECIPE: &str = "sha256 over decoded UTF-8 paths sorted bytewise and deduplicated, each followed by one NUL byte";

/// Digest of the changed-path set: sorted, deduplicated, NUL-terminated.
/// Matches the path-inventory recipe; never an LF-joined digest.
fn changed_files_sha256(paths: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<&[u8]> = paths.iter().map(|path| path.as_bytes()).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut hasher = Sha256::new();
    for path in sorted {
        hasher.update(path);
        hasher.update([0u8]);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}")
}

fn valid_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn pr_evidence_packet(
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check_value: &Value,
) -> Value {
    let check_summary = check_value.get("summary").and_then(Value::as_object);
    let weakly_exposed = count_field(check_summary, "weakly_exposed");
    let reachable_unrevealed = count_field(check_summary, "reachable_unrevealed");
    let no_static_path = count_field(check_summary, "no_static_path");
    let severe_gaps = weakly_exposed + reachable_unrevealed + no_static_path;
    let ripr_severe_gap = severe_gaps > 0;
    let mut warnings = Vec::new();
    if check_summary.is_none() {
        warnings.push(json!({
            "kind": "invalid_json",
            "message": "RIPR check output did not include a summary object.",
            "path": null
        }));
    }

    let routing_reason = if ripr_severe_gap {
        json!("ripr severe gap")
    } else {
        Value::Null
    };
    let targeted_mutation_route = targeted_mutation_route(check_value, ripr_severe_gap);

    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "pr_evidence",
        "scope": "diff",
        "status": if warnings.is_empty() { "advisory" } else { "incomplete" },
        "root": options.root.as_str(),
        "base": options.base.as_str(),
        "head": options.head.as_str(),
        "summary": {
            "changed_files": changed_files.len(),
            "changed_files_sha256": changed_files_sha256(changed_files),
            "changed_files_recipe": CHANGED_FILES_RECIPE,
            "comments": 0,
            "summary_only": 0,
            "suppressed": 0,
            "weakly_exposed": weakly_exposed,
            "reachable_unrevealed": reachable_unrevealed,
            "no_static_path": no_static_path,
            "severe_gaps": severe_gaps,
            "requires_targeted_mutation": ripr_severe_gap,
            "ripr_severe_gap": ripr_severe_gap,
            "routing_reason": routing_reason,
            "targeted_mutation_route": targeted_mutation_route
        },
        "artifacts": [
            {
                "label": "PR evidence JSON",
                "path": PR_EVIDENCE_JSON,
                "kind": "json",
                "scope": "diff",
                "available": true,
                "required": true
            },
            {
                "label": "PR evidence Markdown",
                "path": PR_EVIDENCE_MD,
                "kind": "markdown",
                "scope": "diff",
                "available": true
            },
            {
                "label": "Analyzed PR diff",
                "path": PR_DIFF,
                "kind": "other",
                "scope": "diff",
                "available": true
            }
        ],
        "warnings": warnings,
        "advisory_limits": [
            "RIPR evidence is static and advisory by default.",
            "This packet does not post review comments or execute mutation.",
            "Public badge state must not be derived from this diff-scoped packet."
        ]
    })
}

fn pr_evidence_error_packet(
    options: &PrEvidenceOptions,
    changed_files: &[String],
    error: &str,
) -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "pr_evidence",
        "scope": "diff",
        "status": "error",
        "root": options.root.as_str(),
        "base": options.base.as_str(),
        "head": options.head.as_str(),
        "summary": {
            "changed_files": changed_files.len(),
            "changed_files_sha256": changed_files_sha256(changed_files),
            "changed_files_recipe": CHANGED_FILES_RECIPE,
            "comments": 0,
            "summary_only": 0,
            "suppressed": 0,
            "weakly_exposed": 0,
            "reachable_unrevealed": 0,
            "no_static_path": 0,
            "severe_gaps": 0,
            "requires_targeted_mutation": false,
            "ripr_severe_gap": false,
            "routing_reason": null,
            "targeted_mutation_route": {
                "status": "not_required",
                "candidates": [],
                "limitations": []
            }
        },
        "artifacts": [
            {
                "label": "PR evidence JSON",
                "path": PR_EVIDENCE_JSON,
                "kind": "json",
                "scope": "diff",
                "available": true,
                "required": true
            },
            {
                "label": "PR evidence Markdown",
                "path": PR_EVIDENCE_MD,
                "kind": "markdown",
                "scope": "diff",
                "available": true
            },
            {
                "label": "Analyzed PR diff",
                "path": PR_DIFF,
                "kind": "other",
                "scope": "diff",
                "available": true
            }
        ],
        "warnings": [
            {
                "kind": "tool_error",
                "message": bounded_tool_error_message(error),
                "path": null
            }
        ],
        "advisory_limits": [
            "RIPR evidence is static and advisory by default.",
            "This packet does not post review comments or execute mutation.",
            "Public badge state must not be derived from this diff-scoped packet.",
            "PR evidence generation did not complete, so this packet must not be treated as proof of no gaps."
        ]
    })
}

/// Mirrors `targeted_mutation_route` in `crates/ripr/src/app/pr_evidence.rs`
/// so the compatibility shim emits the same schema-required route the
/// `ripr pr-evidence` producer emits. Candidates derive only from
/// producer-owned probe facts on findings whose `source_currentness` is
/// `candidate_current` — a current head obligation, never base-side evidence.
/// Inputs that cannot yield a safe candidate produce honest limitations,
/// never invented candidates.
fn targeted_mutation_route(check_value: &Value, required: bool) -> Value {
    let mut candidates = Vec::new();
    let mut limitations = Vec::new();
    let mut seen = BTreeSet::new();
    for finding in check_value
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(classification) = finding.get("classification").and_then(Value::as_str) else {
            continue;
        };
        // Candidate-actionable eligibility (#3281): mutation candidates are
        // current obligations; base-side evidence never names a head target.
        if finding.get("source_currentness").and_then(Value::as_str) != Some("candidate_current") {
            continue;
        }
        if !matches!(
            classification,
            "weakly_exposed" | "reachable_unrevealed" | "no_static_path"
        ) {
            continue;
        }
        let Some(probe) = finding.get("probe").and_then(Value::as_object) else {
            limitations.push(json!({
                "kind": "no_safe_candidate",
                "message": "finding has no producer-owned probe facts from which to derive a safe mutation candidate"
            }));
            continue;
        };
        let family = probe
            .get("family")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let file = probe.get("file").and_then(Value::as_str);
        let line = probe.get("line").and_then(Value::as_u64);
        let expression = probe.get("expression").and_then(Value::as_str);
        let Some((from, to)) = (family == "predicate")
            .then(|| expression.and_then(predicate_operator_flip))
            .flatten()
        else {
            limitations.push(json!({
                "kind": "no_safe_candidate",
                "family": family,
                "message": format!("no safe concrete mutation candidate could be derived for {family} producer evidence")
            }));
            continue;
        };
        let Some(file) = file.filter(|file| !file.trim().is_empty()) else {
            limitations.push(json!({
                "kind": "no_safe_candidate",
                "family": family,
                "message": "predicate mutation candidate has no producer-owned source file"
            }));
            continue;
        };
        let Some(line) = line else {
            limitations.push(json!({
                "kind": "no_safe_candidate",
                "family": family,
                "message": "predicate mutation candidate has no unambiguous source line"
            }));
            continue;
        };
        let key = format!("{file}:{line}:{from}:{to}");
        if !seen.insert(key) {
            continue;
        }
        candidates.push(json!({
            "file": file,
            "line": line,
            "kind": "predicate_operator_flip",
            "from": from,
            "to": to,
            "command": format!("cargo mutants --file \"{}\"", file.replace('"', "\\\"")),
            "expected_observation": format!("the focused boundary test should observe the predicate change {from} -> {to}")
        }));
    }
    let status = if !required {
        "not_required"
    } else if candidates.is_empty() {
        "static_limitation"
    } else {
        "candidate"
    };
    json!({
        "status": status,
        "candidates": candidates,
        "limitations": limitations
    })
}

fn predicate_operator_flip(expression: &str) -> Option<(&'static str, &'static str)> {
    [
        (">=", ">"),
        ("<=", "<"),
        ("==", "!="),
        ("!=", "=="),
        (">", ">="),
        ("<", "<="),
    ]
    .into_iter()
    .find_map(|(from, to)| expression.contains(from).then_some((from, to)))
}

fn count_field(summary: Option<&Map<String, Value>>, key: &str) -> usize {
    summary
        .and_then(|summary| summary.get(key))
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0)
}

fn validate_packet_value(
    packet: &Value,
    options: &PrEvidenceOptions,
    expected_changed_files: usize,
    markdown_exists: bool,
) -> Vec<String> {
    let mut violations = Vec::new();
    expect_string(packet, "schema_version", "0.1", &mut violations);
    expect_string(packet, "tool", "ripr", &mut violations);
    expect_string(packet, "kind", "pr_evidence", &mut violations);
    expect_string(packet, "scope", "diff", &mut violations);
    expect_string(packet, "root", options.root.as_str(), &mut violations);
    expect_string(packet, "base", options.base.as_str(), &mut violations);
    expect_string(packet, "head", options.head.as_str(), &mut violations);

    match packet.get("status").and_then(Value::as_str) {
        Some("advisory" | "incomplete" | "error") => {}
        Some(other) => violations.push(format!("status {other:?} is not contract-valid")),
        None => violations.push("status is missing or not a string".to_string()),
    }

    let summary = packet.get("summary").and_then(Value::as_object);
    let Some(summary) = summary else {
        violations.push("summary is missing or not an object".to_string());
        return violations;
    };
    for key in [
        "comments",
        "summary_only",
        "suppressed",
        "weakly_exposed",
        "reachable_unrevealed",
        "no_static_path",
        "severe_gaps",
    ] {
        if !summary.get(key).is_some_and(Value::is_u64) {
            violations.push(format!(
                "summary.{key} is missing or not a non-negative integer"
            ));
        }
    }
    match summary.get("changed_files").and_then(Value::as_u64) {
        Some(value) if value == expected_changed_files as u64 => {}
        Some(value) => violations.push(format!(
            "summary.changed_files is {value}, expected {expected_changed_files}"
        )),
        None => violations
            .push("summary.changed_files is missing or not a non-negative integer".to_string()),
    }
    match summary.get("changed_files_sha256") {
        None => {}
        Some(Value::String(digest)) if valid_sha256_digest(digest) => {}
        Some(_) => violations.push(
            "summary.changed_files_sha256 is not a `sha256:<64 lowercase hex>` string".to_string(),
        ),
    }
    match summary.get("changed_files_recipe") {
        None => {}
        Some(Value::String(recipe)) if !recipe.is_empty() => {}
        Some(_) => {
            violations.push("summary.changed_files_recipe is not a non-empty string".to_string())
        }
    }
    for key in ["requires_targeted_mutation", "ripr_severe_gap"] {
        if !summary.get(key).is_some_and(Value::is_boolean) {
            violations.push(format!("summary.{key} is missing or not a boolean"));
        }
    }
    if !(summary.get("routing_reason").is_some_and(Value::is_string)
        || summary.get("routing_reason").is_some_and(Value::is_null))
    {
        violations.push("summary.routing_reason is missing or not string/null".to_string());
    }
    validate_targeted_mutation_route(summary, &mut violations);

    validate_artifacts(packet, &mut violations);
    if !markdown_exists {
        violations.push(format!("{PR_EVIDENCE_MD} is missing"));
    }
    if !packet.get("warnings").is_some_and(Value::is_array) {
        violations.push("warnings is missing or not an array".to_string());
    }
    match packet.get("advisory_limits").and_then(Value::as_array) {
        Some(limits) if !limits.is_empty() => {}
        Some(_) => violations.push("advisory_limits is empty".to_string()),
        None => violations.push("advisory_limits is missing or not an array".to_string()),
    }
    violations
}

/// Presence and eligibility check for the schema-required
/// `summary.targeted_mutation_route`. The app producer
/// (`crates/ripr/src/app/pr_evidence.rs`) pairs `status: "not_required"`
/// with `requires_targeted_mutation: false` and never derives candidates
/// from base-side evidence, so a packet whose route disagrees with the
/// eligibility rule is producer drift, not a softer state.
fn validate_targeted_mutation_route(summary: &Map<String, Value>, violations: &mut Vec<String>) {
    let Some(route) = summary
        .get("targeted_mutation_route")
        .and_then(Value::as_object)
    else {
        violations.push("summary.targeted_mutation_route is missing or not an object".to_string());
        return;
    };
    let status = route.get("status").and_then(Value::as_str);
    match status {
        Some("not_required" | "candidate" | "static_limitation") => {}
        Some(other) => violations.push(format!(
            "summary.targeted_mutation_route.status {other:?} is not contract-valid"
        )),
        None => violations
            .push("summary.targeted_mutation_route.status is missing or not a string".to_string()),
    }
    for key in ["candidates", "limitations"] {
        if !route.get(key).is_some_and(Value::is_array) {
            violations.push(format!(
                "summary.targeted_mutation_route.{key} is missing or not an array"
            ));
        }
    }
    let required = summary
        .get("requires_targeted_mutation")
        .is_some_and(|value| value == &Value::Bool(true));
    if let Some(status) = status
        && (status == "not_required") == required
    {
        violations.push(format!(
            "summary.targeted_mutation_route.status {status:?} disagrees with \
             summary.requires_targeted_mutation {required}"
        ));
    }
}

fn expect_string(packet: &Value, key: &str, expected: &str, violations: &mut Vec<String>) {
    match packet.get(key).and_then(Value::as_str) {
        Some(actual) if actual == expected => {}
        Some(actual) => violations.push(format!("{key} is {actual:?}, expected {expected:?}")),
        None => violations.push(format!("{key} is missing or not a string")),
    }
}

fn validate_artifacts(packet: &Value, violations: &mut Vec<String>) {
    let Some(artifacts) = packet.get("artifacts").and_then(Value::as_array) else {
        violations.push("artifacts is missing or not an array".to_string());
        return;
    };
    for required_path in [PR_EVIDENCE_JSON, PR_EVIDENCE_MD] {
        if !artifacts.iter().any(|artifact| {
            artifact.get("path").and_then(Value::as_str) == Some(required_path)
                && artifact.get("scope").and_then(Value::as_str) == Some("diff")
                && artifact
                    .get("available")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
        }) {
            violations.push(format!(
                "artifacts[] is missing available diff artifact {required_path}"
            ));
        }
    }
}

fn render_pr_evidence_markdown(packet: &Value) -> String {
    let summary = packet.get("summary").and_then(Value::as_object);
    let changed_files = count_field(summary, "changed_files");
    let comments = count_field(summary, "comments");
    let summary_only = count_field(summary, "summary_only");
    let suppressed = count_field(summary, "suppressed");
    let weakly_exposed = count_field(summary, "weakly_exposed");
    let reachable_unrevealed = count_field(summary, "reachable_unrevealed");
    let no_static_path = count_field(summary, "no_static_path");
    let severe_gaps = count_field(summary, "severe_gaps");
    let requires_targeted_mutation = bool_field(summary, "requires_targeted_mutation");
    let routing_reason = summary
        .and_then(|summary| summary.get("routing_reason"))
        .and_then(Value::as_str)
        .unwrap_or("none");

    let mut out = String::new();
    out.push_str("# PR Evidence Summary\n\n");
    out.push_str("## Fast Gate\n\n");
    out.push_str(&format!(
        "- status: {}\n",
        string_field(packet, "status", "unknown")
    ));
    out.push_str(&format!(
        "- root: `{}`\n",
        md_escape(string_field(packet, "root", "."))
    ));
    out.push_str(&format!(
        "- base: `{}`\n",
        md_escape(string_field(packet, "base", DEFAULT_BASE))
    ));
    out.push_str(&format!(
        "- head: `{}`\n",
        md_escape(string_field(packet, "head", DEFAULT_HEAD))
    ));
    out.push_str(&format!("- changed files: {changed_files}\n\n"));

    out.push_str("## RIPR\n\n");
    out.push_str(&format!("- changed-line comments: {comments}\n"));
    out.push_str(&format!("- summary-only guidance: {summary_only}\n"));
    out.push_str(&format!("- suppressed guidance: {suppressed}\n"));
    out.push_str(&format!("- weakly_exposed: {weakly_exposed}\n"));
    out.push_str(&format!("- reachable_unrevealed: {reachable_unrevealed}\n"));
    out.push_str(&format!("- no_static_path: {no_static_path}\n"));
    out.push_str(&format!("- severe gaps: {severe_gaps}\n\n"));

    out.push_str("## Targeted Mutation\n\n");
    out.push_str(&format!(
        "- requires_targeted_mutation: {requires_targeted_mutation}\n"
    ));
    out.push_str(&format!(
        "- routing_reason: `{}`\n\n",
        md_escape(routing_reason)
    ));

    out.push_str("## Artifacts\n\n");
    out.push_str("| Artifact | Path | Scope | Available |\n");
    out.push_str("| --- | --- | --- | --- |\n");
    if let Some(artifacts) = packet.get("artifacts").and_then(Value::as_array) {
        for artifact in artifacts {
            out.push_str(&format!(
                "| {} | `{}` | {} | {} |\n",
                md_escape(string_field(artifact, "label", "artifact")),
                md_escape(string_field(artifact, "path", "unknown")),
                md_escape(string_field(artifact, "scope", "unknown")),
                artifact
                    .get("available")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            ));
        }
    }

    if let Some(warnings) = packet.get("warnings").and_then(Value::as_array)
        && !warnings.is_empty()
    {
        out.push_str("\n## Warnings\n\n");
        for warning in warnings {
            out.push_str(&format!(
                "- {}: {}\n",
                md_escape(string_field(warning, "kind", "warning")),
                md_warning(string_field(
                    warning,
                    "message",
                    "PR evidence generation warning"
                ))
            ));
        }
    }

    out.push_str(
        "\n_This packet is diff-scoped and advisory. Do not copy it into public badge state._\n",
    );
    out
}

fn bool_field(summary: Option<&Map<String, Value>>, key: &str) -> bool {
    summary
        .and_then(|summary| summary.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn string_field<'a>(packet: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    packet.get(key).and_then(Value::as_str).unwrap_or(fallback)
}

fn md_escape(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', " ")
}

fn md_warning(value: &str) -> String {
    // Warnings are list prose, not table cells. A retry must be code: Markdown
    // consumes backslashes before punctuation and interprets entities, tags,
    // and emphasis in ordinary prose, changing copied shell arguments.
    let flattened = value.replace(['\r', '\n'], " ");
    if flattened.starts_with("ripr check for PR evidence timed out after ")
        && let Some((context, tail)) = flattened.split_once("; retry command (")
        && let Some((shell, command)) = tail.split_once("): ")
        && matches!(shell, "Bash" | "PowerShell")
    {
        return format!(
            "{context}; retry command ({shell}): {}",
            md_code_span(command)
        );
    }
    flattened
}

fn md_code_span(command: &str) -> String {
    let mut run = 0usize;
    let mut longest = 0usize;
    for ch in command.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let delimiter = "`".repeat(longest + 1);
    format!("{delimiter}{command}{delimiter}")
}

fn repo_root() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.parent().map(Path::to_path_buf).ok_or_else(|| {
        format!(
            "failed to resolve repo root from {}",
            manifest_dir.display()
        )
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn changed_files_digest_is_nul_framed_sorted_and_deduplicated() {
        let pair_a = changed_files_sha256(&["a\nb".to_string(), "c".to_string()]);
        let pair_b = changed_files_sha256(&["a".to_string(), "b\nc".to_string()]);
        assert_ne!(pair_a, pair_b, "embedded newline must not collide");
        let ab = changed_files_sha256(&["b".to_string(), "a".to_string(), "a".to_string()]);
        assert_eq!(
            ab,
            changed_files_sha256(&["a".to_string(), "b".to_string()])
        );
        let omitted = changed_files_sha256(&["a".to_string()]);
        assert_ne!(ab, omitted, "omission changes the digest");
        assert!(valid_sha256_digest(&ab));
    }

    #[test]
    fn changed_files_digest_matches_shared_corpus() -> Result<(), String> {
        // Both PR-evidence producers carry their own copy of the digest
        // helper; this corpus (digests computed independently with Python
        // hashlib) is the shared oracle that keeps them in agreement.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("tests/fixtures/verification/ripr/changed-files-digest.corpus.json");
        let text =
            fs::read_to_string(&path).map_err(|err| format!("read {}: {err}", path.display()))?;
        let corpus: Value = serde_json::from_str(&text)
            .map_err(|err| format!("parse {}: {err}", path.display()))?;
        let cases = corpus["cases"].as_array().ok_or("corpus has no cases")?;
        if cases.len() < 8 {
            return Err(format!("corpus shrank to {} cases", cases.len()));
        }
        for case in cases {
            let name = case["name"].as_str().ok_or("case without name")?;
            let paths = case["paths"]
                .as_array()
                .ok_or("case without paths")?
                .iter()
                .map(|p| p.as_str().map(str::to_string).ok_or("non-string path"))
                .collect::<Result<Vec<_>, _>>()?;
            let want = case["sha256"].as_str().ok_or("case without sha256")?;
            let got = changed_files_sha256(&paths);
            if got != want {
                return Err(format!("{name}: digest {got}, corpus expects {want}"));
            }
        }
        Ok(())
    }

    #[test]
    fn packets_carry_digest_and_validator_rejects_malformed_digest() {
        let changed = vec!["src/lib.rs".to_string()];
        let check = json!({"summary": {"weakly_exposed": 0, "reachable_unrevealed": 0, "no_static_path": 0}});
        for mut packet in [
            pr_evidence_packet(&options(), &changed, &check),
            pr_evidence_error_packet(&options(), &changed, "boom"),
        ] {
            assert_eq!(
                packet["summary"]["changed_files_sha256"],
                changed_files_sha256(&changed)
            );
            assert!(packet["summary"]["changed_files_recipe"].is_string());
            let ok = validate_packet_value(&packet, &options(), 1, true);
            assert!(!ok.iter().any(|v| v.contains("changed_files_")), "{ok:?}");
            packet["summary"]["changed_files_sha256"] = json!("sha256:xyz");
            packet["summary"]["changed_files_recipe"] = json!("");
            let bad = validate_packet_value(&packet, &options(), 1, true);
            assert!(bad.iter().any(|v| v.contains("changed_files_sha256")));
            assert!(bad.iter().any(|v| v.contains("changed_files_recipe")));
        }
    }
    use super::*;

    fn options() -> PrEvidenceOptions {
        PrEvidenceOptions {
            root: ".".to_string(),
            base: "origin/main".to_string(),
            head: "HEAD".to_string(),
            check: false,
        }
    }

    const OVERSIZED_DIFF_CHILD: &str = "diff_scope_oversized: 16651 changed Rust lines across 18 Rust files exceed the RIPR_MAX_DIFF_CHANGED_RUST_LINES limit (10000); analysis was not run to protect runner memory before probe expansion. Repair route: reduce the diff scope, split the extraction PR, run a narrower diff, or raise the limit via RIPR_MAX_DIFF_CHANGED_RUST_LINES=<number>.";

    fn synthetic_exit_status(code: i32) -> ExitStatus {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(code << 8)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(code.cast_unsigned())
        }
    }

    #[test]
    fn parse_defaults_and_check_mode() -> Result<(), String> {
        assert_eq!(parse_options(&[])?, options());
        let parsed = parse_options(&["--base".into(), "main".into(), "--check".into()])?;
        assert_eq!(parsed.base, "main");
        assert!(parsed.check);
        Ok(())
    }

    #[test]
    fn parse_rejects_unknown_or_empty_args() {
        assert_eq!(
            parse_options(&["--bad".into()]),
            Err("unknown ripr-pr argument \"--bad\"".to_string())
        );
        assert_eq!(
            parse_options(&["--base".into(), "".into()]),
            Err("ripr-pr --base requires a non-empty value".to_string())
        );
    }

    #[test]
    fn retry_keeps_default_arguments_and_regeneration_semantics() -> Result<(), String> {
        let defaults = options();
        let expected = "cargo xtask ripr-pr --base origin/main --head HEAD --root .";
        for shell in [RetryShell::Bash, RetryShell::PowerShell] {
            let actual = pr_evidence_retry_command(&defaults, shell);
            if actual != expected {
                return Err(format!("default retry changed: {actual:?}"));
            }
        }
        let check_mode = PrEvidenceOptions {
            check: true,
            ..defaults
        };
        let actual = pr_evidence_retry_command(&check_mode, RetryShell::Bash);
        if actual != expected {
            return Err(format!("check-mode recovery must regenerate: {actual:?}"));
        }
        Ok(())
    }

    fn hostile_retry_options() -> PrEvidenceOptions {
        PrEvidenceOptions {
            base: "topic$(touch-marker)".to_string(),
            head: "topic'|`name".to_string(),
            root: if cfg!(windows) {
                "root\\[dir]`a&b with spaces".to_string()
            } else {
                "root\\'$(touch-marker)<tag>*\nwith spaces".to_string()
            },
            check: false,
        }
    }

    fn expected_retry_args(options: &PrEvidenceOptions) -> Vec<String> {
        vec![
            "xtask".to_string(),
            "ripr-pr".to_string(),
            "--base".to_string(),
            options.base.clone(),
            "--head".to_string(),
            options.head.clone(),
            "--root".to_string(),
            options.root.clone(),
        ]
    }

    #[cfg(not(windows))]
    fn execute_retry_command(command: &str) -> Result<Vec<String>, String> {
        let script = format!(
            "touch-marker() {{ printf INJECTED; }}; cargo() {{ printf '%s\\0' \"$@\"; }}; {command}"
        );
        let output = std::process::Command::new("bash")
            .args(["-c", &script])
            .output()
            .map_err(|err| format!("execute Bash retry fixture: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "Bash retry failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        if output
            .stdout
            .windows(b"INJECTED".len())
            .any(|part| part == b"INJECTED")
        {
            return Err("Bash retry ran command substitution".to_string());
        }
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8(arg.to_vec()).map_err(|err| err.to_string()))
            .collect::<Result<_, _>>()
    }

    #[cfg(not(windows))]
    #[test]
    fn bash_retry_executes_with_literal_arguments() -> Result<(), String> {
        let options = hostile_retry_options();
        for revision in [&options.base, &options.head] {
            let status = std::process::Command::new("git")
                .args(["check-ref-format", "--branch", revision])
                .status()
                .map_err(|err| format!("validate hostile ref: {err}"))?;
            if !status.success() {
                return Err(format!("hostile fixture ref is not valid: {revision:?}"));
            }
        }
        let command = pr_evidence_retry_command(&options, RetryShell::Bash);
        let actual = execute_retry_command(&command)?;
        let expected = expected_retry_args(&options);
        if actual != expected {
            return Err(format!("Bash retry argv changed: {actual:?}"));
        }
        let raw = format!(
            "cargo xtask ripr-pr --base {} --head {} --root {}",
            options.base, options.head, options.root
        );
        if execute_retry_command(&raw).is_ok_and(|args| args == expected) {
            return Err("raw Bash interpolation unexpectedly preserved argv".to_string());
        }
        Ok(())
    }

    #[cfg(windows)]
    fn execute_retry_command(command: &str) -> Result<Vec<String>, String> {
        let script = format!(
            "function touch-marker {{ $global:marker = $true }}; function cargo {{ $global:seen = @($args) }}; {command}; if ($global:marker) {{ exit 71 }}; ConvertTo-Json -InputObject $global:seen -Compress"
        );
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|err| format!("execute PowerShell retry fixture: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "PowerShell retry failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        serde_json::from_slice(&output.stdout)
            .map_err(|err| format!("parse PowerShell argv: {err}"))
    }

    #[cfg(windows)]
    #[test]
    fn powershell_retry_executes_with_literal_arguments() -> Result<(), String> {
        let options = hostile_retry_options();
        for revision in [&options.base, &options.head] {
            let status = std::process::Command::new("git")
                .args(["check-ref-format", "--branch", revision])
                .status()
                .map_err(|err| format!("validate hostile ref: {err}"))?;
            if !status.success() {
                return Err(format!("hostile fixture ref is not valid: {revision:?}"));
            }
        }
        let command = pr_evidence_retry_command(&options, RetryShell::PowerShell);
        let actual = execute_retry_command(&command)?;
        let expected = expected_retry_args(&options);
        if actual != expected {
            return Err(format!("PowerShell retry argv changed: {actual:?}"));
        }
        let raw = format!(
            "cargo xtask ripr-pr --base {} --head {} --root {}",
            options.base, options.head, options.root
        );
        if execute_retry_command(&raw).is_ok_and(|args| args == expected) {
            return Err("raw PowerShell interpolation unexpectedly preserved argv".to_string());
        }
        Ok(())
    }

    #[test]
    fn packet_maps_check_summary_to_routing_fields() {
        let check = json!({
            "summary": {
                "weakly_exposed": 2,
                "reachable_unrevealed": 1,
                "no_static_path": 0
            }
        });
        let changed = vec!["src/lib.rs".to_string(), "tests/lib.rs".to_string()];
        let packet = pr_evidence_packet(&options(), &changed, &check);
        assert_eq!(packet["summary"]["changed_files"], 2);
        assert_eq!(packet["summary"]["weakly_exposed"], 2);
        assert_eq!(packet["summary"]["reachable_unrevealed"], 1);
        assert_eq!(packet["summary"]["severe_gaps"], 3);
        assert_eq!(packet["summary"]["requires_targeted_mutation"], true);
        assert_eq!(packet["summary"]["routing_reason"], "ripr severe gap");
    }

    #[test]
    fn packet_derives_targeted_mutation_route_from_candidate_current_findings() {
        let check = json!({
            "summary": {
                "weakly_exposed": 1,
                "reachable_unrevealed": 0,
                "no_static_path": 0
            },
            "findings": [
                {
                    "classification": "weakly_exposed",
                    "source_currentness": "candidate_current",
                    "probe": {
                        "family": "predicate",
                        "file": "src/pricing.rs",
                        "line": 42,
                        "expression": "amount >= threshold"
                    }
                },
                {
                    "classification": "weakly_exposed",
                    "source_currentness": "base_only",
                    "probe": {
                        "family": "predicate",
                        "file": "src/base.rs",
                        "line": 7,
                        "expression": "count >= limit"
                    }
                }
            ]
        });
        let packet = pr_evidence_packet(&options(), &["src/pricing.rs".to_string()], &check);
        let route = &packet["summary"]["targeted_mutation_route"];
        assert_eq!(route["status"], "candidate");
        assert_eq!(route["candidates"].as_array().map(Vec::len), Some(1));
        assert_eq!(route["candidates"][0]["file"], "src/pricing.rs");
        assert_eq!(route["candidates"][0]["from"], ">=");
        assert_eq!(route["candidates"][0]["to"], ">");
        let candidates = route["candidates"].as_array();
        assert!(
            candidates.is_some_and(|candidates| candidates
                .iter()
                .all(|candidate| candidate["file"] != "src/base.rs")),
            "base-side evidence must never name a head mutation target"
        );
        assert_eq!(route["limitations"], json!([]));
        let violations = validate_packet_value(&packet, &options(), 1, true);
        assert_eq!(violations, Vec::<String>::new());
    }

    #[test]
    fn packet_marks_required_route_static_limitation_without_safe_candidate() {
        let check = json!({
            "summary": {
                "weakly_exposed": 1,
                "reachable_unrevealed": 0,
                "no_static_path": 0
            },
            "findings": [
                {
                    "classification": "weakly_exposed",
                    "source_currentness": "candidate_current"
                }
            ]
        });
        let packet = pr_evidence_packet(&options(), &["src/lib.rs".to_string()], &check);
        let route = &packet["summary"]["targeted_mutation_route"];
        assert_eq!(route["status"], "static_limitation");
        assert_eq!(route["candidates"], json!([]));
        assert_eq!(route["limitations"][0]["kind"], "no_safe_candidate");
        let violations = validate_packet_value(&packet, &options(), 1, true);
        assert_eq!(violations, Vec::<String>::new());
    }

    #[test]
    fn validation_rejects_route_status_that_disagrees_with_eligibility() {
        let packet = pr_evidence_packet(
            &options(),
            &["src/lib.rs".to_string()],
            &json!({
                "summary": {
                    "weakly_exposed": 0,
                    "reachable_unrevealed": 0,
                    "no_static_path": 0
                }
            }),
        );
        let mut drifted = packet.clone();
        drifted["summary"]["targeted_mutation_route"]["status"] = "candidate".into();
        let violations = validate_packet_value(&drifted, &options(), 1, true);
        assert!(
            violations
                .iter()
                .any(|violation| violation
                    .contains("disagrees with summary.requires_targeted_mutation")),
            "a not_required route claiming candidates must be rejected: {violations:?}"
        );

        let mut missing = packet;
        assert!(
            matches!(missing.get_mut("summary"), Some(Value::Object(_))),
            "summary must be an object for the removal test"
        );
        if let Some(summary) = missing.get_mut("summary").and_then(Value::as_object_mut) {
            summary.remove("targeted_mutation_route");
        }
        let violations = validate_packet_value(&missing, &options(), 1, true);
        assert!(
            violations.iter().any(|violation| {
                violation.contains("summary.targeted_mutation_route is missing")
            }),
            "an absent route must be rejected: {violations:?}"
        );
    }

    #[test]
    fn packet_without_check_summary_is_incomplete_and_warns() {
        let packet = pr_evidence_packet(&options(), &[], &json!({}));
        assert_eq!(packet["status"], "incomplete");
        assert_eq!(packet["warnings"][0]["kind"], "invalid_json");
    }

    #[test]
    fn error_packet_is_contract_valid_and_actionable() {
        let changed = vec!["src/lib.rs".to_string()];
        let packet = pr_evidence_error_packet(
            &options(),
            &changed,
            "ripr check for PR evidence timed out after 120 seconds; retry command: cargo xtask ripr-pr --base origin/main --head HEAD --root .",
        );
        assert_eq!(packet["status"], "error");
        assert_eq!(packet["summary"]["changed_files"], 1);
        assert_eq!(packet["summary"]["severe_gaps"], 0);
        assert_eq!(packet["summary"]["ripr_severe_gap"], false);
        assert_eq!(packet["warnings"][0]["kind"], "tool_error");
        assert!(
            packet["warnings"][0]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("retry command")
        );
        let violations = validate_packet_value(&packet, &options(), 1, true);
        assert_eq!(violations, Vec::<String>::new());
    }

    #[test]
    fn error_packet_retains_multiline_child_failure_and_native_status() {
        let packet = pr_evidence_error_packet(
            &options(),
            &["src/lib.rs".to_string()],
            &(format_ripr_check_child_failure(
                Some(synthetic_exit_status(2)),
                "",
                OVERSIZED_DIFF_CHILD,
            )),
        );
        let message = packet["warnings"][0]["message"]
            .as_str()
            .unwrap_or_default();
        assert_eq!(packet["status"], "error");
        assert_eq!(packet["warnings"][0]["kind"], "tool_error");
        assert!(
            message.contains("native status: exit 2"),
            "packet dropped native status: {message}"
        );
        assert!(
            message.contains("diff_scope_oversized:"),
            "packet dropped the named guard: {message}"
        );
        assert!(
            message.contains("16651 changed Rust lines across 18 Rust files"),
            "packet dropped observed scope: {message}"
        );
        assert!(
            message.contains("RIPR_MAX_DIFF_CHANGED_RUST_LINES limit (10000)"),
            "packet dropped configured scope: {message}"
        );
        assert!(
            message.contains("Repair route: reduce the diff scope"),
            "packet dropped recovery text: {message}"
        );
        assert!(
            packet.get("analysis_scope").is_none(),
            "child prose must not become typed analysis authority"
        );
        let violations = validate_packet_value(&packet, &options(), 1, true);
        assert_eq!(violations, Vec::<String>::new());
        let console = ripr::reject_pr_evidence_error_packet(&packet).unwrap_or_default();
        assert!(console.contains("review-comments must not run"));
        assert!(console.contains("diff_scope_oversized:"));
        assert!(console.contains("native status: exit 2"));
        let markdown = render_pr_evidence_markdown(&packet);
        assert!(markdown.contains("diff_scope_oversized:"));
        assert!(markdown.contains("Repair route"));
    }

    #[test]
    fn error_packet_truncates_oversized_tool_error_explicitly() {
        let huge = format!(
            "ripr check for PR evidence failed (native status: exit 1)\n{}",
            "x".repeat(10_000)
        );
        let packet = pr_evidence_error_packet(&options(), &[], &huge);
        let message = packet["warnings"][0]["message"]
            .as_str()
            .unwrap_or_default();
        assert!(
            message.contains(TRUNCATED_MARKER),
            "oversized diagnostic must mark truncation: {message}"
        );
        assert!(
            message.chars().count() <= TOOL_ERROR_MAX_CHARS + TRUNCATED_MARKER.chars().count(),
            "truncated packet message still too large: {}",
            message.chars().count()
        );
        assert!(
            !message.contains(&"x".repeat(9000)),
            "packet dumped unlimited child output"
        );
        assert_eq!(packet["status"], "error");
    }

    #[cfg(unix)]
    #[test]
    fn native_status_reports_unix_signal_without_inventing_an_exit_code() {
        use std::os::unix::process::ExitStatusExt;
        let status = ExitStatus::from_raw(15);
        assert_eq!(
            describe_native_status(Some(status)),
            "native status: signal 15"
        );
        assert!(!describe_native_status(Some(status)).contains("exit "));
    }

    #[test]
    fn native_status_stays_unknown_when_process_status_is_missing() {
        assert_eq!(describe_native_status(None), "native status: unknown");
        let message = format_ripr_check_child_failure(None, "", "");
        assert!(message.contains("native status: unknown"));
        assert!(!message.contains("exit "));
        assert!(!message.contains("signal "));
        assert!(!message.contains("PATH="));
        assert!(!message.contains("RIPR_BIN"));
    }

    #[test]
    fn child_failure_prefers_named_guard_and_ignores_json_stdout() {
        let noisy = format!("noise before the guard\nripr: {OVERSIZED_DIFF_CHILD}\n");
        let reason = actionable_child_reason("{\"summary\":{\"weakly_exposed\":1}}", &noisy);
        assert!(reason.starts_with("ripr: diff_scope_oversized:"));
        assert!(!reason.contains("noise before the guard"));
        assert!(!reason.contains("weakly_exposed"));

        let empty_stderr = format_ripr_check_child_failure(
            Some(synthetic_exit_status(3)),
            "{\"summary\":{\"weakly_exposed\":1}}",
            "",
        );
        assert!(empty_stderr.contains("native status: exit 3"));
        assert!(
            !empty_stderr.contains("weakly_exposed"),
            "JSON stdout must not be copied into the diagnostic: {empty_stderr}"
        );
        assert!(
            !empty_stderr.contains("stdout:"),
            "empty stderr must not dump stdout labels: {empty_stderr}"
        );
    }

    #[test]
    fn child_failure_prefers_analysis_timeout_over_progress_heartbeats() {
        let mut noisy = String::from("ripr progress: loading_input [diff]\n");
        for _ in 0..12 {
            noisy.push_str("ripr progress: analyzing still active after 1m\n");
        }
        noisy.push_str(
            "analysis_timeout: ripr check exceeded its 600s wall-clock budget and was stopped.\n",
        );
        let reason = actionable_child_reason("{\"schema_version\":\"0.2\"}", &noisy);
        assert!(
            reason.contains("analysis_timeout:"),
            "progress heartbeats must not hide the timeout identity: {reason}"
        );
        assert!(!reason.contains("loading_input"));
    }

    #[test]
    fn ripr_check_lets_inner_deadline_precede_producer_wrapper() {
        let args = ripr_check_command_args(
            ".".to_string(),
            "origin/main".to_string(),
            "target/ripr/pr/pr.diff".to_string(),
        );
        assert!(
            !args.iter().any(|arg| arg == "--timeout"),
            "an explicit outer wall-clock timeout must not mask the workflow's earlier inner deadline: {args:?}"
        );
        assert!(args.windows(2).any(|pair| pair == ["--format", "json"]));
    }

    #[test]
    fn timeout_parser_rejects_non_positive_and_invalid_values() -> Result<(), String> {
        assert_eq!(
            parse_positive_timeout_secs("RIPR_TEST_TIMEOUT", "120"),
            Ok(120)
        );
        assert_eq!(
            parse_positive_timeout_secs("RIPR_TEST_TIMEOUT", "0"),
            Err("RIPR_TEST_TIMEOUT must be a positive integer".to_string())
        );
        let err = match parse_positive_timeout_secs("RIPR_TEST_TIMEOUT", "abc") {
            Ok(value) => return Err(format!("invalid timeout should fail, got {value}")),
            Err(err) => err,
        };
        assert!(err.contains("RIPR_TEST_TIMEOUT"));
        assert!(err.contains("positive integer"));
        Ok(())
    }

    #[test]
    fn validation_rejects_changed_file_drift() {
        let packet = pr_evidence_packet(
            &options(),
            &["src/lib.rs".to_string()],
            &json!({
                "summary": {
                    "weakly_exposed": 0,
                    "reachable_unrevealed": 0,
                    "no_static_path": 0
                }
            }),
        );
        let violations = validate_packet_value(&packet, &options(), 2, true);
        assert!(
            violations
                .iter()
                .any(|violation| { violation.contains("summary.changed_files is 1, expected 2") })
        );
    }

    #[test]
    fn validation_requires_markdown_artifact() {
        let packet = pr_evidence_packet(
            &options(),
            &[],
            &json!({
                "summary": {
                    "weakly_exposed": 0,
                    "reachable_unrevealed": 0,
                    "no_static_path": 0
                }
            }),
        );
        let violations = validate_packet_value(&packet, &options(), 0, false);
        assert!(violations.contains(&format!("{PR_EVIDENCE_MD} is missing")));
    }

    #[test]
    fn markdown_renders_stable_summary_sections() {
        let packet = pr_evidence_packet(
            &options(),
            &["src/lib.rs".to_string()],
            &json!({
                "summary": {
                    "weakly_exposed": 1,
                    "reachable_unrevealed": 0,
                    "no_static_path": 0
                }
            }),
        );
        let markdown = render_pr_evidence_markdown(&packet);
        assert!(markdown.contains("# PR Evidence Summary"));
        assert!(markdown.contains("## Fast Gate"));
        assert!(markdown.contains("## RIPR"));
        assert!(markdown.contains("## Targeted Mutation"));
        assert!(markdown.contains("target/ripr/pr/repo-exposure.json"));
    }

    #[test]
    fn markdown_renders_error_warnings() {
        let packet = pr_evidence_error_packet(
            &options(),
            &["src/lib.rs".to_string()],
            "ripr check for PR evidence failed; retry command: cargo xtask ripr-pr --base origin/main --head HEAD --root .",
        );
        let markdown = render_pr_evidence_markdown(&packet);
        assert!(markdown.contains("## Warnings"));
        assert!(markdown.contains("tool_error"));
        assert!(markdown.contains("retry command"));
    }

    #[test]
    fn write_pr_evidence_writes_error_packet_when_check_fails() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-error-packet")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, "README.md", "# sample\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;
        let options = hostile_retry_options();
        fs::create_dir_all(repo.join(&options.root))
            .map_err(|err| format!("create hostile root: {err}"))?;
        run_git(&repo, &["branch", &options.base, "HEAD~1"])?;
        // Windows cannot store `|` in a loose-ref filename even though Git
        // accepts it as a ref name. A packed ref exercises the real revision
        // consumer with the same valid hostile name on every host.
        let tip = run_git_output(&repo, &["rev-parse", "HEAD"])?;
        fs::write(
            repo.join(".git/packed-refs"),
            format!(
                "# pack-refs with: peeled fully-peeled sorted\n{} refs/heads/{}\n",
                tip.trim(),
                options.head
            ),
        )
        .map_err(|err| format!("write hostile packed ref: {err}"))?;
        run_git(&repo, &["rev-parse", "--verify", &options.head])?;
        write_parented_file(
            &repo.join(PR_CHECK_JSON),
            PR_CHECK_JSON,
            "{\"stale\":true}\n",
        )?;
        #[cfg(windows)]
        let (binary, args) = (
            "powershell".to_string(),
            vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                "Start-Sleep -Seconds 30".to_string(),
            ],
        );
        #[cfg(not(windows))]
        let (binary, args) = {
            let fake =
                fake_ripr_invocation(&repo, "fake-ripr-packet-timeout", "", "", 0, Some(30))?;
            (fake.binary, fake.args)
        };
        let producer_result = write_pr_evidence_with_runner(
            &repo,
            &options,
            |_repo, options, _binary, _child_env| {
                run_ripr_check_binary(&binary, args, options, Duration::from_secs(1))
            },
        );
        let producer_error = producer_result
            .err()
            .ok_or_else(|| "producer error packet unexpectedly passed generation".to_string())?;
        assert!(producer_error.contains("review-comments must not run"));

        let packet_text = fs::read_to_string(repo.join(PR_EVIDENCE_JSON))
            .map_err(|err| format!("read packet: {err}"))?;
        let packet: Value =
            serde_json::from_str(&packet_text).map_err(|err| format!("parse packet: {err}"))?;
        assert_eq!(packet["status"], "error");
        assert_eq!(packet["warnings"][0]["kind"], "tool_error");
        let warning = packet["warnings"][0]["message"]
            .as_str()
            .ok_or_else(|| "missing timeout warning".to_string())?;
        let (shell, label) = native_retry_shell();
        let marker = format!("retry command ({label}): ");
        let warning_command = warning
            .split_once(&marker)
            .map(|(_, command)| command)
            .ok_or_else(|| format!("error packet lost retry guidance: {warning}"))?;
        let expected_command = pr_evidence_retry_command(&options, shell);
        if warning_command != expected_command {
            return Err(format!("error packet retry changed: {warning_command:?}"));
        }
        let markdown = fs::read_to_string(repo.join(PR_EVIDENCE_MD))
            .map_err(|err| format!("read Markdown packet: {err}"))?;
        let markdown_span = markdown
            .split_once(&marker)
            .and_then(|(_, tail)| tail.lines().next())
            .ok_or_else(|| "Markdown packet lost retry guidance".to_string())?;
        let delimiter_len = markdown_span
            .bytes()
            .take_while(|byte| *byte == b'`')
            .count();
        if delimiter_len == 0 || markdown_span.len() <= delimiter_len * 2 {
            return Err(format!(
                "Markdown retry is not a code span: {markdown_span:?}"
            ));
        }
        let delimiter = "`".repeat(delimiter_len);
        let markdown_command = markdown_span
            .strip_suffix(&delimiter)
            .and_then(|span| span.get(delimiter_len..))
            .ok_or_else(|| format!("Markdown retry span is malformed: {markdown_span:?}"))?;
        if markdown_command.contains(&delimiter) {
            return Err("Markdown retry delimiter collides with command data".to_string());
        }
        if markdown_command != expected_command {
            return Err(format!("Markdown retry changed: {markdown_command:?}"));
        }
        let expected_args = expected_retry_args(&options);
        for command in [warning_command, markdown_command] {
            let actual_args = execute_retry_command(command)?;
            if actual_args != expected_args {
                return Err(format!("packet retry argv changed: {actual_args:?}"));
            }
        }
        assert!(repo.join(PR_DIFF).exists());
        assert!(repo.join(PR_EVIDENCE_MD).exists());
        assert!(!repo.join(PR_CHECK_JSON).exists());
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn run_ripr_check_uses_fake_binary_success_output() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-fake-success")?;
        let fake = fake_ripr_invocation(
            &repo,
            "fake-ripr-success",
            r#"{"summary":{"weakly_exposed":1,"reachable_unrevealed":0,"no_static_path":0}}"#,
            "",
            0,
            None,
        )?;
        let result =
            run_ripr_check_binary(&fake.binary, fake.args, &options(), Duration::from_secs(30))?;
        assert!(result.contains(r#""weakly_exposed":1"#));
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn run_ripr_check_reports_fake_binary_failure() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-fake-failure")?;
        let fake = fake_ripr_invocation(&repo, "fake-ripr-failure", "", "bad diff", 7, None)?;
        let err = match run_ripr_check_binary(
            &fake.binary,
            fake.args,
            &options(),
            Duration::from_secs(30),
        ) {
            Ok(output) => return Err(format!("fake failure should fail, got {output}")),
            Err(err) => err,
        };
        assert!(err.contains("ripr check for PR evidence failed"));
        assert!(err.contains("native status: exit 7"));
        assert!(err.contains("bad diff"));
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn run_ripr_check_reports_multiline_stderr_and_empty_stderr() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-fake-multiline")?;
        let fake = fake_ripr_invocation(
            &repo,
            "fake-ripr-multiline",
            "",
            "first noise\nneeded detail on a later line\n",
            2,
            None,
        )?;
        let err = match run_ripr_check_binary(
            &fake.binary,
            fake.args,
            &options(),
            Duration::from_secs(30),
        ) {
            Ok(output) => return Err(format!("multiline failure should fail, got {output}")),
            Err(err) => err,
        };
        assert!(err.contains("native status: exit 2"));
        assert!(err.contains("needed detail on a later line"));
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;

        let repo = temp_repo("ripr-pr-fake-empty-stderr")?;
        let fake = fake_ripr_invocation(&repo, "fake-ripr-empty-stderr", "", "", 3, None)?;
        let err = match run_ripr_check_binary(
            &fake.binary,
            fake.args,
            &options(),
            Duration::from_secs(30),
        ) {
            Ok(output) => return Err(format!("empty-stderr failure should fail, got {output}")),
            Err(err) => err,
        };
        assert!(err.contains("native status: exit 3"));
        assert!(!err.contains("stdout:"));
        assert!(!err.contains("stderr:"));
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn run_ripr_check_truncates_oversized_child_output() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-fake-oversized-output")?;
        let stderr = (0..80)
            .map(|index| format!("child line {index:02} {}", "y".repeat(60)))
            .collect::<Vec<_>>()
            .join("\n");
        let fake = fake_ripr_invocation(&repo, "fake-ripr-oversized-output", "", &stderr, 4, None)?;
        let err = match run_ripr_check_binary(
            &fake.binary,
            fake.args,
            &options(),
            Duration::from_secs(30),
        ) {
            Ok(output) => return Err(format!("oversized child should fail, got {output}")),
            Err(err) => err,
        };
        assert!(err.contains("native status: exit 4"));
        assert!(
            err.contains(TRUNCATED_MARKER),
            "oversized child output must mark truncation: {err}"
        );
        assert!(
            err.chars().count() < stderr.chars().count(),
            "bounded diagnostic was larger than the child output"
        );
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn run_ripr_check_reports_fake_binary_timeout() -> Result<(), String> {
        #[cfg(not(windows))]
        let repo = temp_repo("ripr-pr-fake-timeout")?;
        #[cfg(windows)]
        let (binary, args) = (
            "powershell".to_string(),
            vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                "Start-Sleep -Seconds 30".to_string(),
            ],
        );
        #[cfg(not(windows))]
        let (binary, args) = {
            let fake = fake_ripr_invocation(&repo, "fake-ripr-timeout", "", "", 0, Some(30))?;
            (fake.binary, fake.args)
        };
        let err = match run_ripr_check_binary(&binary, args, &options(), Duration::from_secs(1)) {
            Ok(output) => return Err(format!("fake timeout should fail, got {output}")),
            Err(err) => err,
        };
        assert!(err.contains("timed out after 1 seconds"));
        let (_, label) = native_retry_shell();
        if !err.contains(&format!("retry command ({label}): cargo xtask ripr-pr")) {
            return Err(format!("timeout retry guidance missing: {err}"));
        }
        if err.contains("snapshot timed out") {
            return Err(format!(
                "main-analysis timeout reused snapshot-timeout wording: {err}"
            ));
        }
        if err.contains("native status:") {
            return Err(format!(
                "timeout diagnostic must stay a timeout, not an exit/signal status: {err}"
            ));
        }
        #[cfg(not(windows))]
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn run_ripr_check_reports_signal_status_on_unix() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-fake-signal")?;
        let script = repo.join("fake-ripr-signal");
        fs::write(&script, "#!/bin/sh\nkill -s TERM $$\n")
            .map_err(|err| format!("write signal fake: {err}"))?;
        let err = match run_ripr_check_binary(
            "/bin/sh",
            vec![script.display().to_string()],
            &options(),
            Duration::from_secs(30),
        ) {
            Ok(output) => return Err(format!("signal fake should fail, got {output}")),
            Err(err) => err,
        };
        if !err.contains("native status: signal 15") {
            return Err(format!("signal diagnostic missing TERM/15: {err}"));
        }
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn write_pr_evidence_keeps_oversized_diff_child_in_error_packet() -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-child-guard")?;
        write_parented_file(
            &repo.join(PR_CHECK_JSON),
            PR_CHECK_JSON,
            "{\"stale\":true}\n",
        )?;
        let limited_json = r#"{"schema_version":"0.2","summary":{"weakly_exposed":0},"analysis_scope":{"run_status":"diff_scope_oversized","downstream_consumable":false}}"#;
        let fake = fake_ripr_invocation(
            &repo,
            "fake-ripr-oversized-diff",
            limited_json,
            &format!("warning noise\nripr: {OVERSIZED_DIFF_CHILD}\n"),
            2,
            None,
        )?;
        let binary = fake.binary;
        let args = fake.args;
        let producer_error = match write_pr_evidence_with_runner(
            &repo,
            &options,
            |_repo, options, _binary, _child_env| {
                run_ripr_check_binary(&binary, args, options, Duration::from_secs(30))
            },
        ) {
            Ok(()) => {
                return Err("oversized-diff child unexpectedly produced evidence".to_string());
            }
            Err(err) => err,
        };
        assert!(producer_error.contains("review-comments must not run"));
        assert!(producer_error.contains("diff_scope_oversized:"));
        assert!(producer_error.contains("native status: exit 2"));
        assert!(producer_error.contains("16651 changed Rust lines across 18 Rust files"));
        assert!(producer_error.contains("RIPR_MAX_DIFF_CHANGED_RUST_LINES limit (10000)"));
        assert!(producer_error.contains("Repair route: reduce the diff scope"));

        let packet_text = fs::read_to_string(repo.join(PR_EVIDENCE_JSON))
            .map_err(|err| format!("read packet: {err}"))?;
        let packet: Value =
            serde_json::from_str(&packet_text).map_err(|err| format!("parse packet: {err}"))?;
        assert_eq!(packet["status"], "error");
        assert_eq!(packet["warnings"][0]["kind"], "tool_error");
        let warning = packet["warnings"][0]["message"]
            .as_str()
            .ok_or_else(|| "missing child-failure warning".to_string())?;
        if !warning.contains("diff_scope_oversized:") || !warning.contains("native status: exit 2")
        {
            return Err(format!("error packet lost child failure: {warning}"));
        }
        if warning.contains("weakly_exposed") {
            return Err("limited JSON stdout leaked into the error packet".to_string());
        }
        let markdown = fs::read_to_string(repo.join(PR_EVIDENCE_MD))
            .map_err(|err| format!("read Markdown packet: {err}"))?;
        if !markdown.contains("diff_scope_oversized:") || !markdown.contains("Repair route") {
            return Err(format!("Markdown packet lost child recovery: {markdown}"));
        }
        assert!(!repo.join(PR_CHECK_JSON).exists());
        assert!(repo.join(PR_DIFF).exists());
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn write_and_check_packet_in_git_repo() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-packet")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, "README.md", "# sample\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;

        let options = PrEvidenceOptions {
            base: "HEAD~1".to_string(),
            head: "HEAD".to_string(),
            ..options()
        };
        let check_json = r#"{
          "schema_version": "0.2",
          "tool": "ripr",
          "mode": "draft",
          "root": ".",
          "base": "HEAD~1",
          "summary": {
            "weakly_exposed": 1,
            "reachable_unrevealed": 0,
            "no_static_path": 0
          },
          "findings": [],
          "analysis_outcome": {
            "analysis_complete": true,
            "outcome": {
              "schema_version": "0.1",
              "kind": "no_behavioral_candidates",
              "identity": {
                "repository_identity": null,
                "root_identity": null,
                "config_identity": null,
                "base_revision": "HEAD~1",
                "input_identity": "sha256:fixture",
                "snapshot_identity": null
              },
              "counts": {
                "changed_file_count": 1,
                "changed_line_count": 1,
                "candidate_line_count": 0,
                "probe_count": 0,
                "finding_count": 0
              },
              "limitations": [],
              "claim_boundary": "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim."
            }
          }
        }"#;
        write_pr_evidence_from_check_json(&repo, &options, check_json)?;
        check_pr_evidence(&repo, &options)?;

        let packet_text = fs::read_to_string(repo.join(PR_EVIDENCE_JSON))
            .map_err(|err| format!("read packet: {err}"))?;
        let packet: Value =
            serde_json::from_str(&packet_text).map_err(|err| format!("parse packet: {err}"))?;
        assert_eq!(packet["summary"]["changed_files"], 1);
        assert_eq!(packet["summary"]["weakly_exposed"], 1);
        assert_eq!(packet["summary"]["requires_targeted_mutation"], true);
        assert!(repo.join(PR_DIFF).exists());
        assert!(repo.join(PR_EVIDENCE_MD).exists());
        let check_text = fs::read_to_string(repo.join(PR_CHECK_JSON))
            .map_err(|err| format!("read canonical check output: {err}"))?;
        let check_value: Value = serde_json::from_str(&check_text)
            .map_err(|err| format!("parse canonical check output: {err}"))?;
        assert_eq!(check_value["summary"]["weakly_exposed"], 1);
        assert_eq!(check_value["schema_version"], "0.2");
        assert_eq!(check_value["tool"], "ripr");
        assert_eq!(check_value["mode"], "draft");
        assert_eq!(check_value["root"], ".");
        assert_eq!(check_value["base"], "HEAD~1");
        assert!(check_value["findings"].is_array());
        assert_eq!(check_value["analysis_outcome"]["analysis_complete"], true);
        assert_eq!(
            check_value["analysis_outcome"]["outcome"]["kind"],
            "no_behavioral_candidates"
        );

        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn pinned_diff_keeps_edit_under_hostile_color_config() -> Result<(), String> {
        // Discriminates the pinned `--no-color` assembly: repo-local
        // `color.diff=always` must not move packet bytes.
        let repo = temp_repo("ripr-pr-color")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        run_git(&repo, &["config", "color.diff", "always"])?;
        let body = (1..=9).map(|n| format!("line {n}\n")).collect::<String>();
        write_repo_file(&repo, "notes.txt", &body)?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let changed = body.replace("line 5\n", "line FIVE\n");
        write_repo_file(&repo, "notes.txt", &changed)?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "edit"])?;

        let options = PrEvidenceOptions {
            base: "HEAD~1".to_string(),
            head: "HEAD".to_string(),
            ..options()
        };
        write_pr_evidence_from_check_json(&repo, &options, MINIMAL_CHECK_JSON)?;
        check_pr_evidence(&repo, &options)?;

        let diff =
            fs::read(repo.join(PR_DIFF)).map_err(|err| format!("read {}: {err}", PR_DIFF))?;
        if diff.contains(&0x1b) {
            return Err("hostile color.diff config leaked ANSI escapes into pr.diff".to_string());
        }
        let text = String::from_utf8(diff).map_err(|err| format!("pr.diff not UTF-8: {err}"))?;
        if !text.contains("+line FIVE") {
            return Err("pr.diff lost the edited line".to_string());
        }
        // Three-context presentation pin: an unchanged line three away from
        // the edit must survive, distinguishing the packet view from a
        // zero-context diff.
        if !text.contains(" line 2") || !text.contains(" line 8") {
            return Err("pr.diff lost three-context presentation lines".to_string());
        }

        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn pinned_diff_survives_textconv_driver() -> Result<(), String> {
        // Discriminates the pinned `--no-textconv` assembly: a repository
        // textconv driver that censors content must not hide the edit.
        let repo = temp_repo("ripr-pr-textconv")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, ".gitattributes", "*.txt diff=riprcensor\n")?;
        run_git(
            &repo,
            &["config", "diff.riprcensor.textconv", "echo CENSORED"],
        )?;
        write_repo_file(&repo, "secret.txt", "alpha\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "secret.txt", "alpha\nbravo\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "edit"])?;

        let options = PrEvidenceOptions {
            base: "HEAD~1".to_string(),
            head: "HEAD".to_string(),
            ..options()
        };
        write_pr_evidence_from_check_json(&repo, &options, MINIMAL_CHECK_JSON)?;
        check_pr_evidence(&repo, &options)?;

        let diff =
            fs::read(repo.join(PR_DIFF)).map_err(|err| format!("read {}: {err}", PR_DIFF))?;
        let text = String::from_utf8(diff).map_err(|err| format!("pr.diff not UTF-8: {err}"))?;
        if !text.contains("+bravo") {
            return Err("textconv driver hid the edited line from pr.diff".to_string());
        }

        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn written_diff_matches_pinned_authority() -> Result<(), String> {
        // Parity/currentness pin (#4004 item 5): the bytes the xtask route
        // writes must stay identical to the shared authority's output for the
        // same repository and range. A deliberate divergence in either route
        // fails here.
        let repo = temp_repo("ripr-pr-parity")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 2 }\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "edit"])?;

        let options = PrEvidenceOptions {
            base: "HEAD~1".to_string(),
            head: "HEAD".to_string(),
            ..options()
        };
        write_pr_evidence_from_check_json(&repo, &options, MINIMAL_CHECK_JSON)?;

        let written =
            fs::read(repo.join(PR_DIFF)).map_err(|err| format!("read {}: {err}", PR_DIFF))?;
        let authority = ripr::analysis::load_pr_evidence_diff_range(&repo, "HEAD~1", "HEAD")
            .map_err(|err| format!("pinned authority: {err}"))?;
        if written != authority.as_bytes() {
            return Err("xtask pr.diff diverged from the pinned diff authority".to_string());
        }

        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn nul_inventory_survives_exotic_names() -> Result<(), String> {
        // Discriminates NUL-delimited inventory: space, non-ASCII, and rename
        // records must decode exact; the old line parser C-quoted or split
        // them. Asserts through the real `changed_files` production path.
        let repo = temp_repo("ripr-pr-names")?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, "base.txt", "base\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "sp ace.txt", "spaces\n")?;
        write_repo_file(&repo, "uni-\u{e9}.txt", "unicode\n")?;
        fs::remove_file(repo.join("base.txt")).map_err(|err| format!("remove base.txt: {err}"))?;
        write_repo_file(&repo, "renamed.txt", "base\n")?;
        run_git(&repo, &["add", "-A"])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "exotic"])?;

        let options = PrEvidenceOptions {
            base: "HEAD~1".to_string(),
            head: "HEAD".to_string(),
            ..options()
        };
        let mut files = changed_files(&repo, &options)?;
        files.sort();
        let expected = vec![
            "renamed.txt".to_string(),
            "sp ace.txt".to_string(),
            "uni-\u{e9}.txt".to_string(),
        ];
        if files != expected {
            return Err(format!(
                "exotic inventory mismatch: got {files:?}, want {expected:?}"
            ));
        }
        write_pr_evidence_from_check_json(&repo, &options, MINIMAL_CHECK_JSON)?;
        check_pr_evidence(&repo, &options)?;

        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn strict_inventory_rejects_non_utf8() -> Result<(), String> {
        // The strict-failure side of the NUL authority at the xtask decode
        // boundary: non-UTF-8 records fail loudly instead of collapsing
        // through lossy conversion. Live non-UTF-8 git names are impractical
        // on Windows runners, so this pins the mapping directly; the
        // end-to-end byte path is covered by `nul_inventory_survives_exotic_names`.
        let err = match decode_changed_files(b"ok.txt\0\xffbad\0") {
            Err(err) => err,
            Ok(files) => {
                return Err(format!("non-UTF-8 inventory must fail, decoded {files:?}"));
            }
        };
        if !err.contains("not valid UTF-8") {
            return Err(format!("unexpected strict-decode error: {err}"));
        }
        Ok(())
    }

    const MINIMAL_CHECK_JSON: &str = r#"{
      "schema_version": "0.2",
      "tool": "ripr",
      "mode": "draft",
      "root": ".",
      "summary": {
        "weakly_exposed": 0,
        "reachable_unrevealed": 0,
        "no_static_path": 0
      },
      "findings": []
    }"#;

    #[test]
    fn stale_check_artifact_is_removed_before_revision_setup_failure() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-stale-before-setup-failure")?;
        write_parented_file(
            &repo.join(PR_CHECK_JSON),
            PR_CHECK_JSON,
            "{\"stale\":true}\n",
        )?;
        let options = PrEvidenceOptions {
            base: "missing-base".to_string(),
            ..options()
        };

        let mut runner_called = false;
        let _error = write_pr_evidence_with_runner(
            &repo,
            &options,
            |_repo, _options, _binary, _child_env| {
                runner_called = true;
                Err("runner must not execute after revision setup failure".to_string())
            },
        )
        .err()
        .ok_or_else(|| "invalid revision should fail before the runner".to_string())?;

        assert!(!runner_called);
        assert!(!repo.join(PR_CHECK_JSON).exists());
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }

    #[test]
    fn scoped_preparation_recovers_after_canonical_preparation_failure() -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-prepare-recovery")?;
        write_repo_file(&repo, PR_CHECK_JSON, "stale")?;
        let fake = fake_ripr_binary(&repo, "recovered-ripr", MINIMAL_CHECK_JSON, "", 0, None)?
            .display()
            .to_string();
        let mut preparations = 0;
        write_pr_evidence_with_preparer(
            &repo,
            &options,
            |_| {
                preparations += 1;
                if preparations == 1 {
                    Err("first preparation unavailable".to_string())
                } else {
                    Ok(fake.clone())
                }
            },
            |repo, options, binary, child_env| {
                assert_eq!(binary, Ok(fake.as_str()));
                run_ripr_check(repo, options, binary, child_env)
            },
        )?;
        assert_eq!(preparations, 2);
        check_pr_evidence(&repo, &options)?;
        let canonical: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(super::super::pr_causal_delta::CANONICAL_DELTA_JSON))
                .map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(canonical["base"]["available"], false);
        assert_eq!(canonical["head"]["available"], false);
        assert_eq!(canonical["coverage"]["complete"], false);
        assert_eq!(canonical["coverage"]["low_coverage_disclosed"], true);
        // #18061: the artifact names the commits it compared, even when the
        // snapshots were unavailable, so consumers can bind it to their run.
        for (side, revision) in [("base", &options.base), ("head", &options.head)] {
            let commit = run_git_output(&repo, &["rev-parse", &format!("{revision}^{{commit}}")])?;
            assert_eq!(canonical[side]["commit"], commit.trim(), "{side} commit");
        }
        fs::remove_dir_all(repo).map_err(|err| err.to_string())
    }

    /// #18061: the delta records the commits its stages compared. A commit
    /// landing while the binary builds moves `HEAD` and `HEAD~1`; the
    /// artifact must still name the commits pinned before that.
    #[test]
    fn canonical_delta_records_commits_pinned_before_the_run_moves() -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-pinned-commits")?;
        let pinned_base = run_git_output(&repo, &["rev-parse", "HEAD~1"])?;
        let pinned_head = run_git_output(&repo, &["rev-parse", "HEAD"])?;
        let fake = fake_ripr_binary(&repo, "pinned-ripr", MINIMAL_CHECK_JSON, "", 0, None)?
            .display()
            .to_string();
        let mut preparations = 0;
        write_pr_evidence_with_preparer(
            &repo,
            &options,
            |repo| {
                preparations += 1;
                if preparations == 1 {
                    run_git(
                        repo,
                        &["commit", "--no-gpg-sign", "--allow-empty", "-m", "mid-run"],
                    )?;
                    Err("first preparation unavailable".to_string())
                } else {
                    Ok(fake.clone())
                }
            },
            run_ripr_check,
        )?;
        let moved_head = run_git_output(&repo, &["rev-parse", "HEAD"])?;
        assert_ne!(
            moved_head.trim(),
            pinned_head.trim(),
            "fixture must move HEAD"
        );
        let canonical: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(super::super::pr_causal_delta::CANONICAL_DELTA_JSON))
                .map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(canonical["base"]["commit"], pinned_base.trim());
        assert_eq!(canonical["head"]["commit"], pinned_head.trim());
        assert_eq!(canonical["head"]["revision"], "HEAD", "spelling is kept");
        fs::remove_dir_all(repo).map_err(|err| err.to_string())
    }

    #[test]
    fn independent_scoped_preparation_failure_stays_fail_closed() -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-build-failure")?;
        write_repo_file(&repo, PR_CHECK_JSON, "stale")?;
        let mut preparations = 0;
        let error = write_pr_evidence_with_preparer(
            &repo,
            &options,
            |_| {
                preparations += 1;
                Err(format!("sentinel build failure {preparations}"))
            },
            run_ripr_check,
        )
        .err()
        .ok_or("failed build unexpectedly passed")?;
        assert_eq!(preparations, 2);
        assert!(error.contains("sentinel build failure 2"));
        assert!(!error.contains("sentinel build failure 1"));
        assert!(!repo.join(PR_CHECK_JSON).exists());
        let canonical: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(super::super::pr_causal_delta::CANONICAL_DELTA_JSON))
                .map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(canonical["base"]["available"], false);
        assert_eq!(canonical["head"]["available"], false);
        assert_eq!(canonical["coverage"]["complete"], false);
        assert_eq!(canonical["coverage"]["low_coverage_disclosed"], true);
        let packet: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(PR_EVIDENCE_JSON)).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(packet["status"], "error");
        fs::remove_dir_all(repo).map_err(|err| err.to_string())
    }

    #[test]
    fn prepared_binary_is_shared_with_scoped_check_and_snapshot_unknown_stays_visible()
    -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-shared-binary")?;
        let fake = fake_ripr_binary(&repo, "shared-ripr", MINIMAL_CHECK_JSON, "", 0, None)?
            .display()
            .to_string();
        let mut preparations = 0;
        write_pr_evidence_with_preparer(
            &repo,
            &options,
            |_| {
                preparations += 1;
                Ok(fake.clone())
            },
            |repo, options, binary, child_env| {
                assert_eq!(binary, Ok(fake.as_str()));
                run_ripr_check(repo, options, binary, child_env)
            },
        )?;
        assert_eq!(preparations, 1);
        check_pr_evidence(&repo, &options)?;
        let canonical: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(super::super::pr_causal_delta::CANONICAL_DELTA_JSON))
                .map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        // The fake succeeds but does not write pilot snapshots. This must not become complete evidence.
        assert_eq!(canonical["base"]["available"], false);
        assert_eq!(canonical["head"]["available"], false);
        assert_eq!(canonical["coverage"]["complete"], false);
        assert_eq!(canonical["base"]["revision"], "HEAD~1");
        assert_eq!(canonical["head"]["revision"], "HEAD");
        fs::remove_dir_all(repo).map_err(|err| err.to_string())
    }

    #[test]
    fn packet_write_failure_cannot_become_success() -> Result<(), String> {
        let (repo, options) = two_commit_repo("ripr-pr-write-failure")?;
        fs::create_dir_all(repo.join(PR_EVIDENCE_MD)).map_err(|err| err.to_string())?;
        let error = write_pr_evidence_with_preparer(
            &repo,
            &options,
            |_| Err("unavailable test binary".to_string()),
            |_, _, _, _| Ok(MINIMAL_CHECK_JSON.to_string()),
        )
        .err()
        .ok_or("unwritable packet unexpectedly passed")?;
        assert!(error.contains(PR_EVIDENCE_MD));
        fs::remove_dir_all(repo).map_err(|err| err.to_string())
    }

    #[test]
    fn default_child_cache_uses_effective_invoking_root_and_preserves_overrides() {
        let repo = std::env::temp_dir().join("invoking repository");
        let external = std::env::temp_dir()
            .join("external root")
            .display()
            .to_string();
        for configured in [None, Some(""), Some(" \t ")] {
            for root in [".", "nested root", external.as_str()] {
                let expected = if Path::new(root).is_absolute() {
                    Path::new(root).to_path_buf()
                } else {
                    repo.join(root)
                };
                assert_eq!(
                    default_pr_cache_dir(&repo, root, configured),
                    Some(expected.join("target/ripr/cache").display().to_string())
                );
            }
        }
        for configured in ["relative cache", "/explicit cache", "  relative cache  "] {
            assert_eq!(
                default_pr_cache_dir(&repo, "nested root", Some(configured)),
                None
            );
        }
    }

    #[test]
    fn phase_timing_distinguishes_failure_without_changing_result() {
        assert_eq!(
            phase_observation("build", Duration::from_millis(17), false),
            json!({
                "pr_evidence_phase": "build", "elapsed_ms": 17, "outcome": "error"
            })
        );
        assert_eq!(
            timed_phase("sentinel", || Err::<(), _>("native failure".to_string())),
            Err("native failure".to_string())
        );
    }

    #[test]
    fn analysis_trace_relay_is_prefix_only_and_explicitly_bounded() {
        let input = "private diagnostic\nripr_repo_exposure_latency phase=index status=finished duration_ms=7\n ripr_resource_cost_receipt hidden\nripr_resource_cost_receipt_spoof hidden\nripr_resource_cost_receipt {\"schema_version\":\"0.1\"}\n";
        assert_eq!(
            retained_analysis_trace(input),
            vec![
                "ripr_repo_exposure_latency phase=index status=finished duration_ms=7",
                "ripr_resource_cost_receipt {\"schema_version\":\"0.1\"}"
            ]
        );
        let long = format!("ripr_repo_exposure_latency {}", "x".repeat(8192));
        let retained = retained_analysis_trace(&long);
        assert_eq!(retained.len(), 1);
        assert!(retained[0].ends_with(TRUNCATED_MARKER));
        assert!(retained[0].chars().count() < 4200);
        let repeated = "ripr_repo_exposure_latency phase=index\n".repeat(258);
        let retained = retained_analysis_trace(&repeated);
        assert_eq!(retained.len(), 257);
        assert_eq!(
            retained[256],
            "{\"pr_evidence_analysis_trace_omitted_lines\":2}"
        );
    }

    #[test]
    fn analysis_trace_relay_keeps_the_final_resource_receipt_past_the_cap() {
        let receipt = "ripr_resource_cost_receipt token=last {}";
        let mut input = "ripr_repo_exposure_latency phase=index\n".repeat(300);
        input.push_str("ripr_resource_cost_receipt token=earlier {}\n");
        input.push_str(receipt);
        input.push('\n');
        input.push_str(&"ripr_repo_exposure_latency phase=tail\n".repeat(2));
        let retained = retained_analysis_trace(&input);
        assert_eq!(retained.len(), 258);
        assert_eq!(retained[256], receipt);
        assert_eq!(
            retained[257],
            "{\"pr_evidence_analysis_trace_omitted_lines\":47}"
        );
    }

    #[test]
    fn child_failure_reason_drops_trace_lines_and_keeps_the_error() {
        let mut stderr =
            "ripr_repo_exposure_latency phase=index status=ok duration_ms=1\n".repeat(14);
        for trace in [
            "ripr_file_fact_cache_receipt token=t {}",
            "ripr_cache_family_store_receipt token=t {}",
            "ripr_work_counts token=t {}",
            "ripr_resource_cost_receipt token=t {}",
            "ripr_private_memory {}",
        ] {
            stderr.push_str(trace);
            stderr.push('\n');
        }
        stderr.push_str("ripr: the diff could not be read\n");
        let message = format_ripr_check_child_failure(None, "", &stderr);
        assert_eq!(
            message,
            "ripr check for PR evidence failed (native status: unknown)\n\
             ripr: the diff could not be read"
        );
    }

    fn two_commit_repo(name: &str) -> Result<(PathBuf, PrEvidenceOptions), String> {
        let repo = temp_repo(name)?;
        run_git(&repo, &["init"])?;
        run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
        run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
        write_repo_file(&repo, "README.md", "# sample\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        write_repo_file(&repo, "src/lib.rs", "pub fn value() -> u8 { 1 }\n")?;
        run_git(&repo, &["add", "."])?;
        run_git(&repo, &["commit", "--no-gpg-sign", "-m", "add rust"])?;
        Ok((
            repo,
            PrEvidenceOptions {
                base: "HEAD~1".to_string(),
                head: "HEAD".to_string(),
                ..options()
            },
        ))
    }

    fn temp_repo(name: &str) -> Result<PathBuf, String> {
        let unique = format!(
            "{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|err| format!("system clock before epoch: {err}"))?
                .as_nanos()
        );
        let path = env::temp_dir().join(unique);
        fs::create_dir_all(&path).map_err(|err| format!("create {}: {err}", path.display()))?;
        Ok(path)
    }

    fn write_repo_file(repo: &Path, relative: &str, text: &str) -> Result<(), String> {
        let path = repo.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("create {}: {err}", parent.display()))?;
        }
        fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
    }

    fn run_git(repo: &Path, args: &[&str]) -> Result<(), String> {
        run_git_output(repo, args).map(|_| ())
    }

    fn fake_ripr_args() -> Vec<String> {
        vec![
            "check".to_string(),
            "--root".to_string(),
            ".".to_string(),
            "--base".to_string(),
            "origin/main".to_string(),
            "--diff".to_string(),
            "target/ripr/pr/pr.diff".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ]
    }

    struct FakeRiprInvocation {
        binary: String,
        args: Vec<String>,
    }

    fn fake_ripr_invocation(
        repo: &Path,
        name: &str,
        stdout: &str,
        stderr: &str,
        exit_code: i32,
        sleep_seconds: Option<u64>,
    ) -> Result<FakeRiprInvocation, String> {
        let fake = fake_ripr_binary(repo, name, stdout, stderr, exit_code, sleep_seconds)?;
        #[cfg(windows)]
        {
            Ok(FakeRiprInvocation {
                binary: fake.display().to_string(),
                args: fake_ripr_args(),
            })
        }
        #[cfg(not(windows))]
        {
            let mut args = vec![fake.display().to_string()];
            args.extend(fake_ripr_args());
            Ok(FakeRiprInvocation {
                binary: "/bin/sh".to_string(),
                args,
            })
        }
    }

    fn fake_ripr_binary(
        repo: &Path,
        name: &str,
        stdout: &str,
        stderr: &str,
        exit_code: i32,
        sleep_seconds: Option<u64>,
    ) -> Result<PathBuf, String> {
        let path = repo.join(fake_ripr_name(name));
        #[cfg(windows)]
        {
            let mut script = String::from("@echo off\r\n");
            if let Some(seconds) = sleep_seconds {
                script.push_str(&format!(
                    "powershell -NoProfile -Command Start-Sleep -Seconds {seconds}\r\n"
                ));
            }
            if !stdout.is_empty() {
                let stdout_path = path.with_extension("stdout.txt");
                fs::write(&stdout_path, stdout)
                    .map_err(|err| format!("write {}: {err}", stdout_path.display()))?;
                script.push_str("type \"%~dpn0.stdout.txt\"\r\n");
            }
            if !stderr.is_empty() {
                let stderr_path = path.with_extension("stderr.txt");
                fs::write(&stderr_path, stderr)
                    .map_err(|err| format!("write {}: {err}", stderr_path.display()))?;
                script.push_str("type \"%~dpn0.stderr.txt\" 1>&2\r\n");
            }
            script.push_str(&format!("exit /b {exit_code}\r\n"));
            fs::write(&path, script).map_err(|err| format!("write {}: {err}", path.display()))?;
        }
        #[cfg(not(windows))]
        {
            let temp_path = path.with_extension("tmp");
            let mut script = String::from("#!/bin/sh\n");
            if let Some(seconds) = sleep_seconds {
                script.push_str(&format!("sleep {seconds}\n"));
            }
            if !stdout.is_empty() {
                script.push_str(&format!("printf '%s\\n' '{}'\n", sh_single_quote(stdout)));
            }
            if !stderr.is_empty() {
                script.push_str(&format!(
                    "printf '%s\\n' '{}' >&2\n",
                    sh_single_quote(stderr)
                ));
            }
            script.push_str(&format!("exit {exit_code}\n"));
            fs::write(&temp_path, script)
                .map_err(|err| format!("write {}: {err}", temp_path.display()))?;
            let mut permissions = fs::metadata(&temp_path)
                .map_err(|err| format!("metadata {}: {err}", temp_path.display()))?
                .permissions();
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
            fs::set_permissions(&temp_path, permissions)
                .map_err(|err| format!("chmod {}: {err}", temp_path.display()))?;
            fs::rename(&temp_path, &path).map_err(|err| {
                format!(
                    "rename {} to {}: {err}",
                    temp_path.display(),
                    path.display()
                )
            })?;
        }
        Ok(path)
    }

    fn fake_ripr_name(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.cmd")
        } else {
            name.to_string()
        }
    }

    #[cfg(not(windows))]
    fn sh_single_quote(value: &str) -> String {
        value.replace('\'', "'\\''")
    }

    /// The repository's own `ripr.toml` is the policy ripr applies to its
    /// own PR evidence (#16130, public #1693/#1791). Drive the production
    /// producer over a real mixed-language change: the committed policy must
    /// analyze Rust plus preview TypeScript and Python to a complete outcome,
    /// and each narrower policy must leave the omitted adapters as named
    /// `language_adapter_unavailable` limitations.
    #[test]
    fn repository_language_policy_admits_real_mixed_language_change() -> Result<(), String> {
        let _cwd_guard = crate::acquire_test_cwd_read_guard();
        let policy = fs::read_to_string(repo_root()?.join("ripr.toml"))
            .map_err(|error| format!("read repository language policy ripr.toml: {error}"))?;
        // Use the binary the fixture owner built, which is the private
        // default-feature build when RIPR_FIXTURE_BINARY_ISOLATE is set; the
        // producer anchors its default path to the workspace root.
        let binary = crate::test_binary::packed_ripr_binary()?
            .map_or_else(crate::reports::fixtures::ripr_fixture_binary, Ok)?;
        let repo = temp_repo("ripr-pr-repository-language-policy")?;
        let result = (|| {
            run_git(&repo, &["init", "-q"])?;
            run_git(&repo, &["config", "user.email", "ripr-pr@example.invalid"])?;
            run_git(&repo, &["config", "user.name", "RIPR PR Test"])?;
            write_repo_file(&repo, ".gitignore", "target/\n")?;
            write_repo_file(
                &repo,
                "Cargo.toml",
                "[package]\nname = \"mixed-policy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )?;
            for (path, text) in [
                (
                    "src/lib.rs",
                    "pub fn eligible(value: i32) -> bool { value > 0 }\n",
                ),
                (
                    "src/eligible.ts",
                    "export function eligible(value: number): boolean { return value > 0; }\n",
                ),
                (
                    "src/eligible.py",
                    "def eligible(value):\n    return value > 0\n",
                ),
                (
                    "tests/eligible.test.ts",
                    "import { eligible } from '../src/eligible';\ntest('positive value is eligible', () => { expect(eligible(2)).toBe(true); });\n",
                ),
                (
                    "tests/test_eligible.py",
                    "from eligible import eligible\ndef test_positive_value():\n    assert eligible(2)\n",
                ),
            ] {
                write_repo_file(&repo, path, text)?;
            }
            run_git(&repo, &["add", "."])?;
            run_git(&repo, &["commit", "-q", "--no-gpg-sign", "-m", "initial"])?;
            let base = run_git_output(&repo, &["rev-parse", "HEAD"])?
                .trim()
                .to_string();
            for (path, text) in [
                (
                    "src/lib.rs",
                    "pub fn eligible(value: i32) -> bool { value > 1 }\n",
                ),
                (
                    "src/eligible.ts",
                    "export function eligible(value: number): boolean { return value > 1; }\n",
                ),
                (
                    "src/eligible.py",
                    "def eligible(value):\n    return value > 1\n",
                ),
            ] {
                write_repo_file(&repo, path, text)?;
            }
            for (config, omitted) in [
                (policy.as_str(), &[][..]),
                (
                    "[languages]\nenabled = [\"rust\"]\n",
                    &["python", "typescript"][..],
                ),
                (
                    "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
                    &["python"][..],
                ),
            ] {
                write_repo_file(&repo, "ripr.toml", config)?;
                run_git(&repo, &["add", "."])?;
                run_git(
                    &repo,
                    &["commit", "-q", "--no-gpg-sign", "-m", "policy case"],
                )?;
                let options = PrEvidenceOptions {
                    root: ".".to_string(),
                    base: base.clone(),
                    head: run_git_output(&repo, &["rev-parse", "HEAD"])?
                        .trim()
                        .to_string(),
                    check: false,
                };
                write_pr_evidence_with_preparer(
                    &repo,
                    &options,
                    |_| Ok(binary.clone()),
                    run_ripr_check,
                )?;
                let check: Value = serde_json::from_str(
                    &fs::read_to_string(repo.join(PR_CHECK_JSON))
                        .map_err(|error| format!("read {PR_CHECK_JSON}: {error}"))?,
                )
                .map_err(|error| format!("parse {PR_CHECK_JSON}: {error}"))?;
                let outcome = &check["analysis_outcome"];
                let complete = omitted.is_empty();
                let languages = check["findings"]
                    .as_array()
                    .ok_or("check output has no findings array")?
                    .iter()
                    .map(|finding| {
                        (
                            finding["language"].as_str().unwrap_or("").to_string(),
                            finding["language_status"].as_str().map(str::to_string),
                        )
                    })
                    .collect::<BTreeSet<_>>();
                if !languages.iter().any(|(language, _)| language == "rust") {
                    return Err(format!(
                        "{config:?}: real Rust finding missing: {languages:?}"
                    ));
                }
                for language in ["typescript", "python"] {
                    let analyzed = !omitted.contains(&language);
                    let preview_finding =
                        languages.contains(&(language.to_string(), Some("preview".to_string())));
                    if preview_finding != analyzed {
                        return Err(format!(
                            "{config:?}: {language} preview finding present={preview_finding}, expected {analyzed}: {languages:?}"
                        ));
                    }
                }
                let unavailable = outcome["outcome"]["limitations"]
                    .as_array()
                    .ok_or("analysis outcome has no limitations array")?
                    .iter()
                    .filter(|limitation| limitation["kind"] == "language_adapter_unavailable")
                    .filter_map(|limitation| limitation["bounded_detail"].as_str())
                    .collect::<Vec<_>>();
                if outcome["analysis_complete"].as_bool() != Some(complete)
                    || unavailable.len() != omitted.len()
                    || !omitted.iter().all(|language| {
                        unavailable
                            .iter()
                            .any(|detail| detail.starts_with(&format!("{language} changed")))
                    })
                {
                    return Err(format!(
                        "{config:?}: expected complete={complete} with unavailable adapters {omitted:?}, got {outcome}"
                    ));
                }
            }
            Ok(())
        })();
        let cleanup = fs::remove_dir_all(&repo)
            .map_err(|error| format!("cleanup {}: {error}", repo.display()));
        result.and(cleanup)
    }

    #[test]
    fn built_binary_path_honors_absolute_target_dir() -> Result<(), String> {
        let repo = temp_repo("ripr-pr-target-dir")?;
        let cwd = repo.join("subdir");
        let target = repo.join("custom-target");
        let expected = target.join("debug").join(ripr_exe_name());
        assert_eq!(
            built_ripr_binary_path_from_target_dir(&repo, &cwd, Some(target.as_os_str())),
            expected
        );
        fs::remove_dir_all(&repo).map_err(|err| format!("cleanup {}: {err}", repo.display()))?;
        Ok(())
    }
}
