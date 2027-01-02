//! Arg-parsing and dispatch for `ripr feedback record / export`.

use crate::app::feedback::{
    ExportFeedbackOptions, RecordFeedbackOptions, RecordStatus, export_feedback_join,
    record_feedback, record_result_json,
};
use crate::cli::commands_context::ensure_command_root_noted;
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::domain::{
    ActorKind, FeedbackJudgment, FeedbackPayload, FeedbackReason, ResultIdentity, ReviewStatus,
};
use crate::output::path;
use std::path::PathBuf;

pub(in crate::cli) fn run_feedback(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("--help" | "-h") => {
            print!(
                "{}",
                help::render_command_help(FEEDBACK_HELP, &["feedback record", "feedback export"])
            );
            Ok(())
        }
        Some("record") => run_record(&args[1..]),
        Some("export") => run_export(&args[1..]),
        Some(other) => Err(unknown_value(
            "feedback subcommand",
            other,
            &["record", "export"],
        )),
    }
}

fn run_record(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{}", help::render_command_help(FEEDBACK_RECORD_HELP, &[]));
        return Ok(());
    }
    let (mut options, json, root_explicit) = parse_record_options(args)?;
    // #17768: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept), so the receipt lands under `<root>/target/ripr/feedback`.
    super::check::resolve_implicit_command_root(&mut options.root, root_explicit)?;
    // #14222: a mistyped `--root` is refused by the shared validator instead of
    // being created as a new directory tree.
    ensure_command_root_noted(&options.root, "feedback record")?;
    // Feedback records land under `target/ripr/feedback`, never the cache, so
    // an explicit `RIPR_CACHE_DIR` must not waive the link check (#11477).
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let recorded = record_feedback(&options)?;
    if json {
        print!("{}", record_result_json(&recorded)?);
    } else {
        let verb = match recorded.status {
            RecordStatus::Created => "Recorded",
            RecordStatus::AlreadyRecorded => "Reused existing",
        };
        println!(
            "{verb} usefulness feedback {} at {}. Diagnostics, classification, baseline, suppressions, gates, and gap closure were not changed.",
            recorded.receipt.feedback_id,
            path::display_path(&recorded.path)
        );
    }
    Ok(())
}

fn run_export(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{}", help::render_command_help(FEEDBACK_EXPORT_HELP, &[]));
        return Ok(());
    }
    let (mut options, json, out, root_explicit) = parse_export_options(args)?;
    // #17768: same root resolution as `feedback record`; a relative `--out`
    // resolves against the resolved root.
    super::check::resolve_implicit_command_root(&mut options.root, root_explicit)?;
    let out = out.map(|out| crate::output::path::anchor_under_root(&options.root, &out));
    // #14222: a mistyped `--root` is refused by the shared validator instead of
    // being created as a new directory tree.
    ensure_command_root_noted(&options.root, "feedback export")?;
    // Feedback records land under `target/ripr/feedback`, never the cache, so
    // an explicit `RIPR_CACHE_DIR` must not waive the link check (#11477).
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let (rendered, _) = export_feedback_join(&options)?;
    if let Some(path) = out {
        crate::atomic_file::write(&path, rendered.as_bytes(), "usefulness-feedback join")?;
        if json {
            print!("{rendered}");
        } else {
            println!(
                "Wrote usefulness-feedback join {} without changing diagnostics, classification, baseline, suppressions, gates, or gap closure.",
                crate::output::path::display_path(&path)
            );
        }
    } else {
        print!("{rendered}");
    }
    Ok(())
}

pub(in crate::cli) fn parse_record_options(
    args: &[String],
) -> Result<(RecordFeedbackOptions, bool, bool), String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "feedback record",
        &[
            "--snapshot",
            "--item",
            "--route-digest",
            "--attempt",
            "--receipt",
            "--actor",
            "--review",
            "--review-actor",
            "--reason",
            "--judgment",
            "--note",
            "--idempotency-key",
        ],
        &["--root"],
    )?;
    let mut snapshot_id: Option<String> = None;
    let mut canonical_item: Option<String> = None;
    let mut route_digest: Option<String> = None;
    let mut attempt_id: Option<String> = None;
    let mut receipt_id: Option<String> = None;
    let mut actor_kind = ActorKind::Unknown;
    let mut review_status = ReviewStatus::Unreviewed;
    let mut review_actor_kind: Option<ActorKind> = None;
    let mut reason: Option<FeedbackReason> = None;
    let mut judgment_override: Option<FeedbackJudgment> = None;
    let mut note: Option<String> = None;
    let mut idempotency_key: Option<String> = None;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--snapshot" => {
                i += 1;
                snapshot_id = Some(expect_value(args, i, "--snapshot")?.to_string());
            }
            "--item" => {
                i += 1;
                canonical_item = Some(expect_value(args, i, "--item")?.to_string());
            }
            "--route-digest" => {
                i += 1;
                route_digest = Some(expect_value(args, i, "--route-digest")?.to_string());
            }
            "--attempt" => {
                i += 1;
                attempt_id = Some(expect_value(args, i, "--attempt")?.to_string());
            }
            "--receipt" => {
                i += 1;
                receipt_id = Some(expect_value(args, i, "--receipt")?.to_string());
            }
            "--actor" => {
                i += 1;
                actor_kind = ActorKind::parse(expect_value(args, i, "--actor")?)?;
            }
            "--review" => {
                i += 1;
                review_status = ReviewStatus::parse(expect_value(args, i, "--review")?)?;
            }
            "--review-actor" => {
                i += 1;
                review_actor_kind =
                    Some(ActorKind::parse(expect_value(args, i, "--review-actor")?)?);
            }
            "--reason" => {
                i += 1;
                reason = Some(
                    FeedbackReason::parse(expect_value(args, i, "--reason")?)
                        .map_err(|err| format!("feedback record --reason: {err}"))?,
                );
            }
            "--judgment" => {
                i += 1;
                judgment_override = Some(FeedbackJudgment::parse(expect_value(
                    args,
                    i,
                    "--judgment",
                )?)?);
            }
            "--note" => {
                i += 1;
                note = Some(expect_value(args, i, "--note")?.to_string());
            }
            "--idempotency-key" => {
                i += 1;
                idempotency_key = Some(expect_value(args, i, "--idempotency-key")?.to_string());
            }
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "feedback record",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--json" => json = true,
            "--file" | "--line" => {
                return Err(
                    "feedback identity is --snapshot and optional --item, not file/line; a current file/line cannot attach an old judgment to a new result; pass `--snapshot <id>` (and `--item <id>` if needed) instead"
                        .to_string(),
                );
            }
            other => return Err(unknown_argument("feedback record", other)),
        }
        i += 1;
    }
    let snapshot_id = snapshot_id.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--snapshot",
            "feedback record requires --snapshot; file and line are not a result identity",
        )
    })?;
    let reason = reason.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--reason",
            "feedback record requires --reason; add `--reason` to the command",
        )
    })?;
    let payload = FeedbackPayload {
        identity: ResultIdentity {
            snapshot_id,
            canonical_item,
            route_digest,
            attempt_id,
            receipt_id,
        },
        actor_kind,
        review_status,
        review_actor_kind,
        reason,
        judgment_override,
        note,
    };
    Ok((
        RecordFeedbackOptions {
            root,
            payload,
            idempotency_key,
            recorded_at: None,
            live_identity: None,
        },
        json,
        root_explicit,
    ))
}

pub(in crate::cli) fn parse_export_options(
    args: &[String],
) -> Result<(ExportFeedbackOptions, bool, Option<PathBuf>, bool), String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "feedback export",
        &["--route-quality", "--out"],
        &["--root"],
    )?;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut route_quality = None;
    let mut out = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "feedback export",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--route-quality" => {
                i += 1;
                route_quality = Some(PathBuf::from(expect_value(args, i, "--route-quality")?));
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(expect_value(args, i, "--out")?));
            }
            "--json" => json = true,
            other => return Err(unknown_argument("feedback export", other)),
        }
        i += 1;
    }
    Ok((
        ExportFeedbackOptions {
            root,
            route_quality,
            live_identity: None,
        },
        json,
        out,
        root_explicit,
    ))
}

pub(in crate::cli) const FEEDBACK_HELP: &str = r#"Record local usefulness feedback against an immutable analysis result.

Usage:
  ripr feedback record --snapshot ID --reason CODE [--item ID] [--root PATH]
                       [--json]
  ripr feedback export [--root PATH] [--route-quality PATH] [--out PATH]
                       [--json]

`ripr feedback record` writes one versioned receipt under
`target/ripr/feedback/`. Recording is explicit: analyze, hover, and packet
paths never record feedback implicitly. Export joins stored receipts onto
existing route-quality rows without creating a second attempt ledger.

Writes:
  target/ripr/feedback/<idempotency-key>.json
  optional --out join document (export only)

Privacy:
  Stores references and reason codes, not source bodies, diffs, logs,
  environment values, or credentials. Notes are bounded and checked against
  known secret patterns (best-effort, not a guarantee). No network
  submission. Default storage is a local ignored artifact.

Exact output:
  JSON receipts use schema_version 0.1, kind usefulness_feedback_receipt.
  Export uses kind usefulness_feedback_join. Status is created or
  already_recorded. Conflict on the same idempotency key with a different
  payload exits non-zero.

Non-effects:
  Recording or aggregating feedback changes none of diagnostic visibility,
  analyzer classification, baseline/suppression/waiver policy, gap movement
  or closure, support tier, or CI gates. Agent feedback stays agent feedback
  until a human review actor is recorded. Silence is not a vote.

Run `ripr feedback record --help` or `ripr feedback export --help` for flags.
"#;

pub(in crate::cli) const FEEDBACK_RECORD_HELP: &str = r#"Record one local usefulness-feedback receipt bound to an immutable result.

Usage: ripr feedback record --snapshot ID --reason CODE [--item ID]
                            [--route-digest DIGEST] [--attempt ID]
                            [--receipt ID]
                            [--actor human|agent|unknown]
                            [--review unreviewed|reviewed_accepted|reviewed_rejected]
                            [--review-actor human|agent|unknown]
                            [--judgment useful|incorrect|unclear|expensive|intentional_no_action]
                            [--note TEXT] [--idempotency-key KEY]
                            [--root PATH] [--json]

Options:
  --snapshot ID         Immutable analysis snapshot or result identity.
                        Required.
  --item ID             Optional canonical item / gap id. Omit for useful
                        limitations and intentional no-action without a gap.
  --route-digest DIGEST Optional repair-route digest or kind used by join.
  --attempt ID          Optional RepairAttempt id. Historical after a later
                        attempt.
  --receipt ID          Optional verify/receipt identity.
  --actor KIND          Who recorded this: human, agent, or unknown. Default
                        unknown.
  --review STATUS       unreviewed (default), reviewed_accepted, or
                        reviewed_rejected.
  --review-actor KIND   Required when --review is not unreviewed.
  --reason CODE         Closed taxonomy of 25 codes:
                        useful_actionable, useful_limitation,
                        correct_target, correct_discriminator,
                        clear_explanation, wrong_target,
                        wrong_discriminator, false_actionable,
                        duplicate_item, already_covered,
                        incorrect_causal_attribution, stale_result,
                        missing_context, ambiguous_target,
                        unclear_explanation, verify_command_failed,
                        receipt_command_failed, route_too_broad,
                        too_slow, too_noisy, unsupported_workflow,
                        intentional_defensive_code,
                        intentional_low_grip, manual_review_preferred,
                        other. `other` requires --note and --judgment.
  --judgment CLASS      Required for --reason other. Must match the reason class
                        otherwise.
  --note TEXT           Optional bounded note (1024 bytes). Fail-closed on known
                        secret patterns. Best-effort, not a secret detector.
  --idempotency-key KEY Repeat of the same key and payload reuses one record.
                        A different payload with the same key is a conflict.
  --root PATH           Repository root. Defaults to the current directory,
                        then walks up to the enclosing workspace or package,
                        or the git top level; `--root .` pins this directory.
                        Writes <root>/target/ripr/feedback/<key>.json.
  --json                Print the receipt JSON, including policy_effects
                        unchanged.
  --file PATH           Rejected. Identity is --snapshot plus optional --item,
                        not a current file/line.
  --line N              Rejected. Identity is --snapshot plus optional --item,
                        not a current file/line.

Non-effects: does not suppress findings, change classification, rewrite
baselines, waive gates, close gaps, or contact a network. File/line is not
accepted as identity.
"#;

pub(in crate::cli) const FEEDBACK_EXPORT_HELP: &str = r#"Join local usefulness-feedback receipts onto existing route-quality rows.

Usage: ripr feedback export [--root PATH] [--route-quality PATH] [--out PATH]
                            [--json]

Options:
  --root PATH             Repository root. Defaults to the current
                          directory, then walks up to the enclosing workspace or
                          package, or the git top level; `--root .` pins this
                          directory. Reads <root>/target/ripr/feedback/*.json.
  --route-quality PATH    Existing route-quality.json. Default
                          <root>/target/ripr/reports/route-quality.json.
                          Missing input still reports unmatched receipts; it
                          does not invent objective movement.
  --out PATH              Write the join JSON; a relative path resolves against
                          the resolved root. Export is explicit and
                          previewable: omitting --out prints the document.
  --json                  Print JSON even when --out is set.

The join keeps objective route-quality counts separate from subjective
usefulness. Unreviewed, stale, unmatched, and missing-feedback states are
counts, not success percentages. Agent feedback is never relabelled
human-approved. No network, process, or policy mutation.
"#;

#[cfg(test)]
#[path = "feedback_tests.rs"]
mod tests;
