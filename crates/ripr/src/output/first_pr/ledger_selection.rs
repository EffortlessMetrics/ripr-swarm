//! Select the first actionable gap or recovery from a gap decision ledger.

use super::gap_repair::{is_first_run_repairable_gap, top_gap_from_record};
use super::options::FirstPrOptions;
use super::{
    CardFallback, CommandOutput, DEFAULT_CHECK_OUTPUT, DEFAULT_REPO_EXPOSURE,
    DEFAULT_REPO_EXPOSURE_LATENCY_JSON, DEFAULT_REPO_EXPOSURE_LATENCY_REPORT, DEFAULT_ROOT,
    PILOT_REPO_EXPOSURE, REPO_EXPOSURE_LATENCY_REPORT_COMMAND, Selection, TopGapSelection,
    bool_path, display_selected_root, first_string_array_item, gap_records, git_args,
    normalized_path, preview_project, read_json, resolve_path, review_card_repair_start, run_git,
    string_path, with_extension,
};
use crate::agent::command_specs::report_regeneration_command_spec_from_display;
use crate::agent::loop_commands::{check_repo_exposure_command, display_path, shell_arg};
use serde_json::Value;
use std::fs;
use std::path::{Component, Path};

pub(super) fn select_from_gap_ledger(
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Selection {
    let records = gap_records(gap_ledger);
    // A foreign or unknown producer root cannot authorize a command that
    // overwrites the supplied check artifact, regardless of ledger status or
    // record count. Only a verified same-root producer may use that route.
    // One exception stays fail-closed either way: a zero-record projection
    // miss whose input is the selected root's own root-relative artifact
    // falls through to its blocked recovery, which regenerates the
    // repo-exposure/ledger inputs under the selected root and never promotes
    // the supplied evidence to an actionable or no-action conclusion.
    if is_check_output_derived(gap_ledger)
        && !matches!(check_output_root(gap_ledger, root), CheckOutputRoot::Same)
        && !(direct_check_output_bound_to_root(root, options)
            && ledger_check_output_projected_nothing(gap_ledger))
        && let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options)
    {
        return limitation;
    }
    if ledger_reports_timeout(gap_ledger) {
        return Selection::blocked(
            "timeout",
            "The gap decision ledger reports a timeout; refresh the first-run evidence before assigning repair work.".to_string(),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_stale(gap_ledger) {
        return Selection::blocked(
            "stale_artifact",
            "The gap decision ledger is stale; refresh the first-run evidence before assigning repair work.".to_string(),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if let Some(observed_root) = string_path(gap_ledger, &["root"])
        && root_mismatch(root, &options.root, &observed_root)
    {
        return Selection::blocked(
            "wrong_root",
            format!(
                "The gap decision ledger was generated for root `{observed_root}`, but first-pr is running for `{}`.",
                options.root
            ),
            Some(regenerate_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_blocked(gap_ledger) {
        let message = first_string_array_item(gap_ledger, &["warnings"]).map_or_else(
            || {
                "The gap decision ledger is blocked; refresh the first-run evidence before assigning repair work.".to_string()
            },
            |warning| {
                format!(
                    "The gap decision ledger is blocked: {warning}. Refresh the first-run evidence before assigning repair work."
                )
            },
        );
        return Selection::blocked(
            "blocked_artifact",
            message,
            Some(regenerate_blocked_gap_ledger_command(root, options)),
        );
    }
    if ledger_check_output_projected_nothing(gap_ledger) {
        // #5264: a clean-parse zero-record ledger from the --check-output
        // route means the route projected nothing for this PR's language
        // (it projects Python/TypeScript/Perl only), not that the evidence
        // is corrupt. Recovery is the same regeneration compound the
        // blocked state offers; the ledger's own warning names the coverage.
        let message = first_string_array_item(gap_ledger, &["warnings"]).map_or_else(
            || {
                "The check-output gap ledger parsed but projected no records. The --check-output route covers presentation/output-text and Python/TypeScript/Perl findings only; if this PR changes Rust behavior, use `ripr check` to read the Rust findings and `ripr repair` to start a repair, otherwise regenerate the ledger from the workspace evidence.".to_string()
            },
            |warning| {
                format!(
                    "The check-output gap ledger parsed but projected no records: {warning}. If the warning points to `ripr check`/`ripr repair`, follow it; otherwise regenerate the ledger from the workspace evidence."
                )
            },
        );
        return Selection::blocked(
            "blocked_artifact",
            message,
            Some(regenerate_blocked_gap_ledger_command(root, options)),
        );
    }
    if ledger_reports_empty_diff(gap_ledger) {
        if let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options) {
            return limitation;
        }
        return Selection::no_action(
            "empty_diff",
            "The PR diff is empty, so no repairable Rust gap was selected.".to_string(),
            records.len(),
        );
    }
    if let Some(record) = records.iter().copied().find(is_first_run_repairable_gap) {
        let confirmed_record =
            if record["language"] == "python" && is_check_output_derived(gap_ledger) {
                let range = Some((options.base.as_str(), options.head.as_str()));
                // A direct check binds the selected row. A persisted ledger must
                // also satisfy the Python first-action ledger contract.
                if options.check_output.is_some() {
                    crate::output::first_useful_action::current_record_subject(
                        gap_ledger, root, record, range,
                    )
                } else {
                    crate::output::first_useful_action::current_python_gap(gap_ledger, root, range)
                }
            } else {
                Some(record)
            };
        // Keep the original row only for the stale-input recovery diagnostic.
        let top_gap = top_gap_from_record(
            confirmed_record.unwrap_or(record),
            gap_ledger,
            root,
            options,
        );
        // Keep the existing mtime recovery, except for an unconfirmed
        // caller-supplied ledger: never suggest rewriting that input.
        let supplied_ledger = options.gap_ledger_explicit && options.check_output.is_none();
        if (confirmed_record.is_some() || !supplied_ledger)
            && let Some(edited) = check_output_evidence_predates_edit(root, options, &top_gap)
        {
            return Selection::blocked(
                "stale_artifact",
                format!(
                    "The gap decision ledger predates the last edit to `{edited}`, so its repair instruction may already be done; refresh the evidence, then rerun first-pr to see whether the gap is still open."
                ),
                // The freshness check reads the check output's timestamp, so
                // the recovery must rewrite it, not only the ledger.
                Some(rerun_check_output_gap_ledger_command(options)),
            );
        }
        if confirmed_record.is_none() {
            return Selection::blocked("blocked_artifact",
                "The Python ledger could not confirm a repair for this checkout and revision range. Refresh the original check output and rebuild the gap ledger.".to_string(),
                None);
        }
        return Selection::TopGap(Box::new(top_gap));
    }
    match review_card_repair_start(root, options) {
        Ok(top_gap) => Selection::TopGap(Box::new(top_gap)),
        Err(CardFallback::Recover(selection)) => selection,
        Err(CardFallback::NoCard(note)) => {
            if let Some(limitation) = unbound_no_action_limit(gap_ledger, root, options) {
                return limitation;
            }
            let mut reason = "No repairable PR-local stable Rust or preview Python/TypeScript gap was selected from the gap decision ledger."
                .to_string();
            if let Some(limitation) = records
                .iter()
                .find_map(|record| static_limitation_note(record))
            {
                reason.push(' ');
                reason.push_str(&limitation);
            }
            if let Some(note) = note {
                reason.push(' ');
                reason.push_str(&note);
            }
            // #7374: the printed regeneration chain mixes a repo-scoped
            // repo-exposure/gap-ledger artifact with a diff-scoped
            // review-cards artifact. On a local checkout where the work is
            // committed on the base branch itself, the cards render from an
            // empty base..head diff while the ledger still carries
            // repo-scoped rows, and a bare "no actionable gap" is vacuous.
            // Name the scope mismatch and the one flag that repairs it.
            if !records.is_empty() && review_comments_report_empty_diff(root, options) {
                reason.push_str(&format!(
                    " The review cards at `{}` were rendered from an empty `{}..{}` diff, so no PR-local repair start exists, while the gap ledger carries repo-scoped rows (repo-exposure is repo-scoped by design); regenerate the cards with the real PR base, for example `ripr review-comments --root {} --base {}~1 --head {} --out {}` when the work is one local commit, then rerun first-pr with the same base, for example `ripr first-pr --root {} --base {}~1 --head {}`.",
                    options.review_comments,
                    options.base,
                    options.head,
                    shell_arg(&options.command_root()),
                    options.head,
                    options.head,
                    options.anchored_arg(&options.review_comments),
                    shell_arg(&options.command_root()),
                    options.head,
                    options.head
                ));
            }
            Selection::no_action("no_action", reason, records.len())
        }
    }
}

/// A check-output ledger is a projection of an earlier analysis, not a new
/// analysis of the selected workspace. Its named-file stamp cannot establish
/// the complete preview/mixed test corpus (#7452), especially for no-action
/// records that do not name the tests they observed. Keep that limitation
/// explicit instead of promoting a lack of repair rows to current no-action.
pub(super) fn unbound_no_action_limit(
    ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<Selection> {
    if !requires_no_action_source_limit(ledger) {
        return None;
    }

    // A supplied input or any guessed output can alias existing data. Offer a
    // direct human check with no redirected artifact, so the operator can
    // inspect current findings without overwriting a foreign or valuable file.
    let inspect = format!(
        "ripr check --root {} --base {} --worktree --format human-full",
        shell_arg(&options.command_root()),
        shell_arg(&options.base)
    );
    let resolve_commit = |revision: &str| {
        let commit = format!("{revision}^{{commit}}");
        run_git(
            root,
            &git_args(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &commit,
            ]),
        )
        .ok()
        .filter(CommandOutput::success)
        .map(|output| output.stdout)
    };
    let selected_head = resolve_commit(&options.head);
    let live_head = resolve_commit("HEAD");
    let inspect = match (selected_head, live_head) {
        (Some(selected), Some(live)) if selected == live => Some(inspect),
        _ => None,
    };
    let inspection_boundary = if inspect.is_some() {
        "The suggested command is a fresh default worktree analysis, not a replay of the input's mode or policy."
    } else {
        "No worktree check is offered because the selected head is not established as the live HEAD; use a checkout at the selected head and the intended analysis configuration."
    };
    let source_root = string_path(ledger, &["input_root"]);
    let root_identity = check_output_root(ledger, root);
    if let CheckOutputRoot::Foreign(source) = &root_identity {
        return Some(Selection::blocked_with_reason(
            "wrong_root",
            "check_output_wrong_root",
            format!(
                "The check output was produced for `{source}`, not the selected root `{}`. {inspection_boundary} The supplied input is not overwritten.",
                options.command_root()
            ),
            inspect,
        ));
    }

    let subject = string_path(
        ledger,
        &["check_output_provenance", "source_subject_unavailable"],
    )
    .or_else(|| string_path(ledger, &["source_subject_unavailable"]))
    .unwrap_or_else(|| "source_corpus_provenance_unavailable".to_string());
    let source_label = source_root.as_deref().unwrap_or("unavailable");
    let root_boundary = if matches!(root_identity, CheckOutputRoot::Unknown) {
        "The check-output producer root cannot be established; the supplied input must not be overwritten."
    } else {
        "Complete source-corpus currentness is unavailable (preview/mixed corpus provenance: #7452)."
    };
    let mut message = format!(
        "The check evidence cannot be bound to the current workspace: source root `{source_label}`; source subject `{subject}`. {root_boundary} {inspection_boundary} If a fresh check still has no repairable gap, this limitation remains until the producer can establish corpus currentness. Do not treat the fresh check alone as proof of no action."
    );
    if let Some(note) = gap_records(ledger)
        .iter()
        .find_map(|record| static_limitation_note(record))
    {
        message.push(' ');
        message.push_str(&note);
    }
    Some(Selection::blocked_with_reason(
        "blocked_artifact",
        "source_currentness_unavailable",
        message,
        inspect,
    ))
}

/// A `--check-output` supplied as a plain root-relative path names the
/// selected root's own artifact slot: first-pr resolves it against the
/// selected root, so regenerating it with the anchored `--root` can only
/// write under that root. An absolute (or `..`-escaping) path can name a
/// foreign file, so it keeps the fail-closed treatment for unknown or
/// foreign producer roots. The artifact must be present and canonicalize
/// inside the selected root, so a symlink cannot smuggle the write out.
pub(super) fn direct_check_output_bound_to_root(root: &Path, options: &FirstPrOptions) -> bool {
    let Some(check_output) = options.check_output.as_deref() else {
        return false;
    };
    let path = Path::new(check_output);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return false;
    }
    match (
        resolve_path(root, check_output).canonicalize(),
        root.canonicalize(),
    ) {
        (Ok(target), Ok(root)) => target.starts_with(&root),
        _ => false,
    }
}

enum CheckOutputRoot {
    Same,
    Foreign(String),
    Unknown,
}

fn check_output_root(ledger: &Value, root: &Path) -> CheckOutputRoot {
    let Some(source) = string_path(ledger, &["input_root"]) else {
        return CheckOutputRoot::Unknown;
    };
    let source_path = Path::new(&source);
    if !source_path.is_absolute()
        || source_path.canonicalize().is_err()
        || root.canonicalize().is_err()
    {
        return CheckOutputRoot::Unknown;
    }
    if crate::output::gap_source_subject::same_root(root, source_path) {
        CheckOutputRoot::Same
    } else {
        CheckOutputRoot::Foreign(source)
    }
}

pub(super) fn is_check_output_derived(ledger: &Value) -> bool {
    string_path(ledger, &["inputs", "source_kind"]).as_deref() == Some("check_output")
        || ledger.get("check_output_provenance").is_some()
}

/// Older `--records` projections may already have lost their check-output
/// origin. Preview/mixed, presentation-text, or unclassifiable populations
/// lack complete corpus authority; changing the immediate input kind cannot
/// turn them into a current no-action. Keep explicitly non-presentation Rust
/// records on their existing route; their separate corpus authority is owned
/// elsewhere.
pub(super) fn requires_no_action_source_limit(ledger: &Value) -> bool {
    if is_check_output_derived(ledger) {
        return true;
    }
    match string_path(ledger, &["inputs", "source_kind"]).as_deref() {
        Some("repo_exposure") => return false,
        Some("records") | None => {}
        Some(_) => return true,
    }
    let records = gap_records(ledger);
    records.is_empty()
        || records.iter().any(|record| {
            string_path(record, &["language"]).as_deref() != Some("rust")
                || string_path(record, &["language_status"]).as_deref() != Some("stable")
                || string_path(record, &["evidence_class"])
                    .is_none_or(|class| class == "presentation_text")
        })
}

/// #7374: true when the current review-cards artifact was rendered from a
/// diff-scoped `review-comments` run whose `base..head` diff was empty (the
/// local-checkout-committed-on-base shape). `CardFallback::NoCard` is only
/// reached after the report passed the root/base/head currentness checks, so
/// the scope fields here describe this invocation's own artifacts.
fn review_comments_report_empty_diff(root: &Path, options: &FirstPrOptions) -> bool {
    let Ok(report) = read_json(&resolve_path(root, &options.review_comments)) else {
        return false;
    };
    string_path(&report, &["analysis_scope", "scope"]).as_deref()
        == Some("diff_scoped_changed_files")
        && report
            .get("analysis_scope")
            .and_then(|scope| scope.get("changed_files"))
            .and_then(Value::as_array)
            .is_some_and(|files| files.is_empty())
}

pub(super) fn missing_gap_ledger_selection(root: &Path, options: &FirstPrOptions) -> Selection {
    if uses_check_output_gap_ledger(root) {
        return missing_gap_ledger_artifact(
            "gap_ledger",
            "Gap decision ledger",
            &options.gap_ledger,
            root,
            options,
        );
    }

    if available_repo_exposure(root, options).is_none() {
        return missing_repo_exposure_selection(root, options);
    }
    missing_gap_ledger_artifact(
        "gap_ledger",
        "Gap decision ledger",
        &options.gap_ledger,
        root,
        options,
    )
}

/// FIX #1617 slice 2: attach the typed spec recovered from the display. The
/// compound `&&` form fails the exact-shape recovery and stays
/// legacy-string-only.
fn missing_gap_ledger_artifact(
    id: &str,
    label: &str,
    path: &str,
    root: &Path,
    options: &FirstPrOptions,
) -> Selection {
    let regeneration_command = regenerate_gap_ledger_command(root, options);
    let command_spec = report_regeneration_command_spec_from_display(
        &regeneration_command,
        display_selected_root(options),
    );
    Selection::missing_artifact(id, label, path, regeneration_command, command_spec)
}

pub(super) fn missing_repo_exposure_selection(root: &Path, options: &FirstPrOptions) -> Selection {
    if repo_exposure_latency_report_available(root) {
        if let Some(summary) = repo_exposure_latency_report_summary(root) {
            return Selection::blocked(
                summary.selection_state(),
                summary.message(),
                Some(repo_exposure_latency_report_command(&options.root)),
            );
        }
        return Selection::blocked(
            "blocked_artifact",
            format!(
                "Repo exposure report is missing at `{DEFAULT_REPO_EXPOSURE}`; run the bounded repo-exposure latency report before assigning repair work."
            ),
            Some(repo_exposure_latency_report_command(&options.root)),
        );
    }
    let regeneration_command = regenerate_repo_exposure_command(&options.command_root());
    let command_spec = report_regeneration_command_spec_from_display(
        &regeneration_command,
        display_selected_root(options),
    );
    Selection::missing_artifact(
        "repo_exposure",
        "Repo exposure report",
        DEFAULT_REPO_EXPOSURE,
        regeneration_command,
        command_spec,
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RepoExposureLatencySummary {
    format: String,
    status: String,
    trace_phase: Option<String>,
    trace_status: Option<String>,
}

impl RepoExposureLatencySummary {
    fn selection_state(&self) -> &'static str {
        match self.status.as_str() {
            "timeout" => "timeout",
            _ => "blocked_artifact",
        }
    }

    fn message(&self) -> String {
        let mut message = format!(
            "Repo exposure report is missing at `{DEFAULT_REPO_EXPOSURE}`; bounded latency JSON `{DEFAULT_REPO_EXPOSURE_LATENCY_JSON}` shows `{}` `{}`",
            self.format, self.status
        );
        if let (Some(phase), Some(status)) = (&self.trace_phase, &self.trace_status) {
            message.push_str(&format!(" at `{phase}` `{status}`"));
        }
        message.push_str(&format!(
            ". Inspect `{DEFAULT_REPO_EXPOSURE_LATENCY_REPORT}` before assigning repair work."
        ));
        message
    }
}

pub(super) fn latency_report_schema_is_readable(version: Option<&str>) -> bool {
    version
        .and_then(|version| version.split_once('.'))
        .is_some_and(|(major, minor)| major == "0" && minor.parse::<u32>().is_ok())
}

fn repo_exposure_latency_report_summary(root: &Path) -> Option<RepoExposureLatencySummary> {
    let report = read_json(&resolve_path(root, DEFAULT_REPO_EXPOSURE_LATENCY_JSON)).ok()?;
    // Every 0.x revision so far only added fields (0.2 the file-fact cache
    // receipt, 0.3 the analyzer's resource cost, 0.4 and 0.5 the output-parity
    // and store receipts); the run status and trace fields read here are
    // unchanged, so any 0.x version stays usable. A new major would not be.
    if !latency_report_schema_is_readable(string_path(&report, &["schema_version"]).as_deref())
        || string_path(&report, &["tool"]).as_deref() != Some("ripr")
        || string_path(&report, &["report"]).as_deref() != Some("repo-exposure-latency")
    {
        return None;
    }
    let run = report
        .get("runs")?
        .as_array()?
        .iter()
        .find(|run| string_path(run, &["format"]).as_deref() == Some("repo-exposure-json"))?;
    let status = string_path(run, &["status"])?;
    if !matches!(status.as_str(), "timeout" | "fail") {
        return None;
    }
    let last_trace = run
        .get("trace")
        .and_then(Value::as_array)
        .and_then(|trace| trace.last());
    Some(RepoExposureLatencySummary {
        format: "repo-exposure-json".to_string(),
        status,
        trace_phase: last_trace.and_then(|trace| string_path(trace, &["phase"])),
        trace_status: last_trace.and_then(|trace| string_path(trace, &["status"])),
    })
}

pub(super) fn repo_exposure_latency_report_available(root: &Path) -> bool {
    fs::read_to_string(root.join("xtask/src/command.rs"))
        .is_ok_and(|text| text.contains("\"repo-exposure-latency-report\""))
}

fn repo_exposure_latency_report_command(root: &str) -> String {
    if root == DEFAULT_ROOT {
        return REPO_EXPOSURE_LATENCY_REPORT_COMMAND.to_string();
    }
    let manifest_path = display_path(&Path::new(root).join("Cargo.toml"));
    format!(
        "cargo run --manifest-path {} -p xtask -- repo-exposure-latency-report",
        shell_arg(&manifest_path)
    )
}

/// A check-output ledger (Python or TypeScript root) records no head or
/// file identity, so after the operator edits the named test, first-pr would
/// repeat the same repair from the old ledger on every run (onboarding
/// Python walk, #4227). The selection is stale when the test file or changed
/// source it names was modified after the evidence was written: the
/// `--check-output` report when one is given (first-pr re-materializes the
/// ledger from it on every run), otherwise the ledger itself. A missing file
/// or unreadable timestamp is not treated as an edit.
fn check_output_evidence_predates_edit(
    root: &Path,
    options: &FirstPrOptions,
    top_gap: &TopGapSelection,
) -> Option<String> {
    if !uses_check_output_gap_ledger(root) {
        return None;
    }
    let evidence = options
        .check_output
        .as_deref()
        .unwrap_or(&options.gap_ledger);
    let evidence_written = fs::metadata(resolve_path(root, evidence))
        .and_then(|metadata| metadata.modified())
        .ok()?;
    [&top_gap.target_file, &top_gap.anchor_file]
        .into_iter()
        .flatten()
        .find(|file| {
            fs::metadata(resolve_path(root, file))
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|edited| edited > evidence_written)
        })
        .cloned()
}

fn ledger_reports_timeout(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("timeout" | "timed_out")
    ) || matches!(bool_path(value, &["timeout"]), Some(true))
}

fn ledger_reports_stale(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("stale" | "analysis_stale")
    ) || matches!(bool_path(value, &["stale"]), Some(true))
}

fn ledger_reports_empty_diff(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .or_else(|| string_path(value, &["reason"]))
            .as_deref(),
        Some("empty_diff")
    )
}

/// Name a PR-local static limitation the ledger recorded (#4224), so a
/// finding whose repair packet failed closed reads as that limitation instead
/// of a bare "no action". The detail and target shape are the ledger record's
/// own fields; nothing here makes the record delegatable.
fn static_limitation_note(record: &Value) -> Option<String> {
    if string_path(record, &["scope"]).as_deref() != Some("pr_local")
        || string_path(record, &["gap_state"]).as_deref() != Some("static_limitation")
    {
        return None;
    }
    let detail = string_path(record, &["static_limit_detail"])?;
    let kind = string_path(record, &["static_limit_kind"])
        .unwrap_or_else(|| "static_limitation".to_string());
    let location = match (
        string_path(record, &["anchor", "file"]),
        record
            .get("anchor")
            .and_then(|anchor| anchor.get("line"))
            .and_then(Value::as_u64),
    ) {
        (Some(file), Some(line)) => format!(" at `{file}:{line}`"),
        (Some(file), None) => format!(" at `{file}`"),
        _ => String::new(),
    };
    let mut note = format!("Static limitation `{kind}`{location}: {detail}.");
    let shape = record
        .get("static_limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|limit| {
            limit.get("kind").and_then(Value::as_str) == Some("not_delegatable_target_shape")
        })
        .and_then(|limit| limit.get("detail").and_then(Value::as_str))
        .filter(|shape| !shape.trim().is_empty());
    if let Some(shape) = shape {
        note.push_str(&format!(" Target shape (not delegatable): {shape}"));
    }
    Some(note)
}

fn ledger_reports_blocked(value: &Value) -> bool {
    matches!(
        string_path(value, &["status"])
            .or_else(|| string_path(value, &["state"]))
            .as_deref(),
        Some("blocked")
    )
}

/// #5264: `no_records` from a `--check-output` ledger is the honest healthy
/// no-op for languages that route cannot project. first-pr must still
/// recover (the route did not see this PR's language), but only for that
/// source: `no_records` from repo-exposure is a genuine empty result, not a
/// projection miss. An empty records input may lack origin and is separately
/// limited before a no-action conclusion (#10983).
fn ledger_check_output_projected_nothing(value: &Value) -> bool {
    string_path(value, &["status"]).as_deref() == Some("no_records")
        && string_path(value, &["inputs", "source_kind"]).as_deref() == Some("check_output")
}

pub(super) fn root_mismatch(expected_root: &Path, expected_arg: &str, observed_root: &str) -> bool {
    let observed = observed_root.trim();
    if observed.is_empty() || observed == "." || observed == expected_arg {
        return false;
    }
    let observed_path = Path::new(observed);
    if observed_path.is_absolute() {
        return normalized_path(observed_path) != normalized_path(expected_root);
    }
    true
}

pub(super) fn regenerate_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
    if uses_check_output_gap_ledger(root) {
        return regenerate_check_output_gap_ledger_command(options);
    }
    regenerate_repo_exposure_gap_ledger_command(
        options,
        available_repo_exposure(root, options).unwrap_or(DEFAULT_REPO_EXPOSURE),
    )
}

/// The repo-exposure report the gap ledger is built from: the default report
/// when present, else (only while the ledger itself is still missing) the
/// report `ripr pilot` wrote (#3905) when it parses and carries the producer
/// `artifact` identity, else `None`. Pilot writes an identity-less snapshot
/// when its seam budget truncated the population, which is not comparable
/// with the default report, so that one stays missing. A ledger that already
/// exists is stale, timed out, wrong-rooted or malformed, and regenerating it
/// from the same pilot snapshot would reproduce that state, so those routes
/// keep naming the default report.
pub(super) fn available_repo_exposure(
    root: &Path,
    options: &FirstPrOptions,
) -> Option<&'static str> {
    if resolve_path(root, DEFAULT_REPO_EXPOSURE).exists() {
        return Some(DEFAULT_REPO_EXPOSURE);
    }
    (!resolve_path(root, &options.gap_ledger).exists()
        && pilot_repo_exposure_is_identified(&resolve_path(root, PILOT_REPO_EXPOSURE)))
    .then_some(PILOT_REPO_EXPOSURE)
}

fn pilot_repo_exposure_is_identified(path: &Path) -> bool {
    path.is_file()
        && read_json(path).is_ok_and(|report| report.get("artifact").is_some_and(Value::is_object))
}

/// A blocked ledger could not use its input, so regenerating the ledger
/// alone reproduces the same state (onboarding re-walk 4: an empty
/// repo-exposure file looped first-pr on the ledger command). A Rust root
/// regenerates the repo-exposure input first; the check-output form already
/// reruns `ripr check` unless the caller supplied its own check output.
fn regenerate_blocked_gap_ledger_command(root: &Path, options: &FirstPrOptions) -> String {
    if uses_check_output_gap_ledger(root) {
        return regenerate_check_output_gap_ledger_command(options);
    }
    // Every path in the compound anchors at --root, like the redirect in its
    // first half: a cwd-relative read or write would split the retry across
    // directories when first-pr runs with a --root other than the cwd.
    format!(
        "{} && {}",
        regenerate_repo_exposure_command(&options.command_root()),
        regenerate_repo_exposure_gap_ledger_command(options, DEFAULT_REPO_EXPOSURE)
    )
}

pub(super) fn uses_check_output_gap_ledger(root: &Path) -> bool {
    preview_project(root).is_some()
}

/// `ripr reports gap-ledger` resolves `--repo-exposure`, `--out` and
/// `--out-md` against its working directory, so each anchors at the bound
/// root that `--root` names (#3948, #4287).
pub(super) fn regenerate_repo_exposure_gap_ledger_command(
    options: &FirstPrOptions,
    repo_exposure: &str,
) -> String {
    format!(
        "ripr reports gap-ledger --root {} --repo-exposure {} --out {} --out-md {}",
        shell_arg(&options.command_root()),
        options.anchored_arg(repo_exposure),
        options.anchored_arg(&options.gap_ledger),
        options.anchored_arg(&with_extension(&options.gap_ledger, "md"))
    )
}

pub(super) fn regenerate_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
    check_output_gap_ledger_command(options, options.check_output.is_none(), false)
}

/// Rewrites the check output (the supplied `--check-output` path when there
/// is one) before rebuilding the ledger from it. This is the stale-evidence
/// refresh after a test or source edit, and that edit is usually still
/// uncommitted. The refresh names `--worktree` explicitly rather than relying
/// on `ripr check`'s dirty-tree default, so a committed-history read can never
/// select the gap the edit just closed again (MCP agent walk, 2026-09-29).
pub(super) fn rerun_check_output_gap_ledger_command(options: &FirstPrOptions) -> String {
    check_output_gap_ledger_command(options, true, true)
}

/// The static re-check after verify (MCP agent walk, 2026-09-29): on the
/// check-output route the receipt records only the verify status it is given,
/// so this reruns check over the working tree, where the test edit usually
/// still is, and compares it with the check report the gap came from.
///
/// That report is the one the ledger names as its input
/// (`inputs.records` with `inputs.source_kind == "check_output"`), never a
/// default path that merely exists: comparing against a report that did not
/// produce the selected gap would show movement that is not the edit's. The
/// command is omitted when the ledger names no check-output input, when it
/// disagrees with a supplied `--check-output`, or when the report is absent.
pub(super) fn static_recheck_command(
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<String> {
    if !uses_check_output_gap_ledger(root) {
        return None;
    }
    if string_path(gap_ledger, &["inputs", "source_kind"]).as_deref() != Some("check_output") {
        return None;
    }
    let before_raw =
        string_path(gap_ledger, &["inputs", "records"]).filter(|path| !path.trim().is_empty())?;
    let before_path = resolve_path(root, &before_raw);
    if let Some(supplied) = options.check_output.as_deref()
        && resolve_path(root, supplied) != before_path
    {
        return None;
    }
    if !before_path.is_file() {
        return None;
    }
    let after_raw = match before_raw.strip_suffix(".json") {
        Some(stem) => format!("{stem}.after.json"),
        None => format!("{before_raw}.after.json"),
    };
    let before = options.anchored_arg(&before_raw);
    let after = options.anchored_arg(&after_raw);
    Some(format!(
        "ripr check --root {} --base {} --worktree --json > {after} && ripr outcome --before {before} --after {after}",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
    ))
}

pub(super) fn check_output_gap_ledger_command(
    options: &FirstPrOptions,
    rerun_check: bool,
    worktree: bool,
) -> String {
    let root = shell_arg(&options.command_root());
    let base = shell_arg(&options.base);
    let check_output_raw = options
        .check_output
        .as_deref()
        .unwrap_or(DEFAULT_CHECK_OUTPUT);
    let check_output = options.anchored_arg(check_output_raw);
    let out = options.anchored_arg(&options.gap_ledger);
    let out_md = options.anchored_arg(&with_extension(&options.gap_ledger, "md"));
    let ledger = format!(
        "ripr reports gap-ledger --check-output {check_output} --root {root} --out {out} --out-md {out_md}"
    );
    if !rerun_check {
        return ledger;
    }
    // The shell redirect target anchors at --root (issue #3872) so the
    // pasted compound reproduces the validated write location from any
    // working directory. The paired --check-output read names the same
    // anchored file: a relative read next to an absolute write would
    // split the compound across directories when pasted elsewhere.
    let worktree = if worktree { " --worktree" } else { "" };
    format!("ripr check --root {root} --base {base}{worktree} --json > {check_output} && {ledger}")
}

pub(super) fn regenerate_repo_exposure_command(root: &str) -> String {
    check_repo_exposure_command(root, "instant", DEFAULT_REPO_EXPOSURE)
}
