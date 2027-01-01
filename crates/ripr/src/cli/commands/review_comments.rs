//! Arg-parsing and dispatch for `ripr review-comments`.
//!
//! This is the CLI adapter layer only. Review-comment classification,
//! placement, rendering, identity, receipt DTOs, and analysis live in
//! `crate::output::review_comments*`, `crate::analysis`, and `crate::app`.
//! This module owns the current CLI transaction: argv/options, input
//! preparation, deadline checks, and output-path handling. Phase receipt
//! lifecycle policy lives in [`crate::app::review_comments_receipt`].

use crate::analysis;
use crate::app::CheckInput;
use crate::app::agent_brief::{
    AgentBriefLine, AgentBriefPolicy, AgentBriefResolvedWorkingSet, BoundedAgentBrief,
};
use crate::app::review_comments_receipt::ReviewCommentsReceiptRun;
use crate::cli::commands_agent_support::{
    AgentBriefOwnerAttribution, agent_brief_lines_from_diff,
    agent_brief_owner_attribution_for_lines,
};
use crate::cli::commands_numeric::parse_positive_u64;
use crate::cli::commands_options::ReviewCommentsOptions;
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root, reconcile_value};
use crate::cli::suggest::unknown_argument;
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::domain::LanguageId;
use crate::output;
use crate::output::review_comments_receipt::attach_to_json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::review_guidance_index_handoff::{
    ReviewGuidancePreparedWorkspace, resolve_review_guidance_prepared_workspace,
    should_record_index_recompute_compatibility, took_index_recompute_compatibility_route,
};
use super::{set_single_path_value, write_text_file};

/// Default cooperative budget: `ripr check`'s 600 s analysis default (#12940).
/// At 120 s a 87-file diff on ripr-swarm (2,646 indexed files) timed out in
/// canonical analysis; with 600 s diffs of 3 to 238 files completed in
/// 43 to 381 s on 4 vCPU.
const DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS: u64 = 600_000;

/// Default ceiling on the union of analyzable workspace files and changed
/// owner-attribution inputs. It was 1,200 while the guidance second stage
/// evaluated every caller-file seam, which drove the 1,600–1,700-file
/// failures in #3768 and a 13.9 GB OOM on this repository (#12940). Since
/// #13919 bounds that stage, ripr-swarm (2,646 indexed files) peaks at
/// 0.99–1.87 GB for diffs of 3 to 238 files, so the default admits about
/// twice that workspace (#12940). Guidance indexes the whole workspace, so
/// it does not follow the 10,000-file diff memory guard.
/// This is input admission, not an RSS bound or evidence that admitted
/// execution will complete on every runner.
const REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT: usize = 5000;

/// Env override for [`REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT`], in the
/// `RIPR_MAX_DIFF_INDEX_FILES` family. Operators on larger, well-resourced
/// runners raise it; CI can lower it to exercise the guard.
const REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV: &str = "RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES";

/// Default byte budget on the guidance payload: the changed diff text plus
/// the closure corpus an admitted dispatch would load. This is the
/// few-giant-files guard; the measured closure scale is bounded by the file
/// count above, because source bytes alone are small next to the index
/// structures they expand into (the #4388 measurement: a 1,700-file
/// synthetic closure carries a ~1.3 MB payload yet ~102 MB peak working
/// set). 256 MiB matches the shared single-input bound
/// (`bounded_input::MAX_CLI_INPUT_BYTES`).
const REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT: u64 = 256 * 1024 * 1024;

/// Env override for [`REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT`].
const REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV: &str = "RIPR_REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES";

/// Named, matchable prefix for the guidance-payload ceiling error (#4388),
/// in the style of `diff_scope_oversized` (#1023): the xtask dispatch
/// wrapper matches this prefix to classify the failure as an
/// instrument-limited pass in its own receipt.
const REVIEW_GUIDANCE_OVERSIZED_PREFIX: &str = "review_guidance_oversized";

/// Per-dispatch memory ceiling over the review-guidance payload (#4388).
/// Both axes are measured before the closure corpus is materialized, so an
/// over-ceiling dispatch never pays the memory the ceiling exists to bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GuidancePayloadCeiling {
    max_index_files: usize,
    max_payload_bytes: u64,
}

impl GuidancePayloadCeiling {
    fn from_env() -> Result<Self, String> {
        Self::parse(
            std::env::var(REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV),
            std::env::var(REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV),
        )
    }

    /// Parse both family overrides. Takes the raw env results as parameters
    /// so tests exercise validation without mutating process state.
    fn parse(
        max_index_files: Result<String, std::env::VarError>,
        max_payload_bytes: Result<String, std::env::VarError>,
    ) -> Result<Self, String> {
        Ok(Self {
            max_index_files: positive_usize_limit_from_env(
                REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV,
                REVIEW_GUIDANCE_MAX_INDEX_FILES_DEFAULT,
                max_index_files,
            )?,
            max_payload_bytes: positive_u64_limit_from_env(
                REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
                REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT,
                max_payload_bytes,
            )?,
        })
    }

    /// Fail closed with a named `review_guidance_oversized` error when the
    /// measured payload exceeds either axis. The error names the exceeded
    /// count or byte total, the owning environment variable, and the repair
    /// route; nothing is truncated silently.
    fn enforce(
        &self,
        corpus: analysis::CorpusPayloadSize,
        payload_bytes: u64,
    ) -> Result<(), String> {
        if corpus.file_count > self.max_index_files {
            return Err(format!(
                "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: {count} closure input files exceed the \
                 review-guidance ceiling ({env}={limit}); the guidance pass was not run to \
                 protect runner memory. Repair route: raise the limit via {env}=<number> on a \
                 runner with enough memory, or reduce the workspace input set. Narrowing only \
                 the diff does not reduce the workspace file count.",
                count = corpus.file_count,
                env = REVIEW_GUIDANCE_MAX_INDEX_FILES_ENV,
                limit = self.max_index_files,
            ));
        }
        if payload_bytes > self.max_payload_bytes {
            return Err(format!(
                "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: {bytes} guidance payload bytes (changed \
                 diff plus closure corpus) exceed the review-guidance ceiling ({env}={limit}); \
                 the guidance pass was not run to protect runner memory. Repair route: raise \
                 the limit via {env}=<number> on a runner with enough memory, or reduce the \
                 workspace corpus bytes and/or diff bytes.",
                bytes = payload_bytes,
                env = REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
                limit = self.max_payload_bytes,
            ));
        }
        Ok(())
    }
}

fn positive_usize_limit_from_env(
    env_name: &str,
    default: usize,
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    let parsed = positive_u64_limit_from_env(env_name, default as u64, value)?;
    usize::try_from(parsed).map_err(|err| {
        format!("{env_name} must be a positive integer within the platform range: {err}")
    })
}

fn positive_u64_limit_from_env(
    env_name: &str,
    default: u64,
    value: Result<String, std::env::VarError>,
) -> Result<u64, String> {
    match value {
        Ok(raw) => {
            let parsed = raw
                .trim()
                .parse::<u64>()
                .map_err(|err| format!("{env_name} must be a positive integer: {err}; set it to a whole number of 1 or more, or unset it"))?;
            if parsed == 0 {
                return Err(format!(
                    "{env_name} must be a positive integer; set it to a whole number of 1 or more, or unset it"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{env_name} must be valid UTF-8; set it to plain digits, or unset it"
        )),
    }
}

fn record_review_comments_oversized(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    error: String,
) -> String {
    receipt.oversized(phase, &error);
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

fn record_review_comments_error(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    error: String,
) -> String {
    record_review_comments_failure(receipt, receipt_path, phase, "analysis_failed", error)
}

fn record_review_comments_failure(
    receipt: &mut ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
    category: &'static str,
    error: String,
) -> String {
    receipt.failed(phase, category, &error);
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

fn enforce_review_comments_deadline(
    receipt: &mut crate::app::review_comments_receipt::ReviewCommentsReceiptRun,
    receipt_path: &Path,
    started: Instant,
    now: Instant,
    timeout_ms: u64,
    phase: &str,
) -> Result<(), String> {
    if now.saturating_duration_since(started) < Duration::from_millis(timeout_ms) {
        return Ok(());
    }
    Err(record_review_comments_timeout(receipt, receipt_path, phase))
}

fn record_review_comments_timeout(
    receipt: &mut ReviewCommentsReceiptRun,
    receipt_path: &Path,
    phase: &str,
) -> String {
    receipt.limited_timeout(phase);
    let error = if phase == "canonical_analysis" {
        // #12940: name the recovery routes instead of failing bare.
        format!(
            "review-comments timed out during {phase}. Next step: {}",
            receipt.timeout_repair_route(phase)
        )
    } else {
        format!("review-comments timed out during {phase}")
    };
    match receipt.write_atomic(receipt_path) {
        Ok(()) => error,
        Err(receipt_error) => {
            format!("{error}; failed to persist terminal receipt: {receipt_error}")
        }
    }
}

/// Early producer-refusal probe (#11161): a producer refusal envelope carries
/// no `analysis_outcome`, so it needs neither the diff nor the inventory.
/// Reading it before that work keeps an earlier diff/inventory/deadline
/// failure from hiding the refusal and its repair route. Anything that is not
/// a refusal (unreadable, malformed, bounded, carrying an outcome) returns
/// `None` and keeps the loader's own validation and error ordering.
fn early_producer_refusal_error(path: Option<&Path>) -> Option<String> {
    let path = path?;
    let text = crate::bounded_input::read_regular_artifact_text(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value.get("analysis_outcome").is_some()
        || crate::output::gate::discloses_limited_findings_bound(&value)
        || crate::output::gate::discloses_bounded_analysis_document(&value)
    {
        return None;
    }
    let refusal = crate::output::gate::producer_refusal(&value)?;
    Some(review_comments_refusal_error(path, &refusal))
}

/// The named refusal error for a producer-refusal check document (#11161):
/// the typed run status when known, the producer's own message, and the
/// next step. A refusal envelope carries no `analysis_outcome` at all —
/// nothing was analyzed — so the generic missing-outcome error would hide
/// the cause.
fn review_comments_refusal_error(
    path: &Path,
    refusal: &crate::output::gate::ProducerRefusal,
) -> String {
    let status = refusal
        .status
        .as_deref()
        .unwrap_or("unknown producer refusal");
    format!(
        "review-comments --check-output {} is invalid: producer refusal (run_status: {status}); \
         nothing was analyzed. Producer message: {}. Next step: {}",
        path.display(),
        refusal.message,
        refusal.repair_route,
    )
}

fn load_review_comments_analysis_outcome(
    path: Option<&Path>,
    root: &Path,
    base: &str,
    diff_text: &str,
) -> Result<Option<crate::analysis_outcome::AnalysisOutcome>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|error| {
        format!(
            "review-comments --check-output {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "review-comments --check-output {} is not valid JSON ({error}); pass the file written by `ripr check --json`",
            path.display()
        )
    })?;
    let _producer_schema_version = value
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "review-comments --check-output {} is invalid: missing producer schema_version; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    if value.get("tool").and_then(serde_json::Value::as_str) != Some("ripr") {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer tool must be ripr; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    for field in ["mode", "root", "base"] {
        if value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .is_none()
        {
            return Err(format!(
                "review-comments --check-output {} is invalid: producer envelope is missing string field {field}; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            ));
        }
    }
    if value.get("root").and_then(serde_json::Value::as_str)
        != Some(output::outcome::display_path(root).as_str())
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer root does not match requested root; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if value.get("base").and_then(serde_json::Value::as_str) != Some(base) {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer base does not match requested base; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if !value
        .get("summary")
        .is_some_and(serde_json::Value::is_object)
        || !value
            .get("findings")
            .is_some_and(serde_json::Value::is_array)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer envelope requires summary and findings; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    // #9010: a findings-bounded check document is a bounded subset, never a complete
    // outcome; present non-`true` (including malformed) fails closed. Runs
    // before the outcome checks so a bounded document keeps its own repair
    // route even when its outcome is absent — a bounded envelope also
    // carries an explicit non-consumable record, exactly as in the gate
    // ordering (#11161).
    if crate::output::gate::discloses_limited_findings_bound(&value)
        || crate::output::gate::discloses_bounded_analysis_document(&value)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: findings-bounded check document (document_complete is not true or run_limitations names limited_findings_bound); re-run with RIPR_CHECK_FINDINGS_BYTES=0",
            path.display()
        ));
    }
    let Some(envelope) = value.get("analysis_outcome") else {
        // #11161: a producer refusal envelope carries no `analysis_outcome`
        // at all — nothing was analyzed — so name the refusal (its run
        // status, the producer's own message, and the next step) instead of
        // the generic missing-outcome error. A consumable envelope without
        // an outcome keeps the generic error below.
        if let Some(refusal) = crate::output::gate::producer_refusal(&value) {
            return Err(review_comments_refusal_error(path, &refusal));
        }
        return Err(format!(
            "review-comments --check-output {} is invalid: missing analysis_outcome; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    };
    if envelope.is_null() {
        return Err(format!(
            "review-comments --check-output {} is invalid: analysis_outcome is null; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    let declared_complete = envelope
        .get("analysis_complete")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            format!(
                "review-comments --check-output {} is invalid: analysis_complete is missing or not boolean; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    let outcome = envelope.get("outcome").cloned().ok_or_else(|| {
        format!(
            "review-comments --check-output {} is invalid: analysis_outcome.outcome is missing; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        )
    })?;
    let outcome: crate::analysis_outcome::AnalysisOutcome =
        serde_json::from_value(outcome).map_err(|error| {
            format!(
                "review-comments --check-output {} is invalid: typed outcome failed validation: {error}; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
                path.display()
            )
        })?;
    let expected_input_identity = format!(
        "sha256:{}",
        Sha256::digest(diff_text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    if outcome.identity.input_identity.as_deref() != Some(expected_input_identity.as_str()) {
        return Err(format!(
            "review-comments --check-output {} is invalid: producer input identity does not match the requested diff; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if outcome
        .identity
        .base_revision
        .as_deref()
        .is_some_and(|revision| revision != base)
    {
        return Err(format!(
            "review-comments --check-output {} is invalid: typed outcome base revision does not match requested base; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    if declared_complete != outcome.kind.is_complete() {
        return Err(format!(
            "review-comments --check-output {} is invalid: analysis_complete does not match typed outcome kind; rerun `ripr check --json` for the same root, base and diff, then pass its output to `--check-output`",
            path.display()
        ));
    }
    Ok(Some(outcome))
}

/// Findings a validated `ripr check --json` document marks suppressed (#13895).
fn load_check_output_findings(
    path: &Path,
) -> Result<
    (
        Vec<output::review_comments::CheckOutputSuppressedFinding>,
        Vec<output::review_comments::CheckOutputOpenFinding>,
    ),
    String,
> {
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|error| {
        format!(
            "review-comments --check-output {} {}",
            path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let document: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "review-comments --check-output {} is not valid JSON ({error}); pass the file written by `ripr check --json`",
            path.display()
        )
    })?;
    Ok((
        output::review_comments::check_output_suppressed_findings(&document),
        output::review_comments::check_output_open_findings(&document),
    ))
}

/// Records on the receipt what the working-tree comparison found (#19023) and
/// returns the warning for stderr and the guidance document. A `--head` that
/// never resolved to a commit id has no commit to compare with, so nothing
/// showed that the files read are that revision: it is recorded as not
/// verified like any other comparison without an answer (#19107).
fn disclose_worktree_head_state(
    receipt: &mut ReviewCommentsReceiptRun,
    state: analysis::WorktreeCommitMatch,
) -> Option<String> {
    match state {
        analysis::WorktreeCommitMatch::Matches => {
            receipt.worktree_matches_head();
            None
        }
        analysis::WorktreeCommitMatch::Differs => {
            receipt.worktree_differs_from_head();
            Some(format!(
                "{}: tracked files in the working tree differ from --head ({}). The diff is the \
                 committed range, but the evidence was read from the working tree, so this \
                 guidance does not describe that commit. Next step: {}",
                output::review_comments_receipt::WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
                receipt.head_sha,
                receipt.worktree_head_repair_route()
            ))
        }
        analysis::WorktreeCommitMatch::UntrackedEvidence { files, total } => {
            let mut named = files
                .iter()
                // One stderr line and one receipt sentence: a line break in a
                // file name must not start a line that reads as ripr output.
                .map(|file| {
                    let shown = output::path::human_path(Path::new(file));
                    format!("`{}`", crate::terminal_text::single_line(&shown))
                })
                .collect::<Vec<_>>()
                .join(", ");
            if total > files.len() {
                named.push_str(&format!(" and {} more", total - files.len()));
            }
            receipt.worktree_has_untracked_evidence(&named);
            Some(format!(
                "{}: the working tree holds untracked files that --head ({}) does not: {named}. \
                 The diff is the committed range, but the evidence was read from the working \
                 tree, untracked files included, so this guidance does not describe that \
                 commit. Next step: {}",
                output::review_comments_receipt::WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
                receipt.head_sha,
                receipt.untracked_evidence_repair_route(&named)
            ))
        }
        analysis::WorktreeCommitMatch::Unverified(reason) => {
            receipt.worktree_head_unverified(&reason);
            Some(format!(
                "{}: the working tree could not be compared with --head ({}): {reason}. The \
                 evidence was read from the working tree, so this guidance is not shown to \
                 describe that commit. Next step: {}",
                output::review_comments_receipt::WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY,
                receipt.head_sha,
                receipt.worktree_head_repair_route()
            ))
        }
    }
}

pub(in crate::cli) fn review_comments(args: &[String]) -> Result<(), String> {
    // review-comments takes no `--diff`, so the missing-git message must not
    // name it (#15257).
    review_comments_with_diff_loader(args, load_review_comments_diff)
        .map_err(|error| crate::git::without_saved_diff_route(&error))
}

fn review_comments_with_diff_loader(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
) -> Result<(), String> {
    review_comments_with_diff_loader_at(args, load_diff, Instant::now)
}

fn review_comments_with_diff_loader_at(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
) -> Result<(), String> {
    review_comments_with_admission(
        args,
        load_diff,
        now,
        GuidancePayloadCeiling::from_env,
        agent_brief_owner_attribution_for_lines,
    )
}

#[cfg(test)]
fn review_comments_with_diff_loader_at_with_ceiling(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
    ceiling: GuidancePayloadCeiling,
) -> Result<(), String> {
    review_comments_with_admission(
        args,
        load_diff,
        now,
        || Ok(ceiling),
        agent_brief_owner_attribution_for_lines,
    )
}

fn review_comments_with_admission(
    args: &[String],
    load_diff: impl Fn(&Path, &str, &str) -> Result<String, crate::core_error::CoreError>,
    now: impl Fn() -> Instant + Send + Sync + 'static,
    load_ceiling: impl FnOnce() -> Result<GuidancePayloadCeiling, String>,
    attribute_owners: impl FnOnce(&Path, &[AgentBriefLine]) -> AgentBriefOwnerAttribution,
) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_review_comments_help();
        return Ok(());
    }
    // Help must stay available even when an operator needs it to repair a
    // malformed runtime limit. Real dispatches still validate both values.
    let ceiling = load_ceiling()?;

    let options = parse_review_comments_options(args)?;
    if !options.root.is_dir() {
        return Err(format!(
            "review-comments root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            options.root.display()
        ));
    }

    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let config = load_for_root(&options.root)?;
    let mut input = CheckInput {
        root: options.root.clone(),
        ..CheckInput::default()
    };
    apply_to_check_input(&mut input, &config, CheckInputExplicit::default());
    let receipt_path = ReviewCommentsReceiptRun::path_for_output(&options.out);
    let markdown_path = review_comments_markdown_path(&options.out);
    let artifacts = vec![
        output::outcome::display_path(&options.out),
        output::outcome::display_path(&markdown_path),
    ];
    let now: analysis::cancellation::AnalysisClock = std::sync::Arc::new(now);
    let started = now();
    let cancellation = analysis::cancellation::AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(options.timeout_ms),
        std::sync::Arc::clone(&now),
    );
    // #4363 review: the receipt's revision probes must respect this run's
    // `--timeout-ms` budget, not a fixed one-minute ceiling per probe — the
    // run's own deadline is only enforced after construction. The constructor
    // runs both probes itself and re-derives the remaining budget between
    // them on its own clock, so no pre-construction subtraction is needed
    // here: a fresh observation would break the run's single clock-observation
    // contract in the source-failure flow
    // (`review_comments_source_error_wins_over_later_clock_expiry`), and
    // `started` is observed immediately before admission, making the run's
    // full budget the remaining budget at this point.
    let revision_budget = Some(Duration::from_millis(options.timeout_ms));
    // #21186: Git reads a name that is both a tag and a branch as the tag. The
    // names are looked at before the receipt pins their commits (#18667).
    let ambiguous_name_warnings = [("--base", &options.base), ("--head", &options.head)]
        .into_iter()
        .filter(|_| options.gap_ledger.is_none())
        .filter_map(|(flag, revision)| {
            crate::app::ambiguous_revision::ambiguous_name_warning(
                &input.root,
                flag,
                revision,
                Duration::from_millis(options.timeout_ms),
            )
        })
        .collect::<Vec<_>>();
    let mut receipt = ReviewCommentsReceiptRun::new(
        &input.root,
        &options.base,
        &options.head,
        options.timeout_ms,
        &artifacts,
        revision_budget,
    );
    // #18667: `--base` and `--head` were read once, by the receipt. Every
    // later stage uses these commits, never the revision names again.
    let (pinned_base, pinned_head) = receipt.pinned_range(&options.base, &options.head);
    let causal_subject = receipt.causal_subject().cloned();
    receipt.write_atomic(&receipt_path)?;
    receipt.phase("input_validation", "configuration");
    receipt.write_atomic(&receipt_path)?;

    if let Some(gap_ledger) = &options.gap_ledger {
        if options.suppression_policy.is_some() {
            // The gap-ledger route renders ledger records, whose policy state
            // is already recorded in the ledger. Ignoring the flag would let
            // a caller believe a policy was applied.
            return Err("review-comments --suppression-policy applies to the base/head seam route, not --gap-ledger (ledger records carry their own policy_state); drop one of the two flags".to_string());
        }
        if options.check_output.is_some() {
            return Err(
                "review-comments accepts at most one of --gap-ledger or --check-output".to_string(),
            );
        }
        let gap_ledger_text = crate::bounded_input::read_regular_artifact_text(gap_ledger)
            .map_err(|err| {
                record_review_comments_error(
                    &mut receipt,
                    &receipt_path,
                    "configuration",
                    format!(
                        "review-comments --gap-ledger {} {}",
                        output::pr_inline_comment_publish_plan::display_path(gap_ledger),
                        crate::bounded_input::unreadable_input_phrase(
                            &err,
                            "pass the file written by `ripr reports gap-ledger`"
                        )
                    ),
                )
            })?;
        // The ledger's own outcome travels with its records (#17926); the
        // records parser has already refused text that is not JSON.
        let ledger_outcome = serde_json::from_str::<serde_json::Value>(&gap_ledger_text)
            .ok()
            .and_then(|ledger| output::review_comments::gap_ledger_analysis_outcome(&ledger));
        let records = output::gap_decision_ledger::parse_gap_records_json(&gap_ledger_text)
            .map_err(|err| {
                record_review_comments_error(
                    &mut receipt,
                    &receipt_path,
                    "configuration",
                    format!(
                        "review-comments --gap-ledger {} is invalid: {err}",
                        output::pr_inline_comment_publish_plan::display_path(gap_ledger)
                    ),
                )
            })?;
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "configuration",
        )?;
        receipt.phase("configuration", "static_rendering");
        receipt.write_atomic(&receipt_path)?;
        // CLI input paths resolve from the invocation directory. Persist a
        // checkout-relative locator only after binding both paths there.
        let bind = std::path::absolute(&input.root)
            .and_then(|root| std::path::absolute(gap_ledger).map(|ledger| (root, ledger)));
        let (workspace, ledger) = bind.map_err(|error| {
            record_review_comments_error(
                &mut receipt,
                &receipt_path,
                "static_rendering",
                error.to_string(),
            )
        })?;
        let render_root = if input.root == Path::new(".") {
            input.root.as_path()
        } else {
            &workspace
        };
        // Keep an existing locator spelling when replay from the checkout
        // already names the producer input (including absolute locators).
        let ledger_path = if workspace.join(gap_ledger) == ledger {
            gap_ledger.as_path()
        } else {
            ledger.as_path()
        };
        let gap_ledger_path = output::pr_inline_comment_publish_plan::display_path(ledger_path);
        let render_context = output::review_comments::ReviewCommentsRenderContext {
            root: render_root,
            base: &options.base,
            head: &options.head,
            mode: &input.mode,
            config: &config,
            suppression: None,
            check_findings: &[],
        };
        let rendered_json =
            output::review_comments::render_gap_record_review_comments_json_for_subject(
                &render_context,
                &gap_ledger_path,
                &records,
                ledger_outcome.as_ref(),
                causal_subject.as_ref(),
            )
            .map_err(|error| {
                record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
            })?;
        // The Markdown is drawn from the document just rendered, so both
        // files carry the same canonical-delta binding.
        let rendered_md = output::review_comments::render_review_comments_markdown_from_json(
            &render_context,
            &rendered_json,
            false,
        );
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "static_rendering",
        )?;
        receipt.phase("static_rendering", "artifact_io");
        receipt.write_atomic(&receipt_path)?;
        let rendered_json = attach_to_json(&rendered_json, &receipt)?;
        write_text_file(&options.out, &rendered_json).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "artifact_io", error)
        })?;
        write_text_file(&markdown_path, &rendered_md).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "artifact_io", error)
        })?;
        enforce_review_comments_deadline(
            &mut receipt,
            &receipt_path,
            started,
            now(),
            options.timeout_ms,
            "artifact_io",
        )?;
        receipt.complete(&artifacts);
        let rendered_json = attach_to_json(&rendered_json, &receipt)?;
        write_text_file(&options.out, &rendered_json)?;
        receipt.write_atomic(&receipt_path)?;
        println!("Wrote {}", output::path::human_path(&options.out));
        println!("Wrote {}", output::path::human_path(&markdown_path));
        return Ok(());
    }

    if let Some(error) = early_producer_refusal_error(options.check_output.as_deref()) {
        return Err(record_review_comments_error(
            &mut receipt,
            &receipt_path,
            "configuration",
            error,
        ));
    }
    // #13895: an explicit policy fails closed (missing or malformed is an
    // error), exactly like `ripr check --suppression-policy`. The default
    // `.ripr/suppressions.toml` stays opt-in (#7998); disclose it the way
    // `ripr check` does instead of applying it silently.
    let suppression_policy = match &options.suppression_policy {
        Some(policy) => {
            let resolved = if policy.is_absolute() {
                policy.clone()
            } else {
                input.root.join(policy)
            };
            let entries = output::suppressions::load_check_suppression_policy(&resolved).map_err(
                |error| {
                    record_review_comments_error(
                        &mut receipt,
                        &receipt_path,
                        "configuration",
                        error,
                    )
                },
            )?;
            Some((policy.display().to_string(), entries))
        }
        None => {
            if input
                .root
                .join(output::suppressions::SUPPRESSIONS_PATH)
                .is_file()
            {
                eprintln!(
                    "ripr: detected .ripr/suppressions.toml under the analyzed root; it was not applied to this review-comments run. Rerun with --suppression-policy .ripr/suppressions.toml to apply it."
                );
            }
            None
        }
    };
    receipt.phase("configuration", "diff_discovery");
    receipt.write_atomic(&receipt_path)?;
    let diff_text = analysis::cancellation::with_token(&cancellation, || {
        load_diff(&input.root, &pinned_base, &pinned_head)
    })
    .map_err(|error| {
        if error.is_git_invocation_timeout()
            || cancellation.observed_abort()
                == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            record_review_comments_timeout(&mut receipt, &receipt_path, "diff_discovery")
        } else {
            // The loader read the pinned commits, but the person typed these
            // names, so the message must use them (#18667).
            let message = error
                .to_string()
                .replace(&pinned_base, &options.base)
                .replace(&pinned_head, &options.head);
            if message.starts_with(REVIEW_GUIDANCE_OVERSIZED_PREFIX) {
                record_review_comments_oversized(
                    &mut receipt,
                    &receipt_path,
                    "diff_discovery",
                    message,
                )
            } else {
                record_review_comments_error(&mut receipt, &receipt_path, "diff_discovery", message)
            }
        }
    })?;
    for warning in &ambiguous_name_warnings {
        eprintln!("ripr: warning: {warning}");
    }
    // #19023: the diff is the committed range, but owners, tests and evidence
    // are read from the files on disk. When those are not the head commit the
    // run goes on, and every surface says the guidance is not bound to it.
    // #19107: the comparison waits no longer than what is left of this run's
    // `--timeout-ms`. With nothing left it does not answer, which reads as
    // not verified, never as a match.
    let worktree_head_state = analysis::worktree_tracked_content_matches_commit(
        &input.root,
        &receipt.head_sha,
        cancellation.remaining_budget(),
        config.languages().enabled(),
    );
    let worktree_head_warning = disclose_worktree_head_state(&mut receipt, worktree_head_state);
    if let Some(warning) = &worktree_head_warning {
        eprintln!("ripr: warning: {warning}");
    }
    // #21182: a root inside a Cargo project (`repo/src`, `repo/docs`, or a
    // run from there) reads that project's changed Rust files as loose files
    // no package owns, or does not see them at all, so a gate over the
    // guidance would read `pass` for a change that blocks from the project
    // root. The project's own diff decides, and a diff that cannot be read
    // refuses the run too.
    let root_refusal = analysis::cancellation::with_token(&cancellation, || {
        root_inside_changed_project_refusal(&input.root, |project| {
            load_diff(project, &options.base, &options.head).map_err(|error| error.to_string())
        })
    });
    if let Some(refusal) = root_refusal {
        return Err(record_review_comments_error(
            &mut receipt,
            &receipt_path,
            "diff_discovery",
            refusal,
        ));
    }
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "diff_discovery",
    )?;
    receipt.phase("diff_discovery", "language_facts");
    receipt.write_atomic(&receipt_path)?;
    // The annotation working set contains added lines only. A removal or a
    // pure rename still needs a language disclosure in the human report.
    let parsed = analysis::parse_unified_diff_with_metadata(&diff_text);
    let exclusions = crate::app::review_config_scope::diff_scoped_review_exclusions(
        &input.root,
        &config,
        &parsed,
        &options.base,
        &options.head,
        true,
        None,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "diff_discovery", error)
    })?;
    let config_scope = exclusions.scope;
    let judgment_excluded = exclusions.judgment_excluded_paths;
    let changed_lines = agent_brief_lines_from_diff(&input.root, &diff_text)
        .into_iter()
        .filter(|line| {
            !crate::app::review_config_scope::path_excluded_from_review_judgment(
                &line.file,
                &judgment_excluded,
            )
        })
        .collect::<Vec<_>>();
    // Admit before either owner attribution or canonical inventory builds
    // an index. Changed paths can include generated/excluded files the
    // canonical corpus skips, so count their union without dropping owners.
    let judged_diff_path = |path: &std::path::Path| {
        !crate::app::review_config_scope::path_excluded_from_review_judgment(
            path,
            &judgment_excluded,
        )
    };
    let python_changed = parsed
        .changed_files
        .iter()
        .map(|file| &file.path)
        .filter(|path| judged_diff_path(path))
        .chain(
            parsed
                .deleted_paths
                .iter()
                .filter(|path| judged_diff_path(path)),
        )
        .chain(
            parsed
                .pure_rename_paths
                .iter()
                .filter(|path| judged_diff_path(path)),
        )
        .chain(
            parsed
                .copy_destination_paths
                .iter()
                .filter(|path| judged_diff_path(path)),
        )
        .chain(
            parsed
                .binary_paths
                .iter()
                .filter(|path| judged_diff_path(path)),
        )
        .any(|path| analysis::language::route(path) == Some(LanguageId::Python));
    let artifact_roots = analysis::ripr_artifact_roots(
        &input.root,
        &analysis::seam_cache::cache_base_dir(&input.root),
        config.perl().cache_dir(),
    );
    let excluded_languages = analysis::unsupported_diff_outcomes(
        parsed.changed_files.iter().filter(|file| {
            !parsed.pure_rename_paths.contains(&file.path)
                && !analysis::is_ripr_artifact_path_under(&file.path, &artifact_roots)
                && !crate::app::review_config_scope::path_excluded_from_review_judgment(
                    &file.path,
                    &judgment_excluded,
                )
        }),
        "diff_scoped_changed_files",
    )
    .map(|(child, files)| {
        let row = ripr_contract::analysis::language_outcome::LanguageCompletenessRow::from_outcome(
            child.mode, &child,
        );
        (row, files)
    })
    .collect();
    // #20561: changed-line seams are read against this diff, so a moved
    // threshold names the value `ripr check` names for it.
    let changed_line_reading = analysis::ChangedLineReading::new(
        &input.root,
        &parsed.changed_files,
        config.analysis().test_harnesses(),
    );
    let owner_files = changed_lines
        .iter()
        .map(|line| line.file.clone())
        // Test-edit disclosure also reads removed-only Rust paths. Admit
        // those inputs without adding them to current placement/selection.
        .chain(parsed.changed_files.into_iter().filter_map(|file| {
            (file
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
                && (!file.added_lines.is_empty() || !file.removed_lines.is_empty())
                && !crate::app::review_config_scope::path_excluded_from_review_judgment(
                    &file.path,
                    &judgment_excluded,
                ))
            .then_some(file.path)
        }))
        .collect::<Vec<_>>();
    receipt.step("corpus_admission");
    receipt.write_atomic(&receipt_path)?;
    let corpus_payload = analysis::cancellation::with_token(&cancellation, || {
        analysis::analyzable_corpus_payload_size(&input.root, &config, &owner_files)
    })
    .map_err(|error| {
        if cancellation.observed_abort()
            == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            record_review_comments_timeout(&mut receipt, &receipt_path, "language_facts")
        } else {
            record_review_comments_failure(
                &mut receipt,
                &receipt_path,
                "language_facts",
                error.category,
                error.detail,
            )
        }
    })?;
    let payload_bytes = corpus_payload
        .total_bytes
        .saturating_add(diff_text.len() as u64);
    if let Err(error) = ceiling.enforce(corpus_payload, payload_bytes) {
        return Err(record_review_comments_oversized(
            &mut receipt,
            &receipt_path,
            "language_facts",
            error,
        ));
    }
    receipt.step("test_change_detection");
    receipt.write_atomic(&receipt_path)?;
    let changed_tests = analysis::cancellation::with_token(&cancellation, || {
        analysis::diff_test_changes(
            &input.root,
            &pinned_head,
            &diff_text,
            &config,
            ceiling
                .max_index_files
                .saturating_sub(corpus_payload.file_count),
            ceiling.max_payload_bytes.saturating_sub(payload_bytes),
        )
    });
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "language_facts",
    )?;
    // Owner attribution builds a Rust index over every changed file. Run it
    // under the same token as the other analysis phases so a large diff
    // cannot spend the budget here with no interior checkpoint to stop it
    // (#1604); an expiry inside it surfaces at the deadline check below.
    receipt.step("owner_attribution");
    receipt.write_atomic(&receipt_path)?;
    let AgentBriefOwnerAttribution {
        changed_owners,
        enclosing_owners,
        edited_function_headers,
    } = analysis::cancellation::with_token(&cancellation, || {
        attribute_owners(&input.root, &changed_lines)
    });
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "language_facts",
    )?;
    receipt.phase("language_facts", "canonical_analysis");
    receipt.write_atomic(&receipt_path)?;
    let working_set = AgentBriefResolvedWorkingSet::base(options.base.clone(), changed_lines)
        .with_changed_tests(changed_tests)
        .with_changed_owners(changed_owners)
        .with_enclosing_owners(enclosing_owners)
        .with_edited_function_headers(edited_function_headers);
    let changed_owner_names = working_set
        .changed_owners
        .iter()
        .map(|owner| owner.owner.clone())
        .collect::<Vec<_>>();
    let policy = AgentBriefPolicy::from_config(&config);
    let mut selection_builder = BoundedAgentBrief::new(
        &working_set,
        output::review_comments::DEFAULT_REVIEW_MAX_SUMMARY_ITEMS,
        policy,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
    })?
    .reading_changed_lines(changed_line_reading);
    let prepared_workspace_decision = resolve_review_guidance_prepared_workspace(
        options.check_output.as_deref(),
        &input.root,
        &options.base,
        &options.head,
        &config,
        None,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
    })?;
    let index_recompute_compatibility = took_index_recompute_compatibility_route(
        &prepared_workspace_decision,
        options.check_output.as_deref(),
    );
    let optional_prepared = match &prepared_workspace_decision {
        ReviewGuidancePreparedWorkspace::Reuse { prepared } => Some(*prepared),
        ReviewGuidancePreparedWorkspace::Recompute { .. } => None,
    };
    let scoped_inventory = analysis::cancellation::with_token(&cancellation, || {
        if let Some(prepared) = optional_prepared {
            analysis::inventory_diff_scoped_streamed_seams_with_optional_prepared(
                &input.root,
                &config,
                &working_set.files,
                &changed_owner_names,
                &mut selection_builder,
                Some(prepared),
            )
        } else {
            analysis::inventory_diff_scoped_streamed_seams_at_with_config(
                &input.root,
                &config,
                &working_set.files,
                &changed_owner_names,
                &mut selection_builder,
            )
        }
    })
    .map_err(|error| {
        if cancellation.observed_abort()
            == Some(analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            receipt.canonical_analysis_progress(selection_builder.observed_seams());
            record_review_comments_timeout(&mut receipt, &receipt_path, "canonical_analysis")
        } else {
            record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
        }
    })?;
    receipt.canonical_analysis_progress(selection_builder.observed_seams());
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "canonical_analysis",
    )?;
    // #13340: a failed seam-evidence warm leaves every streamed seam an opaque
    // stand-in; refuse rather than rank them as ordinary review seams.
    scoped_inventory
        .require_complete_evidence("review-comments")
        .map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "canonical_analysis", error)
        })?;
    receipt.phase("canonical_analysis", "route_construction");
    receipt.write_atomic(&receipt_path)?;
    let mut selection = selection_builder.selection().map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "route_construction", error)
    })?;
    selection.warnings.extend(worktree_head_warning);
    selection.warnings.extend(ambiguous_name_warnings);
    if !scoped_inventory.absent_changed_files.is_empty() {
        let listed = scoped_inventory
            .absent_changed_files
            .iter()
            .map(|path| path.display().to_string().replace('\\', "/"))
            .collect::<Vec<_>>()
            .join(", ");
        selection.warnings.push(format!(
            "changed_file_absent_from_worktree: {listed} is absent from the working tree (sparse checkout or local delete); check out the file, or disable sparse checkout for it"
        ));
    }
    if scoped_inventory.unevaluated_seams > 0 {
        // The cap count covers only evaluated seams, so it is a floor.
        for warning in &mut selection.warnings {
            if warning.ends_with("omitted by the brief cap") {
                *warning = format!("at least {warning}");
            }
        }
        let skipped = scoped_inventory.unevaluated_seams;
        let (noun, verb) = if skipped == 1 {
            ("seam", "was")
        } else {
            ("seams", "were")
        };
        selection.warnings.push(format!(
            "{skipped} scoped {noun} outside changed lines and changed owner functions {verb} \
             not evaluated: seams on changed lines and in changed owners already filled all {} \
             review slots",
            output::review_comments::DEFAULT_REVIEW_MAX_SUMMARY_ITEMS
        ));
    }
    let budget_stopped_seams = selection_builder.second_stage_stopped();
    if let Some(pending) = budget_stopped_seams {
        // #12940: the related-test and same-file stage ran out of its share of
        // the budget. The selection holds only changed-line and changed-owner
        // seams (the first-stage selection).
        receipt.guidance_budget_partial(pending);
        selection.warnings.push(format!(
            "review_guidance_budget_partial: the review budget ran out before {pending} \
             related-test and same-file seams were evaluated; only seams on changed lines and \
             in changed owner functions are listed, so this is not an all-clear for the rest. \
             Next step: {}",
            receipt.timeout_repair_route("canonical_analysis")
        ));
    }
    // #6832 disclosure: the base/head review-comments path is seam-scoped.
    // Preview-language findings are not seams, so they are never projected as
    // comments here; without this warning an empty report is indistinguishable
    // from "no findings". Name the working gap-ledger route so the exclusion
    // is actionable. The `--gap-ledger` route itself renders those records and
    // returns above, so it never carries this warning.
    let preview_language_files = preview_language_changed_files(&working_set, &config);
    if !preview_language_files.is_empty() {
        let listed = preview_language_files
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>();
        let extra = preview_language_files.len().saturating_sub(listed.len());
        selection.warnings.push(format!(
            "{}: the base/head review-comments path is \
             seam-scoped (Rust); findings for the changed preview-language files ({}{}) are not \
             projected as comments here, so zero comments does not mean no findings for them. \
             Run `ripr check --base <base-ref> --json` at the head checkout for preview-language \
             evidence, then `ripr reports gap-ledger --check-output <check-output.json> --root .` \
             and rerun review-comments with `--gap-ledger` to render preview-language repair cards.",
            crate::output::review_comments::digest::PREVIEW_NOT_PROJECTED,
            listed.join(", "),
            if extra > 0 {
                format!(", and {extra} more")
            } else {
                String::new()
            }
        ));
    }
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "route_construction",
    )?;
    receipt.phase("route_construction", "static_rendering");
    receipt.write_atomic(&receipt_path)?;
    let mut analysis_scope =
        output::review_comments::ReviewCommentsAnalysisScope::limited_diff_scope(
            &working_set,
            &scoped_inventory,
        );
    analysis_scope.budget_stopped_seams = budget_stopped_seams.unwrap_or(0);
    analysis_scope.excluded_languages = excluded_languages;
    analysis_scope.config_scope = config_scope;
    let analysis_outcome = load_review_comments_analysis_outcome(
        options.check_output.as_deref(),
        &input.root,
        &options.base,
        &diff_text,
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
    })?;
    // The `--check-output` document was validated above as a consumable
    // producer envelope; honor the suppressions its run recorded. With an
    // explicit policy as well, the union applies.
    let (check_output_suppressed, check_findings) = match options.check_output.as_deref() {
        Some(path) => load_check_output_findings(path).map_err(|error| {
            record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
        })?,
        None => (Vec::new(), Vec::new()),
    };
    // Uniqueness of a finding id is judged over every seam the streamed
    // inventory observed, never over the capped selection (#13895).
    let shared_ids = selection_builder.shared_named_ids();
    let suppression = match suppression_policy {
        Some((path, entries)) => Some(output::review_comments::ReviewCommentsSuppression::new(
            Some(path),
            entries,
            check_output_suppressed,
        )),
        None if !check_output_suppressed.is_empty() => {
            Some(output::review_comments::ReviewCommentsSuppression::new(
                None,
                Vec::new(),
                check_output_suppressed,
            ))
        }
        None => None,
    }
    .map(|suppression| suppression.with_inventory_shared_ids(shared_ids));
    let render_context = output::review_comments::ReviewCommentsRenderContext {
        root: &input.root,
        base: &options.base,
        head: &options.head,
        mode: &input.mode,
        config: &config,
        suppression: suppression.as_ref(),
        check_findings: &check_findings,
    };
    let rendered_json = output::review_comments::render_review_comments_json_for_subject(
        &render_context,
        &working_set,
        &selection,
        &analysis_scope,
        analysis_outcome.as_ref(),
        causal_subject.as_ref(),
    )
    .map_err(|error| {
        record_review_comments_error(&mut receipt, &receipt_path, "static_rendering", error)
    })?;
    let rendered_md = output::review_comments::render_review_comments_markdown_from_json(
        &render_context,
        &rendered_json,
        python_changed,
    );
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "static_rendering",
    )?;
    receipt.phase("static_rendering", "artifact_io");
    receipt.write_atomic(&receipt_path)?;
    let rendered_json = attach_to_json(&rendered_json, &receipt)?;
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&markdown_path, &rendered_md)?;
    enforce_review_comments_deadline(
        &mut receipt,
        &receipt_path,
        started,
        now(),
        options.timeout_ms,
        "artifact_io",
    )?;
    if should_record_index_recompute_compatibility(index_recompute_compatibility, &scoped_inventory)
        && let ReviewGuidancePreparedWorkspace::Recompute { reason } = &prepared_workspace_decision
    {
        receipt.index_recompute_compatibility(reason);
    }
    receipt.complete(&artifacts);
    let rendered_json = attach_to_json(&rendered_json, &receipt)?;
    write_text_file(&options.out, &rendered_json)?;
    receipt.write_atomic(&receipt_path)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&markdown_path));
    Ok(())
}

/// Changed working-set files that belong to an ENABLED preview language
/// (Python, TypeScript/JavaScript), displayed with forward slashes.
///
/// The base/head review-comments path is seam-scoped: findings for
/// preview-language files are never projected as comments, because preview
/// findings are not seams (#6832). The caller discloses this exclusion so an
/// empty report is distinguishable from "no findings"; a file of a DISABLED
/// preview language is not listed (the run never claimed that language).
fn preview_language_changed_files(
    working_set: &AgentBriefResolvedWorkingSet,
    config: &RiprConfig,
) -> Vec<String> {
    let enabled = config.languages().enabled();
    let python_enabled = enabled.contains(&LanguageId::Python);
    let typescript_enabled =
        enabled.contains(&LanguageId::TypeScript) || enabled.contains(&LanguageId::JavaScript);
    if !python_enabled && !typescript_enabled {
        return Vec::new();
    }
    working_set
        .files
        .iter()
        .filter(|file| {
            let ext = file.extension().and_then(|ext| ext.to_str());
            let is_python = ext == Some("py");
            let is_typescript = matches!(
                ext,
                Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts")
            );
            (is_python && python_enabled) || (is_typescript && typescript_enabled)
        })
        .map(|path| path.display().to_string().replace('\\', "/"))
        .collect()
}

/// Changed or deleted Rust paths of a diff, relative to the root the diff
/// was loaded for. A deleted path counts only while its directory still
/// exists: a wholly removed crate takes its manifest with it, and reading
/// its files as another package's would refuse a legitimate root.
fn changed_rust_paths(root: &Path, diff_text: &str) -> Vec<PathBuf> {
    let parsed = analysis::parse_unified_diff_with_metadata(diff_text);
    let is_rust = |path: &PathBuf| path.extension().is_some_and(|extension| extension == "rs");
    let deleted = parsed
        .deleted_paths
        .into_iter()
        .filter(|path| root.join(path).parent().is_some_and(Path::is_dir));
    parsed
        .changed_files
        .into_iter()
        .map(|file| file.path)
        .chain(deleted)
        .filter(is_rust)
        .collect()
}

/// Manifests that make a directory a project root of its own. A root that
/// holds one is the scope its caller chose (a Python or TypeScript project
/// inside a Rust repository), not a stray directory of the Cargo project.
const OWN_PROJECT_MANIFESTS: [&str; 11] = [
    "ripr.toml",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "pytest.ini",
    "package.json",
    "tsconfig.json",
    "pnpm-workspace.yaml",
    "nx.json",
    "deno.json",
    "deno.jsonc",
];

/// The refusal for a root that sits inside the Cargo project owning the
/// change's Rust files (#21182), or `None` when the root reads them all.
///
/// The rule applies when the root holds no `Cargo.toml` and a directory above
/// it, up to the Git top level, does (the enclosing project). That project's
/// own diff is read, and the root is refused when it changes a Rust file the
/// root does not read as package code: a file outside the root (`--root
/// docs`, `--root tests`), or a file under it that no manifest at or below
/// the root owns (`--root src`). A root with another project manifest of its
/// own is refused only for the second kind: Rust changed outside a Python
/// project is not its concern, but a `ripr.toml` written into `src` does not
/// make the loose reading of `src/lib.rs` sound.
/// A project diff that cannot be read refuses the run with its own error.
///
/// A root that holds packages below it (`--root crates`) keeps working while
/// every changed Rust file of the project belongs to one of those packages.
fn root_inside_changed_project_refusal(
    root: &Path,
    load_project_diff: impl FnOnce(&Path) -> Result<String, String>,
) -> Option<String> {
    let project = crate::analysis::enclosing_cargo_package_above(root)?;
    let own_project = OWN_PROJECT_MANIFESTS
        .iter()
        .any(|manifest| root.join(manifest).is_file());
    let root_abs = std::fs::canonicalize(root).ok()?;
    let project_diff = match load_project_diff(&project) {
        Ok(diff) => diff,
        Err(error) => return Some(error),
    };
    let read_as_package_code = |file: &Path| {
        file.starts_with(&root_abs)
            && file.parent().is_some_and(|dir| {
                crate::analysis::owning_manifest_dir(dir, &project).starts_with(&root_abs)
            })
    };
    let unread = changed_rust_paths(&project, &project_diff)
        .into_iter()
        .find(|path| {
            let file = project.join(path);
            !read_as_package_code(&file) && (!own_project || file.starts_with(&root_abs))
        })?;
    let project_text = crate::output::path::human_path(&project);
    Some(format!(
        "review-comments root {} holds no Cargo.toml and sits inside the Cargo project at {project_text}, where this change touches the Rust file {}; from this root that file is not read as a package's code, so the gate would not see it: re-run with `--root {}`, or from that directory",
        crate::output::path::human_path(root),
        crate::output::path::human_path(&unread),
        crate::agent::loop_commands::shell_arg(&project_text),
    ))
}

fn parse_review_comments_options(args: &[String]) -> Result<ReviewCommentsOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut gap_ledger = None;
    let mut check_output = None;
    let mut suppression_policy = None;
    let mut out = None;
    let mut timeout_ms = DEFAULT_REVIEW_COMMENTS_TIMEOUT_MS;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "review-comments",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            // #21654: the range, the inputs and the output are named once; a
            // repeat with a different value is refused, not last-wins.
            "--base" => {
                i += 1;
                let value = expect_value(args, i, "--base")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--base",
                        "review-comments --base requires a non-empty revision",
                    ));
                }
                reconcile_value(base.as_deref(), "--base", value, "review-comments")?;
                base = Some(value.to_string());
            }
            "--head" => {
                i += 1;
                let value = expect_value(args, i, "--head")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--head",
                        "review-comments --head requires a non-empty revision",
                    ));
                }
                reconcile_value(head.as_deref(), "--head", value, "review-comments")?;
                head = Some(value.to_string());
            }
            "--gap-ledger" => {
                i += 1;
                let value = expect_value(args, i, "--gap-ledger")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-ledger",
                        "review-comments --gap-ledger requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                set_single_path_value(
                    &mut gap_ledger,
                    PathBuf::from(value),
                    "--gap-ledger",
                    "review-comments",
                )?;
            }
            "--check-output" => {
                i += 1;
                let value = expect_value(args, i, "--check-output")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--check-output",
                        "review-comments --check-output requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                set_single_path_value(
                    &mut check_output,
                    PathBuf::from(value),
                    "--check-output",
                    "review-comments",
                )?;
            }
            "--suppression-policy" => {
                i += 1;
                let value = expect_value(args, i, "--suppression-policy")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--suppression-policy",
                        "review-comments --suppression-policy requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                set_single_path_value(
                    &mut suppression_policy,
                    PathBuf::from(value),
                    "--suppression-policy",
                    "review-comments",
                )?;
            }
            "--out" => {
                i += 1;
                let value = expect_value(args, i, "--out")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--out",
                        "review-comments --out requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)",
                    ));
                }
                set_single_path_value(&mut out, PathBuf::from(value), "--out", "review-comments")?;
            }
            "--timeout-ms" => {
                i += 1;
                timeout_ms =
                    parse_positive_u64(expect_value(args, i, "--timeout-ms")?, "--timeout-ms")?;
            }
            other => return Err(unknown_argument("review-comments", other)),
        }
        i += 1;
    }

    // #15378: the default guidance lands under --root, where the gate,
    // `reports ci-summary --root` and the report hints read it.
    let out = out.unwrap_or_else(|| {
        crate::cli::parse::default_output_under_root(&root, "target/ripr/review/comments.json")
    });
    Ok(ReviewCommentsOptions {
        root,
        base: base.ok_or_else(|| crate::cli::usage_refusal::missing_required("--base", "review-comments requires --base <sha>; pass the pull request's base commit, for example `--base origin/main --head HEAD`"))?,
        head: head.ok_or_else(|| crate::cli::usage_refusal::missing_required("--head", "review-comments requires --head <sha>; pass the pull request's head commit, for example `--base origin/main --head HEAD`"))?,
        gap_ledger,
        check_output,
        suppression_policy,
        out,
        timeout_ms,
    })
}

/// Review-comments diff through the shared range authority (#4538): the base
/// and head are verified like `ripr check` verifies its base, and the range
/// uses the pinned diff presentation, so ambient `color.diff` or
/// `diff.submodule` config cannot empty or widen the changed-line set.
fn load_review_comments_diff(
    root: &Path,
    base: &str,
    head: &str,
) -> Result<String, crate::core_error::CoreError> {
    let max_git_stdout_bytes =
        GuidancePayloadCeiling::from_env().map_err(crate::core_error::CoreError::message)?;
    let max_git_stdout_bytes = usize::try_from(max_git_stdout_bytes.max_payload_bytes).map_err(
        |error| {
            crate::core_error::CoreError::message(format!(
                "{REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV}={} is too large for this platform: {error}",
                max_git_stdout_bytes.max_payload_bytes
            ))
        },
    )?;
    let base = analysis::resolve_effective_base(
        root,
        Some(base),
        analysis::cancellation::remaining_budget(),
    )?;
    analysis::load_diff_range_with_deadline_and_git_stdout_limit_core(
        root,
        &base,
        head,
        analysis::cancellation::remaining_budget(),
        Some(max_git_stdout_bytes),
    )
    .map_err(map_review_comments_git_diff_ingress_error)
}

fn map_review_comments_git_diff_ingress_error(
    error: crate::core_error::CoreError,
) -> crate::core_error::CoreError {
    let message = error.to_string();
    let ingress = message
        .strip_prefix("failed to run git diff: ")
        .unwrap_or(&message);
    if ingress.starts_with("git_output_limit_exceeded:") {
        return crate::core_error::CoreError::message(format!(
            "{REVIEW_GUIDANCE_OVERSIZED_PREFIX}: git diff stdout exceeds the review-guidance \
             byte ceiling ({env}={limit}); the guidance pass was not run to protect runner \
             memory. Repair route: raise the limit via {env}=<number> on a runner with enough \
             memory, or invoke review-comments on a smaller base/head range.",
            env = REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_ENV,
            limit = GuidancePayloadCeiling::from_env()
                .map(|ceiling| ceiling.max_payload_bytes.to_string())
                .unwrap_or_else(|_| REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES_DEFAULT.to_string()),
        ));
    }
    error
}

pub(super) fn review_comments_markdown_path(json_path: &Path) -> PathBuf {
    let mut path = json_path.to_path_buf();
    path.set_extension("md");
    path
}

#[cfg(test)]
#[path = "review_comments_tests.rs"]
mod tests;
