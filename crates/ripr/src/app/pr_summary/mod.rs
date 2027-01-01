//! `ripr pr-summary` — binary-first PR readiness summary (Campaign 31 item 8).
//!
//! Ports the `cargo xtask ripr-pr-summary` report into the `ripr` binary so
//! downstream consumers (e.g. perl-lsp-swarm) can generate their PR readiness
//! packet without compiling their own `xtask`. The xtask wrapper remains as a
//! compatibility shim until downstream consumers migrate.
//!
//! This command composes existing RIPR artifacts (start-here, gap-decision-
//! ledger, repo-exposure, diff-report) into a PR evidence summary. It does NOT
//! run analysis, invoke Cargo, or change gate semantics.

mod io;
mod json;
mod model;
mod render;
mod util;

use io::{load_json, load_saved_report};
pub use json::{build_pr_evidence_summary, render_pr_evidence_summary_json};
pub use model::PrEvidenceSummaryJson;
use model::{InputState, JsonInput};
pub use render::render_evidence_summary_md;
use render::{SummaryRenderInput, render_pr_evidence_summary};
use std::fs;
use std::path::{Path, PathBuf};

use super::subcommand::resolve_selected_root;

const PR_EVIDENCE_JSON: &str = "target/ripr/pr/repo-exposure.json";
const PR_EVIDENCE_MD: &str = "target/ripr/pr/repo-exposure.md";
const REVIEW_COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const REVIEW_COMMENTS_MD: &str = "target/ripr/review/comments.md";
const START_HERE_JSON: &str = "target/ripr/reports/start-here.json";
const START_HERE_MD: &str = "target/ripr/reports/start-here.md";
const PR_SUMMARY_MD: &str = "target/ripr/pr/summary.md";
const PR_EVIDENCE_SUMMARY_JSON: &str = "target/ripr/reports/pr-evidence-summary.json";
const PR_EVIDENCE_SUMMARY_MD: &str = "target/ripr/reports/pr-evidence-summary.md";
const GAP_DECISION_LEDGER_JSON: &str = "target/ripr/reports/gap-decision-ledger.json";
const REPO_EXPOSURE_JSON: &str = "target/ripr/reports/repo-exposure.json";
const DIFF_REPORT_JSON: &str = "target/ripr/reports/diff-report.json";
const ATTEMPT_LEDGER_JSON: &str = "target/ripr/reports/swarm-attempt-ledger.json";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SummaryOptions {
    pub(crate) root: PathBuf,
    pub(crate) check: bool,
    pub(crate) baseline: Option<String>,
}

/// Entry point for `ripr pr-summary`. Composes existing artifacts into a PR
/// readiness summary. Writes three outputs:
/// - `target/ripr/pr/summary.md` (legacy PR evidence summary)
/// - `target/ripr/reports/pr-evidence-summary.json` (v1 JSON)
/// - `target/ripr/reports/pr-evidence-summary.md` (v1 Markdown panel)
///
/// Argv parsing and `--help` live in the CLI adapter
/// (`cli::commands::pr_summary`); this takes parsed options.
pub(crate) fn execute_pr_summary(options: SummaryOptions) -> Result<(), String> {
    let repo = resolve_selected_root(&options.root)?;
    // The selected root owns every input and output. A missing or file-typed
    // root must refuse before any write: `create_dir_all` below would
    // otherwise conjure the missing tree and report a summary of nothing.
    if !repo.is_dir() {
        return Err(format!(
            "pr-summary root {} is not a directory; pass `--root` naming an existing repository directory",
            options.root.display()
        ));
    }
    // Both output directories, before either is written. `--check` only reads
    // the legacy summary, so its directory is not judged then.
    if !options.check {
        crate::atomic_file::ensure_output_tree_contained(&repo, Path::new(PR_SUMMARY_MD))?;
    }
    crate::atomic_file::ensure_output_tree_contained(&repo, Path::new(PR_EVIDENCE_SUMMARY_JSON))?;
    // A baseline the caller named that cannot be used must not silently drop
    // the delta (honest-baseline rule): refuse before anything is written.
    if let Some(baseline) = options.baseline.as_deref() {
        match load_json(&repo, baseline).state {
            InputState::Present => {}
            InputState::Missing => {
                return Err(format!(
                    "pr-summary --baseline {baseline} is missing or unreadable; pass --baseline naming a before-snapshot JSON that exists, or omit it for a summary without gap deltas"
                ));
            }
            InputState::Invalid(reason) => {
                return Err(format!(
                    "pr-summary --baseline {baseline} is not valid JSON ({reason}); pass --baseline naming a before-snapshot JSON written by the command that produced it, or omit it for a summary without gap deltas"
                ));
            }
        }
    }
    let summary = summary_text(&repo);
    let path = repo.join(PR_SUMMARY_MD);
    if options.check {
        check_summary(&path, &summary)?;
    } else {
        write_summary(&path, &summary)?;
    }
    write_evidence_summary_pair(&repo, &options)?;
    Ok(())
}

fn write_evidence_summary_pair(repo: &Path, options: &SummaryOptions) -> Result<(), String> {
    let start_here = load_saved_report(repo, START_HERE_JSON);
    let mut gap_ledger = load_saved_report(repo, GAP_DECISION_LEDGER_JSON);
    // #16512: an unsupported stamped ledger schema is invalid input, so its
    // records and status are never projected into numeric evidence.
    if let Some(Err(message)) = gap_ledger
        .value
        .as_ref()
        .map(crate::output::gap_decision_ledger::validate_stamped_gap_ledger_schema)
    {
        gap_ledger = JsonInput {
            state: InputState::Invalid(message),
            value: None,
        };
    }
    let repo_exposure = load_saved_report(repo, REPO_EXPOSURE_JSON);
    let diff_report = load_saved_report(repo, DIFF_REPORT_JSON);
    let attempt_ledger = load_saved_report(repo, ATTEMPT_LEDGER_JSON);
    let baseline_loaded;
    let baseline_value = if let Some(path) = options.baseline.as_deref() {
        baseline_loaded = load_json(repo, path);
        baseline_loaded.value.as_ref()
    } else {
        None
    };

    let summary_struct = json::build_pr_evidence_summary_for_root(
        repo,
        start_here.value.as_ref(),
        gap_ledger.value.as_ref(),
        repo_exposure.value.as_ref(),
        diff_report.value.as_ref(),
        baseline_value,
        attempt_ledger.value.as_ref(),
    );

    let json_text = render_pr_evidence_summary_json(&summary_struct);
    let json_path = repo.join(PR_EVIDENCE_SUMMARY_JSON);
    write_parented_file(&json_path, PR_EVIDENCE_SUMMARY_JSON, json_text.as_bytes())?;
    println!("Wrote {PR_EVIDENCE_SUMMARY_JSON}");

    let md_text = render_evidence_summary_md(&summary_struct);
    let md_path = repo.join(PR_EVIDENCE_SUMMARY_MD);
    write_parented_file(&md_path, PR_EVIDENCE_SUMMARY_MD, md_text.as_bytes())?;
    println!("Wrote {PR_EVIDENCE_SUMMARY_MD}");
    Ok(())
}

fn summary_text(repo: &Path) -> String {
    let pr_evidence = load_saved_report(repo, PR_EVIDENCE_JSON);
    let review_comments = load_saved_report(repo, REVIEW_COMMENTS_JSON);
    let start_here = load_saved_report(repo, START_HERE_JSON);
    render_pr_evidence_summary(&SummaryRenderInput {
        repo,
        pr_evidence_json: PR_EVIDENCE_JSON,
        review_comments_json: REVIEW_COMMENTS_JSON,
        start_here_json: START_HERE_JSON,
        pr_evidence_md: PR_EVIDENCE_MD,
        review_comments_md: REVIEW_COMMENTS_MD,
        start_here_md: START_HERE_MD,
        pr_summary_md: PR_SUMMARY_MD,
        pr_evidence: &pr_evidence,
        review_comments: &review_comments,
        start_here: &start_here,
    })
}

/// Help body for `ripr pr-summary`. Also the flag source for unknown-argument
/// suggestions; keep accepted flags on option-list lines.
pub(crate) const PR_SUMMARY_HELP: &str = "\
Write the PR evidence summary from existing RIPR artifacts.

Usage: ripr pr-summary [--root <path>] [--check] [--baseline <before.json>]

Options:
  --root <path>        Select the artifact repository (default: current
                       directory).
  --check              Verify the existing summary is up to date.
  --baseline <path>    Before-snapshot JSON for gap delta counts, relative to
                       the selected root.

Relative artifact inputs and all outputs are anchored under --root.
On Windows, drive-relative and root-relative paths (C:repo or \\repo) are rejected.

Outputs:
  target/ripr/pr/summary.md  — legacy PR evidence summary (Markdown)
  target/ripr/reports/pr-evidence-summary.json  — v1 evidence summary (JSON)
  target/ripr/reports/pr-evidence-summary.md  — v1 evidence summary (Markdown panel)
";

fn check_summary(path: &Path, expected: &str) -> Result<(), String> {
    let actual = fs::read_to_string(path).map_err(|err| {
        format!(
            "missing or unreadable {PR_SUMMARY_MD}: {}; run `ripr pr-summary` to write it",
            crate::bounded_input::read_failure_detail(&err)
        )
    })?;
    if actual == expected {
        println!("PR evidence summary contract ok: {PR_SUMMARY_MD}");
        Ok(())
    } else {
        Err(format!("{PR_SUMMARY_MD} is stale; run `ripr pr-summary`"))
    }
}

fn write_summary(path: &Path, summary: &str) -> Result<(), String> {
    write_parented_file(path, PR_SUMMARY_MD, summary)?;
    println!("Wrote {PR_SUMMARY_MD}");
    Ok(())
}

fn write_parented_file(path: &Path, label: &str, contents: impl AsRef<[u8]>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create parent dir for {label}: {err}; check the output directory is writable"))?;
    }
    crate::output::file_write::write(path, contents.as_ref())
        .map_err(|err| format!("failed to write {label}: {err}; check the output path is writable"))
}

#[cfg(test)]
mod tests;
