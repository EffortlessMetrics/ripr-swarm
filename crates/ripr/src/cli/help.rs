mod agent;
mod core;
mod overview;
mod policy;
mod pr;
mod reports;
mod rerun;
mod swarm;

use agent::*;
use core::*;
use overview::*;
use policy::*;
use pr::*;
use reports::*;
use rerun::*;
use swarm::*;

use crate::app::annotations::ANNOTATIONS_HELP;
use crate::app::impacted_evidence::IMPACTED_EVIDENCE_HELP;
use crate::app::pr_evidence::PR_EVIDENCE_HELP;
use crate::app::pr_summary::PR_SUMMARY_HELP;
use crate::app::ripr_plus::PLUS_HELP;
use crate::cli::commands::{
    CACHE_CLEAR_HELP, CACHE_EXPORT_HELP, CACHE_STATUS_HELP, CONTINUE_HELP, FEEDBACK_EXPORT_HELP,
    FEEDBACK_RECORD_HELP, RECEIPT_CHECK_HELP, RECEIPT_WRITE_HELP, REPAIR_HELP, STATUS_HELP,
};
use crate::output::first_pr::FIRST_PR_HELP;

/// The command paths that resolve to a flag-documenting help body.
///
/// A path here is the space-separated command as the user types it, which is
/// also the string the CLI names in its own unknown-argument errors. Keeping
/// the list next to [`help_text_for`] lets a test assert that every path a user
/// can mistype still lands on real help.
///
/// Only the flag-parity test used to read it, so it was test-only; production
/// now reads it too: [`render_command_help`] groups these paths by help body
/// to append the catalog `Examples:` section, keeping one path list for both.
const REGISTERED_COMMAND_PATHS: &[&str] = &[
    "agent brief",
    "agent card",
    "agent packet",
    "agent repair",
    "agent receipt",
    "agent review-summary",
    "agent start",
    "agent status",
    "agent stub",
    "agent verify",
    "agent verify-execute",
    "annotations",
    "assistant-loop health",
    "assistant-loop proof",
    "baseline create",
    "baseline diff",
    "baseline update",
    "cache clear",
    "cache export",
    "cache status",
    "calibrate cargo-mutants",
    "check",
    "completions",
    "config show",
    "config validate",
    "context",
    "continue",
    "coverage-grip frontier",
    "diff",
    "capabilities",
    "doctor",
    "evidence-health",
    "explain",
    "feedback export",
    "feedback record",
    "first-action",
    "first-pr",
    "gate",
    "gate evaluate",
    "gate check",
    "impacted-evidence",
    "init",
    "lsp",
    "mcp",
    "outcome",
    "pilot",
    "plus",
    "policy history",
    "policy operations",
    "policy preview-promote",
    "policy promote",
    "policy readiness",
    "policy suppression-health",
    "policy waiver-aging",
    "pr-comments existing",
    "pr-comments plan",
    "pr-comments requests",
    "pr-comments summary",
    "pr-evidence",
    "pr-ledger record",
    "pr-review front-panel",
    "pr-summary",
    "receipt check",
    "receipt write",
    "repair",
    "reports ci-packet",
    "reports ci-summary",
    "reports gap-ledger",
    "reports index",
    "reports kani",
    "reports ts-false-actionable",
    "reports ts-limitations",
    "rerun",
    "review-comments",
    "status",
    "swarm ingest",
    "swarm queue",
    "zero status",
];

/// Resolve a command path to the help body that documents its flags.
///
/// Several subcommand groups (`policy`, `baseline`, `reports`, ...) document
/// every subcommand's flags in one shared body, so those paths all map to the
/// same constant. `None` means the path has no help body to mine for flag
/// suggestions; callers fall back to naming `ripr <path> --help`.
pub(super) fn help_text_for(command: &str) -> Option<&'static str> {
    let help_text = match command {
        "agent card" => AGENT_CARD_HELP,
        "agent stub" => AGENT_STUB_HELP,
        "agent brief" => AGENT_BRIEF_HELP,
        "agent packet" => AGENT_PACKET_HELP,
        "agent repair" => AGENT_REPAIR_HELP,
        "agent receipt" => AGENT_RECEIPT_HELP,
        "agent review-summary" => AGENT_REVIEW_SUMMARY_HELP,
        "agent start" => AGENT_START_HELP,
        "agent status" => AGENT_STATUS_HELP,
        "agent verify" => AGENT_VERIFY_HELP,
        "agent verify-execute" => AGENT_VERIFY_EXECUTE_HELP,
        "annotations" => ANNOTATIONS_HELP,
        "assistant-loop health" | "assistant-loop proof" => ASSISTANT_LOOP_HELP,
        "baseline create" | "baseline diff" | "baseline update" => BASELINE_HELP,
        "cache clear" => CACHE_CLEAR_HELP,
        "cache export" => CACHE_EXPORT_HELP,
        "cache status" => CACHE_STATUS_HELP,
        "calibrate cargo-mutants" => CALIBRATE_HELP,
        "capabilities" => CAPABILITIES_HELP,
        "check" => CHECK_HELP,
        "completions" => COMPLETIONS_HELP,
        "config show" => CONFIG_SHOW_HELP,
        "config validate" => CONFIG_HELP,
        "context" => CONTEXT_HELP,
        "continue" => CONTINUE_HELP,
        "coverage-grip frontier" => COVERAGE_GRIP_HELP,
        "diff" => DIFF_HELP,
        "doctor" => DOCTOR_HELP,
        "evidence-health" => EVIDENCE_HEALTH_HELP,
        "explain" => EXPLAIN_HELP,
        "feedback export" => FEEDBACK_EXPORT_HELP,
        "feedback record" => FEEDBACK_RECORD_HELP,
        "first-action" => FIRST_ACTION_HELP,
        "first-pr" => FIRST_PR_HELP,
        "gate" | "gate check" | "gate evaluate" => GATE_HELP,
        "impacted-evidence" => IMPACTED_EVIDENCE_HELP,
        "init" => INIT_HELP,
        "lsp" => LSP_HELP,
        "mcp" => crate::mcp::MCP_HELP,
        "outcome" => OUTCOME_HELP,
        "pilot" => PILOT_HELP,
        "plus" => PLUS_HELP,
        "policy history"
        | "policy operations"
        | "policy preview-promote"
        | "policy promote"
        | "policy readiness"
        | "policy suppression-health"
        | "policy waiver-aging" => POLICY_HELP,
        "pr-comments plan"
        | "pr-comments existing"
        | "pr-comments requests"
        | "pr-comments summary" => PR_COMMENTS_HELP,
        "pr-evidence" => PR_EVIDENCE_HELP,
        "pr-ledger record" => PR_LEDGER_HELP,
        "pr-review front-panel" => PR_REVIEW_HELP,
        "pr-summary" => PR_SUMMARY_HELP,
        "receipt check" => RECEIPT_CHECK_HELP,
        "receipt write" => RECEIPT_WRITE_HELP,
        "repair" => REPAIR_HELP,
        "reports ci-packet"
        | "reports ci-summary"
        | "reports gap-ledger"
        | "reports index"
        | "reports kani"
        | "reports ts-false-actionable"
        | "reports ts-limitations" => REPORTS_HELP,
        "rerun" => RERUN_HELP,
        "review-comments" => REVIEW_COMMENTS_HELP,
        "status" => STATUS_HELP,
        "swarm ingest" => SWARM_INGEST_HELP,
        "swarm queue" => SWARM_QUEUE_HELP,
        "zero status" => ZERO_HELP,
        _ => return None,
    };
    Some(help_text)
}

/// The command paths [`help_text_for`] can resolve.
pub(super) fn registered_command_paths() -> &'static [&'static str] {
    REGISTERED_COMMAND_PATHS
}

pub(super) fn print_help() {
    println!("{HELP}");
}

pub(super) fn print_help_all() {
    println!("{HELP_ALL}");
}

/// `ripr help workflow [name]`: bounded, non-executing workflow guidance
/// (RIPR-SPEC-0189). The render is pure static text from the typed workflow
/// catalog; it performs no repository discovery, analysis, compilation, test,
/// child-process, network, mutation, or product-artifact work.
pub(super) fn print_workflow(name: Option<&str>) -> Result<(), String> {
    let rendered = match name {
        Some(name) => crate::cli::workflow_catalog::render_workflow(name)?,
        None => crate::cli::workflow_catalog::render_workflow_listing(),
    };
    println!("{rendered}");
    Ok(())
}

/// `ripr check --help` is one screen; `--all` selects the exhaustive reference.
pub(super) fn print_check_help(all: bool) {
    println!("{}", if all { CHECK_HELP } else { CHECK_HELP_SHORT });
}

/// Render a per-command help body with an `Examples:` section built from the
/// command catalog (#9864).
///
/// The catalog `example` field is the single source of truth: this function
/// never authors example text. Every registered command path whose help body
/// is `body` contributes its catalog example, so one shared family body
/// (policy, reports, baseline, ...) shows one runnable example per subcommand
/// it documents. `extra_paths` adds catalog paths whose `--help` prints `body`
/// without being registered flag-documenting paths: family overviews such as
/// `ripr agent --help`, and `gate evaluate`, which prints the `gate` body.
///
/// A body that already carries its own `Examples:` section keeps it untouched:
/// the hand-written `check` examples are richer than the one-line catalog
/// field, and richer hand-written content must not be replaced by thinner
/// generated text.
pub(crate) fn render_command_help(body: &str, extra_paths: &[&str]) -> String {
    if body.contains("\nExamples:\n") {
        return body.to_owned();
    }
    let examples = catalog_examples(body, extra_paths);
    if examples.is_empty() {
        return body.to_owned();
    }
    let mut rendered = String::from(body);
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    rendered.push_str("\nExamples:\n");
    for example in examples {
        rendered.push_str("  ");
        rendered.push_str(example);
        rendered.push('\n');
    }
    rendered
}

/// The catalog `example` strings for every command path whose `--help` renders
/// `body`: the registered paths grouped by body, then any explicit extras.
fn catalog_examples(body: &str, extra_paths: &[&str]) -> Vec<&'static str> {
    let mut examples: Vec<&'static str> = Vec::new();
    for path in registered_command_paths() {
        if help_text_for(path).is_some_and(|known| known == body) {
            push_catalog_example(&mut examples, path);
        }
    }
    for path in extra_paths {
        push_catalog_example(&mut examples, path);
    }
    examples
}

/// Append one path's catalog example, deduplicated; a path with no catalog
/// row or an empty example contributes nothing.
fn push_catalog_example(examples: &mut Vec<&'static str>, path: &str) {
    let Some(example) = catalog_example(path) else {
        return;
    };
    if !example.is_empty() && !examples.contains(&example) {
        examples.push(example);
    }
}

/// The catalog `example` field for one command path: the catalog row looked up
/// by path, then the metadata row joined on the catalog id.
pub(super) fn catalog_example(path: &str) -> Option<&'static str> {
    let entry = crate::cli::command_catalog::catalog()
        .iter()
        .find(|entry| entry.path == path)?;
    crate::cli::command_metadata::metadata_for(entry).map(|metadata| metadata.example)
}

pub(super) fn print_config_help() {
    println!("{}", render_command_help(CONFIG_HELP, &[]));
}

pub(super) fn print_config_show_help() {
    println!("{}", render_command_help(CONFIG_SHOW_HELP, &[]));
}

pub(super) fn print_diff_help() {
    println!("{}", render_command_help(DIFF_HELP, &[]));
}

pub(super) fn print_init_help() {
    println!("{}", render_command_help(INIT_HELP, &[]));
}

pub(super) fn print_pilot_help() {
    println!("{}", render_command_help(PILOT_HELP, &[]));
}

pub(super) fn print_outcome_help() {
    println!("{}", render_command_help(OUTCOME_HELP, &[]));
}

pub(super) fn print_evidence_health_help() {
    println!("{}", render_command_help(EVIDENCE_HEALTH_HELP, &[]));
}

pub(super) fn print_review_comments_help() {
    println!("{}", render_command_help(REVIEW_COMMENTS_HELP, &[]));
}

pub(super) fn print_gate_help() {
    // `ripr gate evaluate --help` and `ripr gate check --help` print this same
    // body; the catalog carries richer examples for those nested paths than
    // the bare `gate` row.
    println!(
        "{}",
        render_command_help(GATE_HELP, &["gate evaluate", "gate check"])
    );
}

/// Help for a group command (`policy`, `reports`, `baseline`, `pr-comments`,
/// `assistant-loop`).
///
/// The group shares one body across its leaves. When the first argument names
/// a registered leaf (`policy readiness`), only that leaf's help prints: its
/// catalog summary, its own usage lines, its own options section, its catalog
/// example, and a pointer to the whole family (#14314, see `help_leaf`).
/// Otherwise the group help prints unchanged.
pub(super) fn print_group_help(group: &str, args: &[String]) {
    let prefix = format!("{group} ");
    let Some(group_body) = registered_command_paths()
        .iter()
        .find(|path| path.starts_with(&prefix))
        .and_then(|path| help_text_for(path))
    else {
        return;
    };
    let leaf_help = args.first().and_then(|leaf| {
        let path = format!("{group} {leaf}");
        if !registered_command_paths().contains(&path.as_str()) {
            return None;
        }
        crate::cli::help_leaf::leaf_help(&path)
    });
    match leaf_help {
        Some(scoped) => println!("{scoped}"),
        None => println!("{}", render_command_help(group_body, &[])),
    }
}

/// The catalog `summary` field for one command path.
pub(super) fn catalog_summary(path: &str) -> Option<&'static str> {
    let entry = crate::cli::command_catalog::catalog()
        .iter()
        .find(|entry| entry.path == path)?;
    crate::cli::command_metadata::metadata_for(entry).map(|metadata| metadata.summary)
}

pub(super) fn print_baseline_help() {
    println!("{}", render_command_help(BASELINE_HELP, &[]));
}

pub(super) fn print_zero_help() {
    println!("{}", render_command_help(ZERO_HELP, &[]));
}

pub(super) fn print_policy_help() {
    println!("{}", render_command_help(POLICY_HELP, &[]));
}

pub(super) fn print_pr_ledger_help() {
    println!("{}", render_command_help(PR_LEDGER_HELP, &[]));
}

#[cfg(test)]
pub(super) fn print_pr_comments_help() {
    println!("{}", render_command_help(PR_COMMENTS_HELP, &[]));
}

pub(super) fn print_pr_review_help() {
    println!("{}", render_command_help(PR_REVIEW_HELP, &[]));
}

pub(super) fn print_coverage_grip_help() {
    println!("{}", render_command_help(COVERAGE_GRIP_HELP, &[]));
}

pub(super) fn print_assistant_loop_help() {
    println!("{}", render_command_help(ASSISTANT_LOOP_HELP, &[]));
}

pub(super) fn print_first_action_help() {
    println!("{}", render_command_help(FIRST_ACTION_HELP, &[]));
}

pub(super) fn print_reports_help() {
    println!("{}", render_command_help(REPORTS_HELP, &[]));
}

pub(super) fn print_calibrate_help() {
    println!("{}", render_command_help(CALIBRATE_HELP, &[]));
}

pub(super) fn print_agent_help() {
    // The family overview: no registered path maps to this body, so the
    // parent's examples are the catalog examples of every agent subcommand.
    println!(
        "{}",
        render_command_help(
            AGENT_HELP,
            &[
                "agent brief",
                "agent card",
                "agent packet",
                "agent repair",
                "agent receipt",
                "agent review-summary",
                "agent start",
                "agent status",
                "agent stub",
                "agent verify",
                "agent verify-execute",
            ],
        )
    );
}

pub(super) fn print_agent_start_help() {
    println!("{}", render_command_help(AGENT_START_HELP, &[]));
}

pub(super) fn print_agent_brief_help() {
    println!("{}", render_command_help(AGENT_BRIEF_HELP, &[]));
}

pub(super) fn print_agent_packet_help() {
    println!("{}", render_command_help(AGENT_PACKET_HELP, &[]));
}

pub(super) fn print_agent_card_help() {
    println!("{}", render_command_help(AGENT_CARD_HELP, &[]));
}

pub(super) fn print_agent_stub_help() {
    println!("{}", render_command_help(AGENT_STUB_HELP, &[]));
}

pub(super) fn print_agent_verify_help() {
    println!("{}", render_command_help(AGENT_VERIFY_HELP, &[]));
}

pub(super) fn print_agent_verify_execute_help() {
    println!("{}", render_command_help(AGENT_VERIFY_EXECUTE_HELP, &[]));
}

pub(super) fn print_agent_receipt_help() {
    println!("{}", render_command_help(AGENT_RECEIPT_HELP, &[]));
}

pub(super) fn print_agent_status_help() {
    println!("{}", render_command_help(AGENT_STATUS_HELP, &[]));
}

pub(super) fn print_agent_review_summary_help() {
    println!("{}", render_command_help(AGENT_REVIEW_SUMMARY_HELP, &[]));
}

pub(super) fn print_agent_repair_help() {
    println!("{}", render_command_help(AGENT_REPAIR_HELP, &[]));
}

pub(super) fn print_swarm_help() {
    // The family overview; the queue/ingest bodies are separate constants.
    println!(
        "{}",
        render_command_help(SWARM_HELP, &["swarm ingest", "swarm queue"])
    );
}

pub(super) fn print_swarm_queue_help() {
    println!("{}", render_command_help(SWARM_QUEUE_HELP, &[]));
}

pub(super) fn print_swarm_ingest_help() {
    println!("{}", render_command_help(SWARM_INGEST_HELP, &[]));
}

pub(super) fn print_explain_help() {
    println!("{}", render_command_help(EXPLAIN_HELP, &[]));
}

pub(super) fn print_context_help() {
    println!("{}", render_command_help(CONTEXT_HELP, &[]));
}

pub(super) fn print_capabilities_help() {
    println!("{}", render_command_help(CAPABILITIES_HELP, &[]));
}

pub(super) fn print_completions_help() {
    println!("{}", render_command_help(COMPLETIONS_HELP, &[]));
}

pub(super) fn print_doctor_help() {
    println!("{}", render_command_help(DOCTOR_HELP, &[]));
}

pub(super) fn print_lsp_help() {
    println!("{}", render_command_help(LSP_HELP, &[]));
}

pub(super) fn print_rerun_help() {
    println!("{}", render_command_help(RERUN_HELP, &[]));
}

/// Test-only access to the two rendered human discovery surfaces, for the
/// projection-agreement checks in `command_metadata` (issue #4823).
#[cfg(test)]
pub(crate) fn discovery_surfaces() -> (&'static str, &'static str) {
    (overview::HELP, overview::HELP_ALL)
}

#[cfg(test)]
mod tests;
