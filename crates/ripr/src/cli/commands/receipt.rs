//! Arg-parsing and dispatch for `ripr receipt write / check`.
//!
//! This is the CLI adapter layer only.  All write/check logic lives in
//! `crate::app::receipt`.  This module is responsible for argument parsing
//! and calling into the app layer.

use crate::app::receipt::{
    RECEIPT_SCHEMA_VERSION, ReceiptCheckOptions, ReceiptCrossRefResult, ReceiptWriteOptions,
    check_receipt_report, receipt_out_path, validate_current_head, write_receipt,
};
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

// ── top-level receipt command ─────────────────────────────────────────────────

pub(in crate::cli) fn run_receipt(args: &[String]) -> Result<(), String> {
    match args.first().map(|s| s.as_str()) {
        None | Some("--help" | "-h") => {
            print_receipt_help();
            Ok(())
        }
        Some("write") => run_receipt_write(&args[1..]),
        Some("check") => run_receipt_check(&args[1..]),
        Some(other) => Err(unknown_value(
            "receipt subcommand",
            other,
            &["write", "check"],
        )),
    }
}

// ── receipt write ─────────────────────────────────────────────────────────────

fn run_receipt_write(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_receipt_write_help();
        return Ok(());
    }

    let mut opts = parse_receipt_write_options(args)?;
    // #17768: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept), so the HEAD binding, the default receipts directory
    // and a relative `--out` all use that root, not the current directory.
    let mut root = opts.root.clone().unwrap_or_else(|| PathBuf::from("."));
    super::check::resolve_implicit_command_root(&mut root, opts.root.is_some())?;
    // #15249: a root that is not a directory is the shared root refusal,
    // before the git HEAD lookup or any receipt write.
    crate::cli::commands_context::ensure_command_root_dir(&root, "receipt write")?;
    // Receipts land under `target/ripr/receipts`, never the cache, so an
    // explicit `RIPR_CACHE_DIR` must not waive the link check (#11477).
    crate::atomic_file::ensure_report_output_contained(&root)?;
    opts.root = Some(root.clone());
    let rendered = write_receipt(&opts)?;

    let path = output::path::anchor_under_root(&root, &receipt_out_path(&opts));

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}; check that you can write there, or pass a different `--out` path", parent.display()))?;
    }

    crate::atomic_file::write(&path, rendered.as_bytes(), "receipt").map_err(|err| {
        format!(
            "write {} failed: {err}",
            output::outcome::display_path(&path)
        )
    })?;

    // The file is always written. stdout carries the JSON document only under
    // `--json`; otherwise it is the one `Wrote <path>` line (#17769).
    if opts.json {
        print!("{rendered}");
    } else {
        println!("Wrote {}", output::path::human_path(&path));
    }
    Ok(())
}

// ── receipt check ─────────────────────────────────────────────────────────────

fn resolve_check_root(root: &mut PathBuf, explicit: bool) -> Result<(), String> {
    super::check::resolve_implicit_command_root(root, explicit)?;
    if explicit {
        crate::cli::commands_context::ensure_command_root_dir(root, "receipt check")?;
    }
    Ok(())
}

fn run_receipt_check(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_receipt_check_help();
        return Ok(());
    }

    let mut opts = parse_receipt_check_options(args)?;
    // #17768: the default `--gap` receipt location is read under the resolved
    // root, the one `receipt write` wrote to; `--path` and `--ledger` are read
    // as typed.
    // Resolve only when that default location is used: with `--path`, a
    // positional path or `--ledger` alone the root has nothing to decide.
    if opts.path.is_none() && opts.gap.is_some() {
        let explicit = opts.root.is_some();
        let mut root = opts.root.take().unwrap_or_else(|| PathBuf::from("."));
        // #15260: a root that cannot be used under `--json` is the shared
        // refusal document, like an unusable receipt below.
        resolve_check_root(&mut root, explicit)
            .map_err(|message| crate::cli::usage_refusal::input_unusable(None, &message))?;
        opts.root = Some(root);
    } else {
        opts.root = None;
    }
    let names_a_receipt = opts.path.is_some() || opts.gap.is_some();
    let report = check_receipt_report(&opts).map_err(|error| {
        if names_a_receipt {
            crate::cli::usage_refusal::input_unusable_with_next(
                None,
                &error.message,
                error.next_command,
            )
        } else {
            error.message
        }
    })?;
    if opts.json {
        // Machine-readable mode: one JSON document carrying the typed
        // cross-reference verdict. The human sentence stays the default.
        let rendered = render_receipt_check_json(&report.message, &report.cross_ref)?;
        print!("{rendered}");
    } else {
        println!("{}", report.message);
    }

    // Non-zero exit when the cross-reference reveals a real problem
    // (orphan_receipt or receipt_gap_mismatch). The advice is state-specific
    // and names the ids compared (#16511).
    if let Some(refusal) = report.failure_advice() {
        return Err(refusal);
    }
    Ok(())
}

/// Render the `ripr receipt check --json` document: the typed cross-reference
/// verdict serialized with the same vocabulary the app layer uses
/// (`ReceiptCrossRefResult::as_str`).
fn render_receipt_check_json(
    msg: &str,
    cross_ref: &ReceiptCrossRefResult,
) -> Result<String, String> {
    let value = serde_json::json!({
        "schema_version": RECEIPT_SCHEMA_VERSION,
        "ok": !cross_ref.is_error(),
        "cross_reference": {
            "kind": cross_ref.as_str(),
            "detail": msg,
        }
    });
    output::json::render_pretty_with_newline(&value, "receipt check")
}

// ── option parsers ────────────────────────────────────────────────────────────

pub(in crate::cli) fn parse_receipt_write_options(
    args: &[String],
) -> Result<ReceiptWriteOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "receipt write",
        &[
            "--gap",
            "--packet",
            "--verify-command",
            "--status",
            "--current-head",
            "--out",
        ],
        &["--root"],
    )?;
    let mut canonical_gap_id: Option<String> = None;
    let mut packet_id: Option<String> = None;
    let mut verify_command: Option<String> = None;
    let mut verify_status: Option<String> = None;
    let mut current_head: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut root: Option<PathBuf> = None;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gap" => {
                i += 1;
                let value = expect_value(args, i, "--gap")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap",
                        "receipt write requires a canonical_gap_id; re-run with `--gap <canonical_gap_id>` (`ripr receipt --help` shows the full command)",
                    ));
                }
                canonical_gap_id = Some(value.to_string());
            }
            "--packet" => {
                i += 1;
                let value = expect_value(args, i, "--packet")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--packet",
                        "receipt write --packet requires a non-empty packet ID; pass a value right after --packet",
                    ));
                }
                packet_id = Some(value.to_string());
            }
            "--verify-command" => {
                i += 1;
                let value = expect_value(args, i, "--verify-command")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--verify-command",
                        "receipt write requires --verify-command; add `--verify-command` to the command",
                    ));
                }
                verify_command = Some(value.to_string());
            }
            "--status" => {
                i += 1;
                let value = expect_value(args, i, "--status")?;
                verify_status = Some(value.to_string());
            }
            "--current-head" => {
                i += 1;
                let value = expect_value(args, i, "--current-head")?;
                validate_current_head(value)?;
                current_head = Some(value.to_string());
            }
            "--out" => {
                i += 1;
                let value = expect_value(args, i, "--out")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--out",
                        "receipt write --out requires a non-empty path; pass a value right after --out",
                    ));
                }
                out = Some(PathBuf::from(value));
            }
            "--json" => json = true,
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                let reconciled = reconcile_root(
                    root.as_deref().unwrap_or(Path::new(".")),
                    root.is_some(),
                    value,
                    "receipt write",
                )?;
                root = Some(reconciled);
            }
            other => return Err(unknown_argument("receipt write", other)),
        }
        i += 1;
    }

    let canonical_gap_id = canonical_gap_id.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--gap",
            "receipt write requires a canonical_gap_id; re-run with `--gap <canonical_gap_id>` (`ripr receipt --help` shows the full command)",
        )
    })?;
    let verify_command = verify_command.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--verify-command",
            "receipt write requires --verify-command; add `--verify-command` to the command",
        )
    })?;
    let verify_status = verify_status
        .ok_or_else(|| crate::cli::usage_refusal::missing_required("--status", "receipt requires --status (passed|failed|not_run|unknown); pass one of those values, such as `--status passed`"))?;

    Ok(ReceiptWriteOptions {
        canonical_gap_id,
        packet_id,
        verify_command,
        verify_status,
        current_head,
        out,
        json,
        root,
    })
}

pub(in crate::cli) fn parse_receipt_check_options(
    args: &[String],
) -> Result<ReceiptCheckOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "receipt check",
        &["--gap", "--path", "--ledger"],
        &["--root"],
    )?;
    let mut gap: Option<String> = None;
    let mut path: Option<PathBuf> = None;
    let mut ledger: Option<PathBuf> = None;
    let mut root: Option<PathBuf> = None;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--gap" => {
                i += 1;
                let value = expect_value(args, i, "--gap")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap",
                        "receipt check --gap requires a non-empty canonical_gap_id; pass a value right after --gap",
                    ));
                }
                gap = Some(value.to_string());
            }
            "--path" => {
                i += 1;
                let value = expect_value(args, i, "--path")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--path",
                        "receipt check --path requires a non-empty path; pass a value right after --path",
                    ));
                }
                path = Some(PathBuf::from(value));
            }
            "--ledger" => {
                i += 1;
                let value = expect_value(args, i, "--ledger")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--ledger",
                        "receipt check --ledger requires a non-empty path to a gap-decision-ledger JSON file; pass a value right after --ledger",
                    ));
                }
                ledger = Some(PathBuf::from(value));
            }
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                root = Some(reconcile_root(
                    root.as_deref().unwrap_or(Path::new(".")),
                    root.is_some(),
                    value,
                    "receipt check",
                )?);
            }
            // Also allow a bare positional path argument (spec: `ripr receipt check [<path-or-dir>]`).
            other if !other.starts_with('-') => {
                if path.is_some() {
                    return Err(
                        "receipt check: multiple positional path arguments are not supported"
                            .to_string(),
                    );
                }
                path = Some(PathBuf::from(other));
            }
            "--json" => json = true,
            other => return Err(unknown_argument("receipt check", other)),
        }
        i += 1;
    }

    Ok(ReceiptCheckOptions {
        gap,
        path,
        ledger,
        json,
        root,
    })
}

// ── help text ─────────────────────────────────────────────────────────────────

fn print_receipt_help() {
    println!(
        "{}",
        help::render_command_help(RECEIPT_HELP, &["receipt check", "receipt write"])
    );
}

fn print_receipt_write_help() {
    println!("{}", help::render_command_help(RECEIPT_WRITE_HELP, &[]));
}

fn print_receipt_check_help() {
    println!("{}", help::render_command_help(RECEIPT_CHECK_HELP, &[]));
}

pub(in crate::cli) const RECEIPT_HELP: &str = r#"Write and validate canonical repair receipts.

Usage: ripr receipt <subcommand>

Subcommands:
  write    Author a receipt JSON for a completed repair attempt.
             Options:
               --current-head <SHA>  Optional asserted HEAD; must match the
                                     actual repository HEAD.
  check    Structurally validate a receipt JSON file.

Use `ripr receipt check` on a canonical gap receipt from `ripr receipt write`.
For the workflow receipt at target/ripr/reports/agent-receipt.json from
`ripr continue` or `ripr agent receipt`, use `ripr agent review-summary`.

Run `ripr receipt write --help` or `ripr receipt check --help` for details.
"#;

pub(in crate::cli) const RECEIPT_WRITE_HELP: &str = r#"Author a canonical repair receipt for a completed gap repair attempt.

Usage: ripr receipt write --gap <canonical_gap_id> [--packet <packet_id>]
                          --verify-command "<cmd>" --status <verify_status>
                          [--root <path>] [--out <path>] [--json]

Options:
  --gap ID              The canonical_gap_id this receipt closes. Required.
  --packet ID           The repair packet the agent acted on. Optional; records
                        null when not available.
  --verify-command CMD  The exact shell command run to verify the repair.
                        Required.
  --status STATUS       Outcome of the verify command. Required.
                        Valid values: passed, failed, not_run, unknown.
  --current-head SHA    Optional 40-character hex SHA asserted as the repository
                        HEAD at write time. The receipt writer validates this
                        sha against the actual git HEAD at the resolved root
                        and rejects mismatches.
  --root PATH           Repository root. Defaults to the current directory,
                        then walks up to the enclosing workspace or package, or
                        the git top level; `--root .` pins this directory. The
                        receipt binds to the git HEAD at this root;
                        --current-head is compared against the HEAD at this
                        root and a mismatch is rejected. The default receipt
                        path and a relative --out resolve against this root.
  --out PATH            Write receipt JSON to this path; a relative path
                        resolves against the resolved root. When omitted,
                        writes to
                        <root>/target/ripr/receipts/<canonical_gap_id>.json with
                        filename-unsafe characters (`:`, etc.) percent-encoded
                        so the default path is portable across platforms. The
                        complete relative default path is capped at 260 bytes;
                        long IDs use a bounded prefix and digest.
  --json                Print the receipt JSON to stdout (also written to --out
                        path). Without --json, stdout is one `Wrote <path>`
                        line.

Fail-closed:
  Missing --gap or --verify-command or --status -> error, no receipt written.
  Invalid --status value -> error listing valid values, no receipt written.

Check the saved gap receipt with `ripr receipt check --gap <canonical_gap_id>`
or, for a custom --out path, `ripr receipt check --path <path>`.
"#;

pub(in crate::cli) const RECEIPT_CHECK_HELP: &str = r#"Validate a canonical gap receipt from `ripr receipt write` against its structure and optionally the live gap set.

Usage: ripr receipt check [--path <receipt_path>] [--gap <canonical_gap_id>]
                          [--ledger <gap-decision-ledger.json>] [--root <path>]
                          [--json]
       ripr receipt check <receipt_path>

Options:
  --path PATH       Path to the receipt JSON file to validate. Give --path or
                    --gap (or a positional path); with neither, check exits 2.
  --root PATH       Repository root. Defaults to the current directory, then
                    walks up to the enclosing workspace or package, or the git
                    top level; `--root .` pins this directory. Only the --gap
                    default location resolves against it; --path and --ledger
                    are read as typed from the current directory.
  --gap ID          Resolve path from canonical location
                    <root>/target/ripr/receipts/<canonical_gap_id>.json with
                    filename-unsafe characters (`:`, etc.) percent-encoded. The
                    complete relative default path is capped at 260 bytes;
                    long IDs use the same bounded prefix and digest.
                    With --path, the receipt's canonical_gap_id must equal
                    ID; a receipt for another gap exits non-zero.
  --ledger PATH     Path to a gap-decision-ledger JSON file.  When provided,
                    cross-references the receipt's canonical_gap_id against the
                    live gap set and classifies the result as:
                      receipt_ok           — gap present in the ledger.
                      orphan_receipt       — gap absent from the ledger (exits non-zero).
                      receipt_gap_mismatch — gap moved/changed identity (exits non-zero).
                    When omitted, cross-reference result is not_available.
                    IMPORTANT: absence of --ledger is NOT interpreted as "receipt ok".
                    A named ledger that cannot be read or parsed exits non-zero.
  --json            Emit one machine-readable JSON document instead of the
                    human sentence:
                      {"schema_version": "0.1", "ok": <bool>,
                       "cross_reference": {"kind": <receipt_ok|orphan_receipt|
                       receipt_gap_mismatch|not_available>, "detail": <message>}}
                    `ok` is true whenever no error verdict was reached; it is
                    also true when no cross-reference was performed at all
                    (kind not_available).  Consumers that require a performed
                    cross-reference must assert kind != "not_available" —
                    `ok` alone does not prove a check ran.
                    Exit codes are unchanged: non-zero still means a structural
                    error, an unreadable --ledger, a --gap mismatch, or an
                    orphan_receipt / receipt_gap_mismatch verdict.

When --gap is provided without --path, the path is resolved from the canonical
location.

Exits 0 when structural validation passes and the cross-reference (if run) is
receipt_ok or not_available (no --ledger given).  Exits non-zero on structural
errors, when a named --ledger cannot be read or parsed, when --gap names a
different gap than the receipt, or when the cross-reference reveals
orphan_receipt or receipt_gap_mismatch.
"#;

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
