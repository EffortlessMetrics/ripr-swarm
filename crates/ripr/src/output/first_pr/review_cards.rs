//! Select a repair start from current review cards when the ledger has no top gap.

use super::artifacts::{
    ArtifactReadError, read_json, string_from_sources, string_path, u64_from_sources,
};
use super::freshness::{edited_after_evidence, removed_since_evidence};
use super::options::FirstPrOptions;
use super::selection::{Selection, TopGapSelection};
use super::{
    CommandOutput, REVIEW_CARD_REPAIR_ROUTE, display_selected_root, focused_proof_intent, git_args,
    resolve_path, root_mismatch, run_git, uses_check_output_gap_ledger,
};
use crate::agent::command_specs::report_regeneration_command_spec_from_display;
use crate::agent::loop_commands::shell_arg;
use crate::app::agent_status::pilot_select_command;
use crate::domain::EvidenceState;
use crate::output::review_comments::{SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE, digest};
use serde_json::Value;
use std::path::Path;

/// Second source for a start (#3906): when the ledger yields no top gap, the
/// first review card that carries `llm_guidance.repair_command` becomes the
/// selection. Generated CI builds the ledger from repo-exposure, whose records
/// are all repo-scoped, so without this a PR with an eligible seam card never
/// reaches `agent repair`.
///
/// The card's command is carried, never rebuilt: the card producer offers it
/// only past the fail-closed repair-packet flip and only for a test-surface
/// target (`evidence_record::repair_start_command_for`). Every field of the
/// selection comes from that one card, never mixed with a ledger record.
///
/// Why no review card became the selection.
///
/// `Recover` means the cards could not be read at all (missing, unreadable,
/// or for another root or range): first-pr stops on that input with its
/// regeneration command, because "no actionable gap" would be a verdict on
/// cards it never saw (F60-10). `NoCard` means current cards were read and
/// none carries a repair start; its note is appended to the no-action reason.
pub(super) enum CardFallback {
    Recover(Selection),
    NoCard(Option<String>),
}

pub(super) fn review_card_repair_start(
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Result<TopGapSelection, CardFallback> {
    let path = &options.review_comments;
    let seam_route = seam_review_comments_command(options);
    let report = match read_json(&resolve_path(root, path)) {
        Ok(report) => report,
        // Seam cards come from Rust seam analysis; a preview-language root
        // has no seam-level route to name.
        Err(ArtifactReadError::Missing) if uses_check_output_gap_ledger(root, options) => {
            return Err(CardFallback::NoCard(None));
        }
        Err(ArtifactReadError::Missing) => {
            let command_spec = report_regeneration_command_spec_from_display(
                &seam_route,
                display_selected_root(options),
            );
            return Err(CardFallback::Recover(Selection::missing_artifact(
                "review_comments",
                "PR repair cards",
                path,
                seam_route,
                command_spec,
            )));
        }
        Err(ArtifactReadError::Malformed(message)) => {
            return Err(CardFallback::Recover(Selection::blocked(
                "malformed_artifact",
                format!(
                    "The review cards at `{path}` could not be read ({message}); regenerate them before first-pr can say whether this PR has a repair start."
                ),
                Some(seam_route),
            )));
        }
    };
    if let Some((state, problem)) = review_comments_currentness_problem(&report, root, options) {
        return Err(CardFallback::Recover(Selection::blocked(
            state,
            format!(
                "The review cards at `{path}` were not used because {problem}; regenerate them before first-pr can say whether this PR has a repair start."
            ),
            Some(seam_route),
        )));
    }
    let cards = ["comments", "summary_only"]
        .into_iter()
        .filter_map(|bucket| report.get(bucket).and_then(Value::as_array))
        .flatten();
    let mut unplaced_card = false;
    let mut outside_diff_starts = 0usize;
    let mut changed_line_gaps_without_start: Vec<String> = Vec::new();
    let cards_from_gap_ledger = string_path(&report, &["analysis_scope", "scope"]).as_deref()
        == Some("gap_ledger_artifact");
    for card in cards {
        // A card with no safe changed-line placement is a seam whose line and
        // owner sit outside every hunk. It is a repository repair, not this
        // PR's changed behavior, so it never becomes the PR's top gap.
        if digest::outside_changed_lines(card) {
            if top_gap_from_review_card(card, options).is_some() {
                outside_diff_starts += 1;
            }
            continue;
        }
        if card["summary_reason"] == SUMMARY_REASON_NAVIGATION_ONLY_CROSS_LANGUAGE {
            continue;
        }
        if !cards_from_gap_ledger && !digest::exact_changed_line(card) {
            unplaced_card = true;
            continue;
        }
        if let Some(top_gap) = top_gap_from_review_card(card, options) {
            // #21572: the cards record the revision range, not the files, so
            // after the named test is edited they would offer the finished
            // repair again. Cards for another revision are not made stale by
            // a worktree edit. #22826: the gap ledger beside them does record
            // the files, so it tells that a named one is gone.
            let change = removed_since_evidence(gap_ledger, root, &top_gap)
                .map(|removed| {
                    format!("the removal of `{removed}`, so the repair they name may no longer apply")
                })
                .or_else(|| {
                    edited_after_evidence(root, &[path.as_str()], &top_gap).map(|edited| {
                        format!(
                            "the last edit to `{edited}`, so the repair they name may already be done"
                        )
                    })
                });
            if let Some(change) = change
                && selected_head_is_live(root, options)
            {
                return Err(CardFallback::Recover(Selection::blocked(
                    "stale_artifact",
                    format!(
                        "The review cards at `{path}` predate {change}; refresh them, then rerun first-pr to see whether the gap is still open."
                    ),
                    Some(seam_route),
                )));
            }
            return Ok(top_gap);
        }
        // Only a card with a real changed-line placement counts. A
        // navigation-only cross-language card names a test target, not a
        // changed line; a placed card past the inline cap still counts.
        if !cards_from_gap_ledger && card_is_unrepaired_changed_line_gap(card) {
            let placement = card.get("placement");
            if let (Some(file), Some(line)) = (
                placement
                    .and_then(|placement| placement.get("path"))
                    .and_then(Value::as_str)
                    .filter(|file| !file.trim().is_empty()),
                placement
                    .and_then(|placement| placement.get("line"))
                    .and_then(Value::as_u64),
            ) {
                let place = format!("`{file}:{line}`");
                if !changed_line_gaps_without_start.contains(&place) {
                    changed_line_gaps_without_start.push(place);
                }
            }
        }
    }
    if let Some(row) = digest::changed_limitations(&report).next()
        && !cards_from_gap_ledger
    {
        if !selected_head_is_live(root, options) {
            return Err(CardFallback::Recover(Selection::blocked("blocked_artifact", "The selected revision has a changed-line static limitation. Check out that revision to inspect its changed behavior and tests.".to_string(), None)));
        }
        return Err(CardFallback::Recover(Selection::manual_review(
            "changed_gaps_without_repair_start",
            format!(
                "{}:{}: {}. Inspect the changed behavior and its tests before selecting a repair.",
                row["file"].as_str().unwrap_or_default(),
                row["line"],
                digest::limitation_label(row).trim_end_matches('.')
            ),
            Some(format!(
                "ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()),
                shell_arg(&options.base)
            )),
        )));
    }
    if !cards_from_gap_ledger
        && (unplaced_card
            || digest::has_unplaced_limitation(&report)
            || digest::unlisted_count(&report) > 0)
    {
        return Err(CardFallback::Recover(Selection::blocked(
            "blocked_artifact",
            "The saved review contains evidence without verified changed-line placement. Regenerate the review cards for the selected diff before deciding whether to stop.".to_string(),
            Some(seam_route),
        )));
    }
    if !changed_line_gaps_without_start.is_empty() && selected_head_is_live(root, options) {
        // A weak or unrevealed changed-line finding with no machine repair
        // start is not "no actionable gap": the diff-aware `check` names the
        // missing check and its by-hand route, so stopping here would be a
        // false all-clear. Hand over that one command instead.
        let places = changed_line_gaps_without_start.join(", ");
        return Err(CardFallback::Recover(Selection::manual_review(
            "changed_gaps_without_repair_start",
            format!(
                "The review cards in `{path}` report {} weak or unrevealed changed-line finding(s) at {places}, but none carries a machine repair start, so first-pr cannot say `no actionable gap`. Read them with the one command below: it names the missing check and the by-hand route for each.",
                changed_line_gaps_without_start.len()
            ),
            Some(format!(
                "ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()),
                shell_arg(&options.base)
            )),
        )));
    }
    if !cards_from_gap_ledger
        && (digest::bounded_report(&report)
            || report
                .pointer("/analysis_outcome/analysis_complete")
                .is_some_and(|v| v.as_bool() != Some(true)))
    {
        return Err(CardFallback::Recover(Selection::blocked(
            "blocked_artifact",
            "The review report covers only a subset of the scoped evidence. Inspect the diff before concluding that no repair is needed.".to_string(),
            selected_head_is_live(root, options).then(|| format!("ripr check --root {} --base {} --format human-full",
                shell_arg(&options.command_root()), shell_arg(&options.base))),
        )));
    }
    if outside_diff_starts > 0 {
        return Err(CardFallback::NoCard(Some(format!(
            "{outside_diff_starts} review card(s) in `{path}` carry a repair start for code outside this PR's changed lines; `{}` ranks repository-wide repairs.",
            pilot_select_command(&options.root)
        ))));
    }
    // Gap-ledger-scoped cards never carry a repair start; the seam-level
    // report is the route that can.
    if string_path(&report, &["analysis_scope", "scope"]).as_deref() == Some("gap_ledger_artifact")
    {
        return Err(CardFallback::NoCard(Some(format!(
            "No review card in `{path}` carries a repair start (`llm_guidance.repair_command`) because the cards were rendered from the gap ledger; for a seam-level repair start, run `{seam_route}`."
        ))));
    }
    Err(CardFallback::NoCard(Some(format!(
        "No review card in `{path}` carries a repair start (`llm_guidance.repair_command`)."
    ))))
}

/// Fail closed on a review-comments report that is not a complete, current
/// RIPR report for this invocation: a card for another root or range must not
/// become this PR's repair start.
fn review_comments_currentness_problem(
    report: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> Option<(&'static str, String)> {
    if string_path(report, &["tool"]).as_deref() != Some("ripr") {
        return Some((
            "malformed_artifact",
            "the file is not a RIPR review-comments report".to_string(),
        ));
    }
    match string_path(report, &["status"]) {
        Some(status) if status == "advisory" => {}
        // The analysis finished; it only met changed files in a language it
        // does not read. Its cards stand, and a report without a repair start
        // is still refused below because `analysis_complete` is false.
        Some(status) if status == "incomplete" && digest::unread_files_note(report).is_some() => {}
        Some(status) => {
            return Some((
                "blocked_artifact",
                format!("the report status is `{status}`"),
            ));
        }
        None => {
            return Some((
                "malformed_artifact",
                "the report does not record a status".to_string(),
            ));
        }
    }
    match string_path(report, &["root"]) {
        Some(observed) if root_mismatch(root, &options.root, &observed) => {
            return Some((
                "wrong_root",
                format!(
                    "they were generated for root `{observed}`, not `{}`",
                    options.root
                ),
            ));
        }
        Some(_) => {}
        None => {
            return Some((
                "malformed_artifact",
                "the report does not record its root".to_string(),
            ));
        }
    }
    for (field, expected) in [("base", &options.base), ("head", &options.head)] {
        match string_path(report, &[field]) {
            Some(observed) if observed == *expected => {}
            Some(observed) => {
                return Some((
                    "stale_artifact",
                    format!("they were generated for {field} `{observed}`, not `{expected}`"),
                ));
            }
            None => {
                return Some((
                    "malformed_artifact",
                    format!("the report does not record its {field}"),
                ));
            }
        }
    }
    None
}

/// How to regenerate the review cards first-pr reads. A Rust root needs the
/// seam-level cards, the only ones that can carry a repair start; cards
/// rendered from the gap ledger never do, so offering that form sent a
/// fresh checkout to cards that could not help it. A preview-language root
/// has no seam analysis, so its cards come from the gap ledger.
pub(super) fn review_comments_regeneration_command(
    root: &Path,
    options: &FirstPrOptions,
) -> String {
    if uses_check_output_gap_ledger(root, options) {
        return format!(
            "ripr review-comments --root {} --base {} --head {} --gap-ledger {} --out {}",
            shell_arg(&options.command_root()),
            shell_arg(&options.base),
            shell_arg(&options.head),
            options.anchored_arg(&options.gap_ledger),
            options.anchored_arg(&options.review_comments)
        );
    }
    seam_review_comments_command(options)
}

/// The seam-level review-comments command: without `--gap-ledger`, so the
/// cards come from working-set seam analysis, the only cards that can carry a
/// repair start.
fn seam_review_comments_command(options: &FirstPrOptions) -> String {
    format!(
        "ripr review-comments --root {} --base {} --head {} --out {}",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
        shell_arg(&options.head),
        options.anchored_arg(&options.review_comments)
    )
}

/// Project one review card into the start-here top gap, or `None` when it
/// carries no repair start or lacks a field the top-gap contract requires.
pub(super) fn top_gap_from_review_card(
    card: &Value,
    options: &FirstPrOptions,
) -> Option<TopGapSelection> {
    if string_path(card, &["gap_state"]).as_deref() != Some(EvidenceState::Actionable.as_str()) {
        return None;
    }
    let repair_command = string_path(card, &["llm_guidance", "repair_command"])?;
    let verify_command = string_path(card, &["llm_guidance", "verify_command"])?;
    let receipt_command = string_path(card, &["receipt_command"])?;
    let changed_behavior = string_path(card, &["seam", "expression"])?;
    let missing_discriminator = string_path(card, &["missing_discriminator"])?;
    let canonical_gap_id = string_path(card, &["canonical_gap_id"]);
    let gap_id = canonical_gap_id
        .clone()
        .or_else(|| string_path(card, &["id"]))?;
    let suggested_test = card.get("suggested_test");
    let target_file = string_from_sources(&[(suggested_test, &["recommended_file"])]);
    let related_test = string_from_sources(&[(suggested_test, &["related_test", "name"])]);
    let suggested_assertion = string_from_sources(&[(suggested_test, &["assertion_shape"])]);
    let repair_route = REVIEW_CARD_REPAIR_ROUTE.to_string();
    Some(TopGapSelection {
        gap_id,
        canonical_gap_id,
        // The card producer builds a repair start only from a classified
        // Rust seam; preview languages have no `agent repair` transaction.
        language: Some("rust".to_string()),
        language_status: Some("stable".to_string()),
        kind: string_path(card, &["kind"]).unwrap_or_else(|| "Unknown".to_string()),
        source_artifact: options.review_comments.clone(),
        changed_behavior: Some(changed_behavior),
        current_evidence_strength: current_evidence_strength_for_card(card),
        missing_discriminator,
        focused_proof_intent: focused_proof_intent(
            &repair_route,
            target_file.as_deref(),
            suggested_assertion.as_deref(),
            related_test.as_deref(),
        ),
        why: string_path(card, &["reason"]).unwrap_or_else(|| {
            "The review card names a missing discriminator for this changed seam.".to_string()
        }),
        repair_route,
        target_file,
        related_test,
        suggested_assertion,
        anchor_file: string_path(card, &["seam", "file"])
            .or_else(|| string_path(card, &["placement", "path"])),
        anchor_line: u64_from_sources(&[
            (Some(card), &["seam", "line"]),
            (Some(card), &["placement", "line"]),
        ]),
        anchor_owner: string_path(card, &["owner"]),
        dedupe_fingerprint: string_path(card, &["dedupe_key"]),
        analysis_outcome_command: string_path(card, &["llm_guidance", "analysis_outcome_command"]),
        verify_command,
        receipt_command,
        command_context: None,
        receipt_path: None,
        receipt_command_source: "review_comments.receipt_command".to_string(),
        receipt_state: None,
        static_limit_kind: None,
        static_limit_detail: None,
        agent_packet_command: None,
        repair_command: Some(repair_command),
        static_recheck_command: None,
        recommended_repair_command: None,
        repair_start_withheld: None,
    })
}

/// A card placed on a changed line whose grip class says a test would not
/// notice the change (weak, ungripped or reached-but-unrevealed). Static
/// limitations and unknown states still carry these grip classes; only the
/// repair start is missing.
fn card_is_unrepaired_changed_line_gap(card: &Value) -> bool {
    matches!(
        string_path(card, &["grip_class"]).as_deref(),
        Some("weakly_gripped" | "ungripped" | "reachable_unrevealed")
    ) && matches!(
        string_path(card, &["gap_state"])
            .as_deref()
            .and_then(EvidenceState::parse),
        Some(EvidenceState::StaticLimitation | EvidenceState::Unknown)
    )
}

/// Whether the selected head is the live `HEAD`, the only case where a bare
/// `ripr check --base <base>` (which analyzes the worktree) reads the same
/// change first-pr was asked about.
pub(super) fn selected_head_is_live(root: &Path, options: &FirstPrOptions) -> bool {
    let resolve = |revision: &str| {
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
    matches!((resolve(&options.head), resolve("HEAD")), (Some(a), Some(b)) if a == b)
}

fn current_evidence_strength_for_card(card: &Value) -> String {
    let grip = string_path(card, &["grip_class"]).unwrap_or_else(|| "unknown".to_string());
    let oracle = match (
        string_path(card, &["oracle_strength"]),
        string_path(card, &["oracle_kind"]),
    ) {
        (Some(strength), Some(kind)) => {
            // #7752: the displayed phrase opens with the strength adjective
            // ("a `strong` ..."), so the article agrees with the strength,
            // not the oracle-kind label (Devin review on #8096).
            format!(
                " with {} `{strength}` `{kind}` related-test oracle",
                crate::domain::indefinite_article(&strength)
            )
        }
        _ => String::new(),
    };
    format!(
        "Static evidence classifies this seam as `{grip}`{oracle}; the review card names the missing discriminator."
    )
}
