//! The `gate check` guidance producer: the same steps the generated CI
//! packet runs (`ripr reports ci-packet`), so the local decision is the one
//! CI reaches (#21568).
//!
//! 1. `ripr check --format json` over the committed `base...HEAD` diff, with
//!    the findings byte budget off;
//! 2. `review-comments --check-output` with that document, so the guidance
//!    carries the run's `analysis_outcome` and an incomplete analysis is not
//!    a pass;
//! 3. when the pull request changed preview-language files and no Rust
//!    production file, the gap-ledger route the packet takes (#17926).

use super::super::{ci_packet, reports_command, review_comments};
use crate::cli::CommandError;
use crate::cli::commands_options::GateOptions;
use crate::output;
use crate::output::json::CHECK_FINDINGS_BYTES_ENV;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The files the producer writes next to the guidance document.
pub(super) struct SidePaths {
    pub(super) check: PathBuf,
    pub(super) gap_ledger: PathBuf,
    pub(super) gap_ledger_md: PathBuf,
}

/// `comments.json` gets `comments.check.json`, `comments.gap-ledger.json`
/// and `comments.gap-ledger.md`.
pub(super) fn side_paths(guidance: &Path) -> SidePaths {
    SidePaths {
        check: guidance.with_extension("check.json"),
        gap_ledger: guidance.with_extension("gap-ledger.json"),
        gap_ledger_md: guidance.with_extension("gap-ledger.md"),
    }
}

/// The side files are overwritten, so none may be a file the gate reads or a
/// file ripr did not write (#21568).
pub(super) fn refuse_unsafe_side_paths(
    side: &SidePaths,
    gate: &GateOptions,
    review_args: &[String],
) -> Result<(), String> {
    let input = &gate.input;
    let suppression = flag_value(review_args, "--suppression-policy").map(PathBuf::from);
    let inputs = [
        ("--labels-json", &input.labels_json),
        ("--baseline", &input.baseline),
        ("--exception-policy", &input.exception_policy),
        ("--acknowledgements", &input.acknowledgements),
        ("--suppression-policy", &suppression),
    ];
    for produced in [&side.check, &side.gap_ledger, &side.gap_ledger_md] {
        let produced_abs = std::path::absolute(produced).map_err(|err| {
            format!("gate check could not resolve --guidance-out: {err}; pass a path whose directory exists")
        })?;
        for (flag, path) in inputs {
            // Gate inputs resolve against --root.
            let Some(path) = path else { continue };
            let read = std::path::absolute(input.root.join(path)).map_err(|err| {
                format!(
                    "gate check could not resolve {flag}: {err}; pass a path whose directory exists"
                )
            })?;
            // Resolved too, so a symlinked input cannot name the side file.
            let same_file = read.canonicalize().is_ok_and(|read| {
                produced_abs
                    .canonicalize()
                    .is_ok_and(|produced| produced == read)
            });
            if same_file || output::path::same_output_leaf(&produced_abs, &read) {
                return Err(format!(
                    "gate check writes {} next to the guidance document, and {flag} names it; choose another --guidance-out or move the {flag} file",
                    output::path::human_path(produced)
                ));
            }
        }
        if produced.exists() && !written_by_ripr(produced) {
            return Err(format!(
                "gate check would overwrite {}, which ripr did not write; move that file or choose another --guidance-out",
                output::path::human_path(produced)
            ));
        }
    }
    Ok(())
}

/// Whether an existing side file is one of ripr's own: its JSON names
/// `tool: ripr`, its Markdown opens with ripr's heading, or a failed run left
/// it empty. Anything unreadable is not ours to replace.
fn written_by_ripr(path: &Path) -> bool {
    let Ok(text) = crate::bounded_input::read_regular_artifact_text(path) else {
        return false;
    };
    if text.trim().is_empty() {
        return true;
    }
    if path.extension().is_some_and(|extension| extension == "md") {
        return text.starts_with("# RIPR") || text.starts_with("# ripr");
    }
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(value) => value.get("tool").and_then(serde_json::Value::as_str) == Some("ripr"),
        // A run stopped mid-write leaves a JSON prefix; ripr writes `tool`
        // among the first fields, so that header still says whose it is.
        Err(error) => error.is_eof() && writes_ripr_header(&text),
    }
}

/// Whether truncated JSON opens the way ripr's own documents do.
fn writes_ripr_header(text: &str) -> bool {
    let head = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .take(96)
        .collect::<String>();
    head.starts_with("{\"schema_version\":") && head.contains("\"tool\":\"ripr\"")
}

/// The last value wins, as in the review-comments parser.
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .rev()
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Write the guidance document `review_args` name.
pub(super) fn produce(review_args: &[String]) -> Result<(), String> {
    let root = flag_value(review_args, "--root").unwrap_or(".");
    let base = flag_value(review_args, "--base")
        .ok_or("gate check requires --base <rev>; pass the pull request's base")?;
    let guidance = flag_value(review_args, "--out")
        .map(PathBuf::from)
        .ok_or("gate check has no guidance path; pass --guidance-out <path>")?;
    let side = side_paths(&guidance);
    // A missing root is review-comments' refusal to make: writing under it
    // first would create it.
    let check = if Path::new(root).is_dir() {
        Some(run_check(root, base, &side.check)?)
    } else {
        None
    };

    let mut seam_route = review_args.to_vec();
    seam_route.extend(["--check-output".to_string(), text(&side.check)]);
    let reviewed = review_comments(&seam_route);
    if let Err(error) = reviewed {
        // A failure that has nothing to do with the check document (no git, a
        // bad base, a missing root) is reported in review-comments' own words,
        // which are the run without that document.
        review_comments(review_args)?;
        // Only the check document was at fault: the child's stderr says why.
        if let Some(check) = &check {
            eprint!("{}", check.stderr);
        }
        let head = flag_value(review_args, "--head").unwrap_or("HEAD");
        let commit =
            |revision| crate::analysis::resolve_base_commit(Path::new(root), Some(revision), None);
        if commit(head) == commit("HEAD") {
            return Err(error);
        }
        return Err(format!(
            "{error}. gate check judges the checked-out HEAD, as the generated CI does: check out {head} and rerun without --head"
        ));
    }
    if let Some(check) = &check {
        eprint!("{}", check.stderr);
    }
    preview_gap_ledger_route(review_args, root, base, &guidance, &side, &seam_route)
}

struct CheckRun {
    stderr: String,
}

/// `ripr check ... > out`, in a child process as the CI packet runs it: the
/// findings byte budget is an environment setting. A nonzero exit is not an
/// error here; `review-comments` reads the document and refuses one that is
/// missing or unusable.
fn run_check(root: &str, base: &str, out: &Path) -> Result<CheckRun, String> {
    let cannot_write = |err: String| {
        format!(
            "gate check cannot write {}: {err}; check you can write to that path, then rerun",
            out.display()
        )
    };
    let exe = std::env::current_exe().map_err(|err| {
        format!("gate check cannot locate the running ripr binary: {err}; install ripr again, or run it by its full path")
    })?;
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|err| cannot_write(err.to_string()))?;
    }
    // Same symlink-refusing owner as the other report writes.
    output::file_write::validate_destination(out).map_err(|err| cannot_write(err.to_string()))?;
    if out.exists() {
        fs::remove_file(out).map_err(|err| cannot_write(err.to_string()))?;
    }
    let file =
        output::file_write::create_exclusive(out).map_err(|err| cannot_write(err.to_string()))?;
    let output = Command::new(exe)
        .args([
            "check",
            "--root",
            root,
            "--base",
            base,
            "--committed",
            "--format",
            "json",
            "--quiet",
        ])
        .env(CHECK_FINDINGS_BYTES_ENV, "0")
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| {
            format!("gate check could not start `ripr check`: {err}; install ripr again, or run it by its full path")
        })?;
    Ok(CheckRun {
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The packet's preview-language step: a base/head report that left changed
/// preview-language files out and had no Rust production file is rendered
/// again from the gap ledger of the same check run. If that fails, the
/// base/head report is written again.
fn preview_gap_ledger_route(
    review_args: &[String],
    root: &str,
    base: &str,
    guidance: &Path,
    side: &SidePaths,
    seam_route: &[String],
) -> Result<(), String> {
    let report = crate::bounded_input::read_regular_artifact_text(guidance)
        .ok()
        .and_then(|report| serde_json::from_str::<serde_json::Value>(&report).ok());
    if !report
        .as_ref()
        .is_some_and(ci_packet::preview_only_seam_report)
    {
        return Ok(());
    }
    let head = flag_value(review_args, "--head").unwrap_or("HEAD");
    let absolute = |path: &Path| {
        std::path::absolute(path).map(|path| text(&path)).map_err(|err| {
            format!("gate check could not resolve --guidance-out: {err}; pass a path whose directory exists")
        })
    };
    let ledger = absolute(&side.gap_ledger)?;
    let ledger_args = [
        "gap-ledger",
        "--root",
        root,
        "--check-output",
        &absolute(&side.check)?,
        "--out",
        &ledger,
        "--out-md",
        &absolute(&side.gap_ledger_md)?,
    ]
    .map(str::to_string);
    // The ledger route takes no --suppression-policy, as in the CI packet.
    let mut card_args = [
        "--root",
        root,
        "--base",
        base,
        "--head",
        head,
        "--gap-ledger",
        &ledger,
        "--out",
        &text(guidance),
    ]
    .map(str::to_string)
    .to_vec();
    if let Some(timeout) = flag_value(review_args, "--timeout-ms") {
        card_args.extend(["--timeout-ms".to_string(), timeout.to_string()]);
    }
    let routed = reports_command(&ledger_args)
        .map_err(|error| match error {
            CommandError::Failure(message)
            | CommandError::Decision(message)
            | CommandError::Interrupted(message) => message,
        })
        .and_then(|()| review_comments(&card_args));
    if let Err(error) = routed {
        eprintln!(
            "ripr gate check: kept the base/head review comments: the gap-ledger route failed ({error})"
        );
        return review_comments(seam_route);
    }
    Ok(())
}
