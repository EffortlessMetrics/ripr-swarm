//! `ripr plus` — binary-first RIPR+ repo receipt (composition-only).
//!
//! Ports `cargo xtask ripr-plus` into the `ripr` binary so downstream
//! consumers can compose an informational RIPR+ receipt without
//! compiling their own xtask.
//!
//! # Binary-first scope
//!
//! Unlike the xtask (which ran an expensive full-repo scan via subprocess for
//! its no-args and `--gap-ledger` paths), the binary-first `ripr plus` is
//! **artifact-composition-only**: it never runs an in-process full-repo
//! exposure scan inside a subcommand. It accepts one of two pre-computed
//! artifacts:
//!
//! 1. `--repo-exposure-summary <path>` — pure composition: reads a
//!    `repo-exposure-summary-json` artifact and composes the RIPR+ receipt
//!    from its `metrics`, `top_files`, and `reason_breakdown`.
//! 2. `--gap-ledger <path>` — composes a `repo-badge-json` from the gap
//!    decision ledger (cheap ledger-only composition, no repo scan) and then
//!    builds the receipt from the badge counts.
//!
//! When neither input is provided, the command prints a clear error telling
//! the user to supply one of the two artifacts. The xtask's third path
//! (no-args full-repo scan) is intentionally out of scope: that scan belongs
//! in `ripr check --format repo-exposure-summary-json`, not inside a
//! receipt-composition subcommand.
//!
//! Output: `target/ripr/reports/ripr-plus.{json,md}`. A run whose named
//! artifact cannot be read or composed first copies the receipt it would
//! replace to `target/ripr/reports/ripr-plus.last-good.{json,md}` when an
//! earlier run composed that receipt: any status other than `indeterminate`,
//! or `indeterminate` with cause `quality_evidence_incomplete`. An earlier
//! failed run's error receipt is never kept. Last-good Markdown is kept only
//! when it is the projection of that JSON and the JSON copy succeeded;
//! leftover `.md` from another run is then dropped. The copy describes an
//! earlier run and is never current evidence.

use crate::config::RiprConfig;
use crate::output;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::subcommand::invocation_repo_root_with_directory_hint;

const RIPR_PLUS_JSON: &str = "target/ripr/reports/ripr-plus.json";
const RIPR_PLUS_MD: &str = "target/ripr/reports/ripr-plus.md";
const RIPR_PLUS_LAST_GOOD_JSON: &str = "target/ripr/reports/ripr-plus.last-good.json";
const RIPR_PLUS_LAST_GOOD_MD: &str = "target/ripr/reports/ripr-plus.last-good.md";
/// The authority limit the error text attaches to a kept copy; help repeats
/// the same wording.
const LAST_GOOD_IS_STALE: &str =
    "it describes an earlier run, may be stale for the current HEAD, and is not current evidence.";
/// The same limit as a standalone sentence, for messages that name no copy
/// before it.
const LAST_GOOD_IS_STALE_SENTENCE: &str = "A kept copy describes an earlier run, may be stale for the current HEAD, and is not current evidence.";
/// The cause every composed receipt carries; `qualify_legacy_receipt` sets it.
const COMPOSED_RECEIPT_CAUSE: &str = "quality_evidence_incomplete";
const NO_COPY_KEPT_SENTENCE: &str =
    "Any last-good copy still on disk is from an earlier run and is not current evidence.";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RiprPlusOptions {
    pub(crate) repo_exposure_summary: Option<PathBuf>,
    pub(crate) gap_ledger: Option<PathBuf>,
    pub(crate) check: bool,
    /// Resolved repository root (#18180). The receipt is written under it and
    /// the git HEAD is read there; `None` uses the current directory. Input
    /// paths (`--gap-ledger`, `--repo-exposure-summary`) are read as typed.
    pub(crate) root: Option<PathBuf>,
}

/// Entry point for `ripr plus`. Composes a RIPR+ repo receipt from a
/// pre-computed `repo-exposure-summary-json` or `--gap-ledger` artifact and
/// writes `ripr-plus.{json,md}`. Never runs an in-process full-repo scan.
/// Argv parsing and `--help` live in the CLI adapter
/// (`cli::commands::ripr_plus`); this takes parsed options.
pub(crate) fn execute_ripr_plus(options: RiprPlusOptions) -> Result<(), String> {
    let repo = match options.root.clone() {
        Some(root) => root,
        None => invocation_repo_root_with_directory_hint()?,
    };
    // #18180: the receipt is written under a root that can differ from the
    // current directory, so judge `target/ripr/reports` against that root before
    // anything is written. A root of `.` keeps its existing behaviour.
    if options.root.is_some() && repo != Path::new(".") {
        crate::atomic_file::ensure_relative_output_contained_in(&repo, Path::new(RIPR_PLUS_JSON))?;
    }
    let head = git_head(&repo);
    compose_and_write_receipt(&repo, &options, &head).map_err(|err| {
        // The failure text names receipt files by their path under the
        // repository; say which repository when it is not this directory.
        if repo == Path::new(".") || options.root.is_none() {
            err
        } else {
            format!(
                "{err} The target/ripr paths above are under {}.",
                output::path::human_path(&repo)
            )
        }
    })
}

/// Writes the receipt for `options`. When the named artifact cannot be read
/// or composed, the `indeterminate` receipt is still written so CI keeps a
/// record, and the error is returned so the command exits 2 (could not
/// complete) rather than 0 (#4727).
fn compose_and_write_receipt(
    repo: &Path,
    options: &RiprPlusOptions,
    head: &str,
) -> Result<(), String> {
    // Regeneration hints name the repository this run selected (#18180), not
    // the directory they are later pasted into.
    let check_command = bound_check_command(repo);
    match ripr_plus_receipt_from_options(options, head, &check_command)
        .and_then(qualify_legacy_receipt)
    {
        Ok(receipt) => {
            write_receipt(repo, &receipt)?;
            if options.check && receipt["zero_unresolved_established"] != true {
                return Err("RIPR+ zero is not established; inspect the receipt's incomplete-evidence warnings".to_string());
            }
            Ok(())
        }
        Err(err) => {
            let kept = keep_last_good_receipt(repo);
            let receipt = error_ripr_plus_receipt(head, &err);
            write_receipt(repo, &receipt)?;
            Err(format!("{err}{kept}"))
        }
    }
}

/// `ripr check --root <selected root>`, quoted for a shell and absolute so a
/// pasted hint analyzes the repository this run selected from any directory.
/// A root of `.` stays `.`.
fn bound_check_command(repo: &Path) -> String {
    // Run from the repository itself, the hint and the stored
    // `source_command` keep the portable `--root .` spelling, so a receipt
    // does not carry a machine path.
    if repo == Path::new(".") {
        return "ripr check --root .".to_string();
    }
    format!(
        "ripr check --root {}",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
            &repo.to_string_lossy()
        ))
    )
}

/// Before an error receipt replaces the receipt on disk, sets aside the
/// previous one when an earlier run composed it, so a mistyped path does not
/// cost the last good receipt. Last-good Markdown is kept only when it is the
/// projection of that JSON and this call actually saved the JSON. Leftover
/// Markdown is dropped only after that JSON save, so a failed JSON copy
/// cannot destroy a previous matching pair, and a newer JSON cannot sit
/// beside another run's Markdown. Unreadable canonical Markdown is a
/// Markdown-only failure: JSON is still saved. The canonical path still
/// carries the `indeterminate` record, so no reader mistakes a failed run for
/// a pass.
/// Returns a sentence for the error message, empty when nothing was kept.
fn keep_last_good_receipt(repo: &Path) -> String {
    let json_path = repo.join(RIPR_PLUS_JSON);
    let Ok(previous) = fs::read_to_string(&json_path) else {
        return String::new();
    };
    let previous_value = serde_json::from_str::<Value>(&previous).ok();
    let status = previous_value
        .as_ref()
        .and_then(|value| value["status"].as_str().map(str::to_string));
    let cause = previous_value
        .as_ref()
        .and_then(|value| value["machine_readable_cause"].as_str().map(str::to_string));
    // "Last good" means the last receipt a run actually composed (#6295). Every
    // composed receipt is `indeterminate` with cause
    // `quality_evidence_incomplete`, so that pair is kept; an error receipt
    // (any other indeterminate cause) describes no composition and is not.
    let label = match (status.as_deref(), cause.as_deref()) {
        (None, _) => None,
        (Some("indeterminate"), Some(COMPOSED_RECEIPT_CAUSE)) => Some(format!(
            "status `indeterminate`, cause `{COMPOSED_RECEIPT_CAUSE}`"
        )),
        (Some("indeterminate"), _) => None,
        (Some(status), _) => Some(format!("status `{status}`")),
    };
    let Some(previous_label) = label else {
        return String::new();
    };
    // The shared guarded writer: regular-file destinations only, replaced
    // atomically, so a planted link cannot redirect the copy. Last-good
    // Markdown is kept only when it is the projection of the JSON saved here
    // (#6698); a mismatched `.md` belongs to another run.
    let Some(value) = previous_value else {
        return String::new();
    };
    let expected = ripr_plus_receipt_markdown(&value);
    let (matching_markdown, markdown_read_error) = match fs::read(repo.join(RIPR_PLUS_MD)) {
        Ok(markdown) if markdown == expected.as_bytes() => (Some(markdown), None),
        Ok(_) => (None, None),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (None, None),
        Err(err) => (None, Some(format!("failed to read {RIPR_PLUS_MD}: {err}"))),
    };
    let json_result = write_parented_file(
        &repo.join(RIPR_PLUS_LAST_GOOD_JSON),
        RIPR_PLUS_LAST_GOOD_JSON,
        previous,
    );
    // Markdown is touched only after this call actually saved the JSON: a
    // failed JSON copy leaves a previous matching pair untouched, and a newer
    // JSON never sits beside another run's Markdown. Unreadable canonical
    // Markdown is a Markdown-only failure: JSON is still saved.
    let markdown_result = if json_result.is_ok() {
        if let Some(markdown) = matching_markdown {
            keep_matching_last_good_markdown(repo, &markdown)
        } else {
            match (clear_last_good_markdown_file(repo), markdown_read_error) {
                (Ok(()), Some(err)) => Err(err),
                (Ok(()), None) => Ok(false),
                (Err(drop_err), Some(err)) => Err(format!("{err}; {drop_err}")),
                (Err(drop_err), None) => Err(drop_err),
            }
        }
    } else if let Some(err) = markdown_read_error {
        Err(err)
    } else {
        Ok(false)
    };
    match (json_result, markdown_result) {
        (Ok(()), Ok(markdown_kept)) => {
            let kept_at = if markdown_kept {
                format!("{RIPR_PLUS_LAST_GOOD_JSON} and {RIPR_PLUS_LAST_GOOD_MD}")
            } else {
                RIPR_PLUS_LAST_GOOD_JSON.to_string()
            };
            format!(
                " The previous receipt ({previous_label}) is kept at {kept_at}; {LAST_GOOD_IS_STALE} {RIPR_PLUS_JSON} now records this failed run as indeterminate."
            )
        }
        (json, markdown) => {
            let mut kept = Vec::new();
            let mut failures = Vec::new();
            match json {
                Ok(()) => kept.push(RIPR_PLUS_LAST_GOOD_JSON),
                Err(err) => failures.push(err),
            }
            match markdown {
                Ok(true) => kept.push(RIPR_PLUS_LAST_GOOD_MD),
                Ok(false) => {}
                Err(err) => failures.push(err),
            }
            let failures = failures.join("; ");
            if kept.is_empty() {
                // Nothing was copied, so no copy is named as kept; a
                // file left from an even earlier run is still no
                // evidence for this one.
                format!(
                    " The previous receipt ({previous_label}) could not be kept ({failures}). {NO_COPY_KEPT_SENTENCE} {RIPR_PLUS_JSON} now records this failed run as indeterminate."
                )
            } else {
                format!(
                    " The previous receipt ({previous_label}) was only partly kept ({failures}). Kept: {}. {LAST_GOOD_IS_STALE_SENTENCE} {RIPR_PLUS_JSON} now records this failed run as indeterminate.",
                    kept.join(" and ")
                )
            }
        }
    }
}

/// After last-good JSON was saved, keep matching Markdown without rewriting it
/// when the saved path is already a regular file with those bytes (including a
/// read-only file the guarded writer would refuse). A symlink or FIFO is not
/// that file: `fs::read` would follow or block, so those fall through to drop
/// then copy through the guarded writer.
fn keep_matching_last_good_markdown(repo: &Path, markdown: &[u8]) -> Result<bool, String> {
    let path = repo.join(RIPR_PLUS_LAST_GOOD_MD);
    if last_good_markdown_already_matches(&path, markdown) {
        return Ok(true);
    }
    clear_last_good_markdown_file(repo)?;
    write_parented_file(&path, RIPR_PLUS_LAST_GOOD_MD, markdown).map(|()| true)
}

/// Skip-rewrite only for a regular-file leaf. Same `symlink_metadata` /
/// `is_file` check as `file_write::validate_destination`.
fn last_good_markdown_already_matches(path: &Path, markdown: &[u8]) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            fs::read(path).is_ok_and(|existing| existing == markdown)
        }
        _ => false,
    }
}

/// Removes a leftover last-good Markdown *file* so a newer JSON cannot sit
/// beside another run's Markdown. A missing path or a non-file at the path
/// (the partial-copy tests plant a directory) is not a leftover file.
fn clear_last_good_markdown_file(repo: &Path) -> Result<(), String> {
    match fs::remove_file(repo.join(RIPR_PLUS_LAST_GOOD_MD)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::IsADirectory => Ok(()),
        Err(err) => Err(format!(
            "failed to remove stale {RIPR_PLUS_LAST_GOOD_MD}: {err}; delete it by hand and rerun"
        )),
    }
}

/// Help body for `ripr plus`. Also the flag source for unknown-argument
/// suggestions; keep accepted flags on option-list lines.
pub(crate) const PLUS_HELP: &str = "\
Compose the repo-wide RIPR+ receipt from an existing report artifact.

Usage: ripr plus (--repo-exposure-summary <path> | --gap-ledger <path>)
                 [--root <path>] [--check]

Options:
  --repo-exposure-summary <path>  Compose the receipt from a
                                  repo-exposure-summary-json artifact (pure
                                  composition).
  --gap-ledger <path>             Compose the receipt from a gap decision ledger
                                  (ledger-only composition; no repo scan).
  --root <path>                   Repository root. Defaults to the current
                                  directory, then walks up to the enclosing
                                  workspace or package, or the git top level;
                                  `--root .` pins this directory. The receipt is
                                  written under it and bound to its git HEAD.
                                  The artifact paths are read as typed from the
                                  current directory.
  --check                         Require established zero; incomplete evidence
                                  exits 2.

Exit status: 0 when the receipt was composed; 2 when the named artifact
cannot be read or composed, or --check cannot establish zero (an
`indeterminate` receipt is still written).

Outputs (under the root):
  target/ripr/reports/ripr-plus.json
  target/ripr/reports/ripr-plus.md
  target/ripr/reports/ripr-plus.last-good.json  (only after a read or compose failure)
  target/ripr/reports/ripr-plus.last-good.md    (only after a read or compose failure)

When the named artifact cannot be read or composed, the run still writes an
`indeterminate` receipt to ripr-plus.json. If an earlier run composed the
receipt it replaces (any status other than `indeterminate`, or `indeterminate`
with cause `quality_evidence_incomplete`), that receipt is first copied to
ripr-plus.last-good.json, and its Markdown beside it as
ripr-plus.last-good.md only when the canonical Markdown is that receipt's
projection; a leftover `.md` from another run is then dropped. An earlier
failed run's error receipt is never kept. A --check failure on a composed
receipt writes that receipt and makes no last-good copy; a copy an earlier
failure left stays until a later failure replaces it.
The copy describes an earlier run, may be stale for the current HEAD, and is
not current evidence.

Current inputs contain exposure or ledger evidence only. They do not establish
complete test-efficiency measurement, bind that evidence to current candidate
bytes, or dispose of blocked and unsupported scope. Known actionable counts remain informational; complete unresolved debt
and candidate authority remain indeterminate, so --check cannot pass from these
inputs. No ripr command produces the missing inputs yet, so
these receipts stay indeterminate until that lands. This command does not scan a
repository or turn raw seams into debt.
";

/// The supported legacy inputs have no complete test-quality/current-candidate
/// contract. A zero exposure counter cannot cross that missing proof boundary.
pub(crate) fn qualify_legacy_receipt(mut receipt: Value) -> Result<Value, String> {
    let fields = receipt
        .as_object_mut()
        .ok_or_else(|| "RIPR+ receipt must be an object; this is a ripr bug, report it with the command you ran".to_string())?;
    let known = fields
        .get("known_actionable_unresolved")
        .or_else(|| fields.get("unresolved"))
        .cloned()
        .unwrap_or(Value::Null);
    let observed_head = fields
        .get("observed_repository_head")
        .or_else(|| fields.get("head"))
        .cloned()
        .unwrap_or(Value::Null);
    fields.insert("known_actionable_unresolved".to_string(), known);
    fields.insert("observed_repository_head".to_string(), observed_head);
    fields.insert("unresolved".to_string(), Value::Null);
    fields.insert("head".to_string(), Value::Null);
    fields.insert("status".to_string(), json!("indeterminate"));
    fields.insert("zero_unresolved_established".to_string(), json!(false));
    fields.insert("candidate_binding".to_string(), json!("not_established"));
    fields.insert(
        "machine_readable_cause".to_string(),
        json!(COMPOSED_RECEIPT_CAUSE),
    );
    fields.insert(
        "incomplete_evidence".to_string(),
        json!([
            "complete_test_efficiency_measurement",
            "current_candidate_binding",
            "blocked_and_unsupported_scope_disposition"
        ]),
    );
    let warnings = fields.entry("warnings").or_insert_with(|| json!([]));
    let warnings = warnings
        .as_array_mut()
        .ok_or_else(|| "RIPR+ receipt warnings must be an array; this is a ripr bug, report it with the command you ran".to_string())?;
    let warning = json!(
        "Exposure/ledger counts alone do not establish complete RIPR+ zero. Complete test-efficiency measurement, current-candidate binding and blocked/unsupported scope disposition are not established, and no ripr command produces those inputs yet (tracked in #7222), so this receipt stays indeterminate until that lands. Do not use it as a zero gate."
    );
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
    Ok(receipt)
}

fn ripr_plus_receipt_from_options(
    options: &RiprPlusOptions,
    head: &str,
    check_command: &str,
) -> Result<Value, String> {
    if let Some(summary_path) = options.repo_exposure_summary.as_deref() {
        let repo_summary_json = read_repo_exposure_summary_artifact(summary_path, check_command)?;
        return ripr_plus_receipt_from_repo_exposure_summary_json_with_source(
            &repo_summary_json,
            head,
            check_command,
            &format!(
                "ripr plus --repo-exposure-summary {}",
                normalize_path(summary_path)
            ),
            Some(summary_path),
        );
    }

    if let Some(gap_ledger) = options.gap_ledger.as_deref() {
        let repo_badge_json = render_gap_ledger_repo_badge_json(gap_ledger)?;
        return ripr_plus_receipt_from_repo_badge_json(
            &repo_badge_json,
            head,
            check_command,
            Some(gap_ledger),
        );
    }

    // Unreachable: parse_options rejects the no-input case. Kept for clarity.
    Err(
        "plus requires either --repo-exposure-summary or --gap-ledger; pass one of them"
            .to_string(),
    )
}

/// Composes a `repo-badge-json` string from a gap decision ledger using the
/// crate-private badge model. This mirrors `ripr check --gap-ledger
/// --format repo-badge-json` but stays in-process and ledger-only (no repo
/// scan). The resulting basis is `gap_decision_ledger`, which is a valid
/// RIPR+ basis.
fn render_gap_ledger_repo_badge_json(gap_ledger: &Path) -> Result<String, String> {
    let text = crate::bounded_input::read_artifact_text(gap_ledger)
        .map_err(|err| format!("failed to read gap ledger {}: {}; check the file is readable or pass another with `--gap-ledger`", gap_ledger.display(), crate::bounded_input::read_failure_detail(&err)))?;
    let policy = output::badge::BadgePolicy {
        suppressions_path: RiprConfig::default().suppressions().display_path(),
        ..output::badge::BadgePolicy::default()
    };
    let mut summary = output::badge::repo_gap_ledger_badge_summary_from_json(
        &text,
        output::badge::BadgeKind::Ripr,
        policy,
    )
    .map_err(|err| {
        format!(
            "plus --gap-ledger {} is not a gap decision ledger: {err}. \
             Pass the ledger written by `ripr reports gap-ledger` (default target/ripr/reports/gap-decision-ledger.json).",
            gap_ledger.display()
        )
    })?;
    output::badge::attach_public_projection(&mut summary, &gap_ledger.display().to_string());
    Ok(output::badge::render_native_json(&summary))
}

fn read_repo_exposure_summary_artifact(path: &Path, check_command: &str) -> Result<String, String> {
    let json = crate::bounded_input::read_artifact_text(path).map_err(|err| {
        format!(
            "failed to read {}: {err}; check the file exists and is readable",
            normalize_path(path)
        )
    })?;
    let value: Value = serde_json::from_str(&json).map_err(|err| {
        format!(
            "failed to parse repo exposure summary artifact {}: {err}",
            normalize_path(path)
        )
    })?;
    if audit_bool(&value, &["runtime_status", "downstream_consumable"]) == Some(false) {
        return Err(format!(
            "repo exposure summary artifact {} is not downstream consumable (basis {:?}, run_status {:?}); \
             rerun `{check_command} --format repo-exposure-summary-json` with enough time to produce \
             canonical_actionable_gap data, or pass --gap-ledger to use an existing gap decision ledger",
            normalize_path(path),
            value.get("basis").and_then(Value::as_str),
            value.get("run_status").and_then(Value::as_str)
        ));
    }
    // A refused summary (#14499) keeps the normal shape with zeroed metrics,
    // so composing it would read the refusal as an observed zero and drop
    // the cause. Refuse it here and carry the original cause forward.
    if value.get("run_status").and_then(Value::as_str) == Some("refused") {
        return Err(format!(
            "repo exposure summary artifact {} records a refused run, not an observed zero ({}); \
             fix that cause, then rerun `{check_command} --format repo-exposure-summary-json`",
            normalize_path(path),
            refused_summary_causes(&value)
        ));
    }
    Ok(json)
}

/// The `category`, `repair_route` and `message` of each limitation a refused
/// summary records, so the RIPR+ error names the original cause.
fn refused_summary_causes(value: &Value) -> String {
    let causes = value
        .get("limitations")
        .and_then(Value::as_array)
        .map(|limitations| {
            limitations
                .iter()
                .map(|limitation| {
                    let field = |name: &str| {
                        limitation
                            .get(name)
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string()
                    };
                    format!(
                        "{}: {} (repair route {})",
                        field("category"),
                        field("message"),
                        field("repair_route")
                    )
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if causes.is_empty() {
        "no limitation recorded".to_string()
    } else {
        causes.join("; ")
    }
}

fn ripr_plus_receipt_from_repo_badge_json(
    json: &str,
    head: &str,
    check_command: &str,
    gap_ledger: Option<&Path>,
) -> Result<Value, String> {
    let badge = badge_native_audit_snapshot(json)?;
    ripr_plus_receipt_from_badge(&badge, head, check_command, gap_ledger)
}

fn ripr_plus_receipt_from_badge(
    badge: &BadgeNativeAuditSnapshot,
    head: &str,
    check_command: &str,
    gap_ledger: Option<&Path>,
) -> Result<Value, String> {
    if !ripr_plus_accepts_badge_basis(&badge.basis) {
        return Err(format!(
            "ripr plus requires repo-badge-json with canonical actionable or gap decision ledger basis, got {:?}; regenerate the badge from the gap decision ledger",
            badge.basis
        ));
    }
    let unresolved = badge
        .counts
        .get("unsuppressed_exposure_gaps")
        .copied()
        .ok_or_else(|| {
            "repo-badge-json counts are missing unsuppressed_exposure_gaps".to_string()
        })?;
    let suppressed = badge
        .counts
        .get("suppressed_exposure_gaps")
        .copied()
        .unwrap_or(0)
        + badge
            .counts
            .get("suppressed_test_efficiency_findings")
            .copied()
            .unwrap_or(0);
    let raw_seams = badge
        .counts
        .get("raw_seams")
        .or_else(|| badge.counts.get("analyzed_seams"))
        .copied();
    let status = if unresolved == 0 { "pass" } else { "warn" };

    let source_command = if let Some(gap_ledger) = gap_ledger {
        format!(
            "{check_command} --format repo-badge-json --gap-ledger {}",
            normalize_path(gap_ledger)
        )
    } else {
        format!("{check_command} --format repo-badge-json")
    };

    Ok(json!({
        "schema_version": "0.1",
        "status": status,
        "basis": &badge.basis,
        "source_format": "repo-badge-json",
        "source_command": source_command,
        "unresolved": unresolved,
        "top_files": [],
        "suppressed": suppressed,
        "head": head,
        "counts": &badge.counts,
        "reason_counts": &badge.reason_counts,
        "raw_inventory": {
            "raw_seams": raw_seams,
            "debt_basis": false,
            "note": "Raw seam inventory is supporting analyzer pressure only; it is not the RIPR+ unresolved debt counter."
        },
        "basis_note": "RIPR+ unresolved is sourced from counts.unsuppressed_exposure_gaps in repo-badge-json when the badge basis is canonical_actionable_gap or gap_decision_ledger. top_files is intentionally empty because bounded repo-badge-json does not expose per-file debt and this command must not run full repo-exposure-json.",
        "warnings": &badge.warnings,
        "non_claims": [
            "not raw seam inventory",
            "not runtime mutation confirmation",
            "not coverage",
            "not badge endpoint regeneration"
        ]
    }))
}

fn ripr_plus_accepts_badge_basis(basis: &str) -> bool {
    matches!(basis, "canonical_actionable_gap" | "gap_decision_ledger")
}

fn ripr_plus_receipt_from_repo_exposure_summary_json_with_source(
    json: &str,
    head: &str,
    check_command: &str,
    source_command: &str,
    source_artifact: Option<&Path>,
) -> Result<Value, String> {
    let summary: Value = serde_json::from_str(json)
        .map_err(|err| format!("failed to parse repo-exposure-summary-json: {err}; regenerate it with `{check_command} --format repo-exposure-summary-json`"))?;
    let summary_format = json_string_field_value(&summary, "format");
    if summary_format != "repo-exposure-summary-json" {
        return Err(format!(
            "ripr plus requires repo-exposure-summary-json, got {summary_format:?}; regenerate it with `{check_command} --format repo-exposure-summary-json`"
        ));
    }
    let basis = json_string_field_value(&summary, "basis");
    if basis != "canonical_actionable_gap" {
        return Err(format!(
            "ripr plus requires repo-exposure-summary-json with canonical_actionable_gap basis, got {basis:?}; regenerate it with `{check_command} --format repo-exposure-summary-json`"
        ));
    }

    let unresolved =
        json_path_usize_required(&summary, &["metrics", "unsuppressed_exposure_gaps"])?;
    let suppressed =
        json_path_usize_optional(&summary, &["metrics", "suppressed_exposure_gaps"]).unwrap_or(0);
    let raw_seams = json_path_usize_optional(&summary, &["metrics", "raw_seams"]);
    let headline_eligible_seams =
        json_path_usize_optional(&summary, &["metrics", "headline_eligible_seams"]);
    let canonical_gap_records =
        json_path_usize_optional(&summary, &["metrics", "canonical_gap_records"]);
    let raw_actionable_seam_records =
        json_path_usize_optional(&summary, &["metrics", "raw_actionable_seam_records"]);
    let reason_counts =
        json_path_object_usize_map(&summary, &["reason_breakdown", "actionability"]);
    let counts = json_path_object_usize_map(&summary, &["metrics"]);
    let top_files = summary
        .get("top_files")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| format!("repo-exposure-summary-json is missing top_files array; regenerate it with `{check_command} --format repo-exposure-summary-json`"))?;
    let status = if unresolved == 0 { "pass" } else { "warn" };

    Ok(json!({
        "schema_version": "0.1",
        "status": status,
        "basis": basis,
        "source_format": "repo-exposure-summary-json",
        "source_command": source_command,
        "source_artifact": source_artifact.map(normalize_path),
        "unresolved": unresolved,
        "top_files": top_files,
        "suppressed": suppressed,
        "head": head,
        "counts": counts,
        "metrics": &summary["metrics"],
        "reason_counts": reason_counts,
        "reason_breakdown": &summary["reason_breakdown"],
        "limits": &summary["limits"],
        "raw_inventory": {
            "raw_seams": raw_seams,
            "headline_eligible_seams": headline_eligible_seams,
            "canonical_gap_records": canonical_gap_records,
            "raw_actionable_seam_records": raw_actionable_seam_records,
            "debt_basis": false,
            "note": "Raw seam inventory is supporting analyzer pressure only; it is not the RIPR+ unresolved debt counter."
        },
        "basis_note": "RIPR+ unresolved is sourced from metrics.unsuppressed_exposure_gaps in repo-exposure-summary-json. top_files is bounded by the summary format and this command does not run full repo-exposure-json.",
        "warnings": [],
        "non_claims": [
            "not raw seam inventory",
            "not runtime mutation confirmation",
            "not coverage",
            "not badge endpoint regeneration"
        ]
    }))
}

fn error_ripr_plus_receipt(head: &str, err: &str) -> Value {
    let machine_readable_cause = if err.contains("timed out") {
        "evaluation_timeout"
    } else {
        "evaluation_error"
    };
    let first_warning = err.lines().next().unwrap_or(err).trim().to_string();
    json!({
        "schema_version": "0.1",
        "status": "indeterminate",
        "basis": null,
        "source_format": null,
        "source_command": null,
        "source_artifact": null,
        "unresolved": null,
        "top_files": [],
        "suppressed": null,
        "head": null,
        "observed_repository_head": head,
        "candidate_binding": "not_established",
        "zero_unresolved_established": false,
        "counts": {},
        "reason_counts": {},
        "machine_readable_cause": machine_readable_cause,
        "raw_inventory": {
            "raw_seams": null,
            "debt_basis": false,
            "note": "Raw seam inventory is supporting analyzer pressure only; it is not the RIPR+ unresolved debt counter."
        },
        "basis_note": "Evaluation did not complete; no basis or debt count is available.",
        "warnings": [first_warning],
        "non_claims": [
            "not raw seam inventory",
            "not runtime mutation confirmation",
            "not coverage",
            "not badge endpoint regeneration"
        ]
    })
}

fn ripr_plus_receipt_markdown(receipt: &Value) -> String {
    let mut body = String::from("# ripr+ Repo Receipt\n\n");
    body.push_str("This is an informational projection of supplied exposure/ledger evidence. It does not establish complete test-quality measurement or a current-candidate zero result. Raw seams are not actionable debt.\n\n");
    body.push_str("## Basis\n\n");
    body.push_str("| Field | Value |\n");
    body.push_str("| --- | --- |\n");
    body.push_str(&format!(
        "| Status | `{}` |\n",
        markdown_cell(&json_string_field_value(receipt, "status"))
    ));
    body.push_str(&format!(
        "| Basis | `{}` |\n",
        markdown_cell(&json_string_field_value(receipt, "basis"))
    ));
    body.push_str(&format!(
        "| Source format | `{}` |\n",
        markdown_cell(&json_string_field_value(receipt, "source_format"))
    ));
    let is_indeterminate = receipt
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| s == "indeterminate");
    let unresolved_is_null = receipt
        .get("unresolved")
        .is_some_and(serde_json::Value::is_null);
    if is_indeterminate || unresolved_is_null {
        body.push_str("| Unresolved | N/A — unknown (evaluation did not complete) |\n");
    } else {
        body.push_str(&format!(
            "| Unresolved | {} |\n",
            receipt
                .get("unresolved")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        ));
    }
    body.push_str(&format!(
        "| Suppressed | {} |\n",
        receipt
            .get("suppressed")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    ));
    if let Some(known) = receipt
        .get("known_actionable_unresolved")
        .and_then(Value::as_u64)
    {
        body.push_str(&format!(
            "| Known actionable exposure items (unqualified) | {known} |\n"
        ));
    }
    body.push_str(&format!(
        "| Qualified candidate head | `{}` |\n",
        markdown_cell(&json_string_field_value(receipt, "head"))
    ));
    if is_indeterminate || unresolved_is_null {
        body.push_str("\n## Evaluation Status\n\n");
        body.push_str("> **Indeterminate** — a complete, current quality result is not established. Any known exposure count above is partial evidence, not the complete unresolved total. This receipt must not be treated as evidence of zero unresolved gaps.\n\n");
        if let Some(warnings) = receipt
            .get("warnings")
            .and_then(Value::as_array)
            .filter(|w| !w.is_empty())
        {
            body.push_str("### Warnings\n\n");
            for w in warnings {
                let msg = w.as_str().unwrap_or_default();
                if !msg.is_empty() {
                    body.push_str(&format!("- {}\n", msg.replace('|', "\\|")));
                }
            }
            body.push('\n');
        }
        return body;
    }
    body.push_str("\n## Reason Counts\n\n");
    let reason_counts = json_object_usize_map(receipt, "reason_counts");
    append_count_table(&mut body, &reason_counts);
    body.push_str("\n## Top Files\n\n");
    append_ripr_plus_top_files_table(&mut body, receipt);
    body
}

fn append_ripr_plus_top_files_table(body: &mut String, receipt: &Value) {
    let Some(top_files) = receipt.get("top_files").and_then(Value::as_array) else {
        body.push_str("No bounded top-file summary is available.\n");
        return;
    };
    if top_files.is_empty() {
        body.push_str("No bounded top-file summary is available from this source; this command intentionally does not run full `repo-exposure-json`.\n");
        return;
    }

    body.push_str("| File | Unresolved | Canonical gaps | Headline-eligible seams | Raw seams |\n");
    body.push_str("| --- | ---: | ---: | ---: | ---: |\n");
    for file in top_files {
        body.push_str(&format!(
            "| `{}` | {} | {} | {} | {} |\n",
            markdown_cell(&json_string_field_value(file, "file")),
            file.get("unsuppressed_exposure_gaps")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            file.get("canonical_gap_records")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            file.get("headline_eligible_seams")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            file.get("raw_seams").and_then(Value::as_u64).unwrap_or(0)
        ));
    }
    body.push_str(
        "\nTop files are bounded by `repo-exposure-summary-json`; this command does not run full `repo-exposure-json`.\n",
    );
}

fn write_receipt(repo: &Path, receipt: &Value) -> Result<(), String> {
    let json = serde_json::to_string_pretty(receipt)
        .map_err(|err| format!("failed to serialize ripr-plus receipt: {err}; this is a ripr bug, report it with the command you ran"))?;
    let markdown = ripr_plus_receipt_markdown(receipt);

    write_parented_file(
        &repo.join(RIPR_PLUS_JSON),
        RIPR_PLUS_JSON,
        format!("{json}\n"),
    )?;
    write_parented_file(&repo.join(RIPR_PLUS_MD), RIPR_PLUS_MD, markdown)?;
    for relative in [RIPR_PLUS_JSON, RIPR_PLUS_MD] {
        println!(
            "Wrote {}",
            output::path::human_path(&output::path::anchor_under_root(repo, Path::new(relative)))
        );
    }
    Ok(())
}

// ── JSON helpers (ported from xtask, kept local to this module) ──

#[derive(Clone, Debug, Eq, PartialEq)]
struct BadgeNativeAuditSnapshot {
    label: String,
    kind: String,
    scope: String,
    basis: String,
    message: String,
    status: String,
    color: String,
    counts: BTreeMap<String, usize>,
    reason_counts: BTreeMap<String, usize>,
    warnings: Vec<String>,
}

fn badge_native_audit_snapshot(json: &str) -> Result<BadgeNativeAuditSnapshot, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|err| format!("failed to parse native badge JSON: {err}; this is a ripr bug, report it with the command you ran"))?;
    Ok(BadgeNativeAuditSnapshot {
        label: json_string_field_value(&value, "label"),
        kind: json_string_field_value(&value, "kind"),
        scope: json_string_field_value(&value, "scope"),
        basis: json_string_field_value(&value, "basis"),
        message: json_string_field_value(&value, "message"),
        status: json_string_field_value(&value, "status"),
        color: json_string_field_value(&value, "color"),
        counts: json_object_usize_map(&value, "counts"),
        reason_counts: json_object_usize_map(&value, "reason_counts"),
        warnings: json_array_string_values(&value, "warnings"),
    })
}

fn json_string_field_value(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string()
}

fn json_object_usize_map(value: &Value, key: &str) -> BTreeMap<String, usize> {
    value
        .get(key)
        .map(json_value_object_usize_map)
        .unwrap_or_default()
}

fn json_path_object_usize_map(value: &Value, path: &[&str]) -> BTreeMap<String, usize> {
    audit_get(value, path)
        .map(json_value_object_usize_map)
        .unwrap_or_default()
}

fn json_value_object_usize_map(value: &Value) -> BTreeMap<String, usize> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| value.as_u64().map(|count| (key.clone(), count)))
                .filter_map(|(key, count)| usize::try_from(count).ok().map(|count| (key, count)))
                .collect()
        })
        .unwrap_or_default()
}

fn json_path_usize_optional(value: &Value, path: &[&str]) -> Option<usize> {
    audit_get(value, path)
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
}

fn json_path_usize_required(value: &Value, path: &[&str]) -> Result<usize, String> {
    json_path_usize_optional(value, path).ok_or_else(|| {
        format!(
            "JSON is missing numerical field {}; regenerate the input artifact",
            path.join(".")
        )
    })
}

fn json_array_string_values(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn audit_get<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    Some(current)
}

fn audit_bool(value: &Value, path: &[&str]) -> Option<bool> {
    audit_get(value, path).and_then(Value::as_bool)
}

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|")
}

fn append_count_table(body: &mut String, counts: &BTreeMap<String, usize>) {
    if counts.is_empty() {
        body.push_str("No count breakdown is available.\n");
        return;
    }
    body.push_str("| Class | Count |\n| --- | ---: |\n");
    for (key, value) in counts {
        body.push_str(&format!("| `{}` | {} |\n", markdown_cell(key), value));
    }
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

/// Cooperative deadline for the receipt HEAD stamp (#4363): a hung git
/// records `unknown` instead of pinning `ripr plus`.
const RIPR_PLUS_GIT_HEAD_DEADLINE: std::time::Duration = std::time::Duration::from_mins(1);

fn git_head(repo: &Path) -> String {
    git_head_within(repo, RIPR_PLUS_GIT_HEAD_DEADLINE)
}

/// [`git_head`] with the deadline as a parameter, so a test can prove the
/// deadline reaches the shared git runner.
fn git_head_within(repo: &Path, deadline: std::time::Duration) -> String {
    crate::git::run_git_output_with_deadline(repo, &["rev-parse", "HEAD"], Some(deadline))
        .ok()
        .and_then(|output| {
            if output.status.success() {
                String::from_utf8(output.stdout).ok()
            } else {
                None
            }
        })
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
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
