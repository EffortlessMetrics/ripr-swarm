//! `ripr reports ci-summary`: the generated workflow's step summary.
//!
//! The `Add RIPR advisory summary` step of `ripr init --ci github` used to
//! be 1,266 lines of shell and jq that every adopting repository committed
//! and nobody could read. This renderer prints the same Markdown from the
//! same artifacts, so the step is one command. Reads only; it never runs
//! analysis, edits source, or decides pass/fail.
//!
//! Field fallbacks and `repo_relative` rewriting follow [`jq`]'s model of
//! what the retired shell printed. Full reports are named for the
//! `ripr-reports` artifact rather than inlined (#14301), except the opt-in
//! comment publish plan. Changed-behavior source
//! snippets and Why values use the shared Markdown code-span renderer so
//! source backticks remain literal; other fields retain the legacy
//! `markdown_inline` spelling.

pub(crate) mod annotations;
pub(crate) mod gate_verdict;
mod headline;
mod jq;

/// The inline-comment mode a raw `RIPR_COMMENT_MODE` value means: surrounding
/// whitespace is ignored and empty means `off` (#11146). The summary and the
/// packet's plan stage both read the value through this, so they cannot
/// disagree about whether comments are planned or what mode is planned.
pub(crate) fn effective_comment_mode(raw: &str) -> &str {
    match raw.trim() {
        "" => "off",
        mode => mode,
    }
}

/// A report's path inside the `ripr-reports` artifact. The generated
/// workflow uploads `target/ripr` and `target/ci`, and `upload-artifact`
/// roots the archive at their common parent, so `target/ripr/x.md` is
/// `ripr/x.md` in the downloaded artifact.
fn artifact_path(path: &str) -> &str {
    path.strip_prefix("target/").unwrap_or(path)
}

#[cfg(test)]
mod tests;

use crate::agent::loop_commands::{
    PILOT_BEFORE_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_PACKET_ARTIFACT,
    WORKFLOW_AGENT_RECEIPT_ARTIFACT, WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT,
    WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT,
};
use crate::app::agent_review_summary::NO_RECEIPT_BEFORE_REPAIR;
use crate::output::first_pr::{
    MANUAL_RECEIPT_LABEL, MANUAL_VERIFY_LABEL, RECEIPT_AFTER_VERIFY_LABEL,
    REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP, VERIFY_AFTER_EDIT_LABEL,
};
use crate::output::markdown::code_span;
use crate::output::sarif::{SARIF_RESULTS_BYTES_ENV, sarif_results_cut};
use jq::{Doc, Fail, Inline, Q, RepoRelative, captured, inline};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// A per-object predicate that can fail the way a jq filter does.
type ObjectTest<'a> = dyn Fn(&serde_json::Map<String, Value>) -> Result<bool, Fail> + 'a;

const REPORTS: &str = "target/ripr/reports";
const START_HERE_JSON: &str = "target/ripr/reports/start-here.json";
/// Policy report categories the fold has read, one bit each. Several files
/// can belong to one category (promotion), so presence is tracked per
/// category rather than per file.
const READINESS: u8 = 1;
const OPERATIONS: u8 = 2;
const HISTORY: u8 = 4;
const PROMOTION: u8 = 8;
const SUPPRESSION: u8 = 16;
const PREVIEW: u8 = 32;
const WAIVER: u8 = 64;
/// The categories every producer run emits. Preview packets depend on the
/// enabled languages and waiver aging on a PR ledger, so their absence is not
/// a gap; they still keep the fold open when present and not clean.
const REQUIRED_POLICY_REPORTS: u8 = READINESS | OPERATIONS | HISTORY | PROMOTION | SUPPRESSION;
const START_HERE_MD: &str = "target/ripr/reports/start-here.md";
const INDEX_JSON: &str = "target/ripr/reports/index.json";
const INDEX_MD: &str = "target/ripr/reports/index.md";
const FRONT_PANEL_JSON: &str = "target/ripr/reports/pr-review-front-panel.json";
const FRONT_PANEL_MD: &str = "target/ripr/reports/pr-review-front-panel.md";
const FIRST_ACTION_JSON: &str = "target/ripr/reports/first-useful-action.json";
const FIRST_ACTION_MD: &str = "target/ripr/reports/first-useful-action.md";
const PILOT_SUMMARY_MD: &str = "target/ripr/pilot/pilot-summary.md";
const PILOT_SUMMARY_JSON: &str = "target/ripr/pilot/pilot-summary.json";
const LEDGER_JSON: &str = "target/ripr/reports/pr-evidence-ledger.json";
const LEDGER_MD: &str = "target/ripr/reports/pr-evidence-ledger.md";
const COMMENTS_JSON: &str = "target/ripr/review/comments.json";
/// The producer check document the PR-guidance step renders (#11161). When
/// the producer refused to run, this envelope is the only place that names
/// the cause; every downstream packet degrades to a missing/blocked state.
const CHECK_JSON: &str = "target/ripr/pr/check.json";
const GATE_JSON: &str = gate_verdict::GATE_DECISION_JSON;
const GATE_MD: &str = "target/ripr/reports/gate-decision.md";
const DELTA_JSON: &str = "target/ripr/reports/baseline-debt-delta.json";
const DELTA_MD: &str = "target/ripr/reports/baseline-debt-delta.md";
const ZERO_JSON: &str = "target/ripr/reports/ripr-zero-status.json";
const ZERO_MD: &str = "target/ripr/reports/ripr-zero-status.md";
const POLICY_PROMOTION_MODES: [&str; 4] = [
    "visible-only",
    "acknowledgeable",
    "baseline-check",
    "calibrated-gate",
];

/// Everything the step summary reads besides the artifacts under `root`.
#[derive(Debug, Clone)]
pub(crate) struct CiSummaryInput {
    pub(crate) root: PathBuf,
    /// The PR base branch the missing-start-here route names.
    pub(crate) base_ref: String,
    /// `GITHUB_EVENT_NAME`, empty outside GitHub Actions. A set event other
    /// than `pull_request` has no pull request to analyze (#14148).
    pub(crate) event_name: String,
    /// `RIPR_UPLOAD_SARIF == "true"`.
    pub(crate) upload_sarif: bool,
    /// `github.event_name == "pull_request"`. The packet renders the diff
    /// SARIF on a pull request and the repo seam SARIF otherwise (#14300),
    /// so an absent file is expected only for the other event.
    pub(crate) pull_request: bool,
    /// `RIPR_GATE_BASELINE` is set.
    pub(crate) gate_baseline: bool,
    /// `RIPR_GATE_MODE` is not blank. When false the policy
    /// and governance sections are folded (#11217).
    pub(crate) gate_configured: bool,
    /// `RIPR_GATE_MODE` as set, unvalidated. Names an unknown mode as the
    /// cause when no gate decision was written (#14081).
    pub(crate) gate_mode: String,
    /// `RIPR_COMMENT_MODE`, `off` when unset.
    pub(crate) comment_mode: String,
    /// The enabled language names `ripr doctor --json` reports.
    pub(crate) configured_languages: Vec<String>,
}

fn single_report(doc: &Doc) -> Option<&Value> {
    match doc.values.as_slice() {
        [report] if !doc.broken && report.is_object() => Some(report),
        _ => None,
    }
}

/// What the summary says in place of `blocked` for a start-here packet that
/// read the analysis and found nothing with a ready repair (#20339).
const MANUAL_REVIEW: &str =
    "manual review needed; no finding on this change comes with a ready repair";

/// `blocked` in this summary means the pull request analysis did not run. A
/// packet whose inputs were read and only lack a ready repair is not that.
fn packet_needs_manual_review(doc: &Doc) -> bool {
    single_report(doc).is_some_and(|packet| {
        packet["status"] == "blocked"
            && packet["selected"]["state"] == "blocked_artifact"
            && crate::output::first_pr::needs_manual_review(&packet["selected"])
    })
}

fn python_gap_id(id: &Value) -> bool {
    id.as_str().is_some_and(|id| id.starts_with("gap:python:"))
}

fn stale_saved_action(action: &Value, root: &Path, event_base: Option<&str>) -> bool {
    // The Python ledger producer stamps actionable selections with both the
    // canonical gap and the input kind. Losing the latter cannot waive its check.
    (action["status"] == "actionable"
        && python_gap_id(&action["selected"]["canonical_gap_id"])
        && action["selected"]["source"] != "gap_ledger")
        || crate::output::first_useful_action::saved_python_action_is_stale(
            action, root, event_base,
        )
}

/// Panel paths retain the invocation's spelling. For a relative `--root repo`,
/// a checkout input named from its parent starts with `repo/` too.
fn panel_checkout_path(root: &Path, panel: &Value, name: &str) -> Option<PathBuf> {
    let declared = Path::new(panel["root"].as_str()?);
    let declared = declared.strip_prefix(".").unwrap_or(declared);
    let path = Path::new(name);
    let path = path.strip_prefix(".").unwrap_or(path);
    let local = if !declared.is_absolute() && !path.is_absolute() {
        path.strip_prefix(declared).ok()?
    } else {
        path
    };
    crate::output::first_useful_action::checkout_ledger_path(root, local.to_str()?)
}

/// Replay the existing panel producer against its declared checkout inputs.
/// The JSON and Markdown destinations are independent CLI options. Comparing
/// rendered Markdown bytes keeps a different writer's copy out of navigation.
fn panel_input(
    root: &Path,
    panel: &Value,
    out_md: &str,
) -> crate::output::pr_review_front_panel::PrReviewFrontPanelInput {
    use crate::output::pr_review_front_panel::{PanelInputError, PrReviewFrontPanelInput};
    let path = |key: &str| panel["inputs"][key].as_str().map(str::to_owned);
    let load = |key: &str| {
        let name = path(key)?;
        Some(match panel_checkout_path(root, panel, &name) {
            Some(path) => crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
                PanelInputError {
                    not_found: err.kind() == std::io::ErrorKind::NotFound,
                    message: err.to_string(),
                }
            }),
            None => Err(PanelInputError {
                not_found: true,
                message: format!("Unavailable checkout input: {name}"),
            }),
        })
    };
    let read = |key| load(key).map(|result| result.map_err(|err| err.message));
    PrReviewFrontPanelInput {
        root: panel["root"].as_str().unwrap_or_default().to_owned(),
        generated_at: panel["generated_at"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        out_md_path: out_md.to_owned(),
        pr_guidance_path: path("pr_guidance"),
        first_action_path: path("first_action"),
        assistant_proof_path: path("assistant_proof"),
        assistant_health_path: path("assistant_health"),
        ledger_path: path("ledger"),
        baseline_delta_path: path("baseline_delta"),
        zero_status_path: path("zero_status"),
        gate_decision_path: path("gate_decision"),
        recommendation_calibration_path: path("recommendation_calibration"),
        mutation_calibration_path: path("mutation_calibration"),
        coverage_frontier_path: path("coverage_frontier"),
        receipt_path: path("receipt"),
        pr_guidance_json: read("pr_guidance"),
        first_action_json: read("first_action"),
        assistant_proof_json: load("assistant_proof"),
        assistant_health_json: read("assistant_health"),
        ledger_json: read("ledger"),
        baseline_delta_json: read("baseline_delta"),
        zero_status_json: read("zero_status"),
        gate_decision_json: read("gate_decision"),
        recommendation_calibration_json: read("recommendation_calibration"),
        mutation_calibration_json: read("mutation_calibration"),
        coverage_frontier_json: read("coverage_frontier"),
        receipt_json: read("receipt"),
    }
}

/// The report files one render reads under the checkout, and the ones it
/// refused to read (#17514). Every report read, listing and presence check
/// goes through here; the panel replay's declared inputs are contained by
/// `checkout_ledger_path`.
struct ReportFiles {
    root: PathBuf,
    refused: RefCell<BTreeMap<String, &'static str>>,
}

impl ReportFiles {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            refused: RefCell::default(),
        }
    }

    /// The contained regular file at `name`; a refused one is recorded.
    fn path(&self, name: &str) -> Option<PathBuf> {
        crate::atomic_file::contained_report_file(&self.root, name).unwrap_or_else(|reason| {
            self.refused.borrow_mut().insert(name.to_string(), reason);
            None
        })
    }

    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        crate::bounded_input::read_repository_file_bytes(self.path(name)?).ok()
    }

    fn doc(&self, name: &str) -> Option<Doc> {
        self.path(name).map(|path| Doc::read(&path))
    }

    /// The contained directory at `name`; a refused one is recorded.
    fn directory(&self, name: &str) -> Option<PathBuf> {
        crate::atomic_file::contained_report_directory(&self.root, name).unwrap_or_else(|reason| {
            self.refused.borrow_mut().insert(name.to_string(), reason);
            None
        })
    }

    /// Whether anything sits at `name`, readable or not. A refused link counts;
    /// a file seen only through a directory outside the root does not.
    fn occupied(&self, name: &str) -> bool {
        let leaf = self.root.join(name).symlink_metadata();
        match crate::atomic_file::contained_report_file(&self.root, name) {
            Ok(_) => leaf.is_ok(),
            Err(reason) => {
                self.refused.borrow_mut().insert(name.to_string(), reason);
                leaf.is_ok_and(|metadata| metadata.file_type().is_symlink())
            }
        }
    }
}

#[derive(Default)]
struct PanelPresentation {
    blocked_gate: bool,
    json: bool,
    markdown: bool,
}

fn panel_presentation(
    doc: &Doc,
    root: &Path,
    gate_mode: &str,
    event_base: Option<&str>,
) -> Option<PanelPresentation> {
    use crate::output::first_useful_action::same_artifact_path;
    use crate::output::pr_review_front_panel::{
        build_pr_review_front_panel_report, render_pr_review_front_panel_json,
        render_pr_review_front_panel_markdown,
    };
    let panel = single_report(doc)?;
    let issue = panel.get("top_issue")?;
    let from_action = if issue.is_null() {
        if panel["kind"] != "pr_review_front_panel" {
            return None;
        }
        false
    } else {
        let source = issue["source"].as_str()?;
        let input = match source {
            "first_useful_action" => "first_action",
            "gap_decision_ledger" => "ledger",
            "pr_guidance" | "gate_decision" | "baseline_delta" | "assistant_health" => source,
            _ => return None,
        };
        let path = issue["source_artifact"].as_str()?;
        if path.trim().is_empty()
            || !same_artifact_path(root, path, panel["inputs"][input].as_str()?)
        {
            return None;
        }
        input == "first_action"
    };
    let md_path = panel["artifacts"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|item| {
                item["group"] == "start_here" && item["label"] == "PR review front panel"
            })
        })
        .and_then(|item| item["path"].as_str());
    let markdown = md_path
        .and_then(|path| panel_checkout_path(root, panel, path))
        .filter(|path| {
            root.join(FRONT_PANEL_MD)
                .canonicalize()
                .is_ok_and(|expected| expected == *path)
        })
        .and_then(|path| crate::bounded_input::read_regular_bytes(path).ok());
    let json_only = PanelPresentation {
        json: true,
        ..Default::default()
    };
    if !from_action && markdown.is_none() {
        return Some(json_only);
    }
    let input = panel_input(root, panel, md_path.unwrap_or(FRONT_PANEL_MD));
    // A blocked gate lends its own diagnosis to the panel, even when its
    // selected issue and commands came from an action that can no longer be used.
    let withheld = PanelPresentation {
        blocked_gate: from_action
            && crate::output::gate::GateMode::parse(gate_mode).is_ok()
            && panel["policy"]["decision"] == "blocked"
            && input
                .gate_decision_json
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .is_some_and(|gate| gate["status"] == "blocked" && gate["mode"] == gate_mode),
        ..Default::default()
    };
    if from_action {
        let action = input
            .first_action_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        if !action.is_some_and(|action| {
            action["kind"] == "first_useful_action"
                && action["status"] != "stale"
                && !stale_saved_action(&action, root, event_base)
        }) {
            return Some(withheld);
        }
    }
    let rebuilt = build_pr_review_front_panel_report(input);
    let json: Value =
        serde_json::from_str(&render_pr_review_front_panel_json(&rebuilt).ok()?).ok()?;
    if json["top_issue"] != *issue {
        return Some(if from_action { withheld } else { json_only });
    }
    Some(PanelPresentation {
        blocked_gate: false,
        json: true,
        markdown: markdown.is_some_and(|saved| {
            saved == render_pr_review_front_panel_markdown(&rebuilt).as_bytes()
        }),
    })
}

/// Render the job front page or the detailed local preview.
pub(crate) fn render_ci_summary(input: &CiSummaryInput, full: bool) -> Vec<u8> {
    let files = ReportFiles::new(&input.root);
    let start_here = files.doc(START_HERE_JSON);
    let first_action = files.doc(FIRST_ACTION_JSON);
    let event_base = (!input.base_ref.is_empty()).then(|| format!("origin/{}", input.base_ref));
    let stale_start = start_here.as_ref().is_some_and(|doc| {
        doc.values.iter().any(|packet| {
            crate::output::first_pr::saved_python_repair_is_stale(
                packet,
                &input.root,
                event_base.as_deref().map(|base| (base, "HEAD")),
                |locator| {
                    crate::output::first_useful_action::checkout_ledger_path(&input.root, locator)
                },
            )
        })
    });
    let stale_action = first_action.as_ref().is_some_and(|doc| {
        doc.values
            .iter()
            .any(|action| stale_saved_action(action, &input.root, event_base.as_deref()))
    });
    let front_panel = files.doc(FRONT_PANEL_JSON);
    let panel = front_panel
        .as_ref()
        .and_then(|doc| {
            panel_presentation(doc, &input.root, &input.gate_mode, event_base.as_deref())
        })
        .unwrap_or_default();
    let mut summary = Summary {
        panel,
        stale_start,
        stale_action,
        analysis_refused: false,
        files,
        root: input.root.clone(),
        relative: repo_relative_for(&input.root),
        out: Vec::new(),
        attention: false,
        policy_reports_read: 0,
        headline_names_repair: false,
    };
    let compact = !full && (input.pull_request || input.event_name.is_empty());
    if summary.headline(&input.gate_mode, compact) && compact {
        summary.analysis_refusal_status();
        summary.pilot_deadline();
        if summary.stale_start {
            summary.line(
                "- Start-here packet: stale. Refresh the Python gap ledger and rerun first-pr.",
            );
        } else if let Some(doc) = &start_here {
            if doc.optional(&["status"]) == "blocked" {
                let reason = doc.optional(&["selected.message"]);
                let manual_review = !summary.analysis_refused && packet_needs_manual_review(doc);
                if manual_review {
                    summary.line(&format!("- Start-here packet: {MANUAL_REVIEW}."));
                } else {
                    summary.line("- Start-here packet: blocked.");
                }
                if !reason.is_empty() {
                    summary.line(&format!("- Reason: {}", code_span(&reason)));
                }
                // The reason points at this command ("the one command below").
                let next = doc.optional(&["selected.next_command"]);
                if manual_review && !next.is_empty() {
                    let next = summary.relative.value(&next);
                    summary.line(&format!("- Next command: {}", code_span(&next)));
                }
            }
            let limit = doc.optional(&["selected.static_limit_kind"]);
            if !limit.is_empty() && limit != "none" {
                let detail = doc.optional(&["selected.static_limit_detail"]);
                summary.line(&format!(
                    "- Static limit: {} {}",
                    code_span(&limit),
                    code_span(&detail)
                ));
            }
            // The full page shows this start in its First-run status; a first
            // spot with no repair route leaves it to the packet to carry.
            summary.carried_repair_start(doc);
        }
        if let Some(packet) = start_here.as_ref().filter(|_| !stale_start) {
            if let Some(report) = single_report(packet)
                && report["status"] == "actionable"
                && report["selected"]["state"] == "top_gap"
                && report["selected"]["language"] == "python"
            {
                let selected = &report["selected"];
                let verify = match selected.get("command_context") {
                    Some(context) => &context["verify"]["bash"],
                    None => &selected["verify_command"],
                };
                summary.python_test_start(&selected["repair"]["target_file"], verify);
            }
        } else if !stale_action
            && let Some(action) = first_action.as_ref().and_then(single_report)
            && action["status"] == "actionable"
            && action["selected"]["source"] == "gap_ledger"
            && python_gap_id(&action["selected"]["canonical_gap_id"])
        {
            summary.python_test_start(&action["target"]["file"], &action["commands"]["verify"]);
        }
        if stale_action {
            summary.line("- Saved first action: stale. Refresh the Python gap ledger and rerun first-action.");
        }
        summary.panel_gate_diagnosis();
        summary.code_scanning_note(input.upload_sarif);
        summary.blank();
        summary.line("### Reports in the `ripr-reports` artifact");
        for path in [
            START_HERE_MD,
            INDEX_MD,
            FRONT_PANEL_MD,
            FIRST_ACTION_MD,
            LEDGER_MD,
            PILOT_SUMMARY_MD,
            COMMENTS_JSON,
            CHECK_JSON,
            GATE_JSON,
            GATE_MD,
            "target/ripr/review/comment-publish-plan.md",
        ] {
            if summary.is_file(path)
                && !(stale_start && path == START_HERE_MD
                    || stale_action && path == FIRST_ACTION_MD
                    || !summary.panel.markdown && path == FRONT_PANEL_MD)
            {
                summary.full_report(path);
            }
        }
        summary.refused_reports();
        return summary.out;
    }
    summary.start_here();
    summary.first_run_status(
        &input.base_ref,
        &input.event_name,
        start_here.as_ref(),
        first_action.as_ref(),
    );
    summary.language_preview(&input.configured_languages);
    summary.front_panel(front_panel.as_ref());
    summary.recommended_next_test(first_action.as_ref());
    summary.top_recommendation();
    summary.agent_review_packet(start_here.as_ref().filter(|_| !stale_start));
    summary.artifact_packet();
    summary.uploaded_artifacts();
    summary.evidence_ledger();
    summary.assistant_proof();
    summary.agent_proof_status();
    summary.governance(input.gate_configured);
    summary.gate_decision(&input.gate_mode);
    summary.baseline_delta(input.gate_baseline);
    summary.ripr_zero();
    summary.sarif_and_badges(input.upload_sarif, input.pull_request);
    summary.guidance_annotations();
    summary.inline_comments(&input.comment_mode, full);
    summary.known_limits();
    summary.refused_reports();
    summary.out
}

/// The checkout path as `pwd -P` and `$PWD` spelled it for the step.
fn repo_relative_for(root: &Path) -> RepoRelative {
    let canonical = fs::canonicalize(root).ok();
    let physical = canonical
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Producers print command roots in their human display spelling
    // (`command_root_display`): on Windows that is forward-slashed without the
    // verbatim prefix, not the native canonical spelling. Match it too (#15858).
    let shown = canonical
        .as_deref()
        .map(crate::output::path::human_path)
        .unwrap_or_default();
    // Command fields quote that spelling with `shell_arg` when it holds a
    // shell metacharacter, so `/tmp/O'Brien/project` is printed as
    // `'/tmp/O'\''Brien/project'`. Match the quoted form as well; a plain
    // path needs no quoting and adds no spelling.
    let quoted = quoted_root_opening(&shown);
    let display = if shown == physical {
        String::new()
    } else {
        shown
    };
    // Like the shell, trust `$PWD` only while it still names the working
    // directory; otherwise the logical path is the physical one.
    let cwd = std::env::current_dir().ok();
    let base = std::env::var_os("PWD")
        .map(PathBuf::from)
        .filter(|path| {
            path.is_absolute()
                && fs::canonicalize(path).ok()
                    == cwd.as_ref().and_then(|cwd| fs::canonicalize(cwd).ok())
        })
        .or(cwd);
    let logical = base
        .map(|base| {
            base.join(root)
                .components()
                .filter(|component| !matches!(component, Component::CurDir))
                .collect::<PathBuf>()
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_default();
    RepoRelative {
        physical: physical.into_bytes(),
        display: display.into_bytes(),
        quoted,
        logical: logical.into_bytes(),
    }
}

/// The opening of `shell_arg(root)` without its closing quote, when the
/// producer quotes the root in one plain quote pair (`'…'` or Windows
/// `"…"`); empty otherwise. `RepoRelative` replaces it with the quote and
/// `.`, so `'<root>'` becomes `'.'` and `'<root>/x'` becomes `'./x'`.
fn quoted_root_opening(root: &str) -> Vec<u8> {
    if root.is_empty() {
        return Vec::new();
    }
    let quoted = crate::agent::loop_commands::shell_arg(root);
    let bytes = quoted.as_bytes();
    match (bytes.first(), bytes.split_last()) {
        (Some(open @ (b'\'' | b'"')), Some((close, opening)))
            if opening.len() > 1 && open == close =>
        {
            opening.to_vec()
        }
        _ => Vec::new(),
    }
}

/// Which verify and receipt labels a block uses: after a carried repair
/// start they name the manual alternative (#3906).
struct ProofLabels {
    verify: &'static str,
    receipt: &'static str,
}

impl ProofLabels {
    fn new(led_by_repair: bool) -> Self {
        if led_by_repair {
            Self {
                verify: MANUAL_VERIFY_LABEL,
                receipt: MANUAL_RECEIPT_LABEL,
            }
        } else {
            Self {
                verify: VERIFY_AFTER_EDIT_LABEL,
                receipt: RECEIPT_AFTER_VERIFY_LABEL,
            }
        }
    }
}

struct Summary {
    panel: PanelPresentation,
    stale_start: bool,
    stale_action: bool,
    /// The pull request check declined to run, so `blocked` stands.
    analysis_refused: bool,
    root: PathBuf,
    files: ReportFiles,
    relative: RepoRelative,
    out: Vec<u8>,
    /// A folded governance section carried a count that is not exactly `0`.
    attention: bool,
    /// Bitmask of the required policy report categories read so far (one bit
    /// per category, OR-ed in by `note_attention`); compared against
    /// `REQUIRED_POLICY_REPORTS` to tell a complete read from a partial one.
    policy_reports_read: u8,
    /// The headline named the first spot's repair command, so the compact
    /// page does not repeat the packet's carried start beside it.
    headline_names_repair: bool,
}

impl Summary {
    fn line(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
        self.out.push(b'\n');
    }

    fn blank(&mut self) {
        self.out.push(b'\n');
    }

    fn is_file(&self, path: &str) -> bool {
        self.files.path(path).is_some()
    }

    fn doc(&self, path: &str) -> Option<Doc> {
        self.files.doc(path)
    }

    /// Names each report file the render refused to read, and why.
    fn refused_reports(&mut self) {
        let refused = self.files.refused.take();
        if refused.is_empty() {
            return;
        }
        self.blank();
        self.line("### Report files not read");
        for (path, reason) in refused {
            self.line(&format!("- {}: {reason}.", code_span(&path)));
        }
        self.blank();
    }

    /// One report kept inline, collapsed, as every report was before
    /// #14301; only the comment publish plan uses it.
    fn collapsed_report(&mut self, path: &str) {
        self.line(&format!(
            "<details><summary>Full report: {}</summary>",
            artifact_path(path)
        ));
        self.blank();
        // The whole file is published. `ReportFiles` refuses a linked file, so
        // this is a regular file inside the repository.
        let bytes = self.files.bytes(path).unwrap_or_default();
        self.out.extend(bytes);
        self.blank();
        self.line("</details>");
    }

    /// Names a full report in the uploaded artifact instead of inlining it
    /// (#14301). Inlined reports made a three-line pull request's summary
    /// 50 KB / 1,000 lines, mostly restating the sections above them; the
    /// report itself is unchanged in the `ripr-reports` artifact.
    fn full_report(&mut self, path: &str) {
        self.line(&format!(
            "- Full report: {} in the `ripr-reports` artifact",
            code_span(artifact_path(path))
        ));
    }

    /// The policy and governance sections. With no gate configured they carry
    /// nothing a first-time adopter acts on, so they fold into one collapsed
    /// block; with a gate they stay open. Content is never dropped (#11217).
    fn governance(&mut self, gate_configured: bool) {
        let start = self.out.len();
        self.policy_readiness();
        self.policy_operations();
        self.policy_history();
        self.policy_promotion();
        self.preview_promotion();
        self.waiver_aging();
        self.suppression_health();
        if gate_configured {
            return;
        }
        let body = self.out.split_off(start);
        // Fail closed: only parsed reports with every count exactly `0` fold
        // as clean; anything else stays open or says nothing was read.
        if self.attention {
            self.line("<details open><summary>Policy and governance (advisory; no gate configured; needs attention)</summary>");
        } else if self.policy_reports_read & REQUIRED_POLICY_REPORTS == REQUIRED_POLICY_REPORTS {
            self.line(
                "<details><summary>Policy and governance (advisory; no gate configured; no warnings or unknowns)</summary>",
            );
        } else if self.policy_reports_read > 0 {
            self.line("<details open><summary>Policy and governance (advisory; no gate configured; some policy reports not found)</summary>");
        } else {
            self.line("<details open><summary>Policy and governance (advisory; no gate configured; no policy reports found)</summary>");
        }
        self.blank();
        self.out.extend(body);
        self.line("</details>");
        self.blank();
    }

    /// Record what a folded section's report establishes. Only a report that
    /// parsed with every listed count present and exactly `0` is clean;
    /// unreadable, wrong-shape and missing-count reports need attention.
    fn note_attention(&mut self, doc: &Doc, category: u8, count_paths: &[&str]) {
        self.policy_reports_read |= category;
        if count_paths
            .iter()
            .any(|path| doc.strict_count(path) != Some(0))
        {
            self.attention = true;
        }
    }

    /// A first-run status row, left out when its value is the
    /// `not_available` placeholder (#11217). Only the placeholder is
    /// dropped; `unknown`, `none` and real values still print.
    fn status_row(&mut self, value: &str, text: &str) {
        if value != "not_available" {
            self.line(text);
        }
    }

    /// Lead with a carried repair start and its after phase (#3906).
    fn repair_start(&mut self, label: &str, command: &str) {
        // #17620: the public `ripr repair` spelling `ripr check` prints.
        let command = crate::output::evidence_record::displayed_repair_start(command);
        self.line(&format!("- {label}: {}", code_span(&command)));
        self.line(&format!(
            "- {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}"
        ));
    }

    /// The pull request's own verdict, before ripr's orientation (#11217).
    fn headline(&mut self, gate_mode: &str, compact: bool) -> bool {
        self.line("## RIPR advisory summary");
        self.blank();
        self.line("RIPR is advisory static evidence. It does not edit source, generate tests, or run mutation testing.");
        self.blank();
        self.gate_verdict(gate_mode);
        let report = self
            .files
            .bytes(COMMENTS_JSON)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let check = self
            .files
            .bytes(CHECK_JSON)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let lines = report
            .as_ref()
            .map(|report| headline::headline_lines(report, check.as_ref()))
            .unwrap_or_default();
        self.headline_names_repair = lines.iter().any(|line| line.starts_with("- Next step: "));
        if compact && !lines.is_empty() {
            self.compact_gate_status(gate_mode);
            self.blank();
        }
        for line in &lines {
            self.line(line);
        }
        if !lines.is_empty() {
            if report
                .as_ref()
                .and_then(|value| value["analysis_outcome"]["analysis_complete"].as_bool())
                == Some(false)
            {
                self.line("- Analysis was incomplete. Findings cover only the analyzed scope.");
            }
            self.blank();
        }
        !lines.is_empty()
    }

    /// The start the start-here packet carries (#3906), when the headline
    /// named none for its first spot: a card with no repair route still
    /// leaves the packet's selected gap to start from, and the full page
    /// leads with that start. Shown as the full page shows it, from the
    /// repository root, and never beside a command the headline already names.
    fn carried_repair_start(&mut self, doc: &Doc) {
        if self.headline_names_repair {
            return;
        }
        let command = doc.optional(&["selected.repair_command"]);
        if !command.is_empty() {
            let relative = self.relative.clone();
            self.repair_start("Start repair", &inline(&relative.value(&command)));
        }
    }

    fn python_test_start(&mut self, target: &Value, verify: &Value) {
        if let (Some(target), Some(verify)) = (target.as_str(), verify.as_str()) {
            self.line(&format!(
                "- Test target: {}",
                code_span(&self.relative.value(target))
            ));
            self.line(&format!(
                "- {VERIFY_AFTER_EDIT_LABEL}: {}",
                code_span(&self.relative.value(verify))
            ));
        }
    }

    fn compact_gate_status(&mut self, gate_mode: &str) {
        if !gate_mode.is_empty() {
            self.line("### Gate decision");
            match self.doc(GATE_JSON) {
                Some(doc) if doc.optional(&["mode"]) == gate_mode => {
                    let status = doc.field(&["status"], "unknown", "unknown");
                    self.line(&format!("- Mode: {}", code_span(gate_mode)));
                    self.line(&format!("- Status: {}", code_span(&status)));
                }
                Some(_) => self.line("- No matching gate decision was recorded for this run."),
                None => self.line(&gate_verdict::missing_decision_line(gate_mode)),
            }
        } else {
            self.line("- Gate: advisory (no gate mode configured).");
        }
    }

    /// A failing gate, before the findings (#14081): a blocked or
    /// misconfigured gate is why the job is red, so it leads. A set mode the
    /// gate refuses comes first, because the gate did not run under it. A
    /// decision document is read only when it names this run's mode, so a
    /// report left by an earlier run under another mode is never worded as
    /// this run's verdict. Every other state prints nothing here.
    fn gate_verdict(&mut self, gate_mode: &str) {
        // `for_run` refuses a linked decision silently; record it by name.
        let _ = self.files.path(GATE_JSON);
        let verdict = gate_verdict::GateVerdict::for_run(&self.root, gate_mode);
        let Some(verdict) = verdict else {
            return;
        };
        for line in verdict.summary_lines() {
            self.line(&line);
        }
        self.blank();
    }

    fn stale_index_start(&self, path: &str) -> bool {
        [
            (self.stale_start, START_HERE_MD),
            (self.stale_action, FIRST_ACTION_MD),
            (!self.panel.markdown, FRONT_PANEL_MD),
            (!self.panel.json, FRONT_PANEL_JSON),
        ]
        .iter()
        .any(|(stale, report)| {
            *stale
                && (path == artifact_path(report)
                    || crate::output::first_useful_action::same_artifact_path(
                        &self.root, path, report,
                    ))
        })
    }

    fn start_here(&mut self) {
        self.line("### Start here");
        if self.stale_start {
            self.line("- The saved Python start-here packet is stale.");
            self.blank();
            return;
        }
        self.line("- Open `ripr/reports/start-here.md` in the `ripr-reports` artifact (Artifacts on this run's summary page) first when it exists.");
        self.line(
            "- Then open `ripr/reports/index.md` in the same artifact to navigate deeper evidence artifacts.",
        );
        if self.is_file(START_HERE_MD) {
            self.line("- Start-here artifact: `ripr/reports/start-here.md` in the `ripr-reports` artifact");
        } else if let Some(index) = self.doc(INDEX_JSON) {
            let path =
                inline(&index.field(&["summary.start_here"], "not_available", "not_available"));
            if self.stale_index_start(&path) {
                self.line("- The indexed first-run report is stale.");
            } else if path == "not_available" {
                self.line("- Start-here artifact: `not_available`");
            } else {
                let name = code_span(artifact_path(&path));
                self.line(&format!(
                    "- Start-here artifact: {name} in the `ripr-reports` artifact"
                ));
            }
        } else if self.panel.markdown && self.is_file(FRONT_PANEL_MD) {
            self.line(
                "- Start-here artifact: `ripr/reports/pr-review-front-panel.md` in the `ripr-reports` artifact",
            );
        } else if self.is_file(PILOT_SUMMARY_MD) {
            self.line("- Start-here artifact: `ripr/pilot/pilot-summary.md` in the `ripr-reports` artifact");
        } else {
            self.line("- Start-here artifact: not generated yet; inspect uploaded artifacts and job logs.");
        }
        self.blank();
    }

    /// Name a pilot deadline as the cause when the pilot packet is the
    /// timeout partial (#11205). Without this the later blocks report
    /// `missing_artifact` and `blocked` and the PR author cannot tell that one
    /// deadline produced all of them. Fails closed: only a pilot summary that
    /// says exactly `status: partial` with `reason: timeout` prints it; a
    /// missing, malformed, complete or otherwise partial summary prints
    /// nothing, so the notice never names a cause the artifacts do not show.
    fn pilot_deadline(&mut self) {
        let Some(doc) = self.doc(PILOT_SUMMARY_JSON) else {
            return;
        };
        let [pilot] = doc.values.as_slice() else {
            return;
        };
        if doc.broken || pilot["status"] != "partial" || pilot["reason"] != "timeout" {
            return;
        }
        let spent = doc.optional(&["timeout_ms"]).parse::<u64>().ok();
        match spent {
            Some(ms) => self.line(&format!(
                "- Pilot deadline: `ripr pilot` stopped at its deadline after `{ms}` ms and wrote a partial packet."
            )),
            None => self.line(
                "- Pilot deadline: `ripr pilot` stopped at its deadline and wrote a partial packet.",
            ),
        }
        self.line("- Cause: the pilot deadline, not a missing setup step. The `missing_artifact` and `blocked` states below follow from it.");
        self.line("- Effect: repo exposure and agent seam packets were not written, so this run has no seam findings to report and the steps that read them were skipped or blocked.");
        let next = match spent {
            Some(ms) => format!(
                "set `RIPR_PILOT_TIMEOUT_MS` in the workflow `env:` to at least `{}` (milliseconds; an explicit value is a hard limit with no automatic extension) and re-run the job.",
                ms.saturating_mul(2)
            ),
            None => "raise `RIPR_PILOT_TIMEOUT_MS` in the workflow `env:` (milliseconds; an explicit value is a hard limit with no automatic extension) and re-run the job.".to_string(),
        };
        self.line(&format!("- Next step: {next}"));
        self.line("- Retry note: per-file facts computed before the deadline are written to `target/ripr/cache`; when the workflow restores that directory between runs, the retry resumes from them. Later whole-repo stages are not cached and can still need the larger deadline.");
    }

    /// A run with no pull request, named before the states it causes
    /// (#14148). The packet runs its pull-request stages only for a
    /// `pull_request` event, so a manual or push run has no PR repair cards
    /// and the start-here packet reports them missing; without this line a
    /// first manual run reads as broken. An unset event (a local run) and a
    /// `pull_request` event print nothing.
    fn no_pull_request(&mut self, event_name: &str) {
        if event_name.is_empty() || event_name == "pull_request" {
            return;
        }
        self.line(&format!(
            "- No pull request in this run: the event is {}, so the pull request findings were not produced. A missing PR repair cards state below follows from that; repository-wide reports do not need a pull request.",
            code_span(event_name)
        ));
        self.line(
            "- Next step: open or update a pull request to get changed-behavior findings for it.",
        );
    }

    fn first_run_status(
        &mut self,
        base_ref: &str,
        event_name: &str,
        start_here: Option<&Doc>,
        first_action: Option<&Doc>,
    ) {
        self.line("#### First-run status");
        self.no_pull_request(event_name);
        // #11161: when the producer refused to run, the downstream packets
        // carry missing/blocked states whose regeneration commands cannot
        // succeed — the author sees an unexplained "blocked". The refusal
        // cause lives only in `target/ripr/pr/check.json`'s own disclosure,
        // so name it here: the typed status, the producer's message, that
        // nothing was analyzed, and the next step. A complete, absent, or
        // malformed check document adds nothing (keeps the downstream
        // states), and a non-refusal envelope adds nothing either.
        self.analysis_refusal_status();
        self.pilot_deadline();
        if self.stale_start {
            self.line("- Status: `stale`");
            self.line("- Safe next action: refresh the Python gap ledger and rerun first-pr.");
        } else if let Some(doc) = start_here {
            self.start_here_status(doc);
        } else if self.stale_action {
            self.line("- Status: `stale`");
            self.line("- Safe next action: refresh the Python gap ledger and rerun first-action.");
        } else if let Some(doc) = first_action {
            self.first_action_status(doc);
        } else {
            self.line("- Status: `missing_start_here`");
            self.line("- State: `missing_artifact`");
            if base_ref.is_empty() {
                // Fail closed (#7368): with no base_ref or default_branch in
                // the event payload, `origin/{base_ref}` is the literal
                // `origin/`, and the printed command's refspec is invalid.
                // Name the real condition instead of a next action that
                // cannot succeed.
                self.line("- Safe next action: no base is derivable from the event payload (base_ref and default_branch are both empty); re-run with an event JSON that names the repository's default branch, or resolve the base commit and pass `ripr first-pr --base <ref>` explicitly.");
            } else {
                // #17514: the base ref names a branch of the analyzed
                // repository, so the whole command takes the shared fence.
                let command = format!(
                    "ripr first-pr --root . --base origin/{base_ref} --head HEAD --gap-ledger target/ripr/reports/gap-decision-ledger.json --first-action target/ripr/reports/first-useful-action.json --review-comments target/ripr/review/comments.json --agent-packet {WORKFLOW_AGENT_PACKET_ARTIFACT} --gate-decision target/ripr/reports/gate-decision.json --receipts-dir target/ripr/receipts --output-dir target/ripr/reports"
                );
                self.line(&format!("- Safe next action: run {}.", code_span(&command)));
            }
            self.line("- Fallback safe next action: run `ripr first-action --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/first-useful-action.json --out-md target/ripr/reports/first-useful-action.md` after attaching at least one explicit input.");
            self.line("- Boundary: missing start-here packet does not fail generated CI or create gate authority.");
        }
        self.blank();
    }

    fn start_here_status(&mut self, doc: &Doc) {
        let field = |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
        // Commands and paths the packet wrote with the runner's checkout
        // path: shown from the repository root, as the front panel and first
        // action are, so they paste into the reader's checkout (#15858).
        let relative = self.relative.clone();
        let local = |paths: &[&str], default: &str| {
            inline(&relative.value(&doc.field(paths, default, "unknown")))
        };
        let status = field(&["status"], "unknown");
        let state = field(&["selected.state"], "unknown");
        let gap = field(
            &["selected.canonical_gap_id", "selected.gap_id"],
            "not_available",
        );
        let language = inline(&doc.text(
            |value| {
                let language = jq::at(value, "selected.language")?;
                if !jq::truthy(language) {
                    return Ok(Value::from("not_available"));
                }
                let status = jq::alt(value, &["selected.language_status"], Value::from("unknown"))?;
                let opened = jq::add(language.clone(), Value::from(" ("))?;
                jq::add(jq::add(opened, status)?, Value::from(")"))
            },
            "unknown",
        ));
        let kind = field(&["selected.kind"], "none");
        let changed_raw = doc.field(&["selected.changed_behavior"], "not_available", "unknown");
        let changed = code_span(&changed_raw);
        let evidence = field(
            &["selected.current_evidence_strength", "selected.state"],
            "not_available",
        );
        // #16331: producer text (card assertions, discriminators, proof
        // intents) quotes code in its own backticks; a backslash cannot escape
        // a backtick inside a code span, so these rows take the shared
        // `code_span` fence instead of `inline`.
        let text = |paths: &[&str], default: &str| doc.field(paths, default, "unknown");
        let missing = text(
            &[
                "selected.missing_discriminator",
                "selected.repair.suggested_assertion",
            ],
            "not_available",
        );
        let repair = text(
            &[
                "selected.repair.route",
                "selected.repair.suggested_assertion",
            ],
            "not_available",
        );
        let focused = text(
            &[
                "selected.focused_proof_intent",
                "selected.repair.suggested_assertion",
            ],
            "not_available",
        );
        let boundary = field(
            &["selected.static_evidence_boundary"],
            "static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval.",
        );
        let target = local(&["selected.repair.target_file"], "not_available");
        let related = local(&["selected.repair.related_test"], "not_available");
        let limit = inline(&doc.text(
            |value| {
                let kind = jq::at(value, "selected.static_limit_kind")?;
                if !jq::truthy(kind) {
                    return Ok(Value::from("none"));
                }
                let detail = jq::at(value, "selected.static_limit_detail")?;
                let suffix = if jq::truthy(detail) {
                    jq::add(Value::from(": "), detail.clone())?
                } else {
                    Value::from("")
                };
                jq::add(kind.clone(), suffix)
            },
            "unknown",
        ));
        let verify = local(&["selected.verify_command"], "not_available");
        let receipt = local(&["selected.receipt_command"], "not_available");
        let receipt_path = local(&["selected.receipt_path"], "not_available");
        let receipt_state = field(&["selected.receipt_state"], "receipt_missing");
        let repair_command = doc.optional(&["selected.repair_command"]);
        let next = local(
            &[
                "selected.repair_command",
                "selected.next_command",
                "selected.regeneration_command",
            ],
            "none",
        );
        let warnings = inline(&doc.length("warnings"));
        let labels = ProofLabels::new(!repair_command.is_empty());
        if !repair_command.is_empty() {
            self.repair_start("Start repair", &inline(&relative.value(&repair_command)));
        }
        let manual_review = !self.analysis_refused && packet_needs_manual_review(doc);
        // The evidence row falls back to the state token, which would say
        // `blocked` again.
        let evidence = if manual_review && evidence == state {
            inline("not_available")
        } else {
            evidence
        };
        if manual_review {
            self.line(&format!("- Status: {MANUAL_REVIEW}"));
        } else {
            self.status_row(&status, &format!("- Status: {status}"));
            self.status_row(&state, &format!("- Selected state: {state}"));
        }
        // #14148: a blocked packet carries its own reason; without it the
        // reader sees a state token and a command, and the sentence that
        // explains both is only in the start-here report in the uploaded artifact.
        let reason = doc.optional(&["selected.message"]);
        if !reason.is_empty() {
            self.line(&format!("- Reason: {}", code_span(&reason)));
        }
        self.status_row(&gap, &format!("- Canonical gap: {gap}"));
        self.status_row(&language, &format!("- Language: {language}"));
        self.status_row(&kind, &format!("- Top gap/no-action: {kind}"));
        self.status_row(&repair, &format!("- Repair: {}", code_span(&repair)));
        self.status_row(&changed_raw, &format!("- Changed behavior: {changed}"));
        self.status_row(
            &evidence,
            &format!("- Current evidence strength: {evidence}"),
        );
        self.status_row(
            &missing,
            &format!("- Missing discriminator: {}", code_span(&missing)),
        );
        self.status_row(
            &focused,
            &format!("- Focused proof intent: {}", code_span(&focused)),
        );
        self.status_row(&boundary, &format!("- Boundary: {boundary}"));
        self.status_row(&target, &format!("- Repair target: {target}"));
        self.status_row(&related, &format!("- Related test: {related}"));
        self.status_row(&limit, &format!("- Static limit: {limit}"));
        self.status_row(&verify, &format!("- {}: {verify}", labels.verify));
        self.status_row(&receipt, &format!("- {}: {receipt}", labels.receipt));
        self.status_row(&receipt_path, &format!("- Receipt path: {receipt_path}"));
        self.status_row(&receipt_state, &format!("- Receipt state: {receipt_state}"));
        let next_display = crate::output::evidence_record::displayed_repair_start(&next);
        self.status_row(
            &next,
            &format!("- Safe next action command: {}", code_span(&next_display)),
        );
        self.status_row(&warnings, &format!("- Warnings: {warnings}"));
        self.line("- Artifacts: `ripr/reports/start-here.json`, `ripr/reports/start-here.md` in the `ripr-reports` artifact");
        self.line("- Boundary: start-here is advisory first-run guidance only; gate decision remains separate pass/fail authority when configured.");
        if self.is_file(START_HERE_MD) {
            self.blank();
            self.full_report(START_HERE_MD);
        }
    }

    fn first_action_status(&mut self, doc: &Doc) {
        let field = |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
        // Its commands are shown from the repository root too (#15858).
        let relative = self.relative.clone();
        let local = |paths: &[&str], default: &str| {
            inline(&relative.value(&doc.field(paths, default, "unknown")))
        };
        let status = field(&["status"], "unknown");
        let action_kind = field(&["action_kind"], "unknown");
        let title = field(&["title"], "not_available");
        let why_raw = doc.field(&["why"], "not_available", "unknown");
        let why = code_span(&why_raw);
        let changed_raw = doc.field(
            &["selected.changed_behavior", "why"],
            "not_available",
            "unknown",
        );
        let changed = code_span(&changed_raw);
        let evidence = field(
            &[
                "selected.current_evidence_strength",
                "selected.classification",
                "status",
            ],
            "not_available",
        );
        // #16331: producer text keeps its own backticks; see start_here_status.
        let text = |paths: &[&str], default: &str| doc.field(paths, default, "unknown");
        let missing = text(
            &[
                "selected.missing_discriminator",
                "target.suggested_assertion",
            ],
            "not_available",
        );
        let proof = text(
            &[
                "selected.focused_proof_intent",
                "target.suggested_assertion",
                "title",
            ],
            "not_available",
        );
        let gap = inline(&doc.text(
            |value| {
                let selected = jq::index(value, "selected")?;
                if selected.is_null() {
                    return Ok(Value::from("none"));
                }
                let located = jq::location(selected, "path", "unknown")?;
                let named = jq::alt(
                    selected,
                    &["missing_discriminator", "classification", "seam_id"],
                    Value::from("gap"),
                )?;
                jq::add(jq::add(located, Value::from(" "))?, named)
            },
            "unknown",
        ));
        let target = inline(&doc.text(
            |value| {
                let target = jq::index(value, "target")?;
                if target.is_null() {
                    return Ok(Value::from("none"));
                }
                let mut text = jq::alt(target, &["file"], Value::from("not_available"))?;
                text = jq::add(text, prefixed(target, "related_test", " related_test=")?)?;
                jq::add(
                    text,
                    prefixed(target, "suggested_test_name", " suggested=")?,
                )
            },
            "unknown",
        ));
        let repair = local(&["commands.repair"], "not_available");
        let packet = local(&["commands.context_packet"], "not_available");
        let verify = local(&["commands.verify"], "not_available");
        let receipt = local(&["commands.receipt"], "not_available");
        let fallback = field(&["fallback.summary", "fallback.kind"], "none");
        let warnings = inline(&doc.length("warnings"));
        let led = repair != "not_available" && repair != "unknown";
        let labels = ProofLabels::new(led);
        if led {
            self.repair_start("Repair start", &repair);
        }
        self.status_row(&status, &format!("- Status: {status}"));
        self.status_row(&action_kind, &format!("- Safe next action: {action_kind}"));
        self.status_row(&title, &format!("- Title: {title}"));
        self.status_row(&why_raw, &format!("- Why: {why}"));
        self.status_row(&changed_raw, &format!("- Changed behavior: {changed}"));
        self.status_row(
            &evidence,
            &format!("- Current evidence strength: {evidence}"),
        );
        self.status_row(
            &missing,
            &format!("- Missing discriminator: {}", code_span(&missing)),
        );
        self.status_row(
            &proof,
            &format!("- Focused proof intent: {}", code_span(&proof)),
        );
        self.status_row(&gap, &format!("- Gap: {gap}"));
        self.status_row(&target, &format!("- Repair target: {target}"));
        self.status_row(&packet, &format!("- Agent packet: {packet}"));
        self.status_row(&verify, &format!("- {}: {verify}", labels.verify));
        self.status_row(&receipt, &format!("- {}: {receipt}", labels.receipt));
        self.status_row(&fallback, &format!("- Fallback/no-action: {fallback}"));
        self.status_row(&warnings, &format!("- Warnings: {warnings}"));
        self.line(&format!(
            "- Artifacts: `ripr/reports/first-useful-action.json`, `ripr/reports/first-useful-action.md`, `{}`",
            artifact_path(WORKFLOW_AGENT_PACKET_ARTIFACT)
        ));
        self.line("- Boundary: advisory first-run path only; gate decision remains separate pass/fail authority when configured.");
    }

    fn language_preview(&mut self, configured: &[String]) {
        let configured = if configured.is_empty() {
            vec!["rust".to_string()]
        } else {
            configured.to_vec()
        };
        let mut preview = configured
            .iter()
            .map(|language| language.trim())
            .filter(|language| matches!(*language, "typescript" | "python"))
            .map(str::to_string)
            .collect::<Vec<_>>();
        preview.sort();
        preview.dedup();
        if preview.is_empty() {
            return;
        }
        let mut grouped = preview.clone();
        if preview.iter().any(|language| language == "typescript") {
            grouped.push("javascript".to_string());
        }
        grouped.sort();
        grouped.dedup();
        self.line("### Language preview grouping");
        self.line(&format!(
            "- Configured languages: {}",
            inline(&configured.join(","))
        ));
        self.line(&format!(
            "- Grouped preview evidence languages: {}",
            inline(&grouped.join(" "))
        ));
        self.line("- Boundary: preview-language groups are advisory presentation only; `ripr gate evaluate` remains pass/fail authority when explicitly configured.");
        let inputs = self.language_inputs();
        for language in &grouped {
            let stats = LanguageStats::of(inputs.as_ref(), language);
            let name = inline(language);
            if stats.artifact_entries == "0" {
                self.line(&format!(
                    "- {name}: configured preview/advisory; no language findings were emitted in this run; gate_impact=`none`."
                ));
            } else {
                self.line(&format!(
                    "- {name}: artifact_entries={}, preview_entries={}, missing_preview_status={}, static_limit_entries={}, classifications={}, static_limit_kinds={}, actionability_states={}, actionability_categories={}, repair_packet_ready={}, gate_impact=`none`",
                    stats.artifact_entries,
                    stats.preview_entries,
                    stats.missing_preview_status,
                    stats.static_limit_entries,
                    stats.class_counts,
                    stats.static_limit_kinds,
                    stats.actionability_states,
                    stats.actionability_categories,
                    stats.repair_packet_ready,
                ));
            }
        }
        self.blank();
    }

    /// The artifacts `jq -s` read for language grouping: `None` when there
    /// were none, `Some(Err)` when any one was malformed.
    fn language_inputs(&self) -> Option<Result<Vec<Value>, Fail>> {
        let exposure = [
            "target/ripr/reports/repo-exposure.json",
            PILOT_BEFORE_SNAPSHOT_ARTIFACT,
        ]
        .into_iter()
        .find(|path| self.is_file(path));
        let paths = exposure
            .into_iter()
            .chain(
                [COMMENTS_JSON, GATE_JSON, LEDGER_JSON]
                    .into_iter()
                    .filter(|path| self.is_file(path)),
            )
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return None;
        }
        let mut values = Vec::new();
        for path in paths {
            let Some(doc) = self.doc(path) else {
                return Some(Err(Fail));
            };
            if doc.broken {
                return Some(Err(Fail));
            }
            values.extend(doc.values);
        }
        Some(Ok(values))
    }

    fn panel_gate_diagnosis(&mut self) {
        if self.panel.blocked_gate {
            self.line("- The current gate decision is blocked.");
        }
    }

    fn front_panel(&mut self, panel: Option<&Doc>) {
        self.line("### PR review summary");
        if panel.is_none() && !self.is_file(FRONT_PANEL_MD) {
            self.line("PR review summary was not generated. It runs when existing PR guidance, first-useful-action, assistant proof, health, ledger, baseline, gate, calibration, coverage/grip, or receipt artifacts are available.");
            self.line("Safe next action: run `ripr pr-review front-panel --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/pr-review-front-panel.json --out-md target/ripr/reports/pr-review-front-panel.md` after attaching at least one explicit input.");
            self.blank();
            return;
        }
        if !self.panel.json {
            self.panel_gate_diagnosis();
            self.line("- Refresh the PR review summary. Its source could not be confirmed.");
            self.blank();
            return;
        }
        if let Some(doc) = panel {
            let field =
                |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let command = |path: &str| {
                inline(
                    &self
                        .relative
                        .value(&doc.field(&[path], "not_available", "unknown")),
                )
            };
            let status = field(&["status"], "unknown");
            let headline = field(&["summary.headline"], "not_available");
            let top_state = field(&["summary.top_issue_state"], "unknown");
            let policy_state = field(&["summary.policy_state"], "none");
            let placement = field(&["summary.placement"], "not_available");
            let movement = field(&["summary.movement_state"], "unknown");
            let coverage_grip = field(&["summary.coverage_grip_state"], "not_available");
            let new_policy_eligible = count("summary.new_policy_eligible");
            let baseline_present = count("summary.baseline_still_present");
            let baseline_resolved = count("summary.baseline_resolved");
            let acknowledged = count("summary.acknowledged");
            let suppressed = count("summary.suppressed");
            let blocking = count("summary.blocking_candidates");
            let issue = inline(&doc.text(
                |value| {
                    let issue = jq::index(value, "top_issue")?;
                    if issue.is_null() {
                        Ok(Value::from("not_available"))
                    } else {
                        jq::location(issue, "path", "unknown")
                    }
                },
                "unknown",
            ));
            let class = field(&["top_issue.classification"], "not_available");
            let missing = field(&["top_issue.missing_discriminator"], "not_available");
            let related = field(&["top_issue.related_test"], "not_available");
            let suggested = field(&["top_issue.suggested_test"], "not_available");
            let verify = command("top_issue.verify_command");
            let agent = command("top_issue.agent_command");
            let repair = command("top_issue.repair_command");
            let receipt = command("top_issue.receipt.artifact");
            let gate_mode = field(&["policy.mode"], "not_available");
            let gate_decision = field(&["policy.decision"], "not_available");
            let warnings = inline(&doc.length("warnings"));
            self.line("#### PR review at a glance");
            let led = repair != "not_available" && repair != "unknown";
            if led {
                self.repair_start("Repair start", &repair);
            }
            let verify_label = ProofLabels::new(led).verify;
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Headline: {headline}"));
            self.line(&format!("- Top issue state: {top_state}"));
            self.line(&format!("- Policy state: {policy_state}"));
            self.line(&format!("- Placement: {placement}"));
            self.line(&format!("- Static movement: {movement}"));
            self.line(&format!("- Coverage/grip: {coverage_grip}"));
            self.line(&format!("- Counts: new_policy_eligible={new_policy_eligible}, baseline_still_present={baseline_present}, baseline_resolved={baseline_resolved}, acknowledged={acknowledged}, suppressed={suppressed}, blocking_candidates={blocking}"));
            self.line(&format!("- Top issue: {issue} class={class}"));
            self.line(&format!("- Missing discriminator: {missing}"));
            self.line(&format!("- Suggested focused test: {suggested}"));
            self.line(&format!("- Related test: {related}"));
            self.line(&format!("- {verify_label}: {verify}"));
            if agent != repair {
                self.line(&format!("- Agent handoff: {agent}"));
            }
            self.line(&format!("- Receipt: {receipt}"));
            self.line(&format!(
                "- Gate: mode={gate_mode}, decision={gate_decision}"
            ));
            self.line(&format!("- Warnings: {warnings}"));
            self.full_report(FRONT_PANEL_JSON);
            self.line("- Pass/fail authority remains `ripr gate evaluate` when an explicit gate mode is configured.");
            self.blank();
        }
        if self.panel.markdown && self.is_file(FRONT_PANEL_MD) {
            self.full_report(FRONT_PANEL_MD);
        }
        self.blank();
    }

    fn recommended_next_test(&mut self, first_action: Option<&Doc>) {
        self.line("### Recommended next test");
        if !self.is_file(FIRST_ACTION_JSON) && !self.is_file(FIRST_ACTION_MD) {
            self.line("Recommended next test was not generated. It runs when existing PR guidance, assistant proof, ledger, baseline, receipt, gate, coverage/grip, or editor context artifacts are available.");
            self.line("Safe next action: run `ripr first-action --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/first-useful-action.json --out-md target/ripr/reports/first-useful-action.md` after attaching at least one explicit input.");
            self.blank();
            return;
        }
        if self.stale_action {
            self.line("- The saved Python first action is stale. Refresh its inputs before choosing a test.");
            self.blank();
            return;
        }
        if let Some(doc) = first_action {
            let field =
                |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
            let command = |path: &str| {
                inline(
                    &self
                        .relative
                        .value(&doc.field(&[path], "not_available", "unknown")),
                )
            };
            let status = field(&["status"], "unknown");
            let kind = field(&["action_kind"], "unknown");
            let title = field(&["title"], "not_available");
            let why = code_span(&doc.field(&["why"], "not_available", "unknown"));
            let seam = field(&["selected.seam_id"], "not_available");
            let target = inline(&doc.text(
                |value| {
                    let file = jq::alt(value, &["target.file"], Value::from("not_available"))?;
                    let target = jq::index(value, "target")?;
                    jq::add(file, prefixed(target, "related_test", " related_test=")?)
                },
                "unknown",
            ));
            let repair = command("commands.repair");
            let verify = command("commands.verify");
            let receipt = command("commands.receipt");
            let fallback = field(&["fallback.kind"], "none");
            let warnings = inline(&doc.length("warnings"));
            self.line("#### Recommended next test at a glance");
            let led = repair != "not_available" && repair != "unknown";
            if led {
                self.repair_start("Repair start", &repair);
            }
            let labels = ProofLabels::new(led);
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Safe next action: {kind}"));
            self.line(&format!("- Title: {title}"));
            self.line(&format!("- Why: {why}"));
            self.line(&format!("- Seam: {seam}"));
            self.line(&format!("- Target: {target}"));
            self.line(&format!("- {}: {verify}", labels.verify));
            self.line(&format!("- {}: {receipt}", labels.receipt));
            self.line(&format!("- Fallback: {fallback}"));
            self.line(&format!("- Warnings: {warnings}"));
            self.line("- Action artifacts: `ripr/reports/first-useful-action.json`, `ripr/reports/first-useful-action.md`");
            self.line("- Boundary: static evidence only; no runtime mutation execution.");
            self.blank();
        }
        if self.is_file(FIRST_ACTION_MD) {
            self.full_report(FIRST_ACTION_MD);
        }
        self.blank();
    }

    fn top_recommendation(&mut self) {
        self.line("### Top recommendation");
        if self.is_file(PILOT_SUMMARY_MD) {
            self.full_report(PILOT_SUMMARY_MD);
        } else {
            self.line("Pilot summary was not generated. Inspect the uploaded artifact packet and job logs.");
        }
        self.blank();
    }

    /// CI runs before any test edit, so no receipt exists yet (#3906, N5).
    /// The packet then leads with the carried repair start and its after
    /// phase instead of the low-level post-edit loop.
    fn agent_review_packet(&mut self, start_here: Option<&Doc>) {
        self.line("### Agent review packet");
        let movement = self
            .doc(WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT)
            .map(|doc| doc.optional(&["static_movement.state"]))
            .unwrap_or_default();
        if movement == "missing_artifact" && self.files.occupied(WORKFLOW_AGENT_RECEIPT_ARTIFACT) {
            // Something is at the receipt path but the review summary read no
            // static movement from it (unreadable, not JSON, or no seam).
            // "No receipt yet" would send the reader to start a repair over
            // evidence that exists; name the file and the full packet.
            self.line(&format!(
                "- Receipt: `{WORKFLOW_AGENT_RECEIPT_ARTIFACT}` is present, but no static movement could be read from it (unreadable, invalid, or incomplete). Inspect it, then reissue it on a local checkout: rerun `ripr agent verify`, then `ripr agent receipt`."
            ));
            self.line(&format!(
                "- Full packet: `{WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT}` (workflow artifact)."
            ));
        } else if movement == "missing_artifact" {
            self.line(&format!("- Receipt: {NO_RECEIPT_BEFORE_REPAIR}"));
            let repair = start_here
                .map(|doc| doc.optional(&["selected.repair_command"]))
                .unwrap_or_default();
            if repair.is_empty() {
                self.line("- No repair start is available; `ripr agent status --root .` names the next step on a local checkout.");
            } else {
                self.repair_start("Start repair", &inline(&repair));
            }
            self.line(&format!(
                "- Full packet: `{}` in the `ripr-reports` artifact.",
                artifact_path(WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT)
            ));
        } else if self.is_file(WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT) {
            self.full_report(WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT);
        } else {
            self.line("Agent review summary was not generated. Run `ripr agent status --root .` locally or inspect uploaded workflow artifacts.");
        }
        self.blank();
    }

    fn artifact_packet(&mut self) {
        self.line("### Artifact packet");
        self.line("- Pilot reports: `ripr/pilot/`");
        self.line("- Agent workflow: `ripr/workflow/`");
        self.line("- Agent compatibility copies: `ripr/agent/`");
        self.line("- Repo reports, badges, SARIF, and receipts: `ripr/reports/`");
        self.line("- CI labels and plan inputs: `ci/`");
        if self.files.directory("target/ripr/review").is_some() {
            self.line("- PR test guidance report: `ripr/review/`");
        } else {
            self.line("- PR test guidance report: not generated yet");
        }
        self.blank();
    }

    fn uploaded_artifacts(&mut self) {
        self.line("### Uploaded review artifacts");
        if !self.is_file(INDEX_JSON) && !self.is_file(INDEX_MD) {
            self.line("Uploaded review artifacts summary was not generated. It runs when existing RIPR report, review, receipt, workflow, agent, pilot, or CI artifacts are available.");
            self.line("Regenerate command: `ripr reports index --root . --reports-dir target/ripr/reports --review-dir target/ripr/review --receipts-dir target/ripr/receipts --workflow-dir target/ripr/workflow --agent-dir target/ripr/agent --pilot-dir target/ripr/pilot --ci-dir target/ci --out target/ripr/reports/index.json --out-md target/ripr/reports/index.md`.");
            self.blank();
            return;
        }
        if let Some(doc) = self.doc(INDEX_JSON) {
            let field =
                |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = field(&["status"], "unknown");
            let entries = count("summary.entries");
            let available = count("summary.available");
            let missing = count("summary.missing_expected");
            let warnings = count("summary.warnings");
            let failures = count("summary.failures");
            let start = field(&["summary.start_here"], "not_available");
            let gate = field(&["summary.gate_authority"], "not_available");
            let missing_labels = inline(&doc.text(
                |value| each_field(value, "missing_expected", "label"),
                "unknown",
            ));
            let warning_kinds =
                inline(&doc.text(|value| each_field(value, "warnings", "kind"), "unknown"));
            self.line("#### Uploaded artifacts at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Entries: total={entries}, available={available}, missing_expected={missing}, warnings={warnings}, failures={failures}"));
            if self.stale_index_start(&start) {
                self.line("- The index points to a stale first-run report.");
            } else {
                self.line(&format!("- Start here: {start}"));
            }
            self.line(&format!("- Gate authority: {gate}"));
            self.line(&format!("- Missing expected: {missing_labels}"));
            self.line(&format!("- Warning kinds: {warning_kinds}"));
            self.line("- Index artifacts: `ripr/reports/index.json`, `ripr/reports/index.md`");
            self.line("- Boundary: advisory artifact map only; gate-decision remains configured pass/fail authority.");
            self.blank();
        }
        if self.is_file(INDEX_MD) {
            self.full_report(INDEX_MD);
        }
        self.blank();
    }

    fn evidence_ledger(&mut self) {
        self.line("### PR evidence ledger");
        if let Some(doc) = self.doc(LEDGER_JSON) {
            let field =
                |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = field(&["status"], "unknown");
            let gate_mode = field(&["gate.mode"], "not_evaluated");
            let gate_decision = field(&["gate.decision"], "not_evaluated");
            let new_policy_eligible = count("movement.new_policy_eligible");
            let still_present = count("movement.baseline_still_present");
            let resolved = count("movement.baseline_resolved");
            let acknowledged = count("movement.acknowledged");
            let suppressed = count("movement.suppressed");
            let blocking = count("movement.blocking_candidates");
            let visible = count("movement.visible_unresolved");
            let coverage = field(&["coverage_grip_frontier.status"], "not_available");
            let trend = field(&["history.trend"], "not_available");
            let route = inline(&doc.text(
                |value| repair_route(jq::index(value, "top_repair_route")?),
                "unknown",
            ));
            let verify = field(&["top_repair_route.verify_command"], "not_available");
            let agent = field(&["top_repair_route.agent_command"], "not_available");
            let repair = field(&["top_repair_route.repair_command"], "not_available");
            self.line("#### PR movement at a glance");
            let led = repair != "not_available" && repair != "unknown";
            if led {
                self.repair_start("Repair start", &repair);
            }
            let verify_label = ProofLabels::new(led).verify;
            self.line(&format!("- Status: {status}"));
            self.line(&format!(
                "- Gate: mode={gate_mode}, decision={gate_decision}"
            ));
            // F60-4: counts with no baseline delta or RIPR Zero status
            // behind them were never measured; do not print their zeros.
            if doc.field(&["movement.count_source"], "unknown", "unknown") == "not_measured" {
                self.line(&format!("- Counts: gap counts not measured (no baseline debt delta or RIPR Zero status); acknowledged={acknowledged}, suppressed={suppressed}, blocking_candidates={blocking}"));
            } else {
                self.line(&format!("- Counts: new_policy_eligible={new_policy_eligible}, baseline_still_present={still_present}, baseline_resolved={resolved}, acknowledged={acknowledged}, suppressed={suppressed}, blocking_candidates={blocking}, visible_unresolved={visible}"));
            }
            self.line(&format!("- Top repair route: {route}"));
            self.line(&format!("- {verify_label}: {verify}"));
            if agent != repair {
                self.line(&format!("- Agent command: {agent}"));
            }
            self.line(&format!("- Coverage/grip frontier: {coverage}"));
            self.line(&format!("- History trend: {trend}"));
            self.line("- Ledger artifacts: `ripr/reports/pr-evidence-ledger.json`, `ripr/reports/pr-evidence-ledger.md`");
            self.line("- Pass/fail authority remains `ripr gate evaluate` when an explicit gate mode is configured.");
            self.blank();
        }
        if self.is_file(LEDGER_MD) {
            self.full_report(LEDGER_MD);
        } else if self.is_file(COMMENTS_JSON) {
            self.line("PR evidence ledger was not generated. Inspect `target/ripr/review/comments.json` and rerun `ripr pr-ledger record` locally.");
        } else {
            self.line("PR evidence ledger was not run. It requires pull-request guidance from `target/ripr/review/comments.json`.");
        }
        self.blank();
    }

    fn assistant_proof(&mut self) {
        let json = "target/ripr/reports/test-oracle-assistant-proof.json";
        let md = "target/ripr/reports/test-oracle-assistant-proof.md";
        if !self.is_file(json) && !self.is_file(md) {
            return;
        }
        self.line("### Test-oracle assistant proof");
        if let Some(doc) = self.doc(json) {
            let field =
                |paths: &[&str], default: &str| inline(&doc.field(paths, default, "unknown"));
            let status = field(&["status"], "unknown");
            let seam = inline(&doc.text(
                |value| jq::location(jq::index(value, "seam")?, "path", "unknown"),
                "unknown",
            ));
            let missing = field(&["seam.missing_discriminator"], "not_available");
            let placement = field(&["recommendation.placement"], "not_available");
            let movement = field(&["evidence_movement.state"], "unknown");
            let receipt = field(
                &["evidence_movement.artifact", "inputs.receipt"],
                "not_available",
            );
            let gate = field(&["ci_projection.gate_decision"], "not_supplied");
            let coverage = field(&["ci_projection.coverage_frontier"], "not_supplied");
            let warnings = inline(&doc.length("warnings"));
            self.line("#### Assistant proof at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Seam: {seam}"));
            self.line(&format!("- Missing discriminator: {missing}"));
            self.line(&format!("- Placement: {placement}"));
            self.line(&format!("- Static movement: {movement}"));
            self.line(&format!("- Receipt: {receipt}"));
            self.line(&format!("- Gate input: {gate}"));
            self.line(&format!("- Coverage/grip frontier input: {coverage}"));
            self.line(&format!("- Warnings: {warnings}"));
            self.line("- Proof artifacts: `ripr/reports/test-oracle-assistant-proof.json`, `ripr/reports/test-oracle-assistant-proof.md`");
            self.line("- Pass/fail authority remains `ripr gate evaluate` when an explicit gate mode is configured.");
            self.blank();
        }
        if self.is_file(md) {
            self.full_report(md);
        }
        self.blank();
    }

    fn agent_proof_status(&mut self) {
        let json = "target/ripr/reports/assistant-loop-health.json";
        let md = "target/ripr/reports/assistant-loop-health.md";
        if !self.is_file(json) && !self.is_file(md) {
            return;
        }
        self.line("### Agent proof status");
        if let Some(doc) = self.doc(json) {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = inline(&doc.field(&["status"], "unknown", "unknown"));
            let proofs = count("summary.proofs");
            let complete = count("summary.complete");
            let partial = count("summary.partial");
            let missing_required = count("summary.missing_required_input");
            let missing_optional = count("summary.missing_optional_input");
            let improved = count("summary.improved");
            let unchanged = count("summary.unchanged");
            let regressed = count("summary.regressed");
            let unknown = count("summary.unknown_movement");
            let warnings = count("summary.warnings");
            let repairs = count("summary.repair_queue");
            let top_warning = inline(&doc.text(
                |value| {
                    let mut tallies = Vec::new();
                    for item in jq::each_at(value, "warning_summary")? {
                        tallies.push(Value::from(format!(
                            "{}={}",
                            jq::interpolated(jq::index(item, "kind")?),
                            jq::interpolated(jq::index(item, "count")?)
                        )));
                    }
                    jq::join_or_none(&tallies)
                },
                "unknown",
            ));
            let top_repair = inline(&doc.text(
                |value| first_field(value, "repair_queue", "repair_kind"),
                "unknown",
            ));
            self.line("#### Agent proof status at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Proof packets: total={proofs}, complete={complete}, partial={partial}, missing_required={missing_required}, missing_optional={missing_optional}"));
            self.line(&format!("- Evidence movement: improved={improved}, unchanged={unchanged}, regressed={regressed}, unknown={unknown}"));
            self.line(&format!("- Warnings: total={warnings}, top={top_warning}"));
            self.line(&format!(
                "- Repair queue: total={repairs}, first={top_repair}"
            ));
            self.line("- Health artifacts: `ripr/reports/assistant-loop-health.json`, `ripr/reports/assistant-loop-health.md`");
            self.line("- Boundary: advisory static health over proof artifacts; gate evaluator remains pass/fail authority.");
            self.blank();
        }
        if self.is_file(md) {
            self.full_report(md);
        }
        self.blank();
    }

    fn policy_readiness(&mut self) {
        self.line("### Policy readiness");
        if let Some(doc) = self.doc("target/ripr/reports/policy-readiness.json") {
            let field = |path: &str| inline(&doc.field(&[path], "unknown", "unknown"));
            let status = field("status");
            let mode = field("recommended_mode");
            let blocking = field("blocking_readiness.state");
            let baseline = field("baseline_health.state");
            let waiver = field("waiver_health.state");
            let suppression = field("suppression_health.state");
            let calibration = field("calibration_health.state");
            let preview = field("preview_evidence_boundary.state");
            let warnings = inline(&doc.length("warnings"));
            let unknowns = inline(&doc.length("unknowns"));
            let next = inline(&doc.field(&["next_policy_action"], "not_available", "unknown"));
            self.note_attention(&doc, READINESS, &["warnings", "unknowns"]);
            self.line("#### Policy readiness at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Recommended mode: {mode}"));
            self.line(&format!("- Axes: blocking={blocking}, baseline={baseline}, waiver={waiver}, suppression={suppression}, calibration={calibration}, preview={preview}"));
            self.line(&format!("- Warnings: {warnings}; unknowns: {unknowns}"));
            self.line(&format!("- Next policy action: {next}"));
            self.line("- Policy readiness artifacts: `ripr/reports/policy-readiness.json`, `ripr/reports/policy-readiness.md`");
            self.line("- Boundary: advisory readiness projection only; `ripr gate evaluate` remains pass/fail authority when configured.");
            self.blank();
        }
        self.report_or(
            "target/ripr/reports/policy-readiness.md",
            "Policy readiness was not generated. It is advisory and requires existing policy artifacts to be useful.",
        );
    }

    fn policy_operations(&mut self) {
        self.line("### Policy operations");
        if let Some(doc) = self.doc("target/ripr/reports/policy-operations.json") {
            let ceiling = inline(&doc.field(&["current_policy_ceiling"], "unknown", "unknown"));
            let next = inline(&doc.field(&["recommended_next_action"], "not_available", "unknown"));
            let safe = inline(&doc.length("safe_to_promote_to"));
            let blocked = inline(&doc.length("not_safe_to_promote_to"));
            let blockers = inline(&doc.length("promotion_blockers"));
            let top_blocker = inline(&doc.text(
                |value| first_field(value, "promotion_blockers", "repair_action"),
                "unknown",
            ));
            let warnings = inline(&doc.length("warnings"));
            let unknowns = inline(&doc.length("unknowns"));
            self.note_attention(
                &doc,
                OPERATIONS,
                &["promotion_blockers", "warnings", "unknowns"],
            );
            self.line("#### Policy operations at a glance");
            self.line(&format!("- Current ceiling: {ceiling}"));
            self.line(&format!("- Next safe action: {next}"));
            self.line(&format!(
                "- Promotion modes: allowed={safe}, blocked={blocked}"
            ));
            self.line(&format!(
                "- Blockers: total={blockers}, first={top_blocker}"
            ));
            self.line(&format!("- Warnings: {warnings}; unknowns: {unknowns}"));
            self.line("- Policy operations artifacts: `ripr/reports/policy-operations.json`, `ripr/reports/policy-operations.md`");
            self.line("- Boundary: advisory operations packet only; promotion requires manual review and separate configuration changes.");
            self.blank();
        }
        self.report_or(
            "target/ripr/reports/policy-operations.md",
            "Policy operations was not generated. It requires policy-readiness and keeps promotion advisory until packet review.",
        );
    }

    fn policy_history(&mut self) {
        self.line("### Policy history");
        if let Some(doc) = self.doc("target/ripr/reports/policy-history.json") {
            let direction = |path: &str| inline(&doc.field(&[path], "unknown", "unknown"));
            let ceiling = direction("current.current_policy_ceiling");
            let entries = inline(&doc.field(&["history_summary.entries"], "0", "0"));
            let readiness = direction("trend.ceiling.direction");
            let waiver = direction("trend.waiver_count.direction");
            let suppression = direction("trend.stale_suppression_count.direction");
            let baseline_present = direction("trend.baseline_still_present.direction");
            let baseline_resolved = direction("trend.baseline_resolved.direction");
            let preview = direction("trend.preview_boundary_state.direction");
            let warnings = inline(&doc.length("warnings"));
            let unknowns = inline(&doc.length("unknowns"));
            self.note_attention(&doc, HISTORY, &["warnings", "unknowns"]);
            self.line("#### Policy history at a glance");
            self.line(&format!(
                "- Current ceiling: {ceiling}; history entries: {entries}"
            ));
            self.line(&format!("- Trends: readiness={readiness}, waiver_pressure={waiver}, suppression_health={suppression}, baseline_still_present={baseline_present}, baseline_resolved={baseline_resolved}, preview_boundary={preview}"));
            self.line(&format!("- Warnings: {warnings}; unknowns: {unknowns}"));
            self.line("- Policy history artifacts: `ripr/reports/policy-history.json`, `ripr/reports/policy-history.md`");
            self.line("- Boundary: history is read-only and never appends to `.ripr/policy-history.jsonl` automatically.");
            self.blank();
        }
        self.report_or(
            "target/ripr/reports/policy-history.md",
            "Policy history was not generated. It requires policy-operations and never writes history automatically.",
        );
    }

    fn policy_promotion(&mut self) {
        self.line("### Policy promotion packets");
        let mut found = false;
        for mode in POLICY_PROMOTION_MODES {
            let Some(doc) = self.doc(&format!("{REPORTS}/policy-promotion-{mode}.json")) else {
                continue;
            };
            found = true;
            let target = inline(&doc.field(&["target_mode"], "unknown", "unknown"));
            let allowed = inline(&doc.field(&["allowed_now"], "false", "false"));
            let repairs = inline(&doc.length("required_repairs"));
            let receipts = inline(&doc.length("required_receipts"));
            let warnings = inline(&doc.length("warnings"));
            let unknowns = inline(&doc.length("unknowns"));
            let reason = inline(&doc.field(&["why_or_why_not"], "not_available", "unknown"));
            self.note_attention(&doc, PROMOTION, &["warnings", "unknowns"]);
            self.line(&format!("- {target}: allowed_now={allowed}, repairs={repairs}, receipts={receipts}, warnings={warnings}, unknowns={unknowns}, why={reason}"));
        }
        if found {
            self.line("- Promotion packet artifacts: `ripr/reports/policy-promotion-*.json`, `ripr/reports/policy-promotion-*.md`");
            self.line("- Boundary: packets do not edit `ripr.toml`, baselines, suppressions, workflows, branch protection, CI defaults, or preview eligibility.");
        } else {
            self.line("Policy promotion packets were not generated. They require policy-operations and remain read-only manual review packets.");
        }
        for mode in POLICY_PROMOTION_MODES {
            let md = format!("{REPORTS}/policy-promotion-{mode}.md");
            if self.is_file(&md) {
                self.blank();
                self.full_report(&md);
            }
        }
        self.blank();
    }

    fn preview_promotion(&mut self) {
        self.line("### Preview promotion packets");
        let jsons = self.preview_promotion_files(".json");
        for json in &jsons {
            let Some(doc) = self.doc(json) else {
                continue;
            };
            let language = inline(&doc.field(&["language"], "unknown", "unknown"));
            let class = inline(&doc.field(&["candidate_class"], "unknown", "unknown"));
            let allowed = inline(&doc.field(&["allowed_now"], "false", "false"));
            let missing = inline(&doc.length("missing_evidence"));
            let supplied = inline(&doc.length("supplied_evidence"));
            let warnings = inline(&doc.length("warnings"));
            let unknowns = inline(&doc.length("unknowns"));
            self.note_attention(&doc, PREVIEW, &["warnings", "unknowns"]);
            self.line(&format!("- {language}/{class}: allowed_now={allowed}, supplied_evidence={supplied}, missing_evidence={missing}, warnings={warnings}, unknowns={unknowns}"));
        }
        if jsons.iter().any(|json| self.is_file(json)) {
            self.line("- Preview promotion artifacts: `ripr/reports/preview-promotion-*.json`, `ripr/reports/preview-promotion-*.md`");
            self.line("- Boundary: preview evidence remains visible and non-gating unless a later explicit promotion policy is reviewed.");
        } else {
            self.line("Preview promotion packets were not generated. They are only surfaced when TypeScript or Python preview adapters are configured.");
        }
        for md in self.preview_promotion_files(".md") {
            if self.is_file(&md) {
                self.blank();
                self.full_report(&md);
            }
        }
        self.blank();
    }

    /// `target/ripr/reports/preview-promotion-*-*<suffix>`, in the shell's
    /// glob order.
    fn preview_promotion_files(&self, suffix: &str) -> Vec<String> {
        // Checked before listing: no name from an outside directory is shown.
        let Some(reports) = self.files.directory(REPORTS) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(reports) else {
            return Vec::new();
        };
        let mut names = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix("preview-promotion-")
                    .and_then(|rest| rest.strip_suffix(suffix))
                    .is_some_and(|middle| middle.contains('-'))
            })
            .collect::<Vec<_>>();
        names.sort();
        names
            .into_iter()
            .map(|name| format!("{REPORTS}/{name}"))
            .collect()
    }

    fn waiver_aging(&mut self) {
        self.line("### Waiver aging");
        if let Some(doc) = self.doc("target/ripr/reports/waiver-aging.json") {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = inline(&doc.field(&["status"], "unknown", "unknown"));
            let waivers = count("summary.waiver_count");
            let identities = count("summary.identity_count");
            let repeated_seams = count("summary.repeated_seam_count");
            let repeated_files = count("summary.repeated_file_count");
            let focused = count("summary.focused_test_candidates");
            let suppression = count("summary.durable_suppression_candidates");
            let warnings = count("summary.warnings");
            self.note_attention(
                &doc,
                WAIVER,
                &["summary.durable_suppression_candidates", "summary.warnings"],
            );
            self.line("#### Waiver aging at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Counts: waivers={waivers}, identities={identities}, repeated_seams={repeated_seams}, repeated_files={repeated_files}"));
            self.line(&format!("- Review signals: focused_test_candidates={focused}, durable_suppression_candidates={suppression}, warnings={warnings}"));
            self.line("- Waiver-aging artifacts: `ripr/reports/waiver-aging.json`, `ripr/reports/waiver-aging.md`");
            self.line("- Boundary: repeated waiver is a visible signal, not a failure or durable suppression.");
            self.blank();
        }
        if self.is_file("target/ripr/reports/waiver-aging.md") {
            self.full_report("target/ripr/reports/waiver-aging.md");
        } else if self.is_file(LEDGER_JSON) {
            self.line("Waiver aging was not generated. Inspect `target/ripr/reports/pr-evidence-ledger.json` and rerun `ripr policy waiver-aging` locally.");
        } else {
            self.line("Waiver aging was not run. It requires a PR evidence ledger.");
        }
        self.blank();
    }

    fn suppression_health(&mut self) {
        self.line("### Suppression health");
        if let Some(doc) = self.doc("target/ripr/reports/suppression-health.json") {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = inline(&doc.field(&["status"], "unknown", "unknown"));
            let total = count("summary.suppressions");
            let healthy = count("summary.healthy");
            let missing_owner = count("summary.missing_owner");
            let missing_reason = count("summary.missing_reason");
            let stale = count("summary.stale");
            let overbroad = count("summary.overbroad_scope");
            let unknown_selector = count("summary.unknown_selector");
            let preview_gap = count("summary.preview_without_preview_label");
            let warnings = count("summary.warnings");
            let config_errors = count("summary.config_errors");
            self.note_attention(
                &doc,
                SUPPRESSION,
                &[
                    "summary.missing_owner",
                    "summary.missing_reason",
                    "summary.stale",
                    "summary.overbroad_scope",
                    "summary.unknown_selector",
                    "summary.preview_without_preview_label",
                    "summary.warnings",
                    "summary.config_errors",
                ],
            );
            self.line("#### Suppression health at a glance");
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Counts: suppressions={total}, healthy={healthy}, missing_owner={missing_owner}, missing_reason={missing_reason}"));
            self.line(&format!("- Review signals: stale={stale}, overbroad_scope={overbroad}, unknown_selector={unknown_selector}, preview_without_preview_label={preview_gap}"));
            self.line(&format!(
                "- Warnings: {warnings}; config_errors: {config_errors}"
            ));
            self.line("- Suppression-health artifacts: `ripr/reports/suppression-health.json`, `ripr/reports/suppression-health.md`");
            self.line("- Boundary: suppressions remain visible durable exceptions; this report never applies or gates on suppressions.");
            self.blank();
        }
        self.report_or(
            "target/ripr/reports/suppression-health.md",
            "Suppression health was not generated. It is advisory and reads the durable suppression manifest when present.",
        );
    }

    fn gate_decision(&mut self, gate_mode: &str) {
        self.line("### Gate decision");
        if let Some(doc) = self.doc(GATE_JSON) {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let supplied = |path: &str| inline(&doc.field(&[path], "not supplied", "unknown"));
            let status = inline(&doc.field(&["status"], "unknown", "unknown"));
            let mode = inline(&doc.field(&["mode"], "unknown", "unknown"));
            let blocking = count("summary.blocking");
            let acknowledged = count("summary.acknowledged");
            let advisory = count("summary.advisory");
            let suppressed = count("summary.suppressed");
            let not_applicable = count("summary.not_applicable");
            let unknown_confidence = count("summary.unknown_confidence");
            let labels = |path: &'static str| {
                inline(&doc.text(
                    move |value| {
                        let labels = jq::alt(value, &[path], Value::Array(Vec::new()))?;
                        if jq::length(&labels)?.as_f64() == Some(0.0) {
                            return Ok(Value::from("none"));
                        }
                        match &labels {
                            Value::Array(items) => jq::join(items, ", ").map(Value::from),
                            Value::Object(map) => {
                                jq::join(&map.values().cloned().collect::<Vec<_>>(), ", ")
                                    .map(Value::from)
                            }
                            _ => Err(Fail),
                        }
                    },
                    "unknown",
                ))
            };
            let active_labels = labels("inputs.labels");
            let acknowledgement_labels = labels("policy.acknowledgement_labels");
            let applied_waiver = inline(&doc.text(
                |value| {
                    let mut labels = Vec::new();
                    for decision in jq::each_at(value, "decisions")? {
                        if jq::index(decision, "decision")? == &Value::from("acknowledged") {
                            let label = jq::at(decision, "policy.acknowledgement_label")?;
                            if !label.is_null() {
                                labels.push(label.clone());
                            }
                        }
                    }
                    first_or_none(labels)
                },
                "unknown",
            ));
            let baseline = supplied("inputs.baseline");
            let recommendation = supplied("inputs.recommendation_calibration");
            let mutation = supplied("inputs.mutation_calibration");
            let effects = |calibration: &'static str| {
                inline(&doc.text(
                    move |value| {
                        let mut effects = Vec::new();
                        for decision in jq::each_at(value, "decisions")? {
                            let effect = jq::at(
                                decision,
                                &format!("evidence.{calibration}.confidence_effect"),
                            )?;
                            if !effect.is_null() {
                                effects.push(effect.clone());
                            }
                        }
                        jq::join_or_none(&jq::unique(effects))
                    },
                    "unknown",
                ))
            };
            let recommendation_effects = effects("recommendation_calibration");
            let mutation_effects = effects("mutation_calibration");
            let blocking_reason = inline(&doc.text(
                |value| {
                    let mut reasons = Vec::new();
                    for decision in jq::each_at(value, "decisions")? {
                        if jq::index(decision, "decision")? == &Value::from("blocking") {
                            reasons.push(jq::index(decision, "gate_reason")?.clone());
                        }
                    }
                    Ok(match reasons.as_slice() {
                        [] => Value::from("none"),
                        [only] => only.clone(),
                        [first, rest @ ..] => Value::from(format!(
                            "{} (+{} more, see gate-decision.md)",
                            jq::interpolated(first),
                            rest.len()
                        )),
                    })
                },
                "unknown",
            ));
            self.line("#### Gate decision at a glance");
            self.line(&format!("- Mode: {mode}"));
            self.line(&format!("- Status: {status}"));
            self.line(&format!("- Counts: blocking={blocking}, acknowledged={acknowledged}, advisory={advisory}, suppressed={suppressed}, not_applicable={not_applicable}, unknown_confidence={unknown_confidence}"));
            self.line(&format!("- Active PR labels: {active_labels}"));
            self.line(&format!(
                "- Acknowledgement labels: {acknowledgement_labels}"
            ));
            self.line(&format!("- Applied waiver label: {applied_waiver}"));
            self.line(&format!("- Baseline artifact: {baseline}"));
            self.line(&format!(
                "- Recommendation calibration: {recommendation} (effects: {})",
                recommendation_effects.bare()
            ));
            self.line(&format!(
                "- Mutation calibration: {mutation} (effects: {})",
                mutation_effects.bare()
            ));
            self.line(&format!(
                "- Blocking reason ({blocking}): {blocking_reason}"
            ));
            self.line("- Gate artifacts: `ripr/reports/gate-decision.json`, `ripr/reports/gate-decision.md`");
            self.line("- Related inputs: `ripr/review/comments.json`, `ci/labels.json`");
            self.blank();
        }
        self.report_or(GATE_MD, &gate_verdict::missing_decision_line(gate_mode));
    }

    fn baseline_delta(&mut self, gate_baseline: bool) {
        self.line("### Baseline debt delta");
        if let Some(doc) = self.doc(DELTA_JSON) {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let baseline =
                inline(&doc.field(&["baseline.path", "inputs.baseline"], "unknown", "unknown"));
            let still_present = count("delta.still_present");
            let resolved = count("delta.resolved");
            let new_policy_eligible = count("delta.new_policy_eligible");
            let acknowledged = count("delta.acknowledged");
            let suppressed = count("delta.suppressed");
            let stale = count("delta.stale_baseline_entry");
            let invalid = count("delta.invalid_baseline_entry");
            let missing_current = count("delta.missing_current_input");
            let legacy = count("delta.legacy_fallback_match");
            let limits = inline(&doc.field(
                &["limits_note"],
                "Advisory baseline debt movement; gate decision owns pass or fail.",
                "unknown",
            ));
            self.line("#### Baseline debt movement");
            self.line(&format!("- Baseline: {baseline}"));
            self.line(&format!("- Counts: still_present={still_present}, resolved={resolved}, new_policy_eligible={new_policy_eligible}, acknowledged={acknowledged}, suppressed={suppressed}, stale={stale}, invalid={invalid}, missing_current_input={missing_current}, legacy_fallback={legacy}"));
            self.line(&format!("- Boundary: {}", limits.bare()));
            self.line("- Baseline delta artifacts: `ripr/reports/baseline-debt-delta.json`, `ripr/reports/baseline-debt-delta.md`");
            self.blank();
        }
        if self.is_file(DELTA_MD) {
            self.full_report(DELTA_MD);
        } else if gate_baseline {
            self.line("Baseline debt delta was not generated. Check that `RIPR_GATE_MODE` produced `target/ripr/reports/gate-decision.json` and that `RIPR_GATE_BASELINE` points at a readable baseline.");
        } else {
            self.line("Baseline debt delta was not run. Set `RIPR_GATE_BASELINE` with an explicit gate mode to compare current evidence against reviewed baseline debt.");
        }
        self.blank();
    }

    fn ripr_zero(&mut self) {
        self.line("### RIPR Zero status");
        if let Some(doc) = self.doc(ZERO_JSON) {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let state = inline(&doc.field(&["ripr_zero.state"], "unknown", "unknown"));
            let visible = count("ripr_zero.visible_unresolved");
            let new_policy_eligible = count("ripr_zero.new_policy_eligible");
            let blocking = count("ripr_zero.blocking_candidates");
            let acknowledged = count("ripr_zero.acknowledged");
            let suppressed = count("ripr_zero.suppressed");
            let still_present = count("baseline.still_present");
            let resolved = count("baseline.resolved");
            let metadata_stale = count("baseline.metadata.stale");
            let metadata_missing = count("baseline.metadata.missing_metadata");
            let top_area = inline(&doc.text(
                |value| {
                    let first = first_item(jq::index(value, "top_debt_areas")?)?;
                    jq::alt(first, &["area"], Value::from("none"))
                },
                "unknown",
            ));
            let top_route = inline(&doc.text(
                |value| repair_route(first_item(jq::index(value, "repair_routes")?)?),
                "unknown",
            ));
            let trend = inline(&doc.field(&["trend.source"], "not_available", "unknown"));
            self.line("#### RIPR Zero at a glance");
            self.line(&format!("- State: {state}"));
            self.line(&format!("- Visible unresolved: {visible}"));
            self.line(&format!("- New policy-eligible: {new_policy_eligible}"));
            self.line(&format!("- Blocking candidates: {blocking}"));
            self.line(&format!("- Acknowledged: {acknowledged}"));
            self.line(&format!("- Suppressed: {suppressed}"));
            self.line(&format!("- Baseline still present: {still_present}"));
            self.line(&format!("- Baseline resolved: {resolved}"));
            self.line(&format!(
                "- Baseline metadata: stale={metadata_stale}, missing={metadata_missing}"
            ));
            self.line(&format!("- Top debt area: {top_area}"));
            self.line(&format!("- Top repair route: {top_route}"));
            self.line(&format!("- Trend source: {trend}"));
            self.line("- RIPR Zero artifacts: `ripr/reports/ripr-zero-status.json`, `ripr/reports/ripr-zero-status.md`");
            self.blank();
        }
        if self.is_file(ZERO_MD) {
            self.full_report(ZERO_MD);
        } else if self.is_file(DELTA_JSON) {
            self.line("RIPR Zero status was not generated. Inspect `target/ripr/reports/baseline-debt-delta.json` and rerun `ripr zero status` locally.");
        } else {
            self.line("RIPR Zero status was not run. It requires `baseline-debt-delta.json`, which is produced only after an explicit gate mode and reviewed baseline are configured.");
        }
        self.blank();
    }

    fn sarif_and_badges(&mut self, upload_sarif: bool, pull_request: bool) {
        self.line("### SARIF and badge status");
        if upload_sarif {
            // Each SARIF renders for one event kind only (#14300), so its
            // absence on the other kind is expected, not a fault.
            let (diff_absent, seams_absent) = if pull_request {
                (
                    "missing or skipped",
                    "not generated (manual runs only; on a pull request the diff SARIF covers the changed lines)",
                )
            } else {
                (
                    "not generated (pull request runs only)",
                    "missing or skipped",
                )
            };
            self.generated_or(
                "- Diff SARIF",
                "target/ripr/reports/ripr-findings.sarif",
                diff_absent,
            );
            self.generated_or(
                "- Repo seam SARIF",
                "target/ripr/reports/ripr-seams.sarif",
                seams_absent,
            );
        } else {
            self.line("- SARIF upload: disabled by `RIPR_UPLOAD_SARIF`");
        }
        self.generated("- Badge JSON", "target/ripr/reports/repo-ripr-badge.json");
        self.generated(
            "- Badge Shields JSON",
            "target/ripr/reports/repo-ripr-badge-shields.json",
        );
        self.code_scanning_note(upload_sarif);
        self.blank();
    }

    /// The uploaded diff SARIF is what puts ripr comments on the pull
    /// request when `RIPR_COMMENT_MODE` is `off`: GitHub code scanning turns
    /// each uploaded result on a changed line into a review comment (#17422;
    /// `ci-packet` leaves unjudged and, since #18963, `exposed` findings out
    /// of the uploaded file). Say so
    /// on both pages, where a reader looks for why they are there and how to
    /// stop them.
    fn code_scanning_note(&mut self, upload_sarif: bool) {
        if upload_sarif && self.is_file("target/ripr/reports/ripr-findings.sarif") {
            self.line("- Code scanning shows each uploaded diff finding on a changed line as a review comment from `github-advanced-security[bot]`; findings ripr could not judge, and findings that tests appear to notice, are left out of the upload and stay in the `ripr-reports` artifact. `RIPR_COMMENT_MODE` does not control these comments; set `RIPR_UPLOAD_SARIF` to `\"false\"` in the workflow to stop them.");
        }
        if upload_sarif {
            self.sarif_cut_note();
        }
    }

    /// #20332: an uploaded SARIF cut at its byte budget reads as the whole
    /// list in code scanning, so the summary says how many are missing. A
    /// pull request run writes the diff file, a manual run the seam file.
    fn sarif_cut_note(&mut self) {
        for (label, path) in [
            ("diff SARIF", "target/ripr/reports/ripr-findings.sarif"),
            ("repo seam SARIF", "target/ripr/reports/ripr-seams.sarif"),
        ] {
            let cut = self
                .doc(path)
                .as_ref()
                .and_then(single_report)
                .and_then(sarif_results_cut);
            if let Some(cut) = cut {
                self.line(&format!(
                    "- The uploaded {label} was cut: {} of {} results did not fit the {}-byte results budget, so code scanning does not show all of them. Set `{SARIF_RESULTS_BYTES_ENV}` in the workflow `env:` to a larger byte count, or `0` to remove the cap.",
                    cut.omitted, cut.total, cut.budget
                ));
            }
        }
    }

    fn generated_or(&mut self, label: &str, path: &str, absent: &str) {
        let state = if self.is_file(path) {
            "generated"
        } else {
            absent
        };
        self.line(&format!("{label}: {state}"));
    }

    fn generated(&mut self, label: &str, path: &str) {
        let state = if self.is_file(path) {
            "generated"
        } else {
            "missing or skipped"
        };
        self.line(&format!("{label}: {state}"));
    }

    /// These counts print bare, without `markdown_inline`, as the shell
    /// step did.
    fn guidance_annotations(&mut self) {
        self.line("### PR guidance annotations");
        if let Some(doc) = self.doc(COMMENTS_JSON) {
            let count = |path: &str| doc.field(&[path], "0", "0");
            let comments = count("summary.comments");
            let summary_only = count("summary.summary_only");
            let suppressed = count("summary.suppressed");
            self.line(&format!("- Changed-line annotations emitted: {comments}"));
            self.line(&format!("- Summary-only recommendations: {summary_only}"));
            self.line(&format!("- Suppressed recommendations: {suppressed}"));
        } else {
            self.line("No PR test guidance report was generated. When `ripr review-comments` writes `target/ripr/review/comments.json`, this workflow emits changed-line check annotations by default.");
        }
        self.blank();
    }

    fn inline_comments(&mut self, comment_mode: &str, full: bool) {
        self.line("### PR inline comments");
        let mode = effective_comment_mode(comment_mode);
        self.line(&format!("- Mode: {}", inline(mode)));
        if let Some(doc) = self.doc("target/ripr/review/comment-publish-plan.json") {
            let count = |path: &str| inline(&doc.field(&[path], "0", "0"));
            let status = inline(&doc.field(&["status"], "unknown", "unknown"));
            let publishable = count("summary.publishable");
            let skipped = count("summary.skipped");
            let blocked = count("summary.blocked");
            let safe = inline(&doc.field(&["summary.safe_to_publish"], "false", "false"));
            self.line(&format!("- Status: {status}"));
            self.line(&format!(
                "- Counts: publishable={publishable}, skipped={skipped}, blocked={blocked}"
            ));
            self.line(&format!("- Safe to publish: {safe}"));
            self.line("- Plan artifacts: `ripr/review/comment-publish-plan.json`, `ripr/review/comment-publish-plan.md` in the `ripr-reports` artifact");
            self.line("- Boundary: inline comments remain opt-in; gate decisions remain separate pass/fail authority.");
            self.blank();
            // The plan is what `RIPR_COMMENT_MODE=plan` asks to see: which
            // lines would get a comment and why others are skipped. It stays
            // inline, collapsed. Its comment lines are bounded by the
            // inline-comment cap; each stale-comment delete is one line, and
            // stale comments are the previous run's capped set.
            if self.is_file("target/ripr/review/comment-publish-plan.md") {
                if full {
                    self.collapsed_report("target/ripr/review/comment-publish-plan.md");
                } else {
                    self.full_report("target/ripr/review/comment-publish-plan.md");
                }
            }
        } else {
            self.line("- Inline comments are disabled by default. Set `RIPR_COMMENT_MODE` to `plan` to inspect a publish plan or `inline` to publish same-repo changed-line comments when permissions are safe.");
        }
        self.blank();
    }

    /// A declined producer run, named from its own disclosure (#11161). The
    /// check envelope carries the refusal identity the shared gate predicate
    /// reads (`output::gate::producer_refusal`): an explicit
    /// non-consumable record plus the typed status, message, and repair
    /// route when the producer wrote them. Renders nothing for a complete,
    /// absent, or malformed check document — or for a consumable envelope
    /// without an outcome — so those keep their downstream handling.
    fn analysis_refusal_status(&mut self) {
        let Some(bytes) = self.files.bytes(CHECK_JSON) else {
            return;
        };
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => return,
        };
        // A bounded, partial, or incomplete document is not a refusal: those
        // keep their own named repairs and downstream states. Only a true
        // non-consumable refusal renders this block.
        if crate::output::gate::discloses_limited_findings_bound(&value)
            || crate::output::gate::discloses_limited_partial_scope(&value)
            || crate::output::gate::discloses_incomplete_analysis_outcome(&value)
        {
            return;
        }
        let Some(refusal) = crate::output::gate::producer_refusal(&value) else {
            return;
        };
        self.analysis_refused = true;
        let status = refusal.status.as_deref().unwrap_or("producer refusal");
        self.line("#### PR analysis did not run");
        self.line(&format!("- Producer run status: {}", code_span(status)));
        self.line(&format!(
            "- Producer message: {}",
            code_span(&refusal.message)
        ));
        self.line(
            "- This is a declined run, not a clean result: nothing was analyzed, \
             so downstream PR guidance, evidence, and gate packets carry missing or blocked states.",
        );
        self.line(&format!(
            "- Next step: {}",
            code_span(&refusal.repair_route)
        ));
        self.blank();
    }

    fn known_limits(&mut self) {
        self.line("### Known limits");
        self.line(
            "- Advisory static evidence only; review the named seam and write one focused test.",
        );
        self.line("- No automatic source edits or generated tests.");
        self.line("- No runtime mutation execution is performed by this workflow.");
    }

    /// The full report when it exists, otherwise the not-generated line.
    fn report_or(&mut self, path: &str, missing: &str) {
        if self.is_file(path) {
            self.full_report(path);
        } else {
            self.line(missing);
        }
        self.blank();
    }
}

/// `if .key then " label=" + .key else "" end`.
fn prefixed(value: &Value, key: &str, label: &str) -> Q {
    let found = jq::index(value, key)?;
    if jq::truthy(found) {
        jq::add(Value::from(label), found.clone())
    } else {
        Ok(Value::from(""))
    }
}

/// `[.list[]?.key] | if length == 0 then "none" else join(", ") end`.
fn each_field(value: &Value, list: &str, key: &str) -> Q {
    let mut found = Vec::new();
    for item in jq::each_at(value, list)? {
        found.push(jq::index(item, key)?.clone());
    }
    jq::join_or_none(&found)
}

/// `([.list[]?.key] | first) // "none"`.
fn first_field(value: &Value, list: &str, key: &str) -> Q {
    let mut found = Vec::new();
    for item in jq::each_at(value, list)? {
        found.push(jq::index(item, key)?.clone());
    }
    first_or_none(found)
}

fn first_or_none(values: Vec<Value>) -> Q {
    Ok(values
        .into_iter()
        .next()
        .filter(jq::truthy)
        .unwrap_or_else(|| Value::from("none")))
}

/// `.list[0]` on whatever the list is: null passes through, an array
/// yields its first item, anything else is a type error.
fn first_item(value: &Value) -> Result<&Value, Fail> {
    match value {
        Value::Null => Ok(&Value::Null),
        Value::Array(items) => Ok(items.first().unwrap_or(&Value::Null)),
        _ => Err(Fail),
    }
}

/// A top repair route as `path:line missing-discriminator`, or `none`.
fn repair_route(route: &Value) -> Q {
    if route.is_null() {
        return Ok(Value::from("none"));
    }
    let located = jq::location(route, "path", "unknown")?;
    let missing = jq::alt(
        route,
        &["missing_discriminator"],
        Value::from("missing discriminator unavailable"),
    )?;
    jq::add(jq::add(located, Value::from(" "))?, missing)
}

/// The per-language counts of the Language preview grouping block.
struct LanguageStats {
    artifact_entries: Inline,
    preview_entries: Inline,
    missing_preview_status: Inline,
    static_limit_entries: Inline,
    class_counts: Inline,
    static_limit_kinds: Inline,
    actionability_states: Inline,
    actionability_categories: Inline,
    repair_packet_ready: Inline,
}

impl LanguageStats {
    fn of(inputs: Option<&Result<Vec<Value>, Fail>>, language: &str) -> Self {
        let Some(inputs) = inputs else {
            return Self {
                artifact_entries: inline("0"),
                preview_entries: inline("0"),
                missing_preview_status: inline("0"),
                static_limit_entries: inline("0"),
                class_counts: inline("none"),
                static_limit_kinds: inline("none"),
                actionability_states: inline("none"),
                actionability_categories: inline("none"),
                repair_packet_ready: inline("0"),
            };
        };
        let mut objects = Vec::new();
        if let Ok(values) = inputs {
            for value in values {
                jq::objects(value, &mut objects);
            }
        }
        let wanted = Value::from(language);
        let matching = objects
            .into_iter()
            .filter(|object| object.get("language") == Some(&wanted))
            .collect::<Vec<_>>();
        let field = |object: &serde_json::Map<String, Value>, key: &str| {
            object.get(key).cloned().unwrap_or(Value::Null)
        };
        let query = |run: &dyn Fn() -> Q, fail: &str| match inputs {
            Ok(_) => run()
                .map(|value| inline(&captured(&jq::raw(&value))))
                .unwrap_or_else(|Fail| inline(fail)),
            Err(Fail) => inline(fail),
        };
        let counted = |keep: &ObjectTest<'_>| {
            query(
                &|| {
                    let mut count = 0_usize;
                    for object in &matching {
                        if keep(object)? {
                            count += 1;
                        }
                    }
                    Ok(Value::from(count))
                },
                "0",
            )
        };
        let preview = Value::from("preview");
        let tallied = |key: &str| {
            query(
                &|| {
                    let mut values = Vec::new();
                    for object in &matching {
                        let nested =
                            jq::index(&field(object, "preview_actionability"), key)?.clone();
                        let value = if jq::truthy(&nested) {
                            nested
                        } else {
                            field(object, key)
                        };
                        if !value.is_null() {
                            values.push(value);
                        }
                    }
                    Ok(jq::tally(values))
                },
                "none",
            )
        };
        Self {
            artifact_entries: counted(&|_| Ok(true)),
            preview_entries: counted(&|object| Ok(field(object, "language_status") == preview)),
            missing_preview_status: counted(&|object| {
                Ok(field(object, "language_status") != preview)
            }),
            static_limit_entries: counted(&|object| {
                Ok(!field(object, "static_limit_kind").is_null())
            }),
            class_counts: query(
                &|| {
                    Ok(jq::tally(
                        matching
                            .iter()
                            .map(|object| field(object, "classification"))
                            .filter(|value| !value.is_null())
                            .collect(),
                    ))
                },
                "none",
            ),
            static_limit_kinds: query(
                &|| {
                    jq::join_or_none(&jq::unique(
                        matching
                            .iter()
                            .map(|object| field(object, "static_limit_kind"))
                            .filter(|value| !value.is_null())
                            .collect(),
                    ))
                },
                "none",
            ),
            actionability_states: tallied("gap_state"),
            actionability_categories: tallied("actionability_category"),
            repair_packet_ready: counted(&|object| {
                Ok(jq::index(
                    &field(object, "preview_actionability"),
                    "repair_packet_ready",
                )? == &Value::Bool(true))
            }),
        }
    }
}
