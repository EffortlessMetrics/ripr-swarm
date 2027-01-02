//! `ripr pr-comments existing` and `ripr pr-comments requests` (#5409): the
//! JSON work on either side of the generated workflow's `gh api` calls.
//! Neither command reads a token or the network; the workflow step that
//! holds `GH_TOKEN` makes every call.

use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::output::ci_summary::gate_verdict::{GATE_DECISION_JSON, GateVerdict};
use crate::output::pr_inline_comment_github::{existing_comments, publish_requests};
use crate::output::pr_summary_comment::{GateState, head_identity_mismatch, summary_request};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

use super::non_empty_string_arg;

const EXISTING: &str = "pr-comments existing";
const REQUESTS: &str = "pr-comments requests";
const SUMMARY: &str = "pr-comments summary";
const DEFAULT_GUIDANCE: &str = "target/ripr/review/comments.json";
const DEFAULT_SUMMARY_DIR: &str = "target/ripr/review/summary";
/// Same line shape as [`REQUESTS_MANIFEST`], for the one summary call.
pub(crate) const SUMMARY_MANIFEST: &str = "summary.tsv";
const DEFAULT_RAW: &str = "target/ripr/review/existing-comments.raw.json";
const DEFAULT_EXISTING_OUT: &str = "target/ripr/review/existing-comments.json";
const DEFAULT_PLAN: &str = "target/ripr/review/comment-publish-plan.json";
const DEFAULT_REQUESTS_DIR: &str = "target/ripr/review/publish";
/// One line per call, in order: method, endpoint after `repos/OWNER/REPO/`,
/// request file, and the message to print once the call succeeds,
/// separated by tabs.
pub(crate) const REQUESTS_MANIFEST: &str = "requests.tsv";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExistingOptions {
    pub(super) root: PathBuf,
    pub(super) raw: PathBuf,
    pub(super) out: PathBuf,
}

pub(super) fn parse_pr_comments_existing_options(
    args: &[String],
) -> Result<ExistingOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        EXISTING,
        &["--raw", "--out"],
        &["--root"],
    )?;
    let mut options = ExistingOptions {
        root: PathBuf::from("."),
        raw: PathBuf::from(DEFAULT_RAW),
        out: PathBuf::from(DEFAULT_EXISTING_OUT),
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        i += 1;
        match flag {
            "--root" => {
                let value = non_empty_string_arg(args, i, flag, EXISTING)?;
                let reconciled = reconcile_root(&options.root, root_explicit, &value, EXISTING)?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--raw" => options.raw = PathBuf::from(non_empty_string_arg(args, i, flag, EXISTING)?),
            "--out" => options.out = PathBuf::from(non_empty_string_arg(args, i, flag, EXISTING)?),
            other => return Err(unknown_argument(EXISTING, other)),
        }
        i += 1;
    }
    validate_out_file(&options.out)?;
    Ok(options)
}

/// Keep the raw `gh api` pages beside the normalized file, through the
/// symlink-refusing advisory writer (a planted leaf link is refused).
fn store_raw_copy(root: &Path, bytes: &[u8]) -> Result<(), String> {
    let raw_copy = root.join(DEFAULT_RAW);
    if let Some(parent) = raw_copy.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("{EXISTING} could not create {}: {err}; check the path exists and you can access it, then rerun", parent.display()))?;
    }
    crate::output::file_write::write(&raw_copy, bytes)
        .map_err(|err| format!("{EXISTING} could not write {}: {err}; check the path exists and you can access it, then rerun", raw_copy.display()))
}

pub(super) fn pr_comments_existing(args: &[String]) -> Result<(), String> {
    let options = parse_pr_comments_existing_options(args)?;
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let pages = if options.raw.as_os_str() == "-" {
        // The workflow pipes `gh api` straight in; keep the raw pages beside
        // the normalized file so the uploaded artifact still shows them.
        let bytes = crate::bounded_input::read_reader(std::io::stdin())
            .map_err(|err| format!("{EXISTING} could not read standard input: {err}; pipe the JSON into the command, or check the step that produces it ran"))?;
        store_raw_copy(&options.root, &bytes)?;
        serde_json::from_slice(&bytes)
            .map_err(|err| format!("{EXISTING}: standard input is not JSON: {err}; pass the JSON the earlier step wrote on standard input"))?
    } else {
        read_json(&options.root.join(&options.raw), EXISTING)?
    };
    let existing = existing_comments(&pages);
    refuse_linked_out_file(&options.root, &options.out)?;
    let out = options.root.join(&options.out);
    write_json(&out, &existing, EXISTING)?;
    let count = existing["comments"].as_array().map_or(0, Vec::len);
    println!(
        "Captured {count} existing RIPR inline comment(s) in {}.",
        options.out.display()
    );
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RequestsOptions {
    pub(super) root: PathBuf,
    pub(super) plan: PathBuf,
    pub(super) out_dir: PathBuf,
    pub(super) pull_request: String,
    pub(super) head_sha: String,
}

pub(super) fn parse_pr_comments_requests_options(
    args: &[String],
) -> Result<RequestsOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats_aliased(
        args,
        REQUESTS,
        &["--plan", "--output-dir", "--pull-request", "--head-sha"],
        &[("--out-dir", "--output-dir")],
        &["--root"],
    )?;
    let mut options = RequestsOptions {
        root: PathBuf::from("."),
        plan: PathBuf::from(DEFAULT_PLAN),
        out_dir: PathBuf::from(DEFAULT_REQUESTS_DIR),
        pull_request: String::new(),
        head_sha: String::new(),
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        i += 1;
        match flag {
            "--root" => {
                let value = non_empty_string_arg(args, i, flag, REQUESTS)?;
                let reconciled = reconcile_root(&options.root, root_explicit, &value, REQUESTS)?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--plan" => {
                options.plan = PathBuf::from(non_empty_string_arg(args, i, flag, REQUESTS)?)
            }
            // Canonical `--output-dir` (#10543 item 4); `--out-dir` is a
            // hidden alias kept for existing scripts.
            "--output-dir" | "--out-dir" => {
                options.out_dir = PathBuf::from(non_empty_string_arg(args, i, flag, REQUESTS)?);
            }
            "--pull-request" => options.pull_request = expect_value(args, i, flag)?.to_string(),
            "--head-sha" => options.head_sha = expect_value(args, i, flag)?.to_string(),
            other => return Err(unknown_argument(REQUESTS, other)),
        }
        i += 1;
    }
    validate_out_dir(&options.out_dir)?;
    // Both land in an API path or payload; refuse anything but the shapes
    // GitHub uses so a request can never address another endpoint.
    if options.pull_request.is_empty() || !options.pull_request.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!(
            "{REQUESTS} needs --pull-request N with the pull request number (got {:?}); in the generated workflow that is ${{{{ github.event.pull_request.number }}}}",
            options.pull_request
        ));
    }
    if options.head_sha.is_empty() || !options.head_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "{REQUESTS} needs --head-sha SHA with the pull request head commit (got {:?}); in the generated workflow that is ${{{{ github.event.pull_request.head.sha }}}}",
            options.head_sha
        ));
    }
    Ok(options)
}

/// The run replaces request files in `--output-dir`, so it must stay a relative
/// path inside `--root`: no absolute path, no `..`, not the root itself, and
/// no tab or line break, since the request manifest is tab-separated.
fn validate_out_dir(out_dir: &Path) -> Result<(), String> {
    validate_out_dir_for(REQUESTS, out_dir)
}

fn is_relative_inside_root(path: &Path) -> bool {
    let mut seen_normal = false;
    for part in path.components() {
        match part {
            std::path::Component::Normal(_) => seen_normal = true,
            std::path::Component::CurDir => {}
            _ => return false,
        }
    }
    seen_normal
}

fn validate_out_dir_for(command: &str, out_dir: &Path) -> Result<(), String> {
    if !is_relative_inside_root(out_dir) {
        return Err(format!(
            "{command} --output-dir must be a relative directory inside --root (got {}); the run replaces its request files; pass a relative `--output-dir` under the root",
            out_dir.display()
        ));
    }
    if out_dir.to_string_lossy().contains(['\t', '\r', '\n']) {
        return Err(format!(
            "{command} --output-dir cannot contain a tab or line break: the request manifest is tab-separated; use a plain relative path without tabs or line breaks"
        ));
    }
    Ok(())
}

/// `existing --out` is a file under `--root`: the same relative / inside-root
/// / no-control-char rule as `--output-dir`, applied to a file path.
fn validate_out_file(out: &Path) -> Result<(), String> {
    if !is_relative_inside_root(out) {
        return Err(format!(
            "{EXISTING} --out must be a relative file path inside --root (got {}); pass a relative `--out` path under the root",
            out.display()
        ));
    }
    if out.to_string_lossy().contains(['\t', '\r', '\n']) {
        return Err(format!(
            "{EXISTING} --out cannot contain a tab or line break; use a plain relative path without tabs or line breaks"
        ));
    }
    Ok(())
}

pub(super) fn pr_comments_requests(args: &[String]) -> Result<(), String> {
    let options = parse_pr_comments_requests_options(args)?;
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let plan = read_json(&options.root.join(&options.plan), REQUESTS)?;
    let planned = publish_requests(&plan, &options.pull_request, &options.head_sha);

    refuse_linked_out_dir(&options.root, &options.out_dir)?;
    let out_dir = options.root.join(&options.out_dir);
    // Stale request files from an earlier run must never be replayed. Only
    // files this command writes are removed, so a mistyped --output-dir cannot
    // lose anything else.
    if out_dir.is_dir() {
        let entries = fs::read_dir(&out_dir)
            .map_err(|err| format!("{REQUESTS} could not read {}: {err}; check the path exists and you can access it, then rerun", out_dir.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|err| format!("{REQUESTS} could not read {}: {err}; check the path exists and you can access it, then rerun", out_dir.display()))?
                .path();
            let owned = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_request_file);
            // Not followed: a link left under a request file name, dangling
            // or not, is removed so the write below creates a plain file.
            let removable =
                fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.file_type().is_dir());
            if owned && removable {
                fs::remove_file(&path).map_err(|err| {
                    format!("{REQUESTS} could not remove {}: {err}; check the path exists and you can access it, then rerun", path.display())
                })?;
            }
        }
    }
    fs::create_dir_all(&out_dir)
        .map_err(|err| format!("{REQUESTS} could not create {}: {err}; check the path exists and you can access it, then rerun", out_dir.display()))?;
    let mut manifest = String::new();
    for (index, request) in planned.requests.iter().enumerate() {
        let file = options.out_dir.join(format!(
            "{:02}-{}.json",
            index + 1,
            request.method.to_ascii_lowercase()
        ));
        write_json(&options.root.join(&file), &request.payload, REQUESTS)?;
        // The workflow splits each line on tabs, so no field may carry a tab
        // or line break; the message is last and only ever printed.
        manifest.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            request.method,
            manifest_field(&request.endpoint),
            manifest_field(&file.display().to_string()),
            manifest_field(&request.message)
        ));
    }
    let manifest_path = out_dir.join(REQUESTS_MANIFEST);
    write_manifest(&manifest_path, &manifest, REQUESTS)?;
    for note in &planned.notes {
        println!("{note}");
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SummaryOptions {
    pub(super) root: PathBuf,
    pub(super) pr_guidance: PathBuf,
    pub(super) raw: Option<PathBuf>,
    pub(super) out_dir: PathBuf,
    pub(super) pull_request: String,
    pub(super) head_sha: String,
    pub(super) run_url: String,
}

pub(super) fn parse_pr_comments_summary_options(args: &[String]) -> Result<SummaryOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats_aliased(
        args,
        SUMMARY,
        &[
            "--pr-guidance",
            "--raw",
            "--output-dir",
            "--pull-request",
            "--head-sha",
            "--run-url",
        ],
        &[("--out-dir", "--output-dir")],
        &["--root"],
    )?;
    let mut options = SummaryOptions {
        root: PathBuf::from("."),
        pr_guidance: PathBuf::from(DEFAULT_GUIDANCE),
        raw: None,
        out_dir: PathBuf::from(DEFAULT_SUMMARY_DIR),
        pull_request: String::new(),
        head_sha: String::new(),
        run_url: String::new(),
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        i += 1;
        match flag {
            "--root" => {
                let value = non_empty_string_arg(args, i, flag, SUMMARY)?;
                let reconciled = reconcile_root(&options.root, root_explicit, &value, SUMMARY)?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--pr-guidance" => {
                options.pr_guidance = PathBuf::from(non_empty_string_arg(args, i, flag, SUMMARY)?)
            }
            "--raw" => {
                options.raw = Some(PathBuf::from(non_empty_string_arg(args, i, flag, SUMMARY)?))
            }
            "--output-dir" | "--out-dir" => {
                options.out_dir = PathBuf::from(non_empty_string_arg(args, i, flag, SUMMARY)?)
            }
            "--pull-request" => options.pull_request = expect_value(args, i, flag)?.to_string(),
            "--head-sha" => options.head_sha = expect_value(args, i, flag)?.to_string(),
            "--run-url" => options.run_url = expect_value(args, i, flag)?.to_string(),
            other => return Err(unknown_argument(SUMMARY, other)),
        }
        i += 1;
    }
    validate_out_dir_for(SUMMARY, &options.out_dir)?;
    if options.pull_request.is_empty() || !options.pull_request.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!(
            "{SUMMARY} needs --pull-request N with the pull request number (got {:?})",
            options.pull_request
        ));
    }
    if options.head_sha.is_empty() || !options.head_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "{SUMMARY} needs --head-sha SHA with the pull request head commit (got {:?})",
            options.head_sha
        ));
    }
    Ok(options)
}

pub(super) fn pr_comments_summary(args: &[String]) -> Result<(), String> {
    let options = parse_pr_comments_summary_options(args)?;
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let guidance = read_json(&options.root.join(&options.pr_guidance), SUMMARY)?;
    if let Some(mismatch) = head_identity_mismatch(&guidance, &options.head_sha) {
        return Err(mismatch);
    }
    let pages = match options.raw.as_deref() {
        None => Value::Array(Vec::new()),
        Some(raw) if raw.as_os_str() == "-" => {
            let bytes = crate::bounded_input::read_reader(std::io::stdin())
                .map_err(|err| format!("{SUMMARY} could not read standard input: {err}; pipe the JSON into the command, or check the step that produces it ran"))?;
            serde_json::from_slice(&bytes)
                .map_err(|err| format!("{SUMMARY}: standard input is not JSON: {err}; pass the JSON the earlier step wrote on standard input"))?
        }
        Some(raw) => read_json(&options.root.join(raw), SUMMARY)?,
    };
    // #15718: the job's gate mode, read raw as `reports ci-packet` reads it,
    // and the verdict the gate stage left for that mode.
    let gate_mode = std::env::var("RIPR_GATE_MODE").unwrap_or_default();
    let verdict = GateVerdict::for_run(&options.root, &gate_mode);
    // A refused decision file would otherwise drop a blocked notice silently.
    if verdict.is_none()
        && !gate_mode.is_empty()
        && let Err(reason) =
            crate::atomic_file::contained_report_file(&options.root, GATE_DECISION_JSON)
    {
        eprintln!(
            "ripr: warning: {SUMMARY} did not read `{GATE_DECISION_JSON}`: {reason}. The comment carries no gate verdict; rerun `ripr gate evaluate` so it writes a regular file there."
        );
    }
    let gate = GateState {
        verdict,
        mode: gate_mode,
    };
    let request = summary_request(
        &guidance,
        &pages,
        &options.pull_request,
        &options.head_sha,
        &options.run_url,
        &gate,
    );

    refuse_linked_out_dir(&options.root, &options.out_dir)?;
    let out_dir = options.root.join(&options.out_dir);
    fs::create_dir_all(&out_dir)
        .map_err(|err| format!("{SUMMARY} could not create {}: {err}; check the path exists and you can access it, then rerun", out_dir.display()))?;
    // An earlier run's request must never be replayed.
    for name in [SUMMARY_MANIFEST, "summary-request.json"] {
        let path = out_dir.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.file_type().is_dir()) {
            fs::remove_file(&path)
                .map_err(|err| format!("{SUMMARY} could not remove {}: {err}; check the path exists and you can access it, then rerun", path.display()))?;
        }
    }
    let manifest_path = out_dir.join(SUMMARY_MANIFEST);
    let Some(request) = request else {
        write_manifest(&manifest_path, "", SUMMARY)?;
        if crate::output::review_comments::digest::preview_files_unlisted(&guidance) {
            println!(
                "Nothing to post: the review report lists Rust findings only and has none, and there is no earlier RIPR summary comment. Findings for the changed Python, TypeScript or JavaScript files are in the job summary and the diff check report."
            );
        } else {
            println!("No findings and no earlier RIPR summary comment: nothing to post.");
        }
        return Ok(());
    };
    let file = options.out_dir.join("summary-request.json");
    write_json(&options.root.join(&file), &request.payload, SUMMARY)?;
    let line = format!(
        "{}\t{}\t{}\t{}\n",
        request.method,
        manifest_field(&request.endpoint),
        manifest_field(&file.display().to_string()),
        manifest_field(&request.message)
    );
    write_manifest(&manifest_path, &line, SUMMARY)
}

/// Write a request manifest through the symlink-refusing advisory writer.
fn write_manifest(path: &Path, text: &str, command: &str) -> Result<(), String> {
    crate::output::file_write::write(path, text.as_bytes())
        .map_err(|err| format!("{command} could not write {}: {err}; check the path exists and you can access it, then rerun", path.display()))
}

/// The lexical check in the parser keeps `--output-dir` under `--root` only if
/// no existing component is a link: a symlink or junction there would send
/// the cleanup and the writes outside the workspace, so refuse it.
fn refuse_linked_out_dir(root: &Path, out_dir: &Path) -> Result<(), String> {
    refuse_linked_path(
        REQUESTS,
        "--output-dir",
        root,
        out_dir,
        "the run replaces request files there",
    )
}

/// Same walk as [`refuse_linked_out_dir`], for `existing --out` as a file.
fn refuse_linked_out_file(root: &Path, out: &Path) -> Result<(), String> {
    refuse_linked_path(
        EXISTING,
        "--out",
        root,
        out,
        "the run writes existing-comment metadata there",
    )
}

fn refuse_linked_path(
    command: &str,
    flag: &str,
    root: &Path,
    relative: &Path,
    why: &str,
) -> Result<(), String> {
    let mut current = root.to_path_buf();
    for part in relative.components() {
        current.push(part);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                return Err(format!(
                    "{command} could not inspect {}: {err}; check the path exists and you can access it, then rerun",
                    current.display()
                ));
            }
        };
        if metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
            return Err(format!(
                "{command} {flag} cannot pass through a link ({} is one); {why}; replace the link with a real file or directory",
                current.display()
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

/// `requests.tsv` or an `NN-method.json` request file.
fn is_request_file(name: &str) -> bool {
    if name == REQUESTS_MANIFEST {
        return true;
    }
    let Some((index, rest)) = name.split_once('-') else {
        return false;
    };
    index.len() >= 2
        && index.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(rest, "patch.json" | "post.json")
}

fn manifest_field(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

fn read_json(path: &Path, command: &str) -> Result<Value, String> {
    // A `gh api ... > raw.json` or review-guidance file saved by a Windows
    // PowerShell 5.1 redirect is UTF-16 with a mark (#15936).
    let text = crate::bounded_input::read_regular_artifact_text(path)
        .map_err(|err| format!("{command} could not read {}: {err}; check the path exists and you can access it, then rerun", path.display()))?;
    serde_json::from_str(&text).map_err(|err| {
        format!(
            "{command}: {} is not JSON: {err}; pass the JSON the earlier step wrote",
            path.display()
        )
    })
}

fn write_json(path: &Path, value: &Value, command: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("{command} could not create {}: {err}; check the path exists and you can access it, then rerun", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|err| format!("{command} could not render {}: {err}; check the path exists and you can access it, then rerun", path.display()))?;
    text.push('\n');
    crate::output::file_write::write(path, text.as_bytes())
        .map_err(|err| format!("{command} could not write {}: {err}; check the path exists and you can access it, then rerun", path.display()))
}

#[cfg(test)]
#[path = "comments_github_tests.rs"]
mod tests;
