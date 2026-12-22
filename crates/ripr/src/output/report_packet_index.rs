use super::assistant_loop_health::ASSISTANT_PROOF_COMMAND;
use super::markdown::code_span;
use crate::agent::loop_commands::{bound_root, bound_root_path, root_path_display, shell_arg};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const SCHEMA_VERSION: &str = "0.1";
const REPORT_KIND: &str = "report_packet_index";

pub(crate) const DEFAULT_REPORT_PACKET_INDEX_OUT: &str = "target/ripr/reports/index.json";
pub(crate) const DEFAULT_REPORT_PACKET_INDEX_MD_OUT: &str = "target/ripr/reports/index.md";

const LIMITS: &[&str] = &[
    "Advisory report-packet index only.",
    "Does not rerun analysis.",
    "Does not edit source or generate tests.",
    "Does not call providers.",
    "Does not run mutation testing.",
    "Does not publish inline comments.",
    "Does not change default CI blocking.",
    "Gate decision remains pass/fail authority when configured.",
];

const MARKDOWN_LIMITS: &[&str] = &[
    "Advisory report-packet index only.",
    "Does not rerun analysis.",
    "Does not run mutation testing.",
    "Does not edit source or generate tests.",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReportPacketIndexInput {
    pub(crate) root: String,
    pub(crate) generated_at: String,
    pub(crate) reports_dir: PathBuf,
    pub(crate) review_dir: PathBuf,
    pub(crate) receipts_dir: PathBuf,
    pub(crate) workflow_dir: PathBuf,
    pub(crate) agent_dir: PathBuf,
    pub(crate) pilot_dir: PathBuf,
    pub(crate) ci_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReportPacketIndexReport {
    status: String,
    root: String,
    generated_at: String,
    inputs: IndexInputs,
    summary: IndexSummary,
    groups: Vec<IndexGroup>,
    missing_expected: Vec<MissingExpected>,
    warnings: Vec<IndexWarning>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct IndexInputs {
    reports_dir: String,
    review_dir: String,
    receipts_dir: String,
    workflow_dir: String,
    agent_dir: String,
    pilot_dir: String,
    ci_dir: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct IndexSummary {
    entries: usize,
    available: usize,
    missing_expected: usize,
    warnings: usize,
    failures: usize,
    start_here: Option<String>,
    gate_authority: Option<String>,
    advisory: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct IndexGroup {
    group: String,
    label: String,
    summary: String,
    entries: Vec<IndexEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct IndexEntry {
    id: String,
    label: String,
    kind: String,
    path: String,
    json_path: Option<String>,
    status: String,
    available: bool,
    required: bool,
    authority: bool,
    description: String,
    next_command: Option<String>,
}

/// An [`IndexEntry`] paired with the group the [`ArtifactSpec`] that produced
/// it declared.
///
/// Carrying the group alongside the entry is what keeps one grouping
/// authority: every entry is built from a spec, so the group travels with it
/// and there is no id-to-group lookup that could fail and file an artifact
/// somewhere its spec never asked for.
#[derive(Clone, Debug)]
struct GroupedEntry {
    group: &'static str,
    entry: IndexEntry,
}

/// The groups `docs/OUTPUT_SCHEMA.md` documents, in the order the index
/// renders them. `group_entries` renders these and nothing else, so
/// `every_declared_group_is_rendered` pins every declared group to this list.
const GROUP_ORDER: [&str; 9] = [
    START_HERE_GROUP,
    "pr_review_story",
    "repair_agent_handoff",
    "evidence_movement",
    "policy_gates",
    "calibration",
    "validation_receipts",
    "sarif_badges",
    "local_context",
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct MissingExpected {
    id: String,
    label: String,
    group: String,
    path: String,
    required: bool,
    reason: String,
    next_command: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct IndexWarning {
    kind: String,
    message: String,
    source_artifact: Option<String>,
}

#[derive(Clone, Debug)]
struct ArtifactSpec {
    id: &'static str,
    label: &'static str,
    group: &'static str,
    kind: &'static str,
    path: PathBuf,
    json_path: Option<PathBuf>,
    required: bool,
    authority: bool,
    description: &'static str,
    default_status: &'static str,
    next_command: Option<String>,
}

pub(crate) fn build_report_packet_index_report(
    input: ReportPacketIndexInput,
) -> ReportPacketIndexReport {
    let specs = artifact_specs(&input);
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for spec in &specs {
        match artifact_state(spec) {
            ArtifactState::Available => {
                entries.push(GroupedEntry {
                    group: spec.group,
                    entry: entry_from_spec(spec, true, status_for_spec(spec)),
                });
            }
            ArtifactState::Malformed(reason) => {
                // Fail closed: existence alone never credits a JSON-kind
                // artifact. A malformed receipt/SARIF/badge must not flip the
                // packet to pass; it renders as an explicit `malformed` entry
                // carrying its regeneration command (#7380).
                let path = display_path(&spec.path);
                warnings.push(IndexWarning {
                    kind: "malformed_artifact".to_string(),
                    message: format!(
                        "{} at {} is malformed and was not counted as available: {}",
                        spec.label, path, reason
                    ),
                    source_artifact: Some(path),
                });
                entries.push(GroupedEntry {
                    group: spec.group,
                    entry: entry_from_spec(spec, false, "malformed".to_string()),
                });
            }
            ArtifactState::Missing => {}
        }
    }

    // Receipts living in the advertised receipts home were invisible: the
    // only receipt spec points at reports/agent-receipt.json. Scan the
    // receipts directory itself so a receipt written where the surface
    // advertises it is listed under validation_receipts (#7381).
    let (receipt_entries, receipt_warnings) = scan_receipt_entries(&input.receipts_dir, &specs);
    entries.extend(receipt_entries);
    warnings.extend(receipt_warnings);

    let missing_expected = missing_expected_surfaces(&specs);
    for missing in &missing_expected {
        if entries.iter().any(|grouped| grouped.entry.id == missing.id) {
            // The id already has a state-carrying entry (for example a
            // malformed agent receipt): keep that entry and let the missing
            // expected surface below carry the recovery guidance, instead of
            // also pushing a contradictory `missing` entry for the same id.
            continue;
        }
        if let Some(spec) = specs.iter().find(|spec| spec.id == missing.id) {
            entries.push(GroupedEntry {
                group: spec.group,
                entry: entry_from_spec(spec, false, "missing".to_string()),
            });
        }
    }

    warnings.extend(missing_expected.iter().map(|missing| IndexWarning {
        kind: "missing_expected".to_string(),
        message: format!("{} is missing.", missing.label),
        source_artifact: None,
    }));

    let failures = entries
        .iter()
        .filter(|grouped| matches!(grouped.entry.status.as_str(), "fail" | "blocked"))
        .count();
    let status = if entries.is_empty() {
        "incomplete"
    } else if failures > 0 {
        "fail"
    } else if !missing_expected.is_empty()
        || warnings
            .iter()
            .any(|warning| warning.kind == "receipts_dir_error")
        || entries.iter().any(|grouped| {
            matches!(
                grouped.entry.status.as_str(),
                "warn" | "incomplete" | "unreadable" | "acknowledged" | "malformed" | "stale"
            )
        })
    {
        "warn"
    } else {
        "pass"
    }
    .to_string();

    let start_here = entries
        .iter()
        .find(|grouped| grouped.entry.id == "first_pr_start_here" && grouped.entry.available)
        .or_else(|| {
            entries.iter().find(|grouped| {
                grouped.entry.id == "pr_review_front_panel" && grouped.entry.available
            })
        })
        .map(|grouped| grouped.entry.path.clone());
    let gate_authority = entries
        .iter()
        .find(|grouped| grouped.entry.id == "gate_decision" && grouped.entry.available)
        .map(|grouped| grouped.entry.path.clone());
    let groups = group_entries(entries);
    let entry_count = groups.iter().map(|group| group.entries.len()).sum();
    let available = groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .filter(|entry| entry.available)
        .count();
    let summary = IndexSummary {
        entries: entry_count,
        available,
        missing_expected: missing_expected.len(),
        warnings: warnings.len(),
        failures,
        start_here,
        gate_authority,
        advisory: true,
    };

    ReportPacketIndexReport {
        status,
        root: input.root,
        generated_at: input.generated_at,
        inputs: IndexInputs {
            reports_dir: display_path(&input.reports_dir),
            review_dir: display_path(&input.review_dir),
            receipts_dir: display_path(&input.receipts_dir),
            workflow_dir: display_path(&input.workflow_dir),
            agent_dir: display_path(&input.agent_dir),
            pilot_dir: display_path(&input.pilot_dir),
            ci_dir: display_path(&input.ci_dir),
        },
        summary,
        groups,
        missing_expected,
        warnings,
    }
}

pub(crate) fn render_report_packet_index_json(
    report: &ReportPacketIndexReport,
) -> Result<String, String> {
    #[derive(Serialize)]
    struct JsonReport<'a> {
        schema_version: &'static str,
        tool: &'static str,
        kind: &'static str,
        status: &'a str,
        root: &'a str,
        generated_at: &'a str,
        inputs: &'a IndexInputs,
        summary: &'a IndexSummary,
        groups: &'a [IndexGroup],
        missing_expected: &'a [MissingExpected],
        warnings: &'a [IndexWarning],
        limits: Vec<&'static str>,
    }

    serde_json::to_string_pretty(&JsonReport {
        schema_version: SCHEMA_VERSION,
        tool: "ripr",
        kind: REPORT_KIND,
        status: &report.status,
        root: &report.root,
        generated_at: &report.generated_at,
        inputs: &report.inputs,
        summary: &report.summary,
        groups: &report.groups,
        missing_expected: &report.missing_expected,
        warnings: &report.warnings,
        limits: LIMITS.to_vec(),
    })
    .map_err(|err| format!("render report-packet index JSON failed: {err}; this is a ripr bug, report it with the command you ran"))
}

/// The group key that holds the artifacts a reviewer opens first. It is the
/// group `docs/OUTPUT_SCHEMA.md` documents as `groups[0]`, and the one the
/// Markdown hoists into its `Start here:` block.
const START_HERE_GROUP: &str = "start_here";

/// Render one artifact entry the same way wherever it appears, so an entry
/// hoisted into `Start here:` keeps the `missing` state and the regeneration
/// command it would have carried inside its group.
fn push_entry(out: &mut String, entry: &IndexEntry) {
    if entry.available && entry.status == "stale" {
        out.push_str(&format!("- {}: stale ({})\n", entry.label, entry.path));
    } else if entry.available {
        out.push_str(&format!("- {}: {}\n", entry.label, entry.path));
    } else {
        match entry.status.as_str() {
            "malformed" => {
                out.push_str(&format!("- {}: malformed ({})\n", entry.label, entry.path))
            }
            _ => out.push_str(&format!("- {}: missing\n", entry.label)),
        }
        if let Some(next_command) = &entry.next_command {
            push_next_command(out, &entry.id, next_command);
        }
    }
    if entry.authority {
        out.push_str("- authority: gate decision controls configured pass/fail, not this index\n");
    }
}

pub(crate) fn render_report_packet_index_markdown(report: &ReportPacketIndexReport) -> String {
    let mut out = String::new();
    out.push_str("# RIPR Report Packet Index\n\n");
    out.push_str(&format!("Status: {}\n\n", report.status));

    let first_screens = report
        .groups
        .iter()
        .find(|group| group.group == START_HERE_GROUP);
    let first_screens_hoisted = report.summary.start_here.is_some();
    if first_screens_hoisted {
        out.push_str("Start here:\n");
        for entry in first_screens.iter().flat_map(|group| group.entries.iter()) {
            push_entry(&mut out, entry);
        }
        if let Some(gate_authority) = &report.summary.gate_authority {
            out.push_str(&format!("- Gate authority: {gate_authority}\n"));
        }
        out.push('\n');
    } else {
        out.push_str("Next: generate the PR review front panel before using the packet index as the first-screen PR story.\n\n");
    }

    out.push_str("Packet summary:\n");
    out.push_str(&format!(
        "- Available artifacts: {}\n",
        report.summary.available
    ));
    out.push_str(&format!(
        "- Missing expected artifacts: {}\n",
        report.summary.missing_expected
    ));
    out.push_str(&format!("- Warnings: {}\n", report.summary.warnings));
    out.push_str(&format!("- Failures: {}\n\n", report.summary.failures));

    for group in &report.groups {
        // Skip the first-screen group only when the `Start here:` block above
        // already rendered it. Rendering it again would put a second
        // `Start here:` heading in the same document, naming a different file;
        // skipping it when nothing was hoisted would drop a missing artifact's
        // regeneration command from the listing.
        if group.group == START_HERE_GROUP && first_screens_hoisted {
            continue;
        }
        out.push_str(&format!("{}:\n", group.label));
        for entry in &group.entries {
            push_entry(&mut out, entry);
        }
        out.push('\n');
    }

    if !report.missing_expected.is_empty() {
        out.push_str("Missing expected:\n");
        for missing in &report.missing_expected {
            out.push_str(&format!("- {}: {}\n", missing.label, missing.reason));
            if let Some(next_command) = &missing.next_command {
                push_next_command(&mut out, &missing.id, next_command);
            }
        }
        out.push('\n');
    }

    out.push_str("Limits:\n");
    for limit in MARKDOWN_LIMITS {
        out.push_str(&format!("- {limit}\n"));
    }
    out
}

/// Render one missing artifact's regeneration command, naming the step it
/// waits on when it cannot run yet (#3906). The assistant proof joins the
/// after snapshot and the agent receipt, which only the repair's after phase
/// writes, so before a repair its command is a post-repair step.
fn push_next_command(out: &mut String, id: &str, next_command: &str) {
    match id {
        "assistant_proof" => out.push_str(&format!(
            "  - next, after the repair's after phase writes the agent receipt: {}\n",
            code_span(next_command)
        )),
        _ => out.push_str(&format!("  - next: {}\n", code_span(next_command))),
    }
}

fn artifact_specs(input: &ReportPacketIndexInput) -> Vec<ArtifactSpec> {
    let reports = &input.reports_dir;
    let at_root = |template: &str| Some(command_at_root(template, input));
    let review = &input.review_dir;
    vec![
        ArtifactSpec {
            id: "first_pr_start_here",
            label: "First PR start here",
            group: "start_here",
            kind: "markdown",
            path: reports.join("start-here.md"),
            json_path: Some(reports.join("start-here.json")),
            required: true,
            authority: false,
            description: "Canonical first-screen repair packet.",
            default_status: "available",
            next_command: at_root(
                "ripr first-pr --root . --gap-ledger target/ripr/reports/gap-decision-ledger.json --first-action target/ripr/reports/first-useful-action.json --review-comments target/ripr/review/comments.json --agent-packet target/ripr/workflow/agent-packet.json --gate-decision target/ripr/reports/gate-decision.json --receipts-dir target/ripr/receipts --output-dir target/ripr/reports",
            ),
        },
        ArtifactSpec {
            id: "pr_review_front_panel",
            label: "PR review front panel",
            group: "start_here",
            kind: "markdown",
            path: reports.join("pr-review-front-panel.md"),
            json_path: Some(reports.join("pr-review-front-panel.json")),
            required: true,
            authority: false,
            description: "First-screen PR review story.",
            default_status: "available",
            next_command: at_root(
                "ripr pr-review front-panel --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/pr-review-front-panel.json --out-md target/ripr/reports/pr-review-front-panel.md",
            ),
        },
        ArtifactSpec {
            id: "first_useful_action",
            label: "First useful action",
            group: "pr_review_story",
            kind: "markdown",
            path: reports.join("first-useful-action.md"),
            json_path: Some(reports.join("first-useful-action.json")),
            required: false,
            authority: false,
            description: "One advisory next action.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "review_comments",
            label: "Review guidance",
            group: "pr_review_story",
            kind: "markdown",
            path: review.join("comments.md"),
            json_path: Some(review.join("comments.json")),
            required: false,
            authority: false,
            description: "Bounded PR guidance comments.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "assistant_proof",
            label: "Assistant proof",
            group: "repair_agent_handoff",
            kind: "markdown",
            path: reports.join("test-oracle-assistant-proof.md"),
            json_path: Some(reports.join("test-oracle-assistant-proof.json")),
            required: false,
            authority: false,
            description: "Joined repair proof packet.",
            default_status: "available",
            next_command: at_root(ASSISTANT_PROOF_COMMAND),
        },
        ArtifactSpec {
            id: "assistant_loop_health",
            label: "Assistant loop health",
            group: "repair_agent_handoff",
            kind: "markdown",
            path: reports.join("assistant-loop-health.md"),
            json_path: Some(reports.join("assistant-loop-health.json")),
            required: false,
            authority: false,
            description: "Repair loop health over assistant proof inputs.",
            default_status: "available",
            next_command: at_root(
                "ripr assistant-loop health --proof target/ripr/reports/test-oracle-assistant-proof.json --out target/ripr/reports/assistant-loop-health.json --out-md target/ripr/reports/assistant-loop-health.md",
            ),
        },
        ArtifactSpec {
            id: "pr_evidence_ledger",
            label: "PR evidence ledger",
            group: "evidence_movement",
            kind: "markdown",
            path: reports.join("pr-evidence-ledger.md"),
            json_path: Some(reports.join("pr-evidence-ledger.json")),
            required: false,
            authority: false,
            description: "PR-local movement and policy state ledger.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "baseline_debt_delta",
            label: "Baseline debt delta",
            group: "evidence_movement",
            kind: "markdown",
            path: reports.join("baseline-debt-delta.md"),
            json_path: Some(reports.join("baseline-debt-delta.json")),
            required: false,
            authority: false,
            description: "Baseline still-present, resolved, and new debt.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "ripr_zero_status",
            label: "RIPR Zero status",
            group: "evidence_movement",
            kind: "markdown",
            path: reports.join("ripr-zero-status.md"),
            json_path: Some(reports.join("ripr-zero-status.json")),
            required: false,
            authority: false,
            description: "Movement toward RIPR Zero.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "gate_decision",
            label: "Gate decision",
            group: "policy_gates",
            kind: "markdown",
            path: reports.join("gate-decision.md"),
            json_path: Some(reports.join("gate-decision.json")),
            required: false,
            authority: true,
            description: "Configured gate pass/fail authority.",
            // Fail closed: when the gate-decision sidecar cannot be read the
            // entry must not claim a pass it never verified.
            default_status: "incomplete",
            next_command: None,
        },
        ArtifactSpec {
            id: "recommendation_calibration",
            label: "Recommendation calibration",
            group: "calibration",
            kind: "markdown",
            path: reports.join("recommendation-calibration.md"),
            json_path: Some(reports.join("recommendation-calibration.json")),
            required: false,
            authority: false,
            description: "Recommendation quality evidence.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "mutation_calibration",
            label: "Mutation calibration",
            group: "calibration",
            kind: "markdown",
            path: reports.join("mutation-calibration.md"),
            json_path: Some(reports.join("mutation-calibration.json")),
            required: false,
            authority: false,
            description: "Imported runtime calibration context.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "bun_ub_calibration",
            label: "Bun UB calibration",
            group: "calibration",
            kind: "markdown",
            path: reports.join("bun-ub-calibration.md"),
            json_path: Some(reports.join("bun-ub-calibration.json")),
            required: false,
            authority: false,
            description: "Advisory TypeScript/Bun stable-byte calibration context.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "bun_ub_preview_summary",
            label: "Bun UB preview summary",
            group: "calibration",
            kind: "markdown",
            path: reports.join("bun-ub-preview-summary.md"),
            json_path: Some(reports.join("bun-ub-preview-summary.json")),
            required: false,
            authority: false,
            description: "Compact advisory TypeScript/Bun cross-language route and limitation summary.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "coverage_grip_frontier",
            label: "Coverage/grip frontier",
            group: "calibration",
            kind: "markdown",
            path: reports.join("coverage-grip-frontier.md"),
            json_path: Some(reports.join("coverage-grip-frontier.json")),
            required: false,
            authority: false,
            description: "Coverage delta and static grip movement context; not runtime confirmation.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "agent_receipt",
            label: "Agent receipt",
            group: "validation_receipts",
            kind: "json",
            path: reports.join("agent-receipt.json"),
            json_path: Some(reports.join("agent-receipt.json")),
            required: false,
            authority: false,
            description: "Focused repair receipt.",
            default_status: "available",
            // The repair after phase writes the receipt; agent status names the
            // attempt's next command, or the route to start one.
            next_command: at_root("ripr agent status --root ."),
        },
        ArtifactSpec {
            id: "pr_summary",
            label: "PR summary",
            group: "validation_receipts",
            kind: "markdown",
            path: reports.join("pr-summary.md"),
            json_path: None,
            required: false,
            authority: false,
            description: "Local reviewer packet.",
            default_status: "available",
            // Written by the ripr repository's own `cargo xtask pr-summary`;
            // a user workspace has no xtask, so no command is suggested.
            next_command: None,
        },
        ArtifactSpec {
            id: "check_pr",
            label: "Check PR",
            group: "validation_receipts",
            kind: "markdown",
            path: reports.join("check-pr.md"),
            json_path: None,
            required: false,
            authority: false,
            description: "Local review-ready gate receipt.",
            default_status: "pass",
            // Written by the ripr repository's own `cargo xtask check-pr`;
            // a user workspace has no xtask, so no command is suggested.
            next_command: None,
        },
        ArtifactSpec {
            id: "sarif",
            label: "SARIF output",
            group: "sarif_badges",
            kind: "json",
            path: reports.join("ripr.sarif.json"),
            json_path: Some(reports.join("ripr.sarif.json")),
            required: false,
            authority: false,
            description: "Code scanning projection.",
            default_status: "available",
            next_command: None,
        },
        ArtifactSpec {
            id: "badge",
            label: "Badge output",
            group: "sarif_badges",
            kind: "json",
            path: reports.join("ripr-badge.json"),
            json_path: Some(reports.join("ripr-badge.json")),
            required: false,
            authority: false,
            description: "Badge JSON output.",
            default_status: "available",
            next_command: None,
        },
    ]
}

/// Point a regeneration template at the root and artifact directories this
/// index was built for (#4000). Each `target/...` path in a template is
/// rebased onto the matching input directory (`--reports-dir`,
/// `--review-dir`, ...), so an explicit directory is named instead of the
/// default one. With the default `--root .` and relative directories the
/// command stays portable, and the default packet's templates come back
/// byte-identical. Otherwise the `--root .` placeholder becomes the resolved
/// repository and every artifact path is absolute: `ripr first-pr` resolves
/// its inputs and `--output-dir` against `--root`, so a relative path would read
/// and write under the indexed root, not where the index looks.
fn command_at_root(template: &str, input: &ReportPacketIndexInput) -> String {
    let bind = input.root != ".";
    let mut previous = "";
    template
        .split(' ')
        .map(|token| {
            let rewritten = if bind && previous == "--root" && token == "." {
                shell_arg(&bound_root(&input.root))
            } else if let Some(path) = indexed_artifact_path(token, input) {
                if bind || path.is_absolute() {
                    shell_arg(&root_path_display(&bound_root_path(&path)))
                } else {
                    shell_arg(&root_path_display(&path))
                }
            } else {
                token.to_string()
            };
            previous = token;
            rewritten
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The input directory a template's default `target/...` path stands for,
/// joined with the rest of the path; `None` for any other token.
fn indexed_artifact_path(token: &str, input: &ReportPacketIndexInput) -> Option<PathBuf> {
    [
        ("target/ripr/reports", &input.reports_dir),
        ("target/ripr/review", &input.review_dir),
        ("target/ripr/receipts", &input.receipts_dir),
        ("target/ripr/workflow", &input.workflow_dir),
        ("target/ripr/agent", &input.agent_dir),
        ("target/ripr/pilot", &input.pilot_dir),
        ("target/ci", &input.ci_dir),
    ]
    .into_iter()
    .find_map(|(prefix, dir)| {
        let rest = token.strip_prefix(prefix)?;
        if rest.is_empty() {
            Some(dir.clone())
        } else {
            rest.strip_prefix('/').map(|rest| dir.join(rest))
        }
    })
}

/// Whether an artifact's bytes qualify it as available. Existence alone is
/// not enough for JSON-kind artifacts: a garbage `agent-receipt.json` used to
/// count as available and flipped the packet to pass (#7380), so JSON-kind
/// specs must parse as a JSON object before they are credited. Markdown-kind
/// specs keep existence-only availability; their richer state comes from
/// `status_for_spec`.
#[derive(Clone, Debug, Eq, PartialEq)]
enum ArtifactState {
    Available,
    Malformed(String),
    Missing,
}

fn artifact_state(spec: &ArtifactSpec) -> ArtifactState {
    if !crate::bounded_input::repository_artifact_leaf_is_regular_file(&spec.path) {
        return ArtifactState::Missing;
    }
    if spec.kind != "json" {
        return ArtifactState::Available;
    }
    classify_json_file(&spec.path)
}

/// Classify a JSON file's bytes without crediting existence alone. Used both
/// for declared artifact specs and for receipts discovered in the receipts
/// directory, so every malformed path reports the same actionable reason:
/// unreadable, invalid JSON, or valid JSON that is not an object.
fn classify_json_file(path: &Path) -> ArtifactState {
    match crate::bounded_input::read_repository_artifact(path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(_)) => ArtifactState::Available,
            Ok(_) => ArtifactState::Malformed("valid JSON but not a JSON object".to_string()),
            Err(err) => ArtifactState::Malformed(format!("invalid JSON: {err}")),
        },
        Err(err) => ArtifactState::Malformed(format!("unreadable: {err}")),
    }
}

/// Only a well-formed artifact counts as present. A malformed receipt must
/// not satisfy the "receipt or check_pr exists" dependency: the malformed
/// entry itself stays visible as `malformed` (off pass), and the missing
/// expected surface still renders its recovery guidance (#7380).
fn artifact_available(spec: &ArtifactSpec) -> bool {
    matches!(artifact_state(spec), ArtifactState::Available)
}

/// Receipt JSONs discovered in the receipts directory itself. `reports
/// index` advertises `--receipts-dir` as the receipts home and echoes it in
/// `inputs.receipts_dir`, but the only receipt spec points at
/// `reports/agent-receipt.json`, so receipts written where the surface
/// advertises stayed invisible (#7381). Every `*.json` file directly in the
/// receipts directory becomes a `validation_receipts` entry; one that does
/// not parse as a JSON object renders as `malformed` with a warning instead
/// of silently passing. Files already claimed by a spec are not double
/// listed; an absent directory yields nothing, while an unreadable one warns
/// so it cannot masquerade as "no receipts were written".
fn scan_receipt_entries(
    receipts_dir: &Path,
    specs: &[ArtifactSpec],
) -> (Vec<GroupedEntry>, Vec<IndexWarning>) {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    // An absent receipts directory means nothing was written there yet and
    // stays silent; any other read failure (permissions, a regular file at
    // the path) must warn instead of masquerading as an empty directory.
    let readdir = match std::fs::read_dir(receipts_dir) {
        Ok(readdir) => readdir,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (entries, warnings);
        }
        Err(err) => {
            warnings.push(IndexWarning {
                kind: "receipts_dir_error".to_string(),
                message: format!(
                    "Could not read the receipts directory {}: {err}",
                    display_path(receipts_dir)
                ),
                source_artifact: Some(display_path(receipts_dir)),
            });
            return (entries, warnings);
        }
    };
    // Surface directory-entry failures instead of dropping them, and accept
    // only regular files: `file_type` does not follow symlinks, so a symlink
    // inside the receipts directory cannot point the index at a file outside
    // it (fail closed — the link simply earns no entry).
    let mut paths = Vec::new();
    for entry in readdir {
        match entry {
            Ok(entry) => match entry.file_type() {
                Ok(file_type) if file_type.is_file() => {
                    let path = entry.path();
                    if path.extension().is_some_and(|ext| ext == "json") {
                        paths.push(path);
                    }
                }
                Ok(_) => {}
                Err(err) => warnings.push(IndexWarning {
                    kind: "receipts_dir_entry_error".to_string(),
                    message: format!(
                        "Could not inspect a directory entry in the receipts directory: {err}"
                    ),
                    source_artifact: None,
                }),
            },
            Err(err) => warnings.push(IndexWarning {
                kind: "receipts_dir_entry_error".to_string(),
                message: format!(
                    "Could not read a directory entry in the receipts directory: {err}"
                ),
                source_artifact: None,
            }),
        }
    }
    paths.sort();
    // Entry ids must stay unique selectors: punctuation folding alone maps
    // `gap:a.json` and `gap-a.json` onto the same id, so the first sorted
    // claim keeps the plain slug and later collisions carry a digest of the
    // original file name.
    let mut used_ids = HashSet::new();
    for path in paths {
        if specs.iter().any(|spec| spec.path == path) {
            continue;
        }
        let display = display_path(&path);
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "receipt.json".to_string());
        let (available, status) = match classify_json_file(&path) {
            ArtifactState::Available => (true, "available".to_string()),
            ArtifactState::Malformed(reason) => {
                warnings.push(IndexWarning {
                    kind: "malformed_artifact".to_string(),
                    message: format!(
                        "Receipt {file_name} in the receipts directory is malformed and was not counted as available: {reason}"
                    ),
                    source_artifact: Some(display.clone()),
                });
                (false, "malformed".to_string())
            }
            ArtifactState::Missing => continue,
        };
        let id = unique_receipt_entry_id(&file_name, &mut used_ids);
        entries.push(GroupedEntry {
            group: "validation_receipts",
            entry: IndexEntry {
                id,
                label: format!("Receipt {file_name}"),
                kind: "json".to_string(),
                path: display.clone(),
                json_path: Some(display),
                status,
                available,
                required: false,
                authority: false,
                description: "Receipt JSON discovered in the receipts directory.".to_string(),
                next_command: None,
            },
        });
    }
    (entries, warnings)
}

/// FNV-1a over the file name bytes: a small stable digest that disambiguates
/// punctuation-folded receipt ids without pulling in a hashing dependency.
fn receipt_name_digest(file_name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in file_name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn unique_receipt_entry_id(file_name: &str, used_ids: &mut HashSet<String>) -> String {
    let base = receipt_entry_id(file_name);
    if used_ids.insert(base.clone()) {
        return base;
    }
    let id = format!("{base}_{:08x}", receipt_name_digest(file_name));
    used_ids.insert(id.clone());
    id
}

/// A stable entry id for a discovered receipt file: the file name with
/// non-alphanumeric characters folded to underscores.
fn receipt_file_id(file_name: &str) -> String {
    let mut id = String::new();
    let mut previous_underscore = false;
    for ch in file_name.chars() {
        if ch.is_ascii_alphanumeric() {
            id.push(ch);
            previous_underscore = false;
        } else if !previous_underscore {
            id.push('_');
            previous_underscore = true;
        }
    }
    id.trim_matches('_').to_string()
}

fn receipt_entry_id(file_name: &str) -> String {
    let id = receipt_file_id(file_name);
    if id.is_empty() {
        "unnamed".to_string()
    } else {
        id
    }
}

fn status_for_spec(spec: &ArtifactSpec) -> String {
    if spec.id == "gate_decision" {
        return read_json_status(spec)
            .map(|status| gate_status(&status))
            .unwrap_or_else(|| spec.default_status.to_string());
    }
    if spec.id == "pr_review_front_panel" {
        return read_json_status(spec)
            .map(|status| front_panel_status(&status))
            .unwrap_or_else(|| spec.default_status.to_string());
    }
    if spec.id == "first_useful_action"
        && spec.json_path.as_deref().is_some_and(first_action_is_stale)
    {
        return "stale".to_string();
    }
    if spec.id == "check_pr" {
        return read_markdown_status(&spec.path).unwrap_or_else(|| spec.default_status.to_string());
    }
    spec.default_status.to_string()
}

fn gate_status(status: &str) -> String {
    match status {
        "pass" => "pass".to_string(),
        "blocked" => "blocked".to_string(),
        "config_error" | "fail" | "failure" => "fail".to_string(),
        "advisory" | "warn" => "warn".to_string(),
        "acknowledged" => "acknowledged".to_string(),
        "suppressed" => "suppressed".to_string(),
        // Fail closed: the gate decision is authority, so an unrecognized
        // producer token is reported as incomplete rather than credited as
        // a pass the index never verified. `incomplete` lands here too.
        _ => "incomplete".to_string(),
    }
}

fn front_panel_status(status: &str) -> String {
    match status {
        "pass" => "available".to_string(),
        "blocked" => "blocked".to_string(),
        "fail" | "config_error" => "fail".to_string(),
        "advisory" => "warn".to_string(),
        "acknowledged" => "acknowledged".to_string(),
        "warn" => "warn".to_string(),
        // Fail closed: a required front panel with an unrecognized producer
        // token is not credited as available. `incomplete` lands here too.
        _ => "incomplete".to_string(),
    }
}

fn first_action_is_stale(path: &Path) -> bool {
    #[derive(serde::Deserialize)]
    struct FirstActionState {
        status: String,
    }

    crate::bounded_input::read_repository_artifact(path)
        .ok()
        .and_then(|text| serde_json::from_str::<FirstActionState>(&text).ok())
        .is_some_and(|report| report.status == "stale")
}

fn read_json_status(spec: &ArtifactSpec) -> Option<String> {
    let path = spec.json_path.as_ref()?;
    let text = crate::bounded_input::read_repository_artifact(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value
        .get("decision")
        .or_else(|| value.get("status"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn read_markdown_status(path: &Path) -> Option<String> {
    let text = crate::bounded_input::read_repository_artifact(path).ok()?;
    for line in text.lines() {
        let Some(status) = line.strip_prefix("Status:") else {
            continue;
        };
        return Some(gate_status(status.trim()));
    }
    None
}

fn entry_from_spec(spec: &ArtifactSpec, available: bool, status: String) -> IndexEntry {
    IndexEntry {
        id: spec.id.to_string(),
        label: spec.label.to_string(),
        kind: spec.kind.to_string(),
        path: display_path(&spec.path),
        json_path: spec.json_path.as_ref().map(|path| display_path(path)),
        status,
        available,
        required: spec.required,
        authority: spec.authority,
        description: spec.description.to_string(),
        next_command: if available {
            None
        } else {
            spec.next_command.clone()
        },
    }
}

fn missing_expected_surfaces(specs: &[ArtifactSpec]) -> Vec<MissingExpected> {
    let has_any_review_story = is_available(specs, "first_useful_action")
        || is_available(specs, "review_comments")
        || is_available(specs, "assistant_proof")
        || is_available(specs, "gate_decision");
    let mut missing = Vec::new();

    if has_any_review_story && !is_available(specs, "pr_review_front_panel") {
        push_missing(
            &mut missing,
            specs,
            "pr_review_front_panel",
            "not_generated",
        );
    }
    if (is_available(specs, "first_useful_action") || is_available(specs, "review_comments"))
        && !is_available(specs, "assistant_proof")
    {
        push_missing(
            &mut missing,
            specs,
            "assistant_proof",
            "missing_required_input",
        );
    }
    if is_available(specs, "assistant_proof")
        && is_available(specs, "assistant_loop_health")
        && !is_available(specs, "agent_receipt")
        && !is_available(specs, "check_pr")
    {
        push_missing(&mut missing, specs, "agent_receipt", "not_generated");
        push_missing(&mut missing, specs, "check_pr", "not_generated");
    }
    missing
}

fn push_missing(
    missing: &mut Vec<MissingExpected>,
    specs: &[ArtifactSpec],
    id: &str,
    reason: &str,
) {
    if let Some(spec) = specs.iter().find(|spec| spec.id == id) {
        missing.push(MissingExpected {
            id: spec.id.to_string(),
            label: spec.label.to_string(),
            group: spec.group.to_string(),
            path: display_path(&spec.path),
            required: spec.required,
            reason: reason.to_string(),
            next_command: spec.next_command.clone(),
        });
    }
}

fn is_available(specs: &[ArtifactSpec], id: &str) -> bool {
    specs
        .iter()
        .find(|spec| spec.id == id)
        .is_some_and(artifact_available)
}

/// Group the entries by the group each artifact declares in [`ArtifactSpec`].
///
/// The declared field is the only grouping authority, and each entry carries
/// it from the spec that produced it, so this function never looks a group up
/// by id and has no fallback to reach when a lookup misses. A second
/// id-to-group table drifted from the declared field and silently filed
/// `first_pr_start_here` under `local_context`, against
/// `docs/OUTPUT_SCHEMA.md`, which documents it as a `start_here` entry.
fn group_entries(entries: Vec<GroupedEntry>) -> Vec<IndexGroup> {
    let mut groups = Vec::new();
    for group_name in GROUP_ORDER {
        let group_entries = entries
            .iter()
            .filter(|grouped| grouped.group == group_name)
            .map(|grouped| grouped.entry.clone())
            .collect::<Vec<_>>();
        if group_entries.is_empty() {
            continue;
        }
        groups.push(IndexGroup {
            group: group_name.to_string(),
            label: group_label(group_name).to_string(),
            summary: group_summary(group_name).to_string(),
            entries: group_entries,
        });
    }
    groups
}

fn group_label(group: &str) -> &'static str {
    match group {
        "start_here" => "Start here",
        "pr_review_story" => "PR review story",
        "repair_agent_handoff" => "Repair and agent handoff",
        "evidence_movement" => "Evidence movement",
        "policy_gates" => "Policy and gates",
        "calibration" => "Calibration",
        "validation_receipts" => "Validation receipts",
        "sarif_badges" => "SARIF and badges",
        _ => "Local context",
    }
}

fn group_summary(group: &str) -> &'static str {
    match group {
        "start_here" => "Reviewer-first PR story.",
        "pr_review_story" => "Guidance and first useful action.",
        "repair_agent_handoff" => "Proof, health, and repair routing.",
        "evidence_movement" => "Debt delta and PR movement.",
        "policy_gates" => "Configured pass/fail authority.",
        "calibration" => "Recommendation and coverage/grip context.",
        "validation_receipts" => "Receipts and local readiness reports.",
        "sarif_badges" => "Code scanning and badge surfaces.",
        _ => "Repo-local context.",
    }
}

pub(crate) fn display_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    for marker in ["target/ripr/", "target/ci/"] {
        if let Some(index) = normalized.find(marker) {
            return normalized[index..].to_string();
        }
    }
    normalized
}

#[cfg(test)]
mod tests;
