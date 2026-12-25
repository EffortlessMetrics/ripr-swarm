//! First-class `ripr receipt write / check` logic.
//!
//! This module owns the write and check operations for the canonical
//! `ripr receipt write / check` command defined in RIPR-SPEC-0079.
//! The CLI layer in `crates/ripr/src/cli/commands/receipt.rs` parses
//! arguments and delegates here; it must not contain analysis logic.
//!
//! ## Design notes
//!
//! - `receipt write` does NOT parse or validate a gap ledger at this stage
//!   (structural write only).
//! - `receipt check` validates JSON structure always; when `--ledger` is
//!   supplied it also cross-references the receipt's `canonical_gap_id`
//!   against the live gap set (RIPR-SPEC-0110).
//! - When `--ledger` is ABSENT the cross-reference result is
//!   `not_available` — NOT `receipt_ok`. Absence of the ledger must never be
//!   read as "the receipt is valid/fresh" (fail-closed honesty rule). A
//!   named `--ledger` that cannot be read or parsed is an error (#4727).
//! - All error paths are fail-closed: on any validation failure nothing is
//!   written and the CLI exits non-zero.

use crate::agent::loop_commands::shell_arg;
use crate::output::gap_decision_ledger::parse_gap_records_json;
use crate::output::json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Schema version for receipts written by this command.
pub(crate) const RECEIPT_SCHEMA_VERSION: &str = "0.1";

/// The four allowed verify_status values (RIPR-SPEC-0079).
pub(crate) const VALID_VERIFY_STATUSES: &[&str] = &["passed", "failed", "not_run", "unknown"];

/// Options for `ripr receipt write`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReceiptWriteOptions {
    pub(crate) canonical_gap_id: String,
    pub(crate) packet_id: Option<String>,
    pub(crate) verify_command: String,
    pub(crate) verify_status: String,
    pub(crate) current_head: Option<String>,
    /// When `None`, defaults to `target/ripr/receipts/<sanitized canonical_gap_id>.json`
    /// (see [`receipt_file_stem`]).
    pub(crate) out: Option<PathBuf>,
    pub(crate) json: bool,
    /// Repository root for git HEAD resolution (#1941). When set and
    /// `current_head` is provided, the receipt writer validates that
    /// `current_head` matches `git rev-parse HEAD` at this root.
    /// When `None`, the HEAD binding check is skipped (backward-compatible
    /// with callers that don't have a root).
    pub(crate) root: Option<PathBuf>,
}

/// The cross-reference result from comparing a receipt against the live gap set.
///
/// Returned by `check_receipt` when `--ledger` is provided.  When the ledger
/// is absent this is always `NotAvailable` (fail-closed rule:
/// absence of the ledger must never be interpreted as "receipt is ok").
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReceiptCrossRefResult {
    /// The ledger was not provided.  This is the default
    /// fail-closed value; it does NOT mean the receipt is valid or fresh.
    NotAvailable,
    /// `canonical_gap_id` found in the live gap set.  Gap is present.
    ReceiptOk,
    /// `canonical_gap_id` not found in the live gap set.  The gap disappeared
    /// or never existed.  This is a real problem — callers must exit non-zero.
    OrphanReceipt,
    /// `canonical_gap_id` found but the gap's dedupe fingerprint differs from
    /// the receipt's stored fingerprint.  The gap moved or changed identity.
    /// This is a real problem — callers must exit non-zero.
    ReceiptGapMismatch,
}

impl ReceiptCrossRefResult {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::NotAvailable => "not_available",
            Self::ReceiptOk => "receipt_ok",
            Self::OrphanReceipt => "orphan_receipt",
            Self::ReceiptGapMismatch => "receipt_gap_mismatch",
        }
    }

    /// What the state does and does not say, printed after the token. The
    /// RC walk found agents reading `receipt_ok` against the before and the
    /// after ledger as "the fix is confirmed"; it only says the receipt still
    /// names a gap the ledger lists.
    pub(crate) fn meaning(&self) -> &'static str {
        match self {
            Self::NotAvailable => {
                "no ledger was cross-referenced; pass --ledger to compare against the current gap set"
            }
            Self::ReceiptOk => {
                "the receipt names a gap this ledger lists; this does not say the gap is closed, so re-run `ripr check` for the current class"
            }
            Self::OrphanReceipt => "the receipt names a gap this ledger does not list",
            Self::ReceiptGapMismatch => {
                "the ledger lists the receipt's gap id with a different fingerprint"
            }
        }
    }

    /// Returns `true` if this result represents a real problem that should
    /// cause a non-zero exit from `ripr receipt check`.
    pub(crate) fn is_error(&self) -> bool {
        matches!(self, Self::OrphanReceipt | Self::ReceiptGapMismatch)
    }
}

/// Options for `ripr receipt check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReceiptCheckOptions {
    /// Resolve path from canonical location when `path` is absent.
    pub(crate) gap: Option<String>,
    /// Explicit path to a receipt file.
    pub(crate) path: Option<PathBuf>,
    /// Optional path to a gap-decision-ledger JSON file.  When provided,
    /// the receipt's `canonical_gap_id` is cross-referenced against the live
    /// gap set.  When absent, cross-reference result is `not_available`.
    pub(crate) ledger: Option<PathBuf>,
    /// Emit the machine-readable JSON verdict envelope instead of the human
    /// sentence.  Opt-in only; the prose output remains the default.
    pub(crate) json: bool,
    /// Resolved repository root (#17768). The default receipt location
    /// (`--gap` without `--path`) is read under it; `None` reads under the
    /// current directory. `--path` and `--ledger` stay as typed.
    pub(crate) root: Option<PathBuf>,
}

/// Write a receipt JSON according to RIPR-SPEC-0079 and return the rendered
/// JSON string.  The caller is responsible for writing to disk (or stdout).
pub(crate) fn write_receipt(opts: &ReceiptWriteOptions) -> Result<String, String> {
    validate_write_options(opts)?;

    let repository_root = match opts.root.as_deref() {
        Some(root) => root.to_path_buf(),
        None => std::env::current_dir()
            .map_err(|err| format!("resolve receipt repository root failed: {err}; run ripr from an existing directory inside the repository"))?,
    };
    let actual_head =
        crate::agent::artifact::current_git_head(&repository_root).map_err(|err| {
            // Git resolved HEAD, but to an id receipts cannot bind (for
            // example a SHA-256 object id). `current_git_head` names its own
            // repair; the checkout advice below would send the user back to a
            // condition their repository already meets.
            if err.contains("returned an invalid commit") {
                return err;
            }
            format!(
                "receipt requires a Git repository with a resolvable HEAD: {err}; \
                 run ripr from inside a Git checkout that has at least one commit"
            )
        })?;
    if let Some(declared_head) = opts.current_head.as_deref()
        && !declared_head.eq_ignore_ascii_case(&actual_head)
    {
        return Err(format!(
            "receipt --current-head `{declared_head}` does not match actual repository HEAD `{actual_head}`; pass the output of `git rev-parse HEAD`, or drop --current-head"
        ));
    }

    let packet_id_available = opts.packet_id.is_some();
    let packet_id_json = match &opts.packet_id {
        Some(id) => serde_json::Value::String(id.clone()),
        None => serde_json::Value::Null,
    };

    let written_at = written_at_rfc3339()?;

    let value = serde_json::json!({
        "schema_version": RECEIPT_SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": opts.canonical_gap_id,
        "packet_id": packet_id_json,
        "packet_id_available": packet_id_available,
        "verify_command": opts.verify_command,
        "verify_status": opts.verify_status,
        "current_head": actual_head,
        "written_at": written_at,
        "limits_note": "Static evidence only. Receipt records what was run; does not certify semantic correctness."
    });

    json::render_pretty_with_newline(&value, "receipt")
}

/// Validate the structural integrity of a receipt JSON file, optionally
/// cross-referencing it against a gap-decision-ledger (RIPR-SPEC-0110).
///
/// Returns `(message, cross_ref_result)` on success.  The caller is
/// responsible for exiting non-zero when `cross_ref_result.is_error()`.
///
/// ## Fail-closed honesty rule
///
/// When `opts.ledger` is `None`, the `cross_ref_result` is always
/// `ReceiptCrossRefResult::NotAvailable`. A named ledger that cannot be read
/// or parsed, or a `--gap` that differs from the receipt's
/// `canonical_gap_id`, returns `Err` (#4727).
/// This must NEVER be interpreted as "the receipt is ok / fresh" — the
/// absence of a ledger is not evidence of validity.
#[cfg(test)]
pub(crate) fn check_receipt(
    opts: &ReceiptCheckOptions,
) -> Result<(String, ReceiptCrossRefResult), String> {
    let report = check_receipt_report(opts).map_err(|error| error.message)?;
    Ok((report.message, report.cross_ref))
}

/// Diagnostic for a refused canonical receipt check. A known foreign family
/// can supply its own review route without becoming a valid gap receipt
/// (#16329).
#[derive(Debug)]
pub(crate) struct ReceiptCheckError {
    pub(crate) message: String,
    pub(crate) next_command: Option<&'static str>,
}

impl From<String> for ReceiptCheckError {
    fn from(message: String) -> Self {
        Self {
            message,
            next_command: None,
        }
    }
}

/// A `receipt check` verdict plus the ids it compared, so a failed
/// cross-reference can name a repair that resolves it (#16511).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReceiptCheckReport {
    /// The human sentence `receipt check` prints.
    pub(crate) message: String,
    pub(crate) cross_ref: ReceiptCrossRefResult,
    /// The receipt file as ripr opened it.
    pub(crate) receipt_path: String,
    /// The receipt's recorded `canonical_gap_id`.
    pub(crate) receipt_gap_id: String,
    /// The receipt's recorded `verify_status`, one of
    /// [`VALID_VERIFY_STATUSES`].
    pub(crate) verify_status: String,
    /// For `receipt_gap_mismatch`: the matched ledger record's fingerprint.
    pub(crate) ledger_fingerprint: Option<String>,
    /// For `receipt_gap_mismatch`: whether a receipt written under
    /// `ledger_fingerprint` would pass against the same ledger (true for
    /// ledgers `ripr reports gap-ledger` writes, whose fingerprint is the
    /// record's canonical id).
    pub(crate) rewrite_passes: bool,
}

impl ReceiptCheckReport {
    /// The refusal for a failed cross-reference, naming the state and a
    /// remediation for it, or `None` when it passed.
    ///
    /// Rewriting a receipt under the same id, or passing `--gap`, reproduces
    /// the same failure, so neither is prescribed. Deleting the stale receipt
    /// always exits to the designed `receipt_missing` state.
    pub(crate) fn failure_advice(&self) -> Option<String> {
        let path = &self.receipt_path;
        let id = &self.receipt_gap_id;
        match self.cross_ref {
            ReceiptCrossRefResult::NotAvailable | ReceiptCrossRefResult::ReceiptOk => None,
            ReceiptCrossRefResult::OrphanReceipt => Some(format!(
                "receipt cross-reference failed: orphan_receipt; no gap in this ledger has id `{id}`, and rewriting the receipt under that id fails the same way; \
                 if the gap was fixed or removed, delete the stale receipt `{path}` (no receipt is the `receipt_missing` state); \
                 if the gap still exists, regenerate the ledger with `ripr reports gap-ledger` and check again"
            )),
            ReceiptCrossRefResult::ReceiptGapMismatch => {
                let fingerprint = self.ledger_fingerprint.as_deref().unwrap_or_default();
                if self.rewrite_passes {
                    Some(format!(
                        "receipt cross-reference failed: receipt_gap_mismatch; the ledger lists `{id}` under id `{fingerprint}`; delete the stale receipt `{path}` and write one for that id with \
                         `ripr receipt write --gap {} --verify-command \"<cmd>\" --status <verify_status>`",
                        shell_arg(fingerprint)
                    ))
                } else {
                    Some(format!(
                        "receipt cross-reference failed: receipt_gap_mismatch; the ledger lists `{id}` with fingerprint `{fingerprint}`, and a receipt under that id would not pass either; \
                         regenerate the ledger with `ripr reports gap-ledger`, or delete the stale receipt `{path}`"
                    ))
                }
            }
        }
    }
}

/// [`check_receipt`] with the ids it compared (#16511).
pub(crate) fn check_receipt_report(
    opts: &ReceiptCheckOptions,
) -> Result<ReceiptCheckReport, ReceiptCheckError> {
    let base = opts.root.as_deref().unwrap_or(Path::new(""));
    let resolved = resolve_check_path_from(opts, base)?;
    // Only the canonical default location is root-relative; `--path` is a
    // path the caller typed and is read as typed.
    let path = if opts.path.is_none() {
        crate::output::path::anchor_under_root(base, &resolved)
    } else {
        resolved
    };
    // The path as ripr opens it. `display_path` is a stable identity encoding
    // that escapes `%` again, and a default receipt file name already contains
    // `%XX`; it printed a name no file has (#15899).
    let displayed = crate::output::path::human_path_text(&path.to_string_lossy(), cfg!(windows));

    let content = crate::bounded_input::read_regular_artifact_text(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            let pass_path = if opts.path.is_none() {
                "or pass the receipt file with `--path` if it is stored under another name"
            } else {
                "or pass the correct path"
            };
            // #17768: name the root the default location was read under, so
            // the next step writes where this check looked.
            let root_flag = if base.as_os_str().is_empty() || base == Path::new(".") {
                String::new()
            } else {
                format!(
                    " --root {}",
                    crate::agent::loop_commands::shell_arg(&crate::output::path::human_path(base))
                )
            };
            format!(
                "receipt at {displayed} not found or unreadable. Write one first with \
                 `ripr receipt write{root_flag}` (see `ripr receipt write --help` for the required flags), \
                 {pass_path}"
            )
        } else {
            format!("receipt at {displayed} not found or unreadable: {err}")
        }
    })?;

    let value: serde_json::Value = serde_json::from_str(&content).map_err(|err| {
        format!(
            "receipt at {} is malformed: invalid JSON: {err}; rewrite it with `ripr receipt write`",
            path.display()
        )
    })?;

    if let Err(message) = validate_receipt_structure(&value, &path) {
        if crate::output::agent_receipt::is_agent_workflow_receipt(&value) {
            let next = "ripr agent review-summary";
            let default = crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT;
            // `review-summary` reads only the default workflow receipt, so a
            // receipt checked from another path gets the step that puts it
            // there instead of a runnable route that would review a
            // different (or missing) file.
            if path.ends_with(Path::new(default)) {
                return Err(ReceiptCheckError {
                    message: format!(
                        "receipt at {displayed} is an agent workflow receipt; run `{next}` in the workflow root to review {default}"
                    ),
                    next_command: Some(next),
                });
            }
            return Err(format!(
                "receipt at {displayed} is an agent workflow receipt; `{next}` reviews only {default} in the workflow root, so copy this file to that path before running it"
            )
            .into());
        }
        return Err(message.into());
    }

    // Extract the canonical_gap_id from the validated receipt.
    let canonical_gap_id = value["canonical_gap_id"].as_str().unwrap_or("").to_string();

    // A named `--gap` is a claim about which gap this receipt is for; a
    // receipt for a different gap must not pass as a check of it (#4727).
    if let Some(gap) = opts.gap.as_deref()
        && gap != canonical_gap_id
    {
        return Err(format!(
            "receipt at {} is for canonical_gap_id `{canonical_gap_id}`, not the requested --gap `{gap}`",
            path.display()
        )
        .into());
    }

    // Cross-reference against the ledger when provided.
    let (cross_ref, ledger_fingerprint, rewrite_passes) =
        cross_reference_receipt(&canonical_gap_id, opts.ledger.as_deref())?;

    let mut message = format!(
        "receipt at {} is structurally valid; cross_reference: {} ({})",
        path.display(),
        cross_ref.as_str(),
        cross_ref.meaning()
    );
    // A ledger-printed receipt command records `--status not_run`; the
    // receipt says nothing passed until it is rewritten after verifying.
    if value["verify_status"].as_str() == Some("not_run") {
        message.push_str(not_run_rewrite_hint());
    }
    Ok(ReceiptCheckReport {
        message,
        cross_ref,
        receipt_path: displayed,
        receipt_gap_id: canonical_gap_id,
        verify_status: value["verify_status"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        ledger_fingerprint,
        rewrite_passes,
    })
}

/// The verify status recorded by the canonical receipt `ripr receipt write`
/// keeps for `canonical_gap_id` under `root` (#20523). `None` when there is no
/// receipt there, or when `receipt check` would refuse it.
pub(crate) fn recorded_verify_status(root: &Path, canonical_gap_id: &str) -> Option<String> {
    check_receipt_report(&ReceiptCheckOptions {
        gap: Some(canonical_gap_id.to_string()),
        path: None,
        ledger: None,
        json: false,
        root: Some(root.to_path_buf()),
    })
    .ok()
    .map(|report| report.verify_status)
}

/// The step that turns a `not_run` receipt into a verification record: run
/// its verify command, then rewrite it with the observed status. It names no
/// shell command, so a recorded verify command is never re-quoted here.
fn not_run_rewrite_hint() -> &'static str {
    "; verify_status is not_run, so it records no verification yet: run its verify_command, \
     then rewrite it with `ripr receipt write` using the same --gap, --verify-command and --out, and \
     `--status passed` (or `--status failed`)"
}

/// Cross-reference a receipt's `canonical_gap_id` against the live gap set in
/// a gap-decision-ledger JSON file.
///
/// Returns `NotAvailable` when `ledger_path` is `None`. This is the
/// fail-closed sentinel: absence of the ledger is NOT evidence that the
/// receipt is valid/fresh. A ledger that was named but cannot be read or
/// parsed is an error (exit 2): the requested cross-reference could not be
/// completed, and reporting `not_available` with exit 0 would let a typo in
/// `--ledger` pass as a successful check (#4727).
///
/// For `receipt_gap_mismatch` it also returns the record's fingerprint and
/// whether a receipt written under that fingerprint would pass (#16511).
fn cross_reference_receipt(
    canonical_gap_id: &str,
    ledger_path: Option<&Path>,
) -> Result<(ReceiptCrossRefResult, Option<String>, bool), String> {
    let Some(path) = ledger_path else {
        return Ok((ReceiptCrossRefResult::NotAvailable, None, false));
    };

    let contents = crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        let displayed = crate::output::path::display_path(path);
        if err.kind() == std::io::ErrorKind::NotFound {
            format!(
                "receipt check --ledger {displayed} unreadable: not found. Generate it first \
                 (for example `ripr reports gap-ledger --root . \
                 --repo-exposure target/ripr/reports/repo-exposure.json --out gap-ledger.json`), \
                 or pass the correct path"
            )
        } else {
            format!("receipt check --ledger {displayed} unreadable: {err}")
        }
    })?;

    let records = parse_gap_records_json(&contents).map_err(|err| {
        format!(
            "receipt check --ledger {} is not a gap decision ledger: {err}; pass the ledger written by `ripr reports gap-ledger`",
            path.display()
        )
    })?;

    Ok(match ledger_verdict(&records, canonical_gap_id) {
        (ReceiptCrossRefResult::ReceiptGapMismatch, Some(fp)) => {
            // Name the fingerprint as a repair only when a receipt written
            // under it would pass against this same ledger (#16511).
            let rewrite_passes = matches!(
                ledger_verdict(&records, fp),
                (ReceiptCrossRefResult::ReceiptOk, _)
            );
            (
                ReceiptCrossRefResult::ReceiptGapMismatch,
                Some(fp.to_string()),
                rewrite_passes,
            )
        }
        (verdict, _) => (verdict, None, false),
    })
}

/// The cross-reference verdict for one receipt id against parsed ledger
/// records, with the matched record's differing fingerprint on mismatch.
fn ledger_verdict<'a>(
    records: &'a [crate::output::gap_decision_ledger::GapRecord],
    canonical_gap_id: &str,
) -> (ReceiptCrossRefResult, Option<&'a str>) {
    // Search the live gap set for the receipt's canonical_gap_id.
    // We match on canonical_gap_id (primary) or gap_id (secondary).
    let matched = records.iter().find(|r| {
        (!r.canonical_gap_id.is_empty() && r.canonical_gap_id == canonical_gap_id)
            || (!r.gap_id.is_empty() && r.gap_id == canonical_gap_id)
    });

    match matched {
        None => (ReceiptCrossRefResult::OrphanReceipt, None),
        Some(record) => {
            // If the record carries a dedupe_fingerprint, compare it against
            // the canonical_gap_id the receipt holds.  A mismatch means the
            // gap moved or changed identity.  If no fingerprint is available
            // we accept the match as-is (receipt_ok) — we do NOT invent a
            // fingerprint that doesn't exist in the data.
            match record
                .anchor
                .as_ref()
                .and_then(|a| a.dedupe_fingerprint.as_deref())
                .filter(|fp| !fp.is_empty() && *fp != canonical_gap_id)
            {
                Some(fp) => (ReceiptCrossRefResult::ReceiptGapMismatch, Some(fp)),
                None => (ReceiptCrossRefResult::ReceiptOk, None),
            }
        }
    }
}

/// Return the output path for a receipt write operation.
pub(crate) fn receipt_out_path(opts: &ReceiptWriteOptions) -> PathBuf {
    match &opts.out {
        Some(p) => p.clone(),
        None => receipt_default_path(&opts.canonical_gap_id),
    }
}

const RECEIPT_DEFAULT_DIRECTORY: &str = "target/ripr/receipts";
const MAX_RECEIPT_DEFAULT_PATH_LEN: usize = 260;
const RECEIPT_DEFAULT_DIRECTORY_WITH_SEPARATOR_LEN: usize = RECEIPT_DEFAULT_DIRECTORY.len() + 1;
const RECEIPT_FILENAME_EXTENSION_LEN: usize = ".json".len();
const MAX_RECEIPT_FILENAME_COMPONENT_LEN: usize =
    MAX_RECEIPT_DEFAULT_PATH_LEN - RECEIPT_DEFAULT_DIRECTORY_WITH_SEPARATOR_LEN;
const MAX_RECEIPT_FILENAME_STEM_LEN: usize =
    MAX_RECEIPT_FILENAME_COMPONENT_LEN - RECEIPT_FILENAME_EXTENSION_LEN;
const RECEIPT_FILENAME_HASH_HEX_LEN: usize = 64;

pub(crate) fn receipt_default_path(canonical_gap_id: &str) -> PathBuf {
    receipt_path_in(Path::new(RECEIPT_DEFAULT_DIRECTORY), canonical_gap_id)
}

/// The same bounded filename under a caller-selected receipt directory.
pub(crate) fn receipt_path_in(directory: &Path, canonical_gap_id: &str) -> PathBuf {
    directory.join(format!(
        "{}.json",
        bounded_receipt_file_stem(canonical_gap_id)
    ))
}

fn bounded_receipt_file_stem(canonical_gap_id: &str) -> String {
    let stem = receipt_file_stem(canonical_gap_id);
    if stem.len() <= MAX_RECEIPT_FILENAME_STEM_LEN {
        return stem;
    }

    let digest = format!("{:x}", Sha256::digest(canonical_gap_id.as_bytes()));
    let suffix_len = 1 + RECEIPT_FILENAME_HASH_HEX_LEN;
    let prefix_limit = MAX_RECEIPT_FILENAME_STEM_LEN - suffix_len;
    let prefix_len = complete_percent_encoded_prefix_len(&stem, prefix_limit);
    format!(
        "{}~{}",
        &stem[..prefix_len],
        &digest[..RECEIPT_FILENAME_HASH_HEX_LEN]
    )
}

fn complete_percent_encoded_prefix_len(encoded: &str, limit: usize) -> usize {
    let mut prefix_limit = limit.min(encoded.len());
    while prefix_limit > 0 && !encoded.is_char_boundary(prefix_limit) {
        prefix_limit -= 1;
    }
    let prefix = &encoded[..prefix_limit];
    match prefix.rfind('%') {
        Some(percent) if percent + 3 > prefix_limit => percent,
        _ => prefix_limit,
    }
}

/// Derive the filesystem-safe receipt file stem for a canonical gap id.
///
/// Canonical gap ids commonly contain `:`-delimited segments (for example
/// `gap:rust:pricing:aabbccdd`), and `:` is not valid in a Windows filename.
/// The receipt's JSON content keeps the canonical gap id unchanged; only its
/// filesystem representation is made portable by percent-encoding the escape
/// character `%` itself and every character that is unsafe in filenames
/// (`< > : " / \ | ? *` and ASCII control characters) as `%XX` (uppercase
/// hex of the UTF-8 code point). The encoding is injective — distinct gap
/// ids never collide on one file name — deterministic, and applied on every
/// platform, so `receipt write` and `receipt check` resolve the same default
/// path everywhere.
fn receipt_file_stem(canonical_gap_id: &str) -> String {
    let mut stem = String::with_capacity(canonical_gap_id.len());
    for c in canonical_gap_id.chars() {
        if c == '%'
            || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || c.is_ascii_control()
        {
            stem.push_str(&format!("%{:02X}", c as u32));
        } else {
            stem.push(c);
        }
    }
    stem
}

// ── internal helpers ──────────────────────────────────────────────────────────

fn validate_write_options(opts: &ReceiptWriteOptions) -> Result<(), String> {
    if opts.canonical_gap_id.trim().is_empty() {
        return Err("receipt write requires a canonical_gap_id; re-run with `--gap <canonical_gap_id>` (`ripr receipt --help` shows the full command)".to_string());
    }
    if opts.verify_command.trim().is_empty() {
        return Err("receipt write requires --verify-command; pass the command you ran to verify, as `--verify-command <cmd>`".to_string());
    }
    if opts.verify_status.trim().is_empty() {
        return Err(format!(
            "receipt requires --status ({}); pass one of them",
            VALID_VERIFY_STATUSES.join("|")
        ));
    }
    if !VALID_VERIFY_STATUSES.contains(&opts.verify_status.as_str()) {
        return Err(format!(
            "invalid --status {:?}; valid values are: {}; pass one of them",
            opts.verify_status,
            VALID_VERIFY_STATUSES.join(", ")
        ));
    }
    if let Some(current_head) = opts.current_head.as_deref() {
        validate_current_head(current_head)?;
        // Bind current_head to the actual git HEAD (#1941): when root is
        // provided, verify the caller's --current-head matches what git
        // actually reports. This prevents a caller from stamping an
        // arbitrary SHA on the receipt.
        if let Some(root) = opts.root.as_deref()
            && let Some(actual_head) = resolve_git_head(root)
            && actual_head != current_head
        {
            return Err(format!(
                "receipt --current-head {current_head} does not match the actual git HEAD at {} ({actual_head}); \
                 the receipt must bind to the real commit, not a caller-provided value; pass the output of `git rev-parse HEAD`",
                root.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_current_head(value: &str) -> Result<(), String> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(
            "receipt write --current-head requires a 40-character hexadecimal SHA; pass the output of `git rev-parse HEAD`".to_string(),
        );
    }
    Ok(())
}

/// Cooperative deadline for the receipt HEAD probe (#2303, #4363).
const RECEIPT_HEAD_GIT_DEADLINE: std::time::Duration = std::time::Duration::from_mins(1);

/// Resolve the actual git HEAD SHA at `root` via `git rev-parse HEAD`.
/// Returns `None` when git is unavailable, the root is not a git repo, or
/// the probe exceeds its deadline, so callers can fail open (format-check
/// only) rather than hard-erroring. The spawn goes through the shared
/// `crate::git` deadline and process-owner authority (#4363).
fn resolve_git_head(root: &Path) -> Option<String> {
    resolve_git_head_within(root, RECEIPT_HEAD_GIT_DEADLINE)
}

/// [`resolve_git_head`] with the deadline as a parameter, so a test can
/// prove the deadline reaches the git runner.
fn resolve_git_head_within(root: &Path, deadline: std::time::Duration) -> Option<String> {
    let output =
        crate::git::run_git_output_with_deadline(root, &["rev-parse", "HEAD"], Some(deadline))
            .ok()?;
    if !output.status.success() {
        return None;
    }
    let head = String::from_utf8(output.stdout).ok()?;
    let trimmed = head.trim();
    if trimmed.len() == 40 && trimmed.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn validate_receipt_structure(value: &serde_json::Value, path: &Path) -> Result<(), String> {
    let required_fields = [
        "schema_version",
        "tool",
        "kind",
        "canonical_gap_id",
        "verify_command",
        "verify_status",
        "current_head",
        "written_at",
    ];

    for field in &required_fields {
        if value.get(field).is_none() {
            if *field == "current_head" {
                return Err(missing_current_head_error(value, path));
            }
            return Err(format!(
                "receipt at {} is malformed: missing required field `{field}`; rewrite it with `ripr receipt write`",
                path.display()
            ));
        }
    }

    // #14291: the identity fields must name exactly the record this ripr
    // writes and reads. The receipt lifecycle reader already requires these
    // values, so a receipt that passed here on shape alone would read as no
    // receipt there.
    for (field, expected) in [
        ("kind", "receipt"),
        ("tool", "ripr"),
        ("schema_version", RECEIPT_SCHEMA_VERSION),
    ] {
        let found = &value[field];
        if found.as_str() != Some(expected) {
            return Err(format!(
                "receipt at {} is not a ripr receipt this version reads: `{field}` is {}, expected {expected:?}; {}; check the path, or rewrite the receipt with `ripr receipt write`",
                path.display(),
                describe_untrusted_value(found),
                identity_refusal_reason(field)
            ));
        }
    }

    // A present `canonical_gap_id` must be a nonblank string: SPEC-0079 binds
    // a receipt to a gap identity, and `check_receipt` must not coerce a
    // null/numeric/blank value to "" and then report structural validity.
    match value["canonical_gap_id"].as_str() {
        Some(id) if !id.trim().is_empty() => {}
        Some(_) => {
            return Err(format!(
                "receipt at {} is malformed: `canonical_gap_id` must not be blank; rewrite it with `ripr receipt write --gap <canonical_gap_id> ...`",
                path.display()
            ));
        }
        None => {
            return Err(format!(
                "receipt at {} is malformed: `canonical_gap_id` must be a string; rewrite it with `ripr receipt write --gap <canonical_gap_id> ...`",
                path.display()
            ));
        }
    }

    if value["verify_command"]
        .as_str()
        .is_none_or(|command| command.trim().is_empty())
    {
        return Err(format!(
            "receipt at {} is malformed: `verify_command` must be a nonblank string; see `ripr receipt write --help` to rewrite the receipt",
            path.display()
        ));
    }

    // Validate verify_status is a known value.
    let status = value["verify_status"].as_str().ok_or_else(|| {
        format!(
            "receipt at {} is malformed: `verify_status` must be a string; rewrite it with `ripr receipt write`",
            path.display()
        )
    })?;

    if !VALID_VERIFY_STATUSES.contains(&status) {
        return Err(format!(
            "receipt at {} is malformed: `verify_status` {status:?} is not a valid value; \
             expected one of: {}; rewrite it with `ripr receipt write --status <value>`",
            path.display(),
            VALID_VERIFY_STATUSES.join(", ")
        ));
    }

    let current_head = value["current_head"].as_str().ok_or_else(|| {
        format!(
            "receipt at {} is malformed: `current_head` must be a string; rewrite it with `ripr receipt write`",
            path.display()
        )
    })?;
    validate_current_head(current_head).map_err(|err| {
        format!(
            "receipt at {} is malformed: invalid `current_head`: {err}; rewrite it with `ripr receipt write`",
            path.display()
        )
    })?;

    Ok(())
}

/// A short, printable description of an untrusted JSON value for an error
/// message: a short printable string is echoed, anything else is named by its
/// shape so the file's content never floods or corrupts the terminal.
fn describe_untrusted_value(value: &serde_json::Value) -> String {
    const MAX_ECHO_CHARS: usize = 32;
    match value {
        serde_json::Value::String(text)
            if text.chars().count() <= MAX_ECHO_CHARS
                && text.chars().all(|ch| !ch.is_control()) =>
        {
            format!("{text:?}")
        }
        serde_json::Value::String(_) => "a long or non-printable string".to_string(),
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(_) => "a boolean".to_string(),
        serde_json::Value::Number(_) => "a number".to_string(),
        serde_json::Value::Array(_) => "an array".to_string(),
        serde_json::Value::Object(_) => "an object".to_string(),
    }
}

/// Why a receipt whose identity field names another record is refused.
fn identity_refusal_reason(field: &str) -> &'static str {
    match field {
        "schema_version" => "this ripr reads only that schema",
        _ => {
            "`receipt check` reads only receipts written by `ripr receipt write`, not an agent repair receipt or another tool's record"
        }
    }
}

/// A receipt without `current_head` predates HEAD binding: ripr 0.10 and
/// earlier wrote the same `schema_version` without it (#4737). It stays
/// rejected, because nothing binds it to a revision, but the error says why
/// and how to replace it instead of only calling it malformed.
fn missing_current_head_error(value: &serde_json::Value, path: &Path) -> String {
    let gap = value["canonical_gap_id"]
        .as_str()
        .unwrap_or("<canonical_gap_id>");
    let verify_command = value["verify_command"].as_str().unwrap_or("<cmd>");
    format!(
        "receipt at {} is malformed: missing required field `current_head`; receipts written by \
         ripr 0.10 or earlier do not record the repository HEAD and cannot be checked. After \
         re-running the verify command, rewrite it at the current HEAD: ripr receipt write \
         --gap {} --verify-command {} --status <passed|failed|not_run|unknown> --out {}",
        path.display(),
        shell_arg(gap),
        shell_arg(verify_command),
        shell_arg(&path.display().to_string())
    )
}

/// The path `ripr receipt write` used before default file names were
/// percent-encoded (0.10 and earlier): the raw canonical gap id joined onto
/// the receipts directory. 0.10 created a directory for every `/` in the id,
/// so the receipt for an ordinary Rust gap (`gap:rust:src/lib.rs:...`) sits
/// in a nested path below the receipts directory (#15899).
///
/// Only an id whose every component is an ordinary name qualifies: no empty
/// id, no root, drive prefix or `..`, no backslash and no control character.
/// That is the lexical half of the confinement; `legacy_receipt_is_confined`
/// is the filesystem half.
fn legacy_receipt_default_path(canonical_gap_id: &str) -> Option<PathBuf> {
    if canonical_gap_id.is_empty()
        || canonical_gap_id
            .chars()
            .any(|c| c == '\\' || c.is_control())
    {
        return None;
    }
    let ordinary_names_only = Path::new(canonical_gap_id)
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)));
    if !ordinary_names_only {
        return None;
    }
    let legacy = PathBuf::from(RECEIPT_DEFAULT_DIRECTORY).join(format!("{canonical_gap_id}.json"));
    (legacy != receipt_default_path(canonical_gap_id)).then_some(legacy)
}

/// Whether the 0.10 receipt at `legacy` is a file that really lives inside
/// the receipts directory. Both sides are canonicalized, so a link anywhere
/// on the nested path that leads out of the directory is refused, while a
/// `target` directory that is itself a link still works.
fn legacy_receipt_is_confined(base: &Path, legacy: &Path) -> bool {
    let directory = std::fs::canonicalize(base.join(RECEIPT_DEFAULT_DIRECTORY));
    let receipt = std::fs::canonicalize(base.join(legacy));
    match (directory, receipt) {
        (Ok(directory), Ok(receipt)) => receipt.starts_with(&directory) && receipt.is_file(),
        _ => false,
    }
}

#[cfg(test)]
fn resolve_check_path(opts: &ReceiptCheckOptions) -> Result<PathBuf, String> {
    resolve_check_path_from(opts, Path::new(""))
}

/// `base` is the directory the relative default paths resolve against (the
/// process working directory in production).
fn resolve_check_path_from(opts: &ReceiptCheckOptions, base: &Path) -> Result<PathBuf, String> {
    match (&opts.path, &opts.gap) {
        (Some(p), _) => Ok(p.clone()),
        (None, Some(gap)) => {
            let current = receipt_default_path(gap);
            // `symlink_metadata`, not `exists`: a dangling link at the current
            // path is still the current receipt, and reading it must report
            // that failure rather than fall back to an older file.
            if std::fs::symlink_metadata(base.join(&current)).is_ok() {
                return Ok(current);
            }
            // #4737, #15899: a receipt written by ripr 0.10 sits at the raw
            // gap-id path. Resolve it so the check reports what is wrong with
            // it rather than claiming no receipt exists.
            Ok(legacy_receipt_default_path(gap)
                .filter(|legacy| legacy_receipt_is_confined(base, legacy))
                .unwrap_or(current))
        }
        (None, None) => Err(
            "receipt check requires --path <receipt_path> or --gap <canonical_gap_id>; pass one of them".to_string(),
        ),
    }
}

/// Last second `written_at` can spell with a four-digit year.
const MAX_WRITTEN_AT_SECS: u64 = 253_402_300_799;

/// The receipt's `written_at`: the `RIPR_GENERATED_AT` pin when set, so two
/// writes of one receipt repeat byte for byte (#14230), else the wall clock.
fn written_at_rfc3339() -> Result<String, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = match crate::agent::artifact::pinned_generated_at_unix_ms()? {
        Some(millis) if millis / 1_000 > MAX_WRITTEN_AT_SECS => {
            return Err(format!(
                "RIPR_GENERATED_AT=unix_ms:{millis} is past year 9999, which a receipt's written_at cannot spell; use an earlier stamp or unset it"
            ));
        }
        Some(millis) => millis / 1_000,
        None => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| format!("system clock before unix epoch: {err}"))?
            .as_secs(),
    };
    // Format as ISO 8601 / RFC 3339 UTC without external deps.
    let (year, month, day, hour, minute, second) = seconds_to_ymdhms(secs);
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn seconds_to_ymdhms(mut secs: u64) -> (u64, u64, u64, u64, u64, u64) {
    let second = secs % 60;
    secs /= 60;
    let minute = secs % 60;
    secs /= 60;
    let hour = secs % 24;
    secs /= 24;

    // Days since 1970-01-01 (Gregorian proleptic calendar).
    let mut days = secs;
    let mut year = 1970u64;
    loop {
        let days_in_year = if is_leap(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }
    let leap = is_leap(year);
    let months = [
        31u64,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1u64;
    for &m in &months {
        if days < m {
            break;
        }
        days -= m;
        month += 1;
    }
    let day = days + 1;
    (year, month, day, hour, minute, second)
}

fn is_leap(year: u64) -> bool {
    year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100))
}

#[cfg(test)]
mod tests;
