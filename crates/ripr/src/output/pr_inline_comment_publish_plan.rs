use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use super::baseline_delta::{PreparedAnalysisScope, reported_gap_absence_not_evaluated_reason};
use super::cap_omitted_scope::cap_may_hide_changed_lines;
use super::markdown::{code_span, code_span_content, inline_prose, inline_prose_literal, prose};
use super::review_comments::SUMMARY_REASON_INLINE_CAP_REACHED;

const SCHEMA_VERSION: &str = "0.1";
const REPORT_KIND: &str = "pr_inline_comment_publish_plan";
const STATUS: &str = "advisory";
const DEFAULT_GENERATED_AT: &str = "unknown";
pub(crate) const DEFAULT_MAX_INLINE_COMMENTS: usize = 3;
/// Character budget for one untrusted field rendered as a code span in an
/// inline comment body: a changed expression or behavior, a missing
/// discriminator, or a repair start (#4446). Source text
/// has no size bound; without this a 40,000-character string literal made an
/// 80,324-character body.
const CODE_FIELD_CHAR_BUDGET: usize = 1_000;
/// Character budget for one untrusted prose field (why this matters, repair
/// text, guidance reason), which can embed an assertion shape or expression.
const PROSE_FIELD_CHAR_BUDGET: usize = 2_000;
/// Character budget for a heading field (gap title, repair route title).
const TITLE_FIELD_CHAR_BUDGET: usize = 200;
/// Skip reason for a comment whose projected published body exceeds
/// [`PUBLISHED_BODY_BYTE_CEILING`] (#4446).
const SKIP_REASON_COMMENT_BODY_TOO_LARGE: &str = "comment_body_too_large";
pub(super) const VERIFY_IN_ARTIFACT: &str = "Read the complete Verify command for this gap in the review guidance JSON (repair_card.verify_command).";
const SKIP_REASON_NOT_PUBLISHABLE: &str = "not_publishable";
const GAP_STATE_ACTIONABLE: &str = "actionable";
/// Plan operation for an existing RIPR comment whose gap this run no longer
/// reports (#17596): its body is rewritten in place to [`resolved_body`].
const OPERATION_RESOLVE: &str = "resolve";
/// Placement mode of a `resolve` operation, and of the `keep` planned for a
/// comment an earlier run already rewrote.
pub(super) const PLACEMENT_RESOLVED_EXISTING: &str = "resolved_existing";
const SOURCE_EXISTING_COMMENTS: &str = "existing_comments";
/// Hard ceiling on the projected published body of one inline comment.
///
/// GitHub rejects a comment body over 65,536 characters, and the generated
/// workflow posts every created inline comment in ONE review request, so a
/// single oversized body fails the request with 422 and loses every comment in
/// the batch. The ceiling is measured in UTF-8 bytes, which is never less than
/// the character or UTF-16 unit count GitHub may apply, and it keeps 5,536
/// bytes of headroom below the cap for encoding differences.
const PUBLISHED_BODY_BYTE_CEILING: usize = 60_000;
/// Bytes of fixed text the workflow's `compact_body` wrapper adds around the
/// plan body besides the dedupe key: the bold gap line, the `<details>`
/// block, the dedupe marker, and its fallback repair/verify strings.
const PUBLISHED_BODY_WRAPPER_BYTES: usize = 256;
const LIMITS_NOTE: &str = "Advisory inline-comment publish plan only; default workflows do not post comments, summary-only guidance is never published inline, and gate decisions remain separate.";

pub(crate) const DEFAULT_COMMENT_PUBLISH_PLAN_OUT: &str =
    "target/ripr/review/comment-publish-plan.json";
pub(crate) const DEFAULT_COMMENT_PUBLISH_PLAN_MD_OUT: &str =
    "target/ripr/review/comment-publish-plan.md";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommentMode {
    Off,
    Plan,
    Inline,
}

impl CommentMode {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "off" => Ok(Self::Off),
            "plan" => Ok(Self::Plan),
            "inline" => Ok(Self::Inline),
            "" => Err(
                "pr-comments plan mode is empty; expected `off`, `plan`, or `inline` (leave \
                 `--mode` out, or pass `off`, to publish no comments)"
                    .to_string(),
            ),
            _ => Err(crate::accepted_value::unknown_value(
                "pr-comments plan mode",
                value,
                &["off", "plan", "inline"],
            )),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Plan => "plan",
            Self::Inline => "inline",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommentPermissionContext {
    pub(crate) pull_request: Option<u64>,
    pub(crate) event_name: Option<String>,
    pub(crate) head_repo: Option<String>,
    pub(crate) base_repo: Option<String>,
    pub(crate) token_available: bool,
    pub(crate) write_permission: bool,
}

impl Default for CommentPermissionContext {
    fn default() -> Self {
        Self {
            pull_request: None,
            event_name: None,
            head_repo: None,
            base_repo: None,
            token_available: false,
            write_permission: true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommentPublishPlanInput {
    pub(crate) root: String,
    pub(crate) generated_at: String,
    pub(crate) mode: CommentMode,
    pub(crate) max_inline_comments: usize,
    pub(crate) pr_guidance_path: Option<String>,
    pub(crate) pr_guidance_json: Option<Result<String, String>>,
    pub(crate) existing_comments_path: Option<String>,
    pub(crate) existing_comments_json: Option<Result<String, String>>,
    pub(crate) permission: CommentPermissionContext,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommentPublishPlanReport {
    status: String,
    root: String,
    generated_at: String,
    mode: CommentMode,
    inputs: PlanInputs,
    limits: PlanLimits,
    summary: PlanSummary,
    operations: Vec<PlanOperation>,
    skipped: Vec<PlanSkipped>,
    blocked: Vec<PlanBlocked>,
    warnings: Vec<PlanWarning>,
    limits_note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanInputs {
    pr_guidance: Option<String>,
    existing_comments: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pull_request: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head_repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_repo: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanLimits {
    max_inline_comments: usize,
    advisory: bool,
    comments_default: &'static str,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
struct PlanSummary {
    guidance_comments: usize,
    summary_only: usize,
    suppressed: usize,
    /// Findings `review-comments` left out of its report at the item limit
    /// (`analysis_scope.cap_omitted_seams`, #20325). Omitted when zero, and
    /// when the report says none of them can sit on a changed line.
    #[serde(skip_serializing_if = "is_zero")]
    cap_omitted_seams: u64,
    /// When `false`, omitted cap findings cannot sit on changed lines (#17806).
    /// Omitted when unknown or `true` so inline review text stays conservative.
    #[serde(skip_serializing_if = "Option::is_none")]
    cap_omitted_seams_may_include_changed_lines: Option<bool>,
    /// Code points it did not evaluate at all (`unevaluated_seams` plus
    /// `budget_stopped_seams`). Omitted when zero.
    #[serde(skip_serializing_if = "is_zero")]
    unevaluated_seams: u64,
    publishable: usize,
    planned_create: usize,
    planned_update: usize,
    planned_keep: usize,
    planned_delete: usize,
    planned_resolve: usize,
    skipped: usize,
    blocked: usize,
    safe_to_publish: bool,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanOperation {
    operation: String,
    safe_to_publish: bool,
    dry_run: bool,
    source_collection: String,
    source_id: String,
    dedupe_key: String,
    placement: PlanPlacement,
    body: Option<String>,
    existing_comment_id: Option<u64>,
    skip_reason: Option<String>,
    blocked_reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanPlacement {
    path: String,
    line: u64,
    side: String,
    mode: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanSkipped {
    source_collection: String,
    source_id: Option<String>,
    dedupe_key: Option<String>,
    skip_reason: String,
    message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanBlocked {
    source_collection: String,
    source_id: Option<String>,
    dedupe_key: Option<String>,
    blocked_reason: String,
    message: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct PlanWarning {
    kind: String,
    message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExistingComment {
    comment_id: u64,
    dedupe_key: String,
    placement: PlanPlacement,
    body_hash: Option<String>,
    body: Option<String>,
    outdated: bool,
    /// An earlier run already rewrote this comment to the resolved note.
    resolved: bool,
}

pub(crate) fn build_comment_publish_plan_report(
    input: CommentPublishPlanInput,
) -> CommentPublishPlanReport {
    let generated_at = if input.generated_at.trim().is_empty() {
        DEFAULT_GENERATED_AT.to_string()
    } else {
        input.generated_at.clone()
    };
    let limits = PlanLimits {
        max_inline_comments: input.max_inline_comments,
        advisory: true,
        comments_default: "off",
    };
    let inputs = PlanInputs {
        pr_guidance: input.pr_guidance_path.clone(),
        existing_comments: input.existing_comments_path.clone(),
        pull_request: input.permission.pull_request,
        event_name: input.permission.event_name.clone(),
        head_repo: input.permission.head_repo.clone(),
        base_repo: input.permission.base_repo.clone(),
    };
    let mut warnings = Vec::new();
    let existing = parse_existing_comments(&input, &mut warnings);

    let mut report = CommentPublishPlanReport {
        status: STATUS.to_string(),
        root: input.root.clone(),
        generated_at,
        mode: input.mode,
        inputs,
        limits,
        summary: PlanSummary::default(),
        operations: Vec::new(),
        skipped: Vec::new(),
        blocked: Vec::new(),
        warnings,
        limits_note: LIMITS_NOTE.to_string(),
    };

    if input.mode == CommentMode::Off {
        report.skipped.push(PlanSkipped {
            source_collection: "mode".to_string(),
            source_id: None,
            dedupe_key: None,
            skip_reason: "mode_off".to_string(),
            message: "Inline comment planning is disabled by default.".to_string(),
        });
        report.summary.skipped = report.skipped.len();
        return report;
    }

    let Some(guidance) = parse_pr_guidance(&input, &mut report) else {
        report.summary.blocked = report.blocked.len();
        return report;
    };

    let comments = array_items(&guidance, "comments");
    let summary_only = array_items(&guidance, "summary_only");
    let suppressed = array_items(&guidance, "suppressed");
    report.summary.guidance_comments = comments.len();
    report.summary.summary_only = summary_only.len();
    report.summary.suppressed = suppressed.len();
    let scope_count = |key: &str| guidance["analysis_scope"][key].as_u64().unwrap_or(0);
    report.summary.cap_omitted_seams_may_include_changed_lines = guidance["analysis_scope"]
        .get("cap_omitted_seams_may_include_changed_lines")
        .and_then(Value::as_bool);
    // A cap that dropped only unchanged code hides nothing from this pull
    // request, as the summary comment already reads it.
    if cap_may_hide_changed_lines(&guidance["analysis_scope"]) {
        report.summary.cap_omitted_seams = scope_count("cap_omitted_seams");
    }
    report.summary.unevaluated_seams =
        scope_count("unevaluated_seams").saturating_add(scope_count("budget_stopped_seams"));

    // Keys this run's guidance names. An existing comment with one of them is
    // matched by key and never taken over by the line fallback below.
    let guidance_keys = comments
        .iter()
        .filter_map(|item| string_field(item, "dedupe_key"))
        .collect::<BTreeSet<_>>();
    let mut matched_existing = BTreeSet::new();
    for item in comments {
        add_comment_item_plan(
            &input,
            item,
            &existing,
            &guidance_keys,
            &mut matched_existing,
            &mut report,
        );
    }
    for item in summary_only {
        report.skipped.push(PlanSkipped {
            source_collection: "summary_only".to_string(),
            source_id: string_field(item, "id"),
            dedupe_key: string_field(item, "dedupe_key"),
            skip_reason: "summary_only".to_string(),
            message: "Summary-only guidance is visible in comments.md but is not eligible for inline publishing."
                .to_string(),
        });
    }
    for item in suppressed {
        report.skipped.push(PlanSkipped {
            source_collection: "suppressed".to_string(),
            source_id: string_field(item, "id").or_else(|| string_field(item, "seam_id")),
            dedupe_key: string_field(item, "dedupe_key"),
            skip_reason: "suppressed".to_string(),
            message: "Suppressed guidance is visible in comments.md but is not eligible for inline publishing."
                .to_string(),
        });
    }
    let stale_scope = StaleScope::from_guidance(&guidance);
    let resolve_is_safe =
        input.mode == CommentMode::Inline && permission_blockers(&input).is_empty();
    for existing_comment in existing
        .values()
        .filter(|comment| !matched_existing.contains(&comment.dedupe_key))
    {
        let operation = if existing_comment.resolved && !stale_scope.still_listed(existing_comment)
        {
            // Already rewritten by an earlier run: nothing to send.
            resolved_existing_operation("keep", existing_comment, None, false)
        } else if stale_scope.no_longer_reported(existing_comment) {
            resolved_existing_operation(
                OPERATION_RESOLVE,
                existing_comment,
                Some(resolved_body(existing_comment)),
                resolve_is_safe,
            )
        } else {
            report.warnings.push(PlanWarning {
                kind: "stale_existing_comment".to_string(),
                message:
                    "Existing RIPR comment no longer has a matching publishable recommendation."
                        .to_string(),
            });
            PlanOperation {
                operation: "delete".to_string(),
                safe_to_publish: false,
                dry_run: true,
                source_collection: SOURCE_EXISTING_COMMENTS.to_string(),
                source_id: existing_comment.comment_id.to_string(),
                dedupe_key: existing_comment.dedupe_key.clone(),
                placement: PlanPlacement {
                    mode: "stale_existing".to_string(),
                    ..existing_comment.placement.clone()
                },
                body: None,
                existing_comment_id: Some(existing_comment.comment_id),
                skip_reason: None,
                blocked_reason: None,
            }
        };
        report.operations.push(operation);
    }

    summarize(&mut report);
    report
}

/// What this run's guidance still says, for deciding whether an unmatched
/// existing comment can be rewritten as no longer reported (#17596).
///
/// Fail closed: the rewrite states that RIPR no longer reports the gap, so it
/// is planned only when the analysis completed, the guidance names neither
/// the comment's key nor its line in any collection, and the disclosed
/// `analysis_scope` covers the comment's file. That last part is the
/// baseline's own predicate for reading absence as resolved (#9301), in its
/// form for a reported gap: seams dropped by the cap, a seam ripr could not
/// judge in the function the comment sits in (or one it cannot place outside
/// that function, #20321), seams the staged scope or review budget skipped, a file that was not parsed or not analyzed, and a document with
/// no scope disclosure all keep the comment a review-only `delete`. So does
/// an outdated comment. A seam the run judged and found not actionable is
/// the fixed gap itself and does not refuse.
struct StaleScope<'a> {
    complete: bool,
    analysis_scope: PreparedAnalysisScope<'a>,
    keys: BTreeSet<String>,
    /// The `file:line` tail of each listed key (`ripr:<seam>:<file>:<line>`).
    /// An edit can give a seam a new id on the same line, and a summary-only
    /// item has no placement to compare.
    key_locations: BTreeSet<String>,
    lines: BTreeSet<(String, u64, String)>,
}

/// The part of a dedupe key after its seam id, when the key has one.
fn key_location(dedupe_key: &str) -> Option<&str> {
    dedupe_key
        .splitn(3, ':')
        .nth(2)
        .filter(|tail| !tail.is_empty())
}

impl<'a> StaleScope<'a> {
    fn from_guidance(guidance: &'a Value) -> Self {
        let mut keys = BTreeSet::new();
        let mut key_locations = BTreeSet::new();
        let mut lines = BTreeSet::new();
        for collection in ["comments", "summary_only", "suppressed"] {
            for item in array_items(guidance, collection) {
                if let Some(key) = string_field(item, "dedupe_key") {
                    if let Some(location) = key_location(&key) {
                        key_locations.insert(location.to_string());
                    }
                    keys.insert(key);
                }
                if let Some(placement) = placement_from_comment(item) {
                    lines.insert((placement.path, placement.line, placement.side));
                }
            }
        }
        Self {
            complete: guidance.get("status").and_then(Value::as_str) != Some("incomplete"),
            analysis_scope: PreparedAnalysisScope::new(guidance.get("analysis_scope")),
            keys,
            key_locations,
            lines,
        }
    }

    /// Whether this run's guidance lists the comment's gap, by key or line.
    fn still_listed(&self, comment: &ExistingComment) -> bool {
        self.keys.contains(&comment.dedupe_key)
            || key_location(&comment.dedupe_key)
                .is_some_and(|location| self.key_locations.contains(location))
            || self.lines.contains(&(
                comment.placement.path.clone(),
                comment.placement.line,
                comment.placement.side.clone(),
            ))
    }

    fn no_longer_reported(&self, comment: &ExistingComment) -> bool {
        self.complete
            && !comment.outdated
            && !self.still_listed(comment)
            && reported_gap_absence_not_evaluated_reason(
                &self.analysis_scope,
                &comment.placement.path,
                comment.placement.line,
            )
            .is_none()
    }
}

fn resolved_existing_operation(
    operation: &str,
    existing_comment: &ExistingComment,
    body: Option<String>,
    safe_to_publish: bool,
) -> PlanOperation {
    PlanOperation {
        operation: operation.to_string(),
        safe_to_publish,
        dry_run: true,
        source_collection: SOURCE_EXISTING_COMMENTS.to_string(),
        source_id: existing_comment.comment_id.to_string(),
        dedupe_key: existing_comment.dedupe_key.clone(),
        placement: PlanPlacement {
            mode: PLACEMENT_RESOLVED_EXISTING.to_string(),
            ..existing_comment.placement.clone()
        },
        body,
        existing_comment_id: Some(existing_comment.comment_id),
        skip_reason: None,
        blocked_reason: None,
    }
}

/// The one-line body a comment is rewritten to once its gap is no longer
/// reported: the earlier lead struck through, so a reviewer sees which
/// request it was. The publish step adds the head commit and the marker.
fn resolved_body(existing_comment: &ExistingComment) -> String {
    let title = existing_comment
        .body
        .as_deref()
        .and_then(gap_title_from_comment_body)
        .filter(|title| !title.is_empty());
    match title {
        Some(title) => format!(
            "~~**ripr: {}**~~ No longer reported.",
            inline_prose_literal(&bounded_field(&title, TITLE_FIELD_CHAR_BUDGET))
        ),
        None => "~~**ripr gap**~~ No longer reported.".to_string(),
    }
}

pub(crate) fn render_comment_publish_plan_json(
    report: &CommentPublishPlanReport,
) -> Result<String, String> {
    #[derive(Serialize)]
    struct JsonReport<'a> {
        schema_version: &'static str,
        tool: &'static str,
        kind: &'static str,
        status: &'a str,
        root: &'a str,
        generated_at: &'a str,
        mode: &'static str,
        inputs: &'a PlanInputs,
        limits: &'a PlanLimits,
        summary: &'a PlanSummary,
        operations: &'a [PlanOperation],
        skipped: &'a [PlanSkipped],
        blocked: &'a [PlanBlocked],
        warnings: &'a [PlanWarning],
        limits_note: &'a str,
    }

    serde_json::to_string_pretty(&JsonReport {
        schema_version: SCHEMA_VERSION,
        tool: "ripr",
        kind: REPORT_KIND,
        status: &report.status,
        root: &report.root,
        generated_at: &report.generated_at,
        mode: report.mode.as_str(),
        inputs: &report.inputs,
        limits: &report.limits,
        summary: &report.summary,
        operations: &report.operations,
        skipped: &report.skipped,
        blocked: &report.blocked,
        warnings: &report.warnings,
        limits_note: &report.limits_note,
    })
    .map_err(|err| format!("render PR inline comment publish-plan JSON failed: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn render_comment_publish_plan_markdown(report: &CommentPublishPlanReport) -> String {
    let mut out = String::new();
    out.push_str("# RIPR Inline Comment Publish Plan\n\n");
    out.push_str(&format!("Mode: {}\n", report.mode.as_str()));
    out.push_str(&format!("Status: {}\n\n", report.status));

    if !report.blocked.is_empty() {
        out.push_str("Blocked:\n");
        for (reason, count) in reason_counts(
            report
                .blocked
                .iter()
                .map(|blocked| blocked.blocked_reason.as_str()),
        ) {
            let message = blocked_message_for_markdown(&reason, &report.blocked);
            // #7753: count-aware noun — "1 item blocked", never "1 items blocked".
            out.push_str(&format!(
                "- {reason}: {} ({message})\n",
                crate::output::count_noun::count_noun(count, "item blocked", "items blocked")
            ));
        }
        out.push_str("\nNext:\n");
        if report
            .blocked
            .iter()
            .any(|blocked| blocked.blocked_reason == "missing_pr_guidance")
        {
            out.push_str("- run `ripr review-comments` before planning inline comments.\n\n");
            out.push_str("Limits:\n");
            out.push_str("- Advisory inline-comment publish plan only.\n");
            out.push_str("- Missing input is visible and does not change gate authority.\n");
        } else {
            out.push_str(&blocked_next_steps(&report.blocked));
            out.push('\n');
            out.push_str("Limits:\n");
            out.push_str("- Advisory inline-comment publish plan only.\n");
            out.push_str("- Default workflows do not post comments.\n");
        }
        return out;
    }

    out.push_str("Summary:\n");
    out.push_str(&format!(
        "- publishable comments: {}\n",
        report.summary.publishable
    ));
    out.push_str(&format!("- skipped: {}\n", report.summary.skipped));
    out.push_str(&format!("- blocked: {}\n", report.summary.blocked));
    // #17809: under `Mode: inline` the default line read as a contradiction.
    if report.mode != CommentMode::Inline {
        out.push_str("- default: inline comments are off\n");
    }
    out.push('\n');

    if !report.operations.is_empty() {
        out.push_str("Planned operations:\n");
        for operation in &report.operations {
            if operation.operation == "delete" {
                out.push_str(&format!(
                    "- delete stale existing RIPR comment {}\n",
                    code_span(&operation.dedupe_key)
                ));
                continue;
            }
            if operation.source_collection == SOURCE_EXISTING_COMMENTS {
                let what = if operation.operation == OPERATION_RESOLVE {
                    "mark as no longer reported: existing RIPR comment"
                } else {
                    "keep (already marked as no longer reported): existing RIPR comment"
                };
                out.push_str(&format!("- {what} {}\n", code_span(&operation.dedupe_key)));
                continue;
            }
            out.push_str(&format!(
                "- {} {} {}\n",
                operation.operation,
                inline_prose(&format!(
                    "{}:{}",
                    operation.placement.path, operation.placement.line
                )),
                code_span(&operation.dedupe_key)
            ));
            if let Some(body) = operation.body.as_deref() {
                if let Some(gap) = gap_title_from_comment_body(body) {
                    out.push_str(&format!("  - gap: {}\n", inline_prose(&gap)));
                }
                if let Some(changed) = changed_behavior_from_body(Some(body)) {
                    out.push_str(&format!("  - changed behavior: {}\n", code_span(&changed)));
                }
                if let Some(route) = repair_route_from_body(Some(body)) {
                    out.push_str(&format!("  - repair route: {}\n", inline_prose(&route)));
                }
                if let Some(repair) = repair_from_body(Some(body)) {
                    out.push_str(&format!("  - repair: {}\n", inline_prose(&repair)));
                }
                if let Some(start) = start_repair_from_body(Some(body)) {
                    out.push_str(&format!("  - start the repair: {}\n", code_span(&start)));
                }
                if let Some(verify) = verify_from_body(Some(body)) {
                    out.push_str(&format!("  - verify: {}\n", code_span(&verify)));
                } else if body.ends_with(VERIFY_IN_ARTIFACT) {
                    out.push_str(&format!("  - verify: {VERIFY_IN_ARTIFACT}\n"));
                }
            }
        }
        out.push('\n');
    }

    if !report.skipped.is_empty() {
        out.push_str("Skipped:\n");
        for (reason, count) in reason_counts(
            report
                .skipped
                .iter()
                .map(|skipped| skipped.skip_reason.as_str()),
        ) {
            out.push_str(&format!(
                "- {reason}: {}\n",
                skipped_summary(&reason, count)
            ));
        }
        out.push('\n');
    }

    out.push_str("Limits:\n");
    out.push_str("- Advisory inline-comment publish plan only.\n");
    if report
        .operations
        .iter()
        .any(|operation| operation.operation == "delete")
    {
        out.push_str("- Stale cleanup is explicit and reviewable.\n");
    } else if report
        .operations
        .iter()
        .any(|operation| operation.source_collection == SOURCE_EXISTING_COMMENTS)
    {
        out.push_str(
            "- Rewrites only RIPR comments whose gap is no longer reported; deletes nothing.\n",
        );
    } else if report
        .operations
        .iter()
        .any(|operation| operation.operation == "update" || operation.operation == "keep")
    {
        out.push_str("- Dedupe keys prevent duplicate RIPR comments.\n");
    } else if report
        .skipped
        .iter()
        .any(|skipped| skipped.skip_reason == SUMMARY_REASON_INLINE_CAP_REACHED)
    {
        out.push_str("- Never publishes summary-only guidance inline.\n");
    } else {
        out.push_str("- Does not post comments unless explicit inline mode is configured.\n");
        out.push_str("- Never publishes summary-only guidance inline.\n");
        out.push_str("- Gate decision remains separate pass/fail authority.\n");
    }
    out
}

pub(crate) use crate::output::path::display_path;

fn parse_pr_guidance(
    input: &CommentPublishPlanInput,
    report: &mut CommentPublishPlanReport,
) -> Option<Value> {
    let Some(path) = input.pr_guidance_path.as_deref() else {
        report.blocked.push(PlanBlocked {
            source_collection: "pr_guidance".to_string(),
            source_id: None,
            dedupe_key: None,
            blocked_reason: "missing_pr_guidance".to_string(),
            message: "No review-comments JSON was supplied.".to_string(),
        });
        return None;
    };
    let Some(text) = &input.pr_guidance_json else {
        report.blocked.push(PlanBlocked {
            source_collection: "pr_guidance".to_string(),
            source_id: None,
            dedupe_key: None,
            blocked_reason: "missing_pr_guidance".to_string(),
            message: format!("No review-comments JSON was loaded from {path}."),
        });
        return None;
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            report.blocked.push(PlanBlocked {
                source_collection: "pr_guidance".to_string(),
                source_id: None,
                dedupe_key: None,
                blocked_reason: "missing_pr_guidance".to_string(),
                message: format!("Could not read review-comments JSON {path}: {error}."),
            });
            return None;
        }
    };
    match serde_json::from_str::<Value>(text) {
        Ok(value) => Some(value),
        Err(error) => {
            report.blocked.push(PlanBlocked {
                source_collection: "pr_guidance".to_string(),
                source_id: None,
                dedupe_key: None,
                blocked_reason: "malformed_pr_guidance".to_string(),
                message: format!("Review-comments JSON {path} is malformed: {error}."),
            });
            None
        }
    }
}

fn parse_existing_comments(
    input: &CommentPublishPlanInput,
    warnings: &mut Vec<PlanWarning>,
) -> BTreeMap<String, ExistingComment> {
    let mut existing = BTreeMap::new();
    let Some(path) = input.existing_comments_path.as_deref() else {
        return existing;
    };
    let Some(text) = &input.existing_comments_json else {
        warnings.push(PlanWarning {
            kind: "existing_comments_unavailable".to_string(),
            message: format!("Existing-comment metadata {path} was supplied but not loaded."),
        });
        return existing;
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            warnings.push(PlanWarning {
                kind: "existing_comments_unavailable".to_string(),
                message: format!("Existing-comment metadata {path} could not be read: {error}."),
            });
            return existing;
        }
    };
    let value = match serde_json::from_str::<Value>(text) {
        Ok(value) => value,
        Err(error) => {
            warnings.push(PlanWarning {
                kind: "existing_comments_malformed".to_string(),
                message: format!("Existing-comment metadata {path} is malformed: {error}."),
            });
            return existing;
        }
    };
    for item in array_items(&value, "comments") {
        let Some(dedupe_key) = string_field(item, "dedupe_key") else {
            continue;
        };
        let Some(comment_id) = item.get("comment_id").and_then(Value::as_u64) else {
            continue;
        };
        let placement = PlanPlacement {
            path: string_field(item, "path").unwrap_or_else(|| "unknown".to_string()),
            line: item.get("line").and_then(Value::as_u64).unwrap_or(0),
            side: string_field(item, "side").unwrap_or_else(|| "RIGHT".to_string()),
            mode: "existing_comment".to_string(),
        };
        existing.insert(
            dedupe_key.clone(),
            ExistingComment {
                comment_id,
                dedupe_key,
                placement,
                body_hash: string_field(item, "body_hash"),
                body: string_field(item, "body"),
                outdated: item
                    .get("outdated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                resolved: item
                    .get("resolved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
        );
    }
    existing
}

fn add_comment_item_plan(
    input: &CommentPublishPlanInput,
    item: &Value,
    existing: &BTreeMap<String, ExistingComment>,
    guidance_keys: &BTreeSet<String>,
    matched_existing: &mut BTreeSet<String>,
    report: &mut CommentPublishPlanReport,
) {
    let source_id = string_field(item, "id");
    let dedupe_key = string_field(item, "dedupe_key");
    // Fail closed: only a card whose gap_state is `actionable` names a test to
    // add. Any other state (a static limitation, already observed, internal
    // only, unknown) and a card with no gap_state are notes about what RIPR
    // could not follow or has nothing to ask for. Posted as a review comment
    // they read as ripr's own bookkeeping ("repair route missing") on the
    // author's code and take a slot from a gap the author can act on. They stay
    // in comments.md and the summary comment.
    if string_field(item, "gap_state").as_deref() != Some(GAP_STATE_ACTIONABLE) {
        report.skipped.push(PlanSkipped {
            source_collection: "comments".to_string(),
            source_id,
            dedupe_key,
            skip_reason: SKIP_REASON_NOT_PUBLISHABLE.to_string(),
            message: "RIPR has no test to suggest for this card, so it is not posted as an inline comment.".to_string(),
        });
        return;
    }
    let Some(dedupe_key) = dedupe_key else {
        report.blocked.push(PlanBlocked {
            source_collection: "comments".to_string(),
            source_id,
            dedupe_key: None,
            blocked_reason: "missing_dedupe_key".to_string(),
            message: "Changed-line guidance is missing a dedupe_key.".to_string(),
        });
        return;
    };
    let Some(placement) = placement_from_comment(item) else {
        report.blocked.push(PlanBlocked {
            source_collection: "comments".to_string(),
            source_id,
            dedupe_key: Some(dedupe_key),
            blocked_reason: "missing_changed_line_placement".to_string(),
            message: "Changed-line guidance is missing safe placement.".to_string(),
        });
        return;
    };
    let blockers = permission_blockers(input);
    if input.mode == CommentMode::Inline && !blockers.is_empty() {
        for (reason, message) in blockers {
            report.blocked.push(PlanBlocked {
                source_collection: "comments".to_string(),
                source_id: source_id.clone(),
                dedupe_key: Some(dedupe_key.clone()),
                blocked_reason: reason,
                message,
            });
        }
        return;
    }
    if report.summary.publishable >= input.max_inline_comments {
        report.skipped.push(PlanSkipped {
            source_collection: "comments".to_string(),
            source_id,
            dedupe_key: Some(dedupe_key),
            skip_reason: SUMMARY_REASON_INLINE_CAP_REACHED.to_string(),
            message: "Default inline comment cap reached.".to_string(),
        });
        return;
    }

    let body = comment_body(item);
    let existing_comment = existing.get(&dedupe_key).or_else(|| {
        existing_comment_at_same_line(existing, guidance_keys, matched_existing, &placement)
    });
    if let Some(existing_comment) = existing_comment {
        matched_existing.insert(existing_comment.dedupe_key.clone());
    }
    if projected_published_body_bytes(&body, &dedupe_key) > PUBLISHED_BODY_BYTE_CEILING {
        // Kept out of the batched review so it cannot fail the request for
        // every other comment; the recommendation stays in comments.md.
        report.skipped.push(PlanSkipped {
            source_collection: "comments".to_string(),
            source_id,
            dedupe_key: Some(dedupe_key),
            skip_reason: SKIP_REASON_COMMENT_BODY_TOO_LARGE.to_string(),
            message: format!(
                "Inline comment body would exceed the {PUBLISHED_BODY_BYTE_CEILING}-byte publish ceiling."
            ),
        });
        return;
    }
    let operation = match existing_comment {
        Some(existing_comment) if existing_comment_matches_body(existing_comment, &body) => "keep",
        Some(_) => "update",
        None => "create",
    };
    let safe_to_publish = input.mode == CommentMode::Inline;
    report.summary.publishable += 1;
    report.operations.push(PlanOperation {
        operation: operation.to_string(),
        safe_to_publish,
        dry_run: true,
        source_collection: "comments".to_string(),
        source_id: source_id.unwrap_or_else(|| dedupe_key.clone()),
        dedupe_key,
        placement,
        body: Some(body),
        existing_comment_id: existing_comment.map(|comment| comment.comment_id),
        skip_reason: None,
        blocked_reason: None,
    });
}

/// An existing RIPR comment that GitHub still shows on the line a new
/// recommendation targets, under a key this run no longer produces.
///
/// The dedupe key carries the seam's line, so a push that only moves the code
/// (a line inserted above it) changes the key while GitHub moves the old
/// comment along with the code. Matching by key alone would post a second,
/// identical comment on that line and leave the first one as stale. Taking
/// the old comment over turns that into an `update` that rewrites its body
/// and marker. An outdated comment (GitHub could not follow its line), a
/// comment another recommendation matches by key, and one already taken are
/// never used.
fn existing_comment_at_same_line<'a>(
    existing: &'a BTreeMap<String, ExistingComment>,
    guidance_keys: &BTreeSet<String>,
    matched_existing: &BTreeSet<String>,
    placement: &PlanPlacement,
) -> Option<&'a ExistingComment> {
    existing.values().find(|comment| {
        !comment.outdated
            && comment.placement.path == placement.path
            && comment.placement.line == placement.line
            && comment.placement.side == placement.side
            && !guidance_keys.contains(&comment.dedupe_key)
            && !matched_existing.contains(&comment.dedupe_key)
    })
}

/// Upper bound, in UTF-8 bytes, of the body the generated workflow publishes
/// for `body`. `output::pr_inline_comment_github::compact_body` (once the
/// workflow's jq, #5409) wraps the full plan body with a bold line
/// built from the gap title, the first Repair line, the test facts, and the
/// start or verify line (disjoint parts of `body`, so at most `body` again), plus fixed text
/// and the dedupe key.
fn projected_published_body_bytes(body: &str, dedupe_key: &str) -> usize {
    body.len()
        .saturating_mul(2)
        .saturating_add(super::pr_inline_comment_github::encode_marker_key(dedupe_key).len())
        .saturating_add(PUBLISHED_BODY_WRAPPER_BYTES)
}

/// `text` cut to at most `budget` characters, with an explicit elision marker
/// naming how many characters were dropped. The cut is on a `char` boundary,
/// never inside a multi-byte character, and happens before any code-span
/// rendering so the fence is chosen from the text actually shown.
fn bounded_field(text: &str, budget: usize) -> String {
    let total = text.chars().count();
    if total <= budget {
        return text.to_string();
    }
    let kept = text.chars().take(budget).collect::<String>();
    format!("{kept} ... [ripr elided {} chars]", total - budget)
}

fn permission_blockers(input: &CommentPublishPlanInput) -> Vec<(String, String)> {
    let mut blockers = Vec::new();
    match input.permission.event_name.as_deref() {
        Some("pull_request") => {}
        Some(_) => blockers.push((
            "unsafe_event".to_string(),
            "Inline comments are disabled for this event context.".to_string(),
        )),
        None => blockers.push((
            "unsafe_event".to_string(),
            "Inline comments require an explicit pull_request event context.".to_string(),
        )),
    }
    if input.permission.pull_request.is_none() {
        blockers.push((
            "missing_pull_request".to_string(),
            "Inline comments require a pull request number.".to_string(),
        ));
    }
    if let (Some(head), Some(base)) = (
        input.permission.head_repo.as_deref(),
        input.permission.base_repo.as_deref(),
    ) && head != base
    {
        blockers.push((
            "fork_untrusted".to_string(),
            "Inline comments are disabled for untrusted fork pull requests.".to_string(),
        ));
    }
    if !input.permission.token_available {
        blockers.push((
            "missing_token".to_string(),
            "No pull-request write token is available.".to_string(),
        ));
    } else if !input.permission.write_permission {
        blockers.push((
            "missing_write_permission".to_string(),
            "Workflow token cannot write PR comments.".to_string(),
        ));
    }
    blockers
}

fn summarize(report: &mut CommentPublishPlanReport) {
    report.summary.planned_create = count_operations(report, "create");
    report.summary.planned_update = count_operations(report, "update");
    report.summary.planned_keep = count_operations(report, "keep");
    report.summary.planned_delete = count_operations(report, "delete");
    report.summary.planned_resolve = count_operations(report, OPERATION_RESOLVE);
    report.summary.skipped = report.skipped.len();
    report.summary.blocked = report.blocked.len();
    // A plan with nothing to create or update is still worth publishing when
    // it rewrites a comment whose gap is gone (#17596).
    let safe_resolve = report
        .operations
        .iter()
        .any(|operation| operation.operation == OPERATION_RESOLVE && operation.safe_to_publish);
    report.summary.safe_to_publish = report.mode == CommentMode::Inline
        && (report.summary.publishable > 0 || safe_resolve)
        && report.summary.blocked == 0
        && report
            .operations
            .iter()
            .filter(|operation| operation.source_collection != SOURCE_EXISTING_COMMENTS)
            .all(|operation| operation.safe_to_publish);
}

fn count_operations(report: &CommentPublishPlanReport, operation: &str) -> usize {
    report
        .operations
        .iter()
        .filter(|item| item.operation == operation)
        .count()
}

fn array_items<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn placement_from_comment(item: &Value) -> Option<PlanPlacement> {
    let placement = item.get("placement")?;
    if placement.is_null() {
        return None;
    }
    let path = string_field(placement, "path")?;
    let line = placement.get("line").and_then(Value::as_u64)?;
    let side = string_field(placement, "side").unwrap_or_else(|| "RIGHT".to_string());
    let mode = string_field(placement, "mode").unwrap_or_else(|| "exact_seam_line".to_string());
    Some(PlanPlacement {
        path,
        line,
        side,
        mode,
    })
}

fn comment_body(item: &Value) -> String {
    let verify = item
        .pointer("/repair_card/verify_command")
        .and_then(Value::as_str);
    // The projected limit includes the compact wrapper, dedupe key and any
    // displaced-line note. Render a whole command or a whole recovery message.
    let include_verify =
        verify.is_none_or(|command| command.trim().len() <= PUBLISHED_BODY_BYTE_CEILING);
    let body = placed_comment_body(item, include_verify);
    if include_verify
        && verify.is_some()
        && projected_published_body_bytes(&body, item["dedupe_key"].as_str().unwrap_or_default())
            > PUBLISHED_BODY_BYTE_CEILING
    {
        return placed_comment_body(item, false);
    }
    body
}

fn placed_comment_body(item: &Value, include_verify: bool) -> String {
    let body = card_body(item, include_verify);
    // A card placed on another changed line of the seam's function names the
    // gap's own line first (#14303), so "Changed behavior" is not read as the
    // line the comment sits on.
    let Some((line, expression)) = super::review_comments::displaced_seam_location(item) else {
        return body;
    };
    let mut note = format!("Gap at line {line} of this function");
    if !expression.is_empty() {
        note.push_str(": ");
        note.push_str(&code_span(&bounded_field(
            expression,
            CODE_FIELD_CHAR_BUDGET,
        )));
    }
    note.push_str(". This comment sits on the nearest changed line.\n\n");
    // `prose` is a fixpoint, so the already-rendered body is unchanged by a
    // second pass; the note is parsed in its real block context.
    match body.split_once("\n\n") {
        Some((heading, rest)) => prose(&format!("{heading}\n\n{note}{rest}")),
        None => prose(&format!("{body}\n\n{note}")),
    }
}

fn card_body(item: &Value, include_verify: bool) -> String {
    if let Some(card) = item.get("repair_card").and_then(Value::as_object) {
        let gap_kind = card
            .get("gap_kind")
            .and_then(Value::as_str)
            .unwrap_or("repairable gap");
        let gap_title = gap_title(gap_kind);
        let changed_behavior = card
            .get("changed_behavior")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let why = card
            .get("why_this_matters")
            .and_then(Value::as_str)
            .unwrap_or("This PR-local gap has a bounded repair route.");
        let repair = card
            .get("repair")
            .and_then(Value::as_str)
            .unwrap_or("Follow the repair route in the gap ledger.");
        let repair_route = card
            .get("repair_route")
            .and_then(|value| value.get("route_kind"))
            .and_then(Value::as_str)
            .map(repair_route_title);
        let verify = card
            .get("verify_command")
            .and_then(Value::as_str)
            .unwrap_or("ripr first-action --root .");
        return repair_card_body(
            &gap_title,
            changed_behavior,
            why,
            repair_route.as_deref(),
            repair,
            &gap_card_test_facts(item, repair),
            if include_verify {
                NextStep::Verify(verify)
            } else {
                NextStep::VerifyInArtifact
            },
        );
    }
    if let Some(missing) = string_field(item, "missing_discriminator") {
        let missing = normalize_missing_discriminator(&missing);
        // The changed behavior is the seam's own expression; the missing
        // discriminator is what the tests lack and goes on the Repair line
        // (#18042). With no seam expression the section is omitted rather
        // than filled with the discriminator.
        let changed = item
            .pointer("/seam/expression")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|expression| !expression.is_empty());
        // Boundary wording only for a boundary seam. An item without a
        // `kind` comes from guidance older than the field, which carried a
        // discriminator only for boundary seams, and keeps that wording.
        let boundary = item
            .get("kind")
            .and_then(Value::as_str)
            .is_none_or(|kind| kind == "predicate_boundary");
        // Bounded here before the code span; `repair_card_body` bounds the
        // Changed behavior copy itself, so `changed` goes there unbounded.
        let missing_span = code_span(&bounded_field(&missing, CODE_FIELD_CHAR_BUDGET));
        let (title, why, route, repair) = if boundary {
            (
                "missing boundary assertion",
                "A related test reaches this code, but no equality-boundary assertion was found.",
                "add boundary assertion",
                format!("Add one focused boundary assertion for {missing_span}."),
            )
        } else {
            (
                "missing discriminator",
                "A related test reaches this code, but no assertion was found that would notice this change.",
                "add focused test",
                format!("Add one focused assertion that tells the versions apart: {missing_span}."),
            )
        };
        // A seam that passed the repair-packet flip carries the transaction's
        // start (#3906). It replaces the bare verify line: the before phase
        // prints the after-phase command that verifies the new test.
        let next = item
            .pointer("/llm_guidance/repair_command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map_or(NextStep::Verify("ripr agent verify"), NextStep::StartRepair);
        return repair_card_body(
            title,
            changed,
            why,
            Some(route),
            &repair,
            &seam_card_test_facts(item),
            next,
        );
    }
    let reason = string_field(item, "reason")
        .unwrap_or_else(|| "This changed-line guidance needs a bounded repair route.".to_string());
    repair_card_body(
        "repair route missing",
        None,
        &reason,
        None,
        "Regenerate PR guidance from a gap ledger so this comment has a repair route.",
        &[],
        NextStep::Verify("ripr review-comments --root . --base <base> --head <head>"),
    )
}

/// Heading of the card section naming where the new test goes (#20324).
/// `pr_inline_comment_github::compact_body` copies its lines into the visible
/// part of the comment.
pub(super) const TEST_TO_ADD: &str = "Test to add";

/// What a seam card's `comments.json` item says about the test to write: the
/// function, the test file, a related test to follow and the assertion shape
/// (#20324). A reviewer without ripr installed has only the comment to act
/// on. Absent facts add no line; nothing is inferred here.
fn seam_card_test_facts(item: &Value) -> Vec<String> {
    let text = |pointer: &str| non_blank_at(item, pointer);
    let mut facts = Vec::new();
    if let Some(owner) = text("/owner") {
        // The owner key starts with the seam's file, which the comment
        // already sits on.
        let name = text("/seam/file")
            .and_then(|file| owner.strip_prefix(file))
            .and_then(|rest| rest.strip_prefix("::"))
            .filter(|name| !name.is_empty())
            .unwrap_or(owner);
        push_fact(&mut facts, "Function", name);
    }
    if let Some(file) =
        text("/suggested_test/recommended_file").filter(|file| *file != "not_applicable")
    {
        push_fact(&mut facts, "Test file", file);
    }
    push_related_test(&mut facts, item);
    if let Some(shape) = text("/suggested_test/assertion_shape") {
        push_fact(&mut facts, "Assertion shape", shape);
    }
    facts
}

/// [`seam_card_test_facts`] for a gap-ledger card. The file comes from the
/// repair route: `recommended_file` falls back to a test's name there. The
/// assertion shape is added only when the Repair line does not already say it.
fn gap_card_test_facts(item: &Value, repair: &str) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(file) = non_blank_at(item, "/repair_card/repair_route/target_file") {
        push_fact(&mut facts, "Test file", file);
    }
    push_related_test(&mut facts, item);
    if let Some(shape) = non_blank_at(item, "/suggested_test/assertion_shape")
        .filter(|shape| *shape != repair.trim())
    {
        push_fact(&mut facts, "Assertion shape", shape);
    }
    facts
}

fn push_related_test(facts: &mut Vec<String>, item: &Value) {
    let Some(name) = non_blank_at(item, "/suggested_test/related_test/name") else {
        return;
    };
    let mut fact = format!("- Related test to follow: {}", fact_span(name));
    if let Some(file) = non_blank_at(item, "/suggested_test/related_test/file") {
        let line = item
            .pointer("/suggested_test/related_test/line")
            .and_then(Value::as_u64)
            .filter(|line| *line > 0);
        let place = line.map_or_else(|| file.to_string(), |line| format!("{file}:{line}"));
        fact.push_str(&format!(" at {}", fact_span(&place)));
    }
    facts.push(fact);
}

fn push_fact(facts: &mut Vec<String>, label: &str, value: &str) {
    facts.push(format!("- {label}: {}", fact_span(value)));
}

/// Repository text as one bounded, literal code span on one line.
fn fact_span(value: &str) -> String {
    code_span(&bounded_field(value, CODE_FIELD_CHAR_BUDGET))
}

fn non_blank_at<'a>(item: &'a Value, pointer: &str) -> Option<&'a str> {
    item.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The command a repair card closes with.
#[derive(Clone, Copy)]
enum NextStep<'a> {
    Verify(&'a str),
    VerifyInArtifact,
    /// `ripr agent repair ... --phase before` for a seam past the
    /// repair-packet flip (#3906).
    StartRepair(&'a str),
}

fn repair_card_body(
    gap_title: &str,
    changed_behavior: Option<&str>,
    why: &str,
    repair_route: Option<&str>,
    repair: &str,
    test_facts: &[String],
    next: NextStep<'_>,
) -> String {
    // Every field may carry text from user source; each is bounded before it
    // is rendered (#4446), and prose outside ripr's code spans cannot mention
    // a user or render raw HTML (#4468).
    let mut body = format!(
        "### ripr gap: {}\n\n",
        inline_prose(&bounded_field(gap_title, TITLE_FIELD_CHAR_BUDGET))
    );
    if let Some(changed) = changed_behavior {
        body.push_str("Changed behavior:\n");
        body.push_str(&code_span(&bounded_field(changed, CODE_FIELD_CHAR_BUDGET)));
        body.push_str("\n\n");
    }
    body.push_str("Why this matters:\n");
    body.push_str(&bounded_field(why.trim(), PROSE_FIELD_CHAR_BUDGET));
    if let Some(route) = repair_route {
        body.push_str("\n\nRepair route:\n");
        body.push_str(&inline_prose(&bounded_field(
            route.trim(),
            TITLE_FIELD_CHAR_BUDGET,
        )));
    }
    body.push_str("\n\nRepair:\n");
    body.push_str(&bounded_field(repair.trim(), PROSE_FIELD_CHAR_BUDGET));
    if !test_facts.is_empty() {
        body.push_str(&format!("\n\n{TEST_TO_ADD}:\n{}", test_facts.join("\n")));
    }
    match next {
        NextStep::Verify(verify) => {
            body.push_str("\n\nVerify:\n");
            body.push_str(&code_span(verify.trim()));
        }
        NextStep::VerifyInArtifact => {
            body.push_str("\n\n");
            body.push_str(VERIFY_IN_ARTIFACT);
        }
        NextStep::StartRepair(command) => {
            body.push_str("\n\nStart the repair:\n");
            body.push_str(&code_span(&bounded_field(
                command.trim(),
                CODE_FIELD_CHAR_BUDGET,
            )));
            body.push_str("\n\nIt prints the after-phase command that verifies the new test.");
        }
    }
    // Parse in the actual block context: a field can continue the label's
    // paragraph, and a table-shaped fragment alone may parse differently.
    prose(&body)
}

fn repair_route_title(route_kind: &str) -> String {
    match route_kind {
        "AddBoundaryAssertion" => "add boundary assertion".to_string(),
        "AddBoundaryCase" => "add boundary case".to_string(),
        "AddFocusedTest" => "add focused test".to_string(),
        "AddMockExpectation" => "add mock expectation".to_string(),
        "AddOutputGolden" => "add output golden".to_string(),
        "AddRuntimeCalibration" => "add runtime calibration".to_string(),
        "StrengthenAssertion" => "strengthen assertion".to_string(),
        "SuppressOrWaiveWithReason" => "suppress or waive with reason".to_string(),
        value => split_pascal_like(value),
    }
}

fn gap_title(kind: &str) -> String {
    match kind {
        "MissingBoundaryAssertion" | "MissingDiscriminator" => {
            "missing boundary assertion".to_string()
        }
        "MissingOutputContract" => "missing output contract".to_string(),
        "MissingRelatedTest" => "missing related test".to_string(),
        "WeakOracle" => "weak oracle".to_string(),
        "StaticLimitBlocksClassification" => "static limit blocks classification".to_string(),
        "UnclassifiedBehavior" => "unclassified behavior".to_string(),
        value => split_pascal_like(value),
    }
}

fn split_pascal_like(value: &str) -> String {
    let mut out = String::new();
    let mut previous_lower_or_digit = false;
    for ch in value.chars() {
        if ch == '_' || ch == '-' {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            previous_lower_or_digit = false;
            continue;
        }
        if ch.is_uppercase() && previous_lower_or_digit {
            out.push(' ');
        }
        out.extend(ch.to_lowercase());
        previous_lower_or_digit = ch.is_lowercase() || ch.is_ascii_digit();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_missing_discriminator(value: &str) -> String {
    value
        .strip_prefix("input that hits the boundary: ")
        .unwrap_or(value)
        .to_string()
}

fn section_from_comment_body(body: &str, heading: &str) -> Option<String> {
    let marker = format!("{heading}:\n");
    let start = body.find(&marker)? + marker.len();
    let rest = &body[start..];
    let end = rest.find("\n\n").unwrap_or(rest.len());
    let section = rest[..end].trim();
    // A section that is one whole code span (changed behavior, start, verify)
    // reads back to its exact content, backticks included; prose sections keep
    // the earlier edge-backtick trim.
    Some(code_span_content(section).unwrap_or_else(|| section.trim_matches('`').to_string()))
}

fn gap_title_from_comment_body(body: &str) -> Option<String> {
    let rest = body.strip_prefix("### ripr gap: ")?;
    let (title, _) = rest.split_once("\n\n")?;
    Some(title.trim().to_string())
}

fn changed_behavior_from_body(body: Option<&str>) -> Option<String> {
    section_from_comment_body(body?, "Changed behavior")
}

fn repair_from_body(body: Option<&str>) -> Option<String> {
    section_from_comment_body(body?, "Repair")
}

fn repair_route_from_body(body: Option<&str>) -> Option<String> {
    section_from_comment_body(body?, "Repair route")
}

fn start_repair_from_body(body: Option<&str>) -> Option<String> {
    section_from_comment_body(body?, "Start the repair")
}

fn verify_from_body(body: Option<&str>) -> Option<String> {
    section_from_comment_body(body?, "Verify")
}

fn existing_comment_matches_body(existing: &ExistingComment, body: &str) -> bool {
    if existing.outdated {
        return false;
    }
    if existing.body.as_deref() == Some(body) {
        return true;
    }
    match existing.body_hash.as_deref() {
        Some("sha256:same") => true,
        Some(hash) => hash == sha256_text(body),
        None => false,
    }
}

fn sha256_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut rendered = String::from("sha256:");
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

fn string_field(value: &Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn reason_counts<'a>(reasons: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut counts = BTreeMap::new();
    for reason in reasons {
        *counts.entry(reason.to_string()).or_insert(0usize) += 1;
    }
    counts.into_iter().collect()
}

fn skipped_summary(reason: &str, count: usize) -> String {
    use crate::output::count_noun::count_noun;
    match reason {
        "summary_only" => count_noun(
            count,
            "recommendation remains in `comments.md`",
            "recommendations remain in `comments.md`",
        ),
        SUMMARY_REASON_INLINE_CAP_REACHED => count_noun(
            count,
            "recommendation was kept out of inline comments",
            "recommendations were kept out of inline comments",
        ),
        "suppressed" => count_noun(
            count,
            "suppressed recommendation remains visible",
            "suppressed recommendations remain visible",
        ),
        SKIP_REASON_COMMENT_BODY_TOO_LARGE => count_noun(
            count,
            "recommendation was too large to post inline and remains in `comments.md`",
            "recommendations were too large to post inline and remain in `comments.md`",
        ),
        SKIP_REASON_NOT_PUBLISHABLE => count_noun(
            count,
            "recommendation has no test to suggest and stays in `comments.md`",
            "recommendations have no test to suggest and stay in `comments.md`",
        ),
        "mode_off" => "inline comment planning is disabled".to_string(),
        _ => count_noun(
            count,
            "recommendation was skipped",
            "recommendations were skipped",
        ),
    }
}

fn blocked_message_for_markdown(reason: &str, blocked: &[PlanBlocked]) -> String {
    blocked
        .iter()
        .find(|item| item.blocked_reason == reason)
        .map(|item| lower_first(&trim_period(&item.message)))
        .unwrap_or_else(|| "publishing is not safe".to_string())
}

/// The `Next:` lines for a blocked plan, one per cause the reader can act on.
/// A fork pull request is expected to stay blocked: its token cannot write,
/// and no setting in the base repository changes that, so it must not be
/// told to configure permissions.
fn blocked_next_steps(blocked: &[PlanBlocked]) -> String {
    let has = |reason: &str| blocked.iter().any(|item| item.blocked_reason == reason);
    let mut out = String::new();
    if has("fork_untrusted") {
        out.push_str(
            "- nothing to configure: a pull request from a fork never gets inline\n  comments. The job summary and check annotations carry the same guidance.\n",
        );
    }
    if has("missing_token") || has("missing_write_permission") {
        out.push_str(
            "- this run's token cannot write pull-request comments (Dependabot runs are\n  always read-only). For other pull requests, give the job\n  `pull-requests: write`, as the generated workflow does.\n",
        );
    }
    if has("unsafe_event") || has("missing_pull_request") {
        out.push_str("- inline comments post only from a `pull_request` run.\n");
    }
    if out.is_empty() {
        out.push_str(
            "- keep job summary and check annotations as the PR surface, or configure safe\n  pull-request write permissions before enabling inline mode.\n",
        );
    }
    out
}

fn trim_period(value: &str) -> String {
    value.trim_end_matches('.').to_string()
}

fn lower_first(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    format!("{}{}", first.to_lowercase(), chars.collect::<String>())
}

/// RIPR-SPEC-0025: escaping HTML must not invalidate protected code ranges.
#[cfg(test)]
#[path = "pr_inline_comment_publish_plan/context_transition_regression_tests.rs"]
mod context_transition_regression;

#[cfg(test)]
mod tests;
