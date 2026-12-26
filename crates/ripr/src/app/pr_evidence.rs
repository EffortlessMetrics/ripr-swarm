//! `ripr pr-evidence` — binary-first PR evidence packet (Campaign 31 item 8c).
//!
//! Ports `cargo xtask ripr-pr` into the `ripr` binary so downstream consumers
//! (e.g. perl-lsp-swarm) can generate their PR evidence packet without
//! compiling their own `xtask`. The xtask wrapper remains as a compatibility
//! shim until downstream consumers migrate.
//!
//! Unlike the xtask, this command does NOT shell out to `cargo run -p ripr --
//! check ...`. It calls [`crate::check_workspace`] directly and renders the
//! resulting [`crate::CheckOutput`] as JSON via `crate::app::render_check_json_unbounded`.
//! This avoids recompilation and keeps the analysis in-process.

use crate::app::{CheckInput, Mode, OutputFormat, check_workspace};
use crate::config::{load_for_root, repo_exposure_config_identity_hash};
use crate::output::markdown::{code_span, inline_prose, table_cell_text, table_code_span};
use crate::review_input::{
    CanonicalFindingIndexV1, REVIEW_INDEX_MAX_BYTES, REVIEW_INDEX_MAX_ENTRIES,
    REVIEW_INDEX_SCHEMA_VERSION, REVIEW_INPUT_PROJECTION_LIMIT, REVIEW_INPUT_SCHEMA_VERSION,
    REVIEW_INPUT_SELECTION_POLICY, REVIEW_INPUT_SELECTION_POLICY_VERSION, ReviewInputV1,
    canonical_projection, canonical_projection_all, canonical_projection_from_index,
    canonical_root_identity,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::subcommand::invocation_repo_root;

const DEFAULT_ROOT: &str = ".";
const DEFAULT_BASE: &str = "origin/main";
const DEFAULT_HEAD: &str = "HEAD";
const PR_EVIDENCE_JSON: &str = "target/ripr/pr/repo-exposure.json";
const PR_EVIDENCE_MD: &str = "target/ripr/pr/repo-exposure.md";
const PR_CHECK_JSON: &str = "target/ripr/pr/check.json";
const PR_CHECK_SUBJECT_SCHEMA_VERSION: &str = "ripr.pr_check_subject.v1";
const PR_CHECK_SUBJECT_JSON: &str = "target/ripr/pr/check.subject.json";
const PR_REVIEW_INPUT_JSON: &str = "target/ripr/pr/review-input.json";
const PR_DIFF: &str = "target/ripr/pr/pr.diff";
const REVIEW_INPUT_MAX_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PrEvidenceOptions {
    pub(crate) root: String,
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
            base: DEFAULT_BASE.to_string(),
            base_explicit: false,
            head: DEFAULT_HEAD.to_string(),
            check: false,
            canonical_delta: false,
        }
    }
}

/// Entry point for `ripr pr-evidence`. Generates the PR diff, runs an
/// in-process RIPR check over that diff, and composes the result into a PR
/// evidence packet (`repo-exposure.{json,md}`). Writes:
/// - `target/ripr/pr/pr.diff` (analyzed diff)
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
  target/ripr/pr/pr.diff          — analyzed PR diff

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
    let prefix = run_git_output_bytes(&root, &["rev-parse", "--show-prefix"])?;
    let prefix = std::str::from_utf8(&prefix).map_err(|err| format!("decode Git prefix: {err}"))?;
    let prefix = prefix.strip_suffix('\n').unwrap_or(prefix);
    // Git tree paths are repository-relative. In particular ls-tree launched
    // inside a member would apply that prefix again to the already scoped tree.
    let git_root = crate::git::discovered_work_tree_toplevel(&root, PR_EVIDENCE_GIT_DEADLINE)
        .ok_or_else(|| format!("cannot locate the Git work tree for {}; run the command from the affected workspace", root.display()))?;
    let paths = changed_files(&git_root, &options)?
        .into_iter()
        .filter_map(|path| path.strip_prefix(prefix).map(str::to_owned))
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
    write_pr_evidence_with_runner(repo, options, run_ripr_check)
}

fn write_pr_evidence_with_runner(
    repo: &Path,
    options: &PrEvidenceOptions,
    run_check: impl FnOnce(&Path, &PrEvidenceOptions) -> Result<String, String>,
) -> Result<(), String> {
    verify_revision(repo, "--base", &options.base)?;
    verify_revision(repo, "--head", &options.head)?;
    let changed_files = changed_files(repo, options)?;
    write_diff(repo, options)?;
    match run_check(repo, options) {
        Ok(check_json) => {
            match write_pr_evidence_packet(repo, options, &changed_files, &check_json) {
                Ok(()) => Ok(()),
                Err(err) => write_pr_evidence_error_packet(
                    repo,
                    options,
                    &changed_files,
                    &format!("RIPR check output could not be converted into PR evidence: {err}"),
                ),
            }
        }
        Err(err) => write_pr_evidence_error_packet(repo, options, &changed_files, &err),
    }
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
    if !check_value.is_object() {
        return Err("ripr check output must be a JSON object".to_string());
    }
    let packet = pr_evidence_packet(options, changed_files, &check_value);
    let json_text = serde_json::to_string_pretty(&packet)
        .map_err(|err| format!("serialize PR evidence packet: {err}"))?;
    let markdown = render_pr_evidence_markdown(&packet);
    let check_json_text = format!(
        "{}\n",
        serde_json::to_string_pretty(&check_value)
            .map_err(|err| format!("serialize canonical check output: {err}"))?
    );
    let root = repo
        .join(&options.root)
        .canonicalize()
        .map_err(|err| format!("resolve review input root failed: {err}"))?;
    let config = load_for_root(&root)?;
    let canonical_diff = fs::read(repo.join(PR_DIFF))
        .map_err(|err| format!("read canonical diff for check subject binding: {err}"))?;
    let findings = check_value
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| "ripr check output findings must be an array".to_string())?;
    let entries = canonical_projection_all(findings, &root)
        .map_err(|error| format!("derive canonical finding index: {error}"))?;
    if entries.len() > REVIEW_INDEX_MAX_ENTRIES {
        return Err("canonical finding index exceeds entry limit".to_string());
    }
    let encoded_entries = serde_json::to_vec(&entries)
        .map_err(|error| format!("serialize canonical finding index: {error}"))?;
    if encoded_entries.len() > REVIEW_INDEX_MAX_BYTES {
        return Err(format!(
            "canonical finding index exceeds byte limit ({} > {})",
            encoded_entries.len(),
            REVIEW_INDEX_MAX_BYTES
        ));
    }
    let index = CanonicalFindingIndexV1 {
        schema_version: REVIEW_INDEX_SCHEMA_VERSION.to_string(),
        total_finding_count: entries.len() as u64,
        index_sha256: format!("sha256:{:x}", Sha256::digest(&encoded_entries)),
        entries,
    };
    let mut subject = json!({
        "schema_version": PR_CHECK_SUBJECT_SCHEMA_VERSION,
        "root_identity": canonical_root_identity(&root),
        "base_sha": resolve_revision(repo, &options.base, "commit")?,
        "head_sha": resolve_revision(repo, &options.head, "commit")?,
        "head_tree": resolve_revision(repo, &options.head, "tree")?,
        "check_sha256": format!("sha256:{:x}", Sha256::digest(check_json_text.as_bytes())),
        "check_byte_count": check_json_text.len(),
        "check_schema": check_value.get("schema_version").cloned().unwrap_or(Value::Null),
        "mode": check_value.get("mode").cloned().unwrap_or(Value::Null),
        "canonical_diff_sha256": format!("sha256:{:x}", Sha256::digest(&canonical_diff)),
        "configuration_fingerprint": repo_exposure_config_identity_hash(&config),
        "analyzer_generation": crate::review_input::REVIEW_ANALYZER_GENERATION,
        "analysis_outcome": check_value.get("analysis_outcome").cloned().unwrap_or(Value::Null),
        "canonical_finding_index": serde_json::to_value(&index)
            .map_err(|error| format!("serialize canonical finding index: {error}"))?,
        "canonical_finding_index_entry_count": findings.len(),
        "canonical_finding_index_byte_count": encoded_entries.len(),
    });
    let review_input = producer_review_input(&check_value, repo, options, &subject)?;
    let review_input_text = format!(
        "{}\n",
        serde_json::to_string_pretty(&review_input)
            .map_err(|err| format!("serialize producer review input: {err}"))?
    );
    subject["review_input_sha256"] = json!(format!(
        "sha256:{:x}",
        Sha256::digest(review_input_text.as_bytes())
    ));
    subject["review_input_byte_count"] = json!(review_input_text.len());
    for field in [
        "projected_finding_count",
        "projection_limit",
        "projection_truncated",
        "projection_selection_policy",
        "projection_selection_policy_version",
    ] {
        subject[field] = review_input[field].clone();
    }
    let subject_text = format!(
        "{}\n",
        serde_json::to_string_pretty(&subject)
            .map_err(|err| format!("serialize check subject receipt: {err}"))?
    );

    write_parented_file(&repo.join(PR_CHECK_JSON), PR_CHECK_JSON, check_json_text)?;
    write_parented_file(
        &repo.join(PR_REVIEW_INPUT_JSON),
        PR_REVIEW_INPUT_JSON,
        review_input_text,
    )?;
    write_parented_file(
        &repo.join(PR_CHECK_SUBJECT_JSON),
        PR_CHECK_SUBJECT_JSON,
        subject_text,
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

fn producer_review_input(
    check: &Value,
    repo: &Path,
    options: &PrEvidenceOptions,
    subject: &Value,
) -> Result<Value, String> {
    let findings = check
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| "ripr check output findings must be an array".to_string())?;
    let root = repo
        .join(&options.root)
        .canonicalize()
        .map_err(|err| format!("resolve review input root failed: {err}"))?;
    let projected = canonical_projection(findings, &root)
        .map_err(|error| format!("derive review input projection: {error}"))?;
    let projected_count = projected.len();
    let total_finding_count = findings.len();
    let analysis_complete = check
        .get("analysis_outcome")
        .and_then(|outcome| outcome.get("analysis_complete"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let projection_truncated = projected_count < total_finding_count;
    let findings_value = serde_json::to_value(projected)
        .map_err(|error| format!("serialize review input projection: {error}"))?;
    let projection_bytes = serde_json::to_vec(&findings_value)
        .map_err(|err| format!("serialize producer review input digest: {err}"))?;
    let canonical_diff = fs::read(repo.join(PR_DIFF))
        .map_err(|err| format!("read canonical diff for review input binding: {err}"))?;
    if projection_bytes.len() > REVIEW_INPUT_MAX_BYTES {
        return Err(format!(
            "producer review input exceeds {REVIEW_INPUT_MAX_BYTES} byte limit"
        ));
    }
    let input = json!({
        "schema_version": REVIEW_INPUT_SCHEMA_VERSION,
        "mode": check["mode"],
        "root_identity": canonical_root_identity(&root),
        "base_sha": subject["base_sha"],
        "head_sha": subject["head_sha"],
        "head_tree": subject["head_tree"],
        "check_sha256": subject["check_sha256"],
        "canonical_diff_sha256": format!("sha256:{:x}", Sha256::digest(canonical_diff)),
        "analysis_complete": analysis_complete,
        "total_finding_count": total_finding_count,
        "projected_finding_count": projected_count,
        "projection_limit": REVIEW_INPUT_PROJECTION_LIMIT,
        "projection_truncated": projection_truncated,
        "projection_selection_policy": REVIEW_INPUT_SELECTION_POLICY,
        "projection_selection_policy_version": REVIEW_INPUT_SELECTION_POLICY_VERSION,
        "reviewed_count": projected_count,
        "projection_sha256": format!("sha256:{:x}", Sha256::digest(&projection_bytes)),
        "findings": findings_value,
    });
    let typed: ReviewInputV1 = serde_json::from_value(input)
        .map_err(|error| format!("producer review input does not match ReviewInputV1: {error}"))?;
    serde_json::to_value(typed)
        .map_err(|error| format!("serialize typed producer review input: {error}"))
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
    if !violations.is_empty() {
        return Err(format!(
            "PR evidence contract violations:\n{}",
            violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    validate_producer_artifacts(repo, options)?;
    println!("PR evidence contract ok: {PR_EVIDENCE_JSON}");
    Ok(())
}

fn validate_producer_artifacts(repo: &Path, options: &PrEvidenceOptions) -> Result<(), String> {
    let check_path = repo.join(PR_CHECK_JSON);
    let subject_path = repo.join(PR_CHECK_SUBJECT_JSON);
    let review_input_path = repo.join(PR_REVIEW_INPUT_JSON);
    let (check_digest, check_byte_count) = digest_file(&check_path)
        .map_err(|error| format!("missing or unreadable {PR_CHECK_JSON}: {error}"))?;
    let subject_bytes = fs::read(&subject_path)
        .map_err(|error| format!("missing or unreadable {PR_CHECK_SUBJECT_JSON}: {error}"))?;
    let review_input_bytes = fs::read(&review_input_path)
        .map_err(|error| format!("missing or unreadable {PR_REVIEW_INPUT_JSON}: {error}"))?;
    let subject: Value = serde_json::from_slice(&subject_bytes)
        .map_err(|error| format!("{PR_CHECK_SUBJECT_JSON} is not valid JSON: {error}"))?;
    let review_input: ReviewInputV1 = serde_json::from_slice(&review_input_bytes)
        .map_err(|error| format!("{PR_REVIEW_INPUT_JSON} is not valid ReviewInputV1: {error}"))?;
    if subject.get("schema_version").and_then(Value::as_str)
        != Some(PR_CHECK_SUBJECT_SCHEMA_VERSION)
    {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} schema_version is unsupported"
        ));
    }
    let expected_root = repo
        .join(&options.root)
        .canonicalize()
        .map_err(|error| format!("resolve producer evidence root: {error}"))?;
    let expected_root = canonical_root_identity(&expected_root);
    let expected_base_sha = resolve_revision(repo, &options.base, "commit")?;
    let expected_head_sha = resolve_revision(repo, &options.head, "commit")?;
    let expected_head_tree = resolve_revision(repo, &options.head, "tree")?;
    for (field, actual, expected) in [
        (
            "root_identity",
            subject.get("root_identity").and_then(Value::as_str),
            Some(expected_root.as_str()),
        ),
        (
            "base_sha",
            subject.get("base_sha").and_then(Value::as_str),
            Some(expected_base_sha.as_str()),
        ),
        (
            "head_sha",
            subject.get("head_sha").and_then(Value::as_str),
            Some(expected_head_sha.as_str()),
        ),
        (
            "head_tree",
            subject.get("head_tree").and_then(Value::as_str),
            Some(expected_head_tree.as_str()),
        ),
    ] {
        if actual != expected {
            return Err(format!(
                "{PR_CHECK_SUBJECT_JSON} {field} does not match the requested revision"
            ));
        }
    }
    for (field, subject_value, review_value) in [
        (
            "root_identity",
            subject.get("root_identity").and_then(Value::as_str),
            review_input.root_identity.as_str(),
        ),
        (
            "base_sha",
            subject.get("base_sha").and_then(Value::as_str),
            review_input.base_sha.as_str(),
        ),
        (
            "head_sha",
            subject.get("head_sha").and_then(Value::as_str),
            review_input.head_sha.as_str(),
        ),
        (
            "head_tree",
            subject.get("head_tree").and_then(Value::as_str),
            review_input.head_tree.as_str(),
        ),
        (
            "check_sha256",
            subject.get("check_sha256").and_then(Value::as_str),
            review_input.check_sha256.as_str(),
        ),
        (
            "canonical_diff_sha256",
            subject.get("canonical_diff_sha256").and_then(Value::as_str),
            review_input.canonical_diff_sha256.as_str(),
        ),
        (
            "mode",
            subject.get("mode").and_then(Value::as_str),
            review_input.mode.as_str(),
        ),
    ] {
        if subject_value != Some(review_value) {
            return Err(format!(
                "{PR_CHECK_SUBJECT_JSON} {field} contradicts {PR_REVIEW_INPUT_JSON}"
            ));
        }
    }
    if subject.get("check_sha256").and_then(Value::as_str) != Some(&check_digest) {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} check_sha256 does not match {PR_CHECK_JSON}"
        ));
    }
    if subject.get("check_byte_count").and_then(Value::as_u64) != Some(check_byte_count) {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} check_byte_count does not match {PR_CHECK_JSON}"
        ));
    }
    let index: CanonicalFindingIndexV1 = subject
        .get("canonical_finding_index")
        .cloned()
        .ok_or_else(|| format!("{PR_CHECK_SUBJECT_JSON} is missing canonical_finding_index"))
        .and_then(|value| {
            serde_json::from_value(value).map_err(|error| {
                format!("{PR_CHECK_SUBJECT_JSON} canonical_finding_index is invalid: {error}")
            })
        })?;
    let expected_projection = canonical_projection_from_index(&index)
        .map_err(|error| format!("validate canonical finding index: {error}"))?;
    if subject
        .get("canonical_finding_index_entry_count")
        .and_then(Value::as_u64)
        != Some(index.entries.len() as u64)
    {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} canonical finding index entry count is contradictory"
        ));
    }
    let encoded_index = serde_json::to_vec(&index.entries)
        .map_err(|error| format!("serialize canonical finding index: {error}"))?;
    if subject
        .get("canonical_finding_index_byte_count")
        .and_then(Value::as_u64)
        != Some(encoded_index.len() as u64)
    {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} canonical finding index byte count is contradictory"
        ));
    }
    let actual_projection = review_input.findings.clone();
    if actual_projection != expected_projection {
        return Err(format!(
            "{PR_REVIEW_INPUT_JSON} is not the canonical projection"
        ));
    }
    if subject.get("review_input_sha256").and_then(Value::as_str)
        != Some(&format!("sha256:{:x}", Sha256::digest(&review_input_bytes)))
    {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} review_input_sha256 does not match {PR_REVIEW_INPUT_JSON}"
        ));
    }
    if subject
        .get("review_input_byte_count")
        .and_then(Value::as_u64)
        != Some(review_input_bytes.len() as u64)
    {
        return Err(format!(
            "{PR_CHECK_SUBJECT_JSON} review_input_byte_count does not match {PR_REVIEW_INPUT_JSON}"
        ));
    }
    Ok(())
}

fn digest_file(path: &Path) -> Result<(String, u64), String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(file);
    let mut digest = Sha256::new();
    let mut byte_count = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("read {} failed: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        byte_count = byte_count
            .checked_add(read as u64)
            .ok_or_else(|| format!("byte count overflow for {}", path.display()))?;
    }
    Ok((format!("sha256:{:x}", digest.finalize()), byte_count))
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

/// Run the RIPR check in-process and return the JSON rendering. This replaces
/// the xtask's `cargo run -p ripr -- check ...` subprocess with a direct call
/// to [`crate::check_workspace`], avoiding recompilation. The diff written by
/// [`write_diff`] is passed via `--diff`, matching the xtask's scope.
fn run_ripr_check(repo: &Path, options: &PrEvidenceOptions) -> Result<String, String> {
    let diff_path = repo.join(PR_DIFF);
    let root_path = command_root_path(repo, &options.root);
    let input = CheckInput {
        root: root_path,
        base: None,
        diff_file: Some(diff_path),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        perl_facts_path: None,
        suppression_policy: None,
        git_timeout: None,
        git_candidate: None,
        scope: crate::analysis::DiffScopeFilter::default(),
    };
    let output = crate::analysis::with_git_range_input(&options.base, &options.head, || {
        check_workspace(input)
    })?;
    // #5203: the internal packet input renders unbounded. Routing counts
    // the full finding set; the external findings-array byte budget must
    // not silently truncate the counts this packet routes from (Codex P1:
    // a bounded prefix under-counted severe gaps with no disclosure).
    Ok(crate::app::render_check_json_unbounded(&output))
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

fn resolve_revision(repo: &Path, revision: &str, object: &str) -> Result<String, String> {
    let expression = format!("{revision}^{{{object}}}");
    let bytes = run_git_output_bytes(repo, &["rev-parse", "--verify", expression.as_str()])?;
    std::str::from_utf8(&bytes)
        .map(|output| output.trim().to_string())
        .map_err(|error| format!("invalid UTF-8 in git revision: {error}"))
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

fn pr_evidence_packet(
    options: &PrEvidenceOptions,
    changed_files: &[String],
    check_value: &Value,
) -> Value {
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
