//! `ripr pr-evidence` — binary-first PR evidence packet (Campaign 31 item 8c).
//!
//! Ports `cargo xtask ripr-pr` into the `ripr` binary so downstream consumers
//! (e.g. perl-lsp-swarm) can generate their PR evidence packet without
//! compiling their own `xtask`. The xtask wrapper remains as a compatibility
//! shim until downstream consumers migrate.
//!
//! Unlike the xtask, this command does NOT shell out to `cargo run -p ripr --
//! check ...`. It calls [`crate::check_workspace_with_config`] directly and renders the
//! resulting [`crate::CheckOutput`] as JSON via `crate::app::render_check_json_unbounded`.
//! This avoids recompilation and keeps the analysis in-process.

use crate::analysis_outcome::AnalysisOutcome;
use crate::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config};
use crate::config::{ConfigLoadFailure, RiprConfig};
use crate::domain::LanguageId;
use crate::output::markdown::{code_span, inline_prose, table_cell_text, table_code_span};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::subcommand::invocation_repo_root;

const DEFAULT_ROOT: &str = ".";
const DEFAULT_BASE: &str = "origin/main";
const DEFAULT_HEAD: &str = "HEAD";
const PR_EVIDENCE_JSON: &str = "target/ripr/pr/repo-exposure.json";
const PR_EVIDENCE_MD: &str = "target/ripr/pr/repo-exposure.md";
const PR_DIFF: &str = "target/ripr/pr/pr.diff";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PrEvidenceOptions {
    pub(crate) root: String,
    /// `true` when `--root` was typed, so a suggested command keeps it even
    /// when it spells the default.
    pub(crate) root_explicit: bool,
    pub(crate) base: String,
    /// `false` when `--base` was omitted: `base` then holds a placeholder
    /// until [`run_pr_evidence`] resolves the repository's default branch.
    pub(crate) base_explicit: bool,
    pub(crate) head: String,
    pub(crate) check: bool,
    pub(crate) canonical_delta: bool,
}

impl Default for PrEvidenceOptions {
    fn default() -> Self {
        Self {
            root: DEFAULT_ROOT.to_string(),
            root_explicit: false,
            base: DEFAULT_BASE.to_string(),
            base_explicit: false,
            head: DEFAULT_HEAD.to_string(),
            check: false,
            canonical_delta: false,
        }
    }
}

/// Entry point for `ripr pr-evidence`. Generates the PR diff, runs an
/// in-process RIPR check within the selected root, and composes the result into a PR
/// evidence packet (`repo-exposure.{json,md}`). Writes:
/// - `target/ripr/pr/pr.diff` (repository-wide diff)
/// - `target/ripr/pr/repo-exposure.json` (PR evidence JSON)
/// - `target/ripr/pr/repo-exposure.md` (PR evidence Markdown)
///
/// When the check fails, an `error` packet is still written so downstream
/// consumers see a contract-valid, actionable artifact rather than a gap.
/// Run `ripr pr-evidence` for parsed options. Argv parsing and `--help` live in
/// the CLI adapter (`cli::commands::pr_evidence`).
pub(crate) fn execute_pr_evidence(
    mut options: PrEvidenceOptions,
    pilot: impl Fn(&Path, &Path) -> Result<(), String>,
) -> Result<(), String> {
    if options.canonical_delta
        && let Some(name) = crate::git::inherited_repository_selector()
    {
        return Err(format!(
            "canonical delta needs the Git history of each selected workspace; unset {name} and rerun `ripr pr-evidence --canonical-delta` from the affected workspace"
        ));
    }
    let repo = invocation_repo_root()?;
    ensure_root_inside_invocation_repo(&repo, &options.root)?;
    if !options.base_explicit {
        // #3952 / RIPR-SPEC-0084: resolve the repository's default branch
        // through the diff loader's authority instead of assuming
        // `origin/main`, which need not exist; nothing resolving is a named
        // failure, never a guessed base recorded in the packet.
        // Resolve from the analysis root, so `--root sub` reads `sub/ripr.toml`
        // (`analysis.base_ref`) the way `ripr check --root sub` does.
        options.base = crate::analysis::resolve_effective_base(
            std::path::Path::new(&options.root),
            None,
            Some(PR_EVIDENCE_GIT_DEADLINE),
        )
        .map_err(|err| {
            format!(
                "pr-evidence: {}",
                crate::git::without_saved_diff_route(&err.to_string())
            )
        })?;
    }
    if options.canonical_delta {
        return write_workspace_delta(&repo, options, pilot);
    }
    if options.check {
        check_pr_evidence(&repo, &options)
    } else {
        write_pr_evidence(&repo, &options)
    }
}

/// Help body for `ripr pr-evidence`. Also the flag source for unknown-argument
/// suggestions; keep accepted flags on option-list lines.
pub(crate) const PR_EVIDENCE_HELP: &str = "\
Write the diff-scoped PR evidence packet for one base and head.

Usage: ripr pr-evidence [--base <rev>] [--head <rev>] [--root <path>]
                        [--check | --canonical-delta]

Options:
  --base <rev>   PR base revision. When omitted, resolved like `ripr check`:
                 `analysis.base_ref` from ripr.toml when set, else origin/HEAD,
                 then origin/main, origin/master, main, master.
  --head <rev>   PR head revision. Defaults to HEAD.
  --root <path>  Workspace to analyze, inside the repository of the current
                 directory (Git history and outputs stay there). Defaults to
                 the current directory.
  --canonical-delta  Compare committed base and head snapshots and write only
                 target/ripr/pr/canonical-delta.json under the selected workspace.
  --check        Verify the existing PR evidence packet is contract-valid.

Outputs:
  target/ripr/pr/repo-exposure.json  — PR evidence JSON packet
  target/ripr/pr/repo-exposure.md   — PR evidence Markdown panel
  target/ripr/pr/pr.diff          — repository-wide PR diff

This packet is diff-scoped and advisory. It does not post review
comments, edit source, or change gate semantics.
";

/// A complete snapshot with no classified seams, for example when a workspace
/// subtree did not exist at the base revision (#18668).
fn empty_complete_snapshot(label: &str) -> Result<super::pr_causal_delta::Snapshot, String> {
    super::pr_causal_delta::parse_snapshot(r#"{"run_status":"complete","seams":[]}"#, label)
}

/// Whether `subtree` is absent at an existing `revision` commit.
/// Empty stdout from `git ls-tree` is absence; git failures stay errors.
fn revision_subtree_absent_at_revision(
    git_root: &Path,
    revision: &str,
    subtree: &str,
) -> Result<bool, String> {
    if subtree.is_empty() {
        return Ok(false);
    }
    let output = crate::git::run_git_output_with_deadline(
        git_root,
        &["--literal-pathspecs", "ls-tree", revision, "--", subtree],
        Some(PR_EVIDENCE_GIT_DEADLINE),
    )
    .map_err(|err| {
        format!(
            "pr-evidence could not run git to inspect {revision}:{subtree}: {}; check that git is installed and on PATH, then rerun",
            crate::git::without_saved_diff_route(&err.to_string())
        )
    })?;
    if output.status.success() {
        return Ok(output.stdout.is_empty());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| format!(" (git: {line})"))
        .unwrap_or_default();
    Err(format!(
        "pr-evidence could not read {revision}:{subtree}{detail}; fix the git failure, then rerun `ripr pr-evidence --canonical-delta`"
    ))
}

/// Pin both revisions before enumerating changed paths or snapshotting either side.
fn write_workspace_delta(
    repo: &Path,
    mut options: PrEvidenceOptions,
    pilot: impl Fn(&Path, &Path) -> Result<(), String>,
) -> Result<(), String> {
    use super::causal_projection::DEFAULT_CANONICAL_DELTA;
    use super::pr_causal_delta::{compare_snapshots, parse_snapshot, record_resolved_commits};

    let root = command_root_path(repo, &options.root);
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    crate::atomic_file::ensure_path_within_root(&root, &path, "canonical delta")?;
    options.base = verify_revision(repo, "--base", &options.base)?;
    options.head = verify_revision(repo, "--head", &options.head)?;
    let prefix = git_prefix(&root)?;
    // Git tree paths are repository-relative. In particular ls-tree launched
    // inside a member would apply that prefix again to the already scoped tree.
    let git_root = crate::git::discovered_work_tree_toplevel(&root, PR_EVIDENCE_GIT_DEADLINE)
        .ok_or_else(|| format!("cannot locate the Git work tree for {}; run the command from the affected workspace", root.display()))?;
    let paths = changed_files(&git_root, &options)?
        .into_iter()
        .filter_map(|path| path.strip_prefix(&prefix).map(str::to_owned))
        .collect();
    let subtree = prefix.trim_end_matches('/');
    let snapshot = |revision: &str, label: &str| {
        if revision_subtree_absent_at_revision(&git_root, revision, subtree)? {
            return empty_complete_snapshot(label);
        }
        // Materialize the whole revision, not only the selected member
        // (#19196): a committed `ripr.toml` or workspace manifest above the
        // member governs it in the checkout, and in the source-repository
        // driver's worktree, so the snapshot must see it too.
        let whole = format!("{revision}^{{tree}}");
        let oid = run_git_output_bytes(
            &git_root,
            &["rev-parse", "--verify", "--end-of-options", &whole],
        )?;
        let tree_oid = std::str::from_utf8(&oid)
            .map_err(|err| format!("decode tree ID: {err}"))?
            .trim();
        let tree_oid = crate::domain::GitObjectId::parse(tree_oid)
            .map_err(|err| format!("resolve {label} tree: {err}"))?;
        let (tree, _cleanup) = crate::analysis::git_candidate_execution::materialize(
            &git_root,
            tree_oid.as_str(),
            Some(PR_EVIDENCE_GIT_DEADLINE),
        )
        .map_err(|err| format!("materialize {label} revision {revision}: {err}"))?;
        // The materialized revision is the whole repository the snapshot may
        // read (#19196). Without a `.git` entry, configuration discovery and
        // Git walk on into the temporary directory's ancestors, so a
        // `ripr.toml` or a repository above it would shape both snapshots.
        // An empty `.git` file ends both walks here; pilot records the
        // current change as unavailable, as it does outside a repository.
        fs::write(tree.join(".git"), "")
            .map_err(|err| format!("bound {label} snapshot tree: {err}"))?;
        // The tree is removed when this snapshot ends, so no later run can
        // read a cache written under it. Write none: a cache base that is
        // never created is also never probed for tracked files, which Git
        // cannot answer behind the empty `.git` (#21567). Cache files the
        // revision itself commits are still refused and reported.
        let _uncached = crate::atomic_file::CacheMutationSuppressed::under(&tree);
        let selected_root = if subtree.is_empty() {
            tree.clone()
        } else {
            tree.join(subtree)
        };
        let output = tree.with_file_name("pilot-output");
        pilot(&selected_root, &output).map_err(|err| format!("{label} snapshot failed: {err}; address the reported error and rerun `ripr pr-evidence --canonical-delta`"))?;
        let exposure_path = output.join("repo-exposure.json");
        let text = fs::read_to_string(&exposure_path)
            .map_err(|err| format!("read {label} snapshot: {err}"))?;
        parse_snapshot(&text, label)
    };
    let base = snapshot(&options.base, "base")?;
    let head = snapshot(&options.head, "head")?;
    let mut delta = compare_snapshots(&options.base, &options.head, &base, &head, &paths);
    // Both revisions were verified as commits above; consumers bind to them.
    record_resolved_commits(
        &mut delta,
        Some(options.base.clone()),
        Some(options.head.clone()),
    );
    write_parented_file(&path, DEFAULT_CANONICAL_DELTA, format!("{delta:#}\n"))?;
    println!("Wrote {}", path.display());
    Ok(())
}

fn write_pr_evidence(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    write_pr_evidence_with_runner(repo, options, |root, patch, config| {
        run_ripr_check(root, patch, config, options)
    })
}

struct PrCheck {
    json: String,
    coverage_warning: Option<String>,
}

fn write_pr_evidence_with_runner(
    repo: &Path,
    options: &PrEvidenceOptions,
    run_check: impl FnOnce(&Path, &Path, &RiprConfig) -> Result<PrCheck, String>,
) -> Result<(), String> {
    // The directory, not the file: the write replaces a link at the file's
    // own name instead of following it.
    if let Some(directory) = Path::new(PR_DIFF).parent() {
        crate::atomic_file::ensure_output_tree_contained(repo, directory)?;
    }
    verify_revision(repo, "--base", &options.base)?;
    verify_revision(repo, "--head", &options.head)?;
    let changed_files = changed_files(repo, options)?;
    write_diff(repo, options)?;
    let result = check_selected_root(repo, options, run_check).and_then(|(check, outside)| {
        write_pr_evidence_packet(repo, options, &changed_files, check.as_ref(), &outside)
            .map_err(|err| {
                // The error packet keeps only the first line, including the recovery step.
                format!(
                    "RIPR check output could not be converted into PR evidence: {}. \
                     Fix the reported error and rerun `ripr pr-evidence` from the original directory \
                     with the same --root, --base and --head. To inspect the range, run \
                     `ripr diff --format json` with those options (use --root . if omitted).",
                    first_line(&err).trim_end_matches(['.', ':'])
                )
            })
    });
    match result {
        Ok(()) => Ok(()),
        Err(err) => write_pr_evidence_error_packet(repo, options, &changed_files, &err),
    }
}

fn git_prefix(root: &Path) -> Result<String, String> {
    let bytes = run_git_output_bytes(root, &["rev-parse", "--show-prefix"])?;
    let prefix = std::str::from_utf8(&bytes).map_err(|err| format!("decode Git prefix: {err}"))?;
    Ok(prefix.strip_suffix('\n').unwrap_or(prefix).to_owned())
}

/// Check the selected workspace with the same language adapters and source
/// selection as `check`. Other options stay fixed for PR evidence. In
/// particular a repository setting must not start an external producer.
fn pr_check_config(root: &Path) -> Result<RiprConfig, String> {
    let loaded = crate::config::load_for_root_failure(root)
        .map_err(|failure| pr_config_error(root, failure))?;
    Ok(RiprConfig {
        languages: loaded.languages,
        languages_enabled_explicit: loaded.languages_enabled_explicit,
        // Keep the loaded-text identity distinct from the effective settings.
        source_path: loaded.source_path,
        source_text: loaded.source_text,
        ..RiprConfig::default()
    })
}

/// A shared packet must not quote source lines or rejected values.
fn pr_config_error(root: &Path, failure: ConfigLoadFailure) -> String {
    let retry = "rerun `ripr pr-evidence` with the same --root, --base and --head";
    let problem = match failure {
        ConfigLoadFailure::DetectedLanguageUnavailable { language, .. } => {
            return format!(
                "The detected {} adapter is unavailable. Please {} and {retry}.",
                language.as_str(),
                language.unavailable_adapter_recovery()
            );
        }
        ConfigLoadFailure::Parse { diagnostic, .. } if diagnostic.kind == "config_syntax" => {
            crate::config::config_error_summary(&diagnostic.message)
        }
        ConfigLoadFailure::Parse { diagnostic, .. } => diagnostic.location.map_or_else(
            || "Invalid ripr.toml".to_string(),
            |loc| {
                format!(
                    "Invalid ripr.toml at line {}, column {}",
                    loc.start.line, loc.start.column
                )
            },
        ),
        ConfigLoadFailure::Read(_) => "Cannot use ripr.toml for the selected workspace".to_string(),
    };
    let validate = crate::output::limited_check::config_validate_command(root);
    format!(
        "{problem}. Run {}, fix the reported problem and {retry}.",
        code_span(&validate)
    )
}

/// The packet keeps repository paths. The checker opens files relative to
/// its selected root, so a nested workspace needs Git's own scoped patch.
fn check_selected_root(
    repo: &Path,
    range: &PrEvidenceOptions,
    run_check: impl FnOnce(&Path, &Path, &RiprConfig) -> Result<PrCheck, String>,
) -> Result<(Option<PrCheck>, Vec<String>), String> {
    let root = command_root_path(repo, &range.root);
    // An explicit base, empty patch or outside-only range still needs a
    // usable selected workspace (#21942).
    let config = pr_check_config(&root)?;
    let prefix = git_prefix(&root)?;
    if prefix.is_empty() {
        return Ok((
            Some(run_check(&root, &repo.join(PR_DIFF), &config)?),
            Vec::new(),
        ));
    }

    // Include deletions and both sides of moves in the disclosure, without
    // changing the packet's ACMR inventory or its digest.
    let names = run_git_output_bytes(
        repo,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            crate::git::SUBMODULE_POINTERS_ONLY,
            &format!("{}...{}", range.base, range.head),
        ],
    )?;
    let outside: Vec<_> = decode_changed_files(&names)?
        .into_iter()
        .filter(|path| !path.starts_with(&prefix))
        .collect();
    let text = crate::analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
        &root,
        &range.base,
        &range.head,
        Some(PR_EVIDENCE_GIT_DEADLINE),
        None,
    )
    .map_err(|err| err.to_string())?;
    if text.is_empty() && !outside.is_empty() {
        // No local input. Sending an empty file through the range checker
        // here would incorrectly announce that the entire range was empty.
        return Ok((None, outside));
    }
    let patch = super::temp_diff::write_temporary_diff_file(&text)?;
    let result = run_check(&root, &patch, &config);
    let _ = fs::remove_file(&patch);
    if let Some(parent) = patch.parent() {
        let _ = fs::remove_dir(parent);
    }
    Ok((Some(result?), outside))
}

#[cfg(test)]
fn write_pr_evidence_from_check_json(
    repo: &Path,
    options: &PrEvidenceOptions,
    check_json: &str,
) -> Result<(), String> {
    verify_revision(repo, "--base", &options.base)?;
    verify_revision(repo, "--head", &options.head)?;

    let changed_files = changed_files(repo, options)?;
    write_diff(repo, options)?;
    let check = PrCheck {
        json: check_json.to_string(),
        coverage_warning: None,
    };
    write_pr_evidence_packet(repo, options, &changed_files, Some(&check), &[])
}

fn write_pr_evidence_packet(
    repo: &Path,
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check: Option<&PrCheck>,
    outside: &[String],
) -> Result<(), String> {
    let check_value: Option<Value> = check
        .map(|check| serde_json::from_str(&check.json))
        .transpose()
        .map_err(|err| format!("ripr check output was not valid JSON: {err}"))?;
    // A downstream consumer may run the candidate from the packet directory's
    // workspace without retaining --root. Only offer a command there when
    // its file names resolve against the same directory as the check.
    let local_commands = options.root == DEFAULT_ROOT
        || fs::canonicalize(repo)
            .ok()
            .zip(fs::canonicalize(command_root_path(repo, &options.root)).ok())
            .is_some_and(|(cwd, selected)| cwd == selected);
    let packet = scoped_pr_evidence_packet(
        options,
        changed_files,
        check_value.as_ref(),
        check.and_then(|check| check.coverage_warning.as_deref()),
        outside,
        local_commands,
    );
    let json_text = serde_json::to_string_pretty(&packet)
        .map_err(|err| format!("serialize PR evidence packet: {err}"))?;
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
    Err(reject_pr_evidence_error_packet(&packet).unwrap_or_else(|| {
        "PR evidence producer failed; review-comments must not run: unknown producer error"
            .to_string()
    }))
}

/// Return the fail-closed error for a producer error packet, if present.
///
/// This is the single status-level actionability authority shared by the
/// public `ripr pr-evidence` command and the xtask compatibility wrapper.
pub fn reject_pr_evidence_error_packet(packet: &Value) -> Option<String> {
    (packet.get("status").and_then(Value::as_str) == Some("error")).then(|| {
        format!(
            "PR evidence producer failed; review-comments must not run: {}",
            packet["warnings"]
                .as_array()
                .and_then(|warnings| warnings.first())
                .and_then(|warning| warning["message"].as_str())
                .unwrap_or("unknown producer error")
        )
    })
}

fn check_pr_evidence(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    verify_revision(repo, "--base", &options.base)?;
    verify_revision(repo, "--head", &options.head)?;
    let changed_files = changed_files(repo, options)?;
    let json_path = repo.join(PR_EVIDENCE_JSON);
    let markdown_path = repo.join(PR_EVIDENCE_MD);
    let text = fs::read_to_string(&json_path)
        .map_err(|err| {
        format!(
            "missing or unreadable {PR_EVIDENCE_JSON}: {}; run `ripr pr-evidence` with the same --base, --head and --root to write it, then rerun with --check",
            crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    let packet: Value = serde_json::from_str(&text)
        .map_err(|err| format!("{PR_EVIDENCE_JSON} is not valid JSON: {err}; regenerate it with `ripr pr-evidence` (same --base, --head and --root), then rerun with --check"))?;
    if let Some(error) = reject_pr_evidence_error_packet(&packet) {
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

/// Refuse a `--base` / `--head` that git cannot resolve to a commit (#14076
/// follow-up). The refusal names the flag and the next step. It does not
/// print the Debug-formatted git argv or empty stdout/stderr blocks; the one
/// useful line of git's own stderr is kept so a non-repository or a broken
/// object store is still visible.
fn verify_revision(repo: &Path, flag: &str, rev: &str) -> Result<String, String> {
    let commit = format!("{rev}^{{commit}}");
    let output = crate::git::run_git_output_with_deadline(
        repo,
        &["rev-parse", "--verify", "--end-of-options", commit.as_str()],
        Some(PR_EVIDENCE_GIT_DEADLINE),
    )
    .map_err(|err| {
        format!(
            "pr-evidence could not run git to resolve {flag} `{rev}`: {}; check that git is installed and on PATH, then rerun",
            crate::git::without_saved_diff_route(&err.to_string())
        )
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("not a git repository") {
        return Err(format!(
            "pr-evidence needs a git repository, and {} is not inside one; run it from inside the repository, or pass `--root <path>` naming a directory inside it",
            repo.display()
        ));
    }
    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| format!(" (git: {line})"))
        .unwrap_or_default();
    Err(format!(
        "pr-evidence {flag} `{rev}` does not resolve to a commit{detail}; check the spelling (`git branch --list` shows local branches), fetch the ref if it lives on a remote, or pass `{flag} <rev>` naming a commit this repository has"
    ))
}

fn changed_files(repo: &Path, options: &PrEvidenceOptions) -> Result<Vec<String>, String> {
    // Raw NUL-delimited inventory (#4006): `-z` output is never C-quoted,
    // so exotic names survive byte-exact; parsing rules come from the
    // shared authority in `decode_changed_files`, not from line splitting
    // here. The `--diff-filter=ACMR` scope contract is unchanged.
    // Keep gitlinks in the inventory just as the saved packet diff does (#8209).
    let range = format!("{}...{}", options.base, options.head);
    let output = run_git_output_bytes(
        repo,
        &[
            "diff",
            "--name-only",
            "-z",
            "--diff-filter=ACMR",
            crate::git::SUBMODULE_POINTERS_ONLY,
            range.as_str(),
        ],
    )?;
    decode_changed_files(&output)
}

/// Decode raw `--name-only -z` bytes through the shared NUL path-record
/// authority (#4006). Strict: non-UTF-8 or empty records fail loudly
/// instead of collapsing through lossy conversion.
fn decode_changed_files(output: &[u8]) -> Result<Vec<String>, String> {
    crate::analysis::parse_git_path_records(output)
        .map_err(|err| format!("pr-evidence changed-file inventory: {err}"))
        .and_then(|paths| {
            paths
                .iter()
                .map(|path| {
                    path.to_str().map(str::to_string).ok_or_else(|| {
                        format!(
                            "pr-evidence changed-file inventory: decoded path {} is not valid UTF-8",
                            path.display()
                        )
                    })
                })
                .collect()
        })
}

fn write_diff(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    let out = repo.join(PR_DIFF);
    // Route the packet diff through the shared pinned Git assembly (issue
    // #3930) rather than restating flags: ambient presentation helpers
    // (external diff, textconv, color) must not change what the packet
    // records. `--binary` stays the caller extra and the evidence path
    // selects three context lines (the pre-#3930 presentation); the
    // assembly pins `-c core.quotePath=true`, `--no-ext-diff`,
    // `--no-textconv`, `--no-color`, `--src-prefix=a/`,
    // `--dst-prefix=b/`, and `--inter-hunk-context=0`.
    let diff = crate::analysis::load_pr_evidence_diff_range(repo, &options.base, &options.head)?;
    write_parented_file(&out, PR_DIFF, diff)
}

/// A check can be complete for the requested language scope while the
/// PR packet describes a wider diff. Use the adapter's actual decisions,
/// including partial language rows, without matching the patterns again.
fn coverage_warning(outcome: Option<&AnalysisOutcome>) -> Option<String> {
    let unavailable = || {
        Some(
            "Language coverage is unavailable. Verify coverage before interpreting the gap counts."
                .to_string(),
        )
    };
    let Some(AnalysisOutcome {
        language_view: Some(view),
        changed_lines: Some(index),
        limitations,
        ..
    }) = outcome
    else {
        return unavailable();
    };
    if view.rows.is_empty() {
        return unavailable();
    }
    let limited: Vec<_> = view
        .rows
        .iter()
        .filter(|row| !row.status.is_complete_for_aggregate())
        .map(|row| format!("{} ({})", row.label, row.status.as_str()))
        .collect();
    if !limited.is_empty() {
        return Some(format!(
            "Analysis was incomplete for {}. Verify the affected changes before interpreting the gap counts.",
            limited.join(", ")
        ));
    }

    // A scope note also covers files excluded before adapter intake, such
    // as generated sources marked by Git attributes. Only files retained
    // for dispatch have entries we can use to name a language setting.
    if !limitations
        .iter()
        .any(|note| note.kind.is_requested_scope_note())
    {
        return None;
    }
    let settings: BTreeSet<_> = index
        .changed_files()
        .filter_map(|(path, _)| index.configured_exclusion_of(path))
        .collect();
    let detail = if settings.is_empty() {
        String::new()
    } else {
        format!(
            " Matching settings include {}.",
            settings.into_iter().collect::<Vec<_>>().join(", ")
        )
    };
    Some(format!(
        "The requested check scope excluded changed files.{detail} The counts cover only the selected files. Review the remaining changes separately."
    ))
}

/// Run the RIPR check in-process and return the JSON rendering. This replaces
/// the xtask's subprocess with a direct call to [`crate::check_workspace_with_config`].
fn run_ripr_check(
    root: &Path,
    patch: &Path,
    config: &RiprConfig,
    options: &PrEvidenceOptions,
) -> Result<PrCheck, String> {
    let input = CheckInput {
        root: root.to_path_buf(),
        base: None,
        diff_file: Some(patch.to_path_buf()),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        perl_facts_path: None,
        suppression_policy: None,
        git_timeout: None,
        git_candidate: None,
        scope: crate::analysis::DiffScopeFilter::default(),
    };
    let typed_root = options.root_explicit.then_some(options.root.as_str());
    let output = crate::analysis::with_git_range_input(
        &options.base,
        &options.head,
        crate::analysis::GitRangeScope::WholeRepository,
        typed_root,
        || check_workspace_with_config(input, config),
    )?;
    // #5203: the internal packet input renders unbounded. Routing counts
    // the full finding set; the external findings-array byte budget must
    // not silently truncate the counts this packet routes from (Codex P1:
    // a bounded prefix under-counted severe gaps with no disclosure).
    Ok(PrCheck {
        json: crate::app::render_check_json_unbounded(&output),
        coverage_warning: coverage_warning(output.analysis_outcome.as_ref()),
    })
}

/// `pr-evidence` reads Git history and writes `target/ripr/pr/` from the
/// invocation directory, and analyzes the `--root` workspace with that diff.
/// A `--root` outside the invocation repository would pair one repository's
/// diff with another's source and stamp the packet with the selected root,
/// so a clean-looking packet could describe a change it never read. Refuse
/// a missing, file-typed, or foreign root before any Git read or write.
fn ensure_root_inside_invocation_repo(repo: &Path, root: &str) -> Result<(), String> {
    let root_path = command_root_path(repo, root);
    if !root_path.is_dir() {
        return Err(format!(
            "pr-evidence root {root} is not a directory; pass `--root` naming an existing \
             directory inside the repository you run `ripr pr-evidence` from"
        ));
    }
    let same_directory = match (fs::canonicalize(repo), fs::canonicalize(&root_path)) {
        (Ok(repo), Ok(root)) => repo == root,
        _ => false,
    };
    if same_directory {
        return Ok(());
    }
    let toplevel =
        |dir: &Path| crate::git::discovered_work_tree_toplevel(dir, PR_EVIDENCE_GIT_DEADLINE);
    match (toplevel(repo), toplevel(&root_path)) {
        (Some(invocation), Some(selected)) if invocation == selected => Ok(()),
        _ => Err(format!(
            "pr-evidence root {root} is not inside the Git work tree of the current directory \
             ({}); pr-evidence reads history and writes target/ripr/pr/ from the current \
             directory; run it from the repository that contains the root \
             (for example `cd <repository> && ripr pr-evidence --root <member>`)",
            repo.display()
        )),
    }
}

fn command_root_path(repo: &Path, root: &str) -> PathBuf {
    let root_path = Path::new(root);
    if root_path.is_absolute() {
        root_path.to_path_buf()
    } else {
        repo.join(root_path)
    }
}

/// Strict UTF-8 git capture for this file's tests; production callers decode
/// bytes at the call site.
#[cfg(test)]
fn run_git_output(repo: &Path, args: &[&str]) -> Result<String, String> {
    String::from_utf8(run_git_output_bytes(repo, args)?)
        .map_err(|err| format!("git {} produced non-UTF-8 output: {err}", args.join(" ")))
}

/// Cooperative deadline for every git probe in this file (#2303, #4363).
/// PR evidence answers bounded revision and path-inventory questions; a hung
/// git must not pin the command. One minute matches the other bounded git
/// consumers.
const PR_EVIDENCE_GIT_DEADLINE: Duration = Duration::from_mins(1);

/// Capture raw git stdout bytes through this file's single git call site
/// (#4006). Path inventories decode through the shared NUL authority at
/// the call site; tests keep the strict UTF-8 wrapper above. The
/// spawn goes through the shared `crate::git` deadline and process-owner
/// authority (#4363).
fn run_git_output_bytes(repo: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    run_git_output_bytes_within(repo, args, PR_EVIDENCE_GIT_DEADLINE)
}

/// [`run_git_output_bytes`] with the deadline as a parameter, so a test can
/// prove the deadline reaches the git runner.
fn run_git_output_bytes_within(
    repo: &Path,
    args: &[&str],
    deadline: Duration,
) -> Result<Vec<u8>, String> {
    let output =
        crate::git::run_git_output_with_deadline(repo, args, Some(deadline)).map_err(|err| {
            format!(
                "failed to run git {}: {}; fix the git failure, then rerun the command",
                args.join(" "),
                crate::git::without_saved_diff_route(&err.to_string())
            )
        })?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!(
            "git {} failed\nstdout:\n{stdout}\nstderr:\n{stderr}",
            args.join(" ")
        ))
    }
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

#[cfg(test)]
fn pr_evidence_packet(
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check_value: &Value,
) -> Value {
    scoped_pr_evidence_packet(options, changed_files, Some(check_value), None, &[], true)
}

fn scoped_pr_evidence_packet(
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check: Option<&Value>,
    coverage_warning: Option<&str>,
    outside: &[String],
    local_commands: bool,
) -> Value {
    let check_value = check.unwrap_or(&Value::Null);
    let check_summary = check_value.get("summary").and_then(Value::as_object);
    // Candidate-actionable eligibility (#3281): PR routing counts current
    // candidate-side obligations, not base-side evidence. Recompute the
    // three severe-gap classes from the findings array when it is present;
    // fall back to the classification summary only when it is not.
    let candidate_current_counts =
        check_value
            .get("findings")
            .and_then(Value::as_array)
            .map(|findings| {
                let mut weakly_exposed = 0;
                let mut reachable_unrevealed = 0;
                let mut no_static_path = 0;
                for finding in findings {
                    if finding.get("source_currentness").and_then(Value::as_str)
                        != Some("candidate_current")
                    {
                        continue;
                    }
                    match finding.get("classification").and_then(Value::as_str) {
                        Some("weakly_exposed") => weakly_exposed += 1,
                        Some("reachable_unrevealed") => reachable_unrevealed += 1,
                        Some("no_static_path") => no_static_path += 1,
                        _ => {}
                    }
                }
                (weakly_exposed, reachable_unrevealed, no_static_path)
            });
    let (weakly_exposed, reachable_unrevealed, no_static_path) = candidate_current_counts
        .unwrap_or_else(|| {
            (
                count_field(check_summary, "weakly_exposed"),
                count_field(check_summary, "reachable_unrevealed"),
                count_field(check_summary, "no_static_path"),
            )
        });
    let severe_gaps = weakly_exposed + reachable_unrevealed + no_static_path;
    let ripr_severe_gap = severe_gaps > 0;
    let mut warnings = Vec::new();
    for path in outside {
        warnings.push(json!({
            "kind": "other",
            "message": format!("{path:?} was not analyzed because it is outside the selected root. Run `ripr pr-evidence` from the repository root to include it."),
            "path": path,
        }));
    }
    let warning = if crate::output::gate::discloses_incomplete_analysis_outcome(check_value) {
        Some(
            "Analysis was incomplete. Inspect `ripr diff` for limitations before interpreting the gap counts.",
        )
    } else {
        coverage_warning
    };
    if let Some(message) = warning {
        warnings.push(json!({
            "kind": "other",
            "message": message,
            "path": null
        }));
    }
    if check.is_some() && check_summary.is_none() {
        warnings.push(json!({
            "kind": "invalid_json",
            "message": "RIPR check output did not include a summary object.",
            "path": null
        }));
    }

    let limited = warning.is_some() || !outside.is_empty();
    let routing_reason = if ripr_severe_gap {
        json!("ripr severe gap")
    } else if limited {
        json!("analysis incomplete")
    } else {
        Value::Null
    };
    // Only observed eligible gaps require targeted mutation. A coverage
    // limitation is not a candidate and cannot make a fast-only route safe.
    let mut targeted_mutation_route = if ripr_severe_gap && !local_commands {
        json!({
            "status": "static_limitation",
            "candidates": [],
            "limitations": [{
                "kind": "different_workspace_root",
                "message": "Mutation paths are relative to the selected root. Run ripr pr-evidence from that workspace to obtain local commands."
            }]
        })
    } else {
        targeted_mutation_route(check_value, ripr_severe_gap)
    };
    if limited && let Some(limitations) = targeted_mutation_route["limitations"].as_array_mut() {
        limitations.push(json!({
            "kind": "incomplete_analysis",
            "message": "The gap counts cover only analyzed changes. See the PR evidence warnings."
        }));
    }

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
                "label": if limited { "Repository PR diff" } else { "Analyzed PR diff" },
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
        // The gap still requires targeted review. A predicate in another
        // language cannot supply a Rust mutation command.
        if crate::analysis::route(Path::new(file)) != Some(LanguageId::Rust)
            || finding
                .get("language")
                .is_some_and(|language| language != "rust")
        {
            limitations.push(json!({
                "kind": "no_safe_candidate",
                "family": family,
                "message": "Only Rust source supports a Cargo mutation command. Review this gap with the source language's tools."
            }));
            continue;
        }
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
                "label": "Repository PR diff",
                "path": PR_DIFF,
                "kind": "other",
                "scope": "diff",
                "available": true
            }
        ],
        "warnings": [
            {
                "kind": "tool_error",
                "message": first_line(error),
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

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .unwrap_or("RIPR PR evidence generation did not complete.")
        .to_string()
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

fn validate_targeted_mutation_route(summary: &Map<String, Value>, violations: &mut Vec<String>) {
    let Some(route) = summary
        .get("targeted_mutation_route")
        .and_then(Value::as_object)
    else {
        violations.push("summary.targeted_mutation_route is missing or not an object".to_string());
        return;
    };
    match route.get("status").and_then(Value::as_str) {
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
        "- root: {}\n",
        code_span(string_field(packet, "root", "."))
    ));
    out.push_str(&format!(
        "- base: {}\n",
        code_span(string_field(packet, "base", DEFAULT_BASE))
    ));
    out.push_str(&format!(
        "- head: {}\n",
        code_span(string_field(packet, "head", DEFAULT_HEAD))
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
        "- routing_reason: {}\n\n",
        code_span(routing_reason)
    ));
    render_targeted_mutation_route(
        &mut out,
        summary.and_then(|summary| summary.get("targeted_mutation_route")),
    );

    out.push_str("## Artifacts\n\n");
    out.push_str("| Artifact | Path | Scope | Available |\n");
    out.push_str("| --- | --- | --- | --- |\n");
    if let Some(artifacts) = packet.get("artifacts").and_then(Value::as_array) {
        for artifact in artifacts {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                table_cell_text(string_field(artifact, "label", "artifact")),
                table_code_span(string_field(artifact, "path", "unknown")),
                table_cell_text(string_field(artifact, "scope", "unknown")),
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
                inline_prose(string_field(warning, "kind", "warning")),
                inline_prose(string_field(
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

fn render_targeted_mutation_route(out: &mut String, route: Option<&Value>) {
    let Some(route) = route.and_then(Value::as_object) else {
        return;
    };
    let status = route
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    out.push_str(&format!("- route: {}\n", code_span(status)));
    if let Some(candidates) = route.get("candidates").and_then(Value::as_array) {
        for candidate in candidates {
            let Some(candidate) = candidate.as_object() else {
                continue;
            };
            out.push_str(&format!(
                "- candidate: {}:{} {} -> {}\n- command: {}\n- expected: {}\n",
                code_span(
                    candidate
                        .get("file")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                ),
                candidate.get("line").and_then(Value::as_u64).unwrap_or(0),
                inline_prose(candidate.get("from").and_then(Value::as_str).unwrap_or("?")),
                inline_prose(candidate.get("to").and_then(Value::as_str).unwrap_or("?")),
                code_span(
                    candidate
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                ),
                inline_prose(
                    candidate
                        .get("expected_observation")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                )
            ));
        }
    }
    if let Some(limitations) = route.get("limitations").and_then(Value::as_array) {
        for limitation in limitations {
            out.push_str(&format!(
                "- limitation: {}\n",
                code_span(
                    limitation
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("no safe candidate")
                )
            ));
        }
    }
    out.push('\n');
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

/// Publish one packet file through the shared atomic writer: the bytes go to
/// a same-directory temporary file that then replaces the destination. An
/// interrupted or failed run leaves the previous complete file (or none), so
/// a reader such as `ripr pr-evidence check` or a later CI step never sees a
/// truncated packet, panel or diff.
fn write_parented_file(path: &Path, label: &str, contents: impl AsRef<[u8]>) -> Result<(), String> {
    crate::atomic_file::write(path, contents.as_ref(), label)
}

#[cfg(test)]
mod tests;
