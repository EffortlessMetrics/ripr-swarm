//! `ripr pr-comments existing` and `ripr pr-comments requests` (#5409): the
//! JSON work on either side of the generated workflow's `gh api` calls.
//! Neither command reads a token or the network; the workflow step that
//! holds `GH_TOKEN` makes every call.

use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::output::ci_summary::gate_verdict::GateVerdict;
use crate::output::pr_inline_comment_github::{existing_comments, publish_requests};
use crate::output::pr_summary_comment::{GateState, summary_request};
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

// Keeps the pr-ledger identity silence for unresolved revisions. Guidance may
// record the caller's abbreviated SHA rather than a resolved full SHA, so a
// prefix in either direction is unproven rather than a mismatch. Hex case is
// normalized because the parser and Git both accept either spelling.
fn validate_summary_head_identity(guidance: &Value, head_sha: &str) -> Result<(), String> {
    let Some(recorded_head) = guidance.get("head").and_then(Value::as_str) else {
        return Ok(());
    };
    if !is_comparable_revision(head_sha) || !is_comparable_revision(recorded_head) {
        return Ok(());
    }
    let asserted = head_sha.to_ascii_lowercase();
    let recorded = recorded_head.to_ascii_lowercase();
    if recorded.starts_with(asserted.as_str()) || asserted.starts_with(recorded.as_str()) {
        return Ok(());
    }
    Err(format!(
        "{SUMMARY} pr identity mismatch: --head-sha `{head_sha}` names a different commit than the guidance head `{recorded_head}`; regenerate the guidance for this pull request head or pass the matching --head-sha"
    ))
}

fn is_comparable_revision(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 40
        && value.chars().all(|character| character.is_ascii_hexdigit())
}

pub(super) fn pr_comments_summary(args: &[String]) -> Result<(), String> {
    let options = parse_pr_comments_summary_options(args)?;
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let guidance = read_json(&options.root.join(&options.pr_guidance), SUMMARY)?;
    validate_summary_head_identity(&guidance, &options.head_sha)?;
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
    let gate = GateState {
        verdict: GateVerdict::for_run(&options.root, &gate_mode),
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
        println!("No findings and no earlier RIPR summary comment: nothing to post.");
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
    let text = crate::bounded_input::read_artifact_text(path)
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
mod tests {
    use super::{
        is_request_file, parse_pr_comments_existing_options, parse_pr_comments_requests_options,
        pr_comments_existing, pr_comments_requests, validate_out_dir, validate_out_file,
    };
    // Only the unix planted-leaf-link test calls this; importing it
    // unconditionally is an unused import on Windows.
    #[cfg(unix)]
    use super::store_raw_copy;
    use std::path::{Path, PathBuf};

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    fn scratch(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ripr-pr-comments-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn write_summary_guidance(root: &Path, head: Option<&str>) -> Result<(), String> {
        let head_json = head.map_or_else(String::new, |head| format!("\"head\": \"{head}\","));
        std::fs::write(
            root.join("guidance.json"),
            format!(
                "{{\"schema_version\": \"0.2\", {head_json} \"comments\": [{{\"seam\": {{\"file\": \"src/lib.rs\", \"line\": 1}}, \"owner\": \"owner\", \"kind\": \"exposed\", \"missing_discriminator\": \"assert the boundary\"}}], \"summary\": {{\"summary_only\": 0}}, \"analysis_outcome\": {{\"analysis_complete\": true}}}}"
            ),
        )
        .map_err(|error| error.to_string())
    }

    fn run_summary(root: &Path, head_sha: &str) -> Result<(), String> {
        super::pr_comments_summary(&strings(&[
            "--root",
            &root.display().to_string(),
            "--pr-guidance",
            "guidance.json",
            "--pull-request",
            "7",
            "--head-sha",
            head_sha,
        ]))
    }

    #[test]
    fn summary_refuses_a_guidance_head_mismatch_before_writing() -> Result<(), String> {
        use std::fs;
        let asserted = "2222222222222222222222222222222222222222";
        for (label, recorded) in [
            ("full", "1111111111111111111111111111111111111111"),
            ("abbreviated", "1111111"),
        ] {
            let root = scratch(&format!("summary-head-mismatch-{label}"));
            fs::create_dir_all(&root).map_err(|error| error.to_string())?;
            write_summary_guidance(&root, Some(recorded))?;

            let result = run_summary(&root, asserted);
            let wrote_manifest = root.join("target/ripr/review/summary/summary.tsv").exists();
            let wrote_request = root
                .join("target/ripr/review/summary/summary-request.json")
                .exists();
            let _ = fs::remove_dir_all(&root);

            let error = result
                .err()
                .ok_or_else(|| format!("{label}: summary accepted a fabricated head sha"))?;
            assert!(
                error.contains("pr identity mismatch")
                    && error.contains(asserted)
                    && error.contains(recorded),
                "{label}: mismatch error lost the identities: {error}"
            );
            assert!(
                !wrote_manifest,
                "{label}: mismatch wrote a replayable manifest"
            );
            assert!(
                !wrote_request,
                "{label}: mismatch wrote a replayable request"
            );
        }
        Ok(())
    }

    #[test]
    fn summary_accepts_matching_prefix_and_unresolvable_guidance_heads() -> Result<(), String> {
        use std::fs;
        let full = "abcdef0123456789abcdef0123456789abcdef01";
        let uppercase = full.to_ascii_uppercase();
        for (label, recorded, asserted) in [
            ("exact", Some(full), full),
            ("uppercase", Some(full), uppercase.as_str()),
            ("prefix", Some(full), "abcdef0"),
            ("recorded-prefix", Some("abcdef0"), full),
            ("revision-name", Some("HEAD"), "abc123"),
            ("missing", None, "abc123"),
        ] {
            let root = scratch(&format!("summary-head-{label}"));
            fs::create_dir_all(&root).map_err(|error| error.to_string())?;
            write_summary_guidance(&root, recorded)?;
            let result = run_summary(&root, asserted);
            let request =
                fs::read_to_string(root.join("target/ripr/review/summary/summary-request.json"))
                    .map_err(|error| error.to_string());
            let _ = fs::remove_dir_all(&root);
            result?;
            let request = request?;
            let attribution: String = asserted.chars().take(7).collect();
            assert!(
                request.contains(&attribution),
                "{label}: summary request lost the asserted head attribution `{attribution}`: {request}"
            );
        }
        Ok(())
    }

    #[test]
    fn only_request_files_are_cleared() {
        for owned in [
            "requests.tsv",
            "01-patch.json",
            "12-post.json",
            "100-post.json",
        ] {
            assert!(is_request_file(owned), "{owned}");
        }
        for other in [
            "lib.rs",
            "1-post.json",
            "01-get.json",
            "ab-post.json",
            "01-post.json.bak",
        ] {
            assert!(!is_request_file(other), "{other}");
        }
    }

    fn parse(out_dir: &str) -> Result<String, String> {
        let args: Vec<String> = [
            "--pull-request",
            "7",
            "--head-sha",
            "abc",
            "--out-dir",
            out_dir,
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        parse_pr_comments_requests_options(&args)
            .map(|options| options.out_dir.display().to_string())
    }

    /// The run clears --output-dir, so only a dedicated directory under --root
    /// may be named.
    #[test]
    fn requests_out_dir_must_stay_inside_the_root() {
        assert_eq!(
            parse("target/ripr/review/publish"),
            Ok("target/ripr/review/publish".to_string())
        );
        assert_eq!(parse("./out"), Ok("./out".to_string()));
        for escaping in ["/tmp/publish", "../sibling", "target/../..", ".", "a\tb"] {
            assert!(parse(escaping).is_err(), "{escaping} was accepted");
        }
    }

    fn parse_existing_out(out: &str) -> Result<String, String> {
        parse_pr_comments_existing_options(&strings(&["--out", out]))
            .map(|options| options.out.display().to_string())
    }

    /// `existing --out` writes one file, so only a relative path inside --root
    /// may be named (#6789).
    #[test]
    fn existing_out_must_stay_inside_the_root() {
        assert_eq!(
            parse_existing_out("target/ripr/review/existing-comments.json"),
            Ok("target/ripr/review/existing-comments.json".to_string())
        );
        assert_eq!(parse_existing_out("./o.json"), Ok("./o.json".to_string()));
        for escaping in [
            "/tmp/o.json",
            "../sibling.json",
            "target/../x.json",
            ".",
            "a\tb",
            "a\rb",
            "a\nb",
        ] {
            assert!(
                parse_existing_out(escaping).is_err(),
                "{escaping:?} was accepted"
            );
        }
    }

    /// A `publish` symlink to a directory outside --root is refused before
    /// anything there is removed or written.
    #[cfg(unix)]
    #[test]
    fn requests_refuse_an_out_dir_that_links_outside_the_root() -> Result<(), String> {
        use std::fs;
        let base = std::env::temp_dir().join(format!(
            "ripr-pr-comments-link-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let root = base.join("root");
        let external = base.join("external");
        let review = root.join("target/ripr/review");
        fs::create_dir_all(&review).map_err(|err| err.to_string())?;
        fs::create_dir_all(&external).map_err(|err| err.to_string())?;
        fs::write(review.join("comment-publish-plan.json"), "{}").map_err(|err| err.to_string())?;
        let sentinel = external.join("requests.tsv");
        fs::write(&sentinel, "keep\n").map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&external, review.join("publish"))
            .map_err(|err| err.to_string())?;

        let args: Vec<String> = [
            "--root",
            &root.display().to_string(),
            "--pull-request",
            "7",
            "--head-sha",
            "abc",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let result = pr_comments_requests(&args);
        let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
        let entries = fs::read_dir(&external).map(Iterator::count);
        let _ = fs::remove_dir_all(&base);

        let err = match result {
            Ok(()) => return Err("a linked --output-dir was accepted".to_string()),
            Err(err) => err,
        };
        assert!(err.contains("cannot pass through a link"), "{err}");
        assert_eq!(kept?, "keep\n");
        assert_eq!(entries.map_err(|err| err.to_string())?, 1);
        Ok(())
    }

    /// A `--out` path that passes through a symlink to a directory outside
    /// --root is refused before anything there is written.
    #[cfg(unix)]
    #[test]
    fn existing_refuses_an_out_that_links_outside_the_root() -> Result<(), String> {
        use std::fs;
        let base = scratch("existing-link");
        let root = base.join("root");
        let external = base.join("external");
        fs::create_dir_all(&root).map_err(|err| err.to_string())?;
        fs::create_dir_all(&external).map_err(|err| err.to_string())?;
        fs::write(root.join("pages.json"), "[]").map_err(|err| err.to_string())?;
        let sentinel = external.join("keep.txt");
        fs::write(&sentinel, "keep\n").map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&external, root.join("leak")).map_err(|err| err.to_string())?;

        let result = pr_comments_existing(&strings(&[
            "--root",
            &root.display().to_string(),
            "--raw",
            "pages.json",
            "--out",
            "leak/existing.json",
        ]));
        let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
        let leaked = external.join("existing.json").exists();
        let _ = fs::remove_dir_all(&base);

        let err = match result {
            Ok(()) => return Err("a linked --out was accepted".to_string()),
            Err(err) => err,
        };
        assert!(err.contains("cannot pass through a link"), "{err}");
        assert_eq!(kept?, "keep\n");
        assert!(
            !leaked,
            "existing-comment metadata was written through the link"
        );
        Ok(())
    }

    /// A dangling `requests.tsv` link inside the request directory is
    /// removed, not written through.
    #[cfg(unix)]
    #[test]
    fn requests_replace_a_linked_manifest_instead_of_writing_through_it() -> Result<(), String> {
        use std::fs;
        let base = std::env::temp_dir().join(format!(
            "ripr-pr-comments-manifest-link-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let root = base.join("root");
        let outside = base.join("outside.tsv");
        let publish = root.join("target/ripr/review/publish");
        fs::create_dir_all(&publish).map_err(|err| err.to_string())?;
        fs::write(
            root.join("target/ripr/review/comment-publish-plan.json"),
            "{}",
        )
        .map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&outside, publish.join("requests.tsv"))
            .map_err(|err| err.to_string())?;

        let args: Vec<String> = [
            "--root",
            &root.display().to_string(),
            "--pull-request",
            "7",
            "--head-sha",
            "abc",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let result = pr_comments_requests(&args);
        let leaked = outside.exists();
        let manifest_is_plain = fs::symlink_metadata(publish.join("requests.tsv"))
            .map(|metadata| metadata.file_type().is_file());
        let _ = fs::remove_dir_all(&base);

        result?;
        assert!(!leaked, "the manifest was written through the link");
        assert!(manifest_is_plain.map_err(|err| err.to_string())?);
        Ok(())
    }

    #[test]
    fn out_dir_validation_is_lexical() {
        for allowed in ["publish", "./out", "target/ripr/review/publish", "a/./b"] {
            assert_eq!(validate_out_dir(Path::new(allowed)), Ok(()), "{allowed}");
        }
        for refused in [
            "/tmp/publish",
            "../sibling",
            "target/../..",
            ".",
            "./.",
            "",
            "a\tb",
            "a\rb",
            "a\nb",
        ] {
            assert!(
                validate_out_dir(Path::new(refused)).is_err(),
                "{refused:?} was accepted"
            );
        }
    }

    #[test]
    fn existing_out_validation_is_lexical() {
        for allowed in [
            "existing-comments.json",
            "./o.json",
            "target/ripr/review/existing-comments.json",
            "a/./b.json",
        ] {
            assert_eq!(validate_out_file(Path::new(allowed)), Ok(()), "{allowed}");
        }
        for refused in [
            "/tmp/o.json",
            "../sibling.json",
            "target/../x.json",
            ".",
            "./.",
            "",
            "a\tb",
            "a\rb",
            "a\nb",
        ] {
            assert!(
                validate_out_file(Path::new(refused)).is_err(),
                "{refused:?} was accepted"
            );
        }
    }

    /// Both values land in an API path or payload, so only a number and a
    /// hex SHA pass.
    #[test]
    fn requests_refuse_a_pull_request_or_head_sha_of_another_shape() {
        let parse = |pull_request: &str, head_sha: &str| {
            parse_pr_comments_requests_options(&strings(&[
                "--pull-request",
                pull_request,
                "--head-sha",
                head_sha,
            ]))
        };
        assert_eq!(parse("7", "abc123").err(), None);
        for pull_request in ["7/../x", "", "-1", "7 ", "0x7"] {
            let err = parse(pull_request, "abc").err();
            assert!(
                err.as_deref()
                    .is_some_and(|err| err.contains("needs --pull-request N")),
                "{pull_request:?}: {err:?}"
            );
        }
        for head_sha in ["", "xyz", "abc/../x", "abc def", "g1"] {
            let err = parse("7", head_sha).err();
            assert!(
                err.as_deref()
                    .is_some_and(|err| err.contains("needs --head-sha SHA")),
                "{head_sha:?}: {err:?}"
            );
        }
        let missing = parse_pr_comments_requests_options(&strings(&["--head-sha", "abc"]));
        assert!(
            missing
                .err()
                .is_some_and(|err| err.contains("needs --pull-request N")),
            "a missing --pull-request was accepted"
        );
    }

    /// A rerun whose plan is not safe clears the request files an earlier
    /// run left, so the workflow replays nothing stale.
    #[test]
    fn a_rerun_with_an_unsafe_plan_leaves_no_stale_requests() -> Result<(), String> {
        use std::fs;
        let root = scratch("stale");
        let review = root.join("target/ripr/review");
        let publish = review.join("publish");
        fs::create_dir_all(&publish).map_err(|err| err.to_string())?;
        let plan = review.join("comment-publish-plan.json");
        let args = strings(&[
            "--root",
            &root.display().to_string(),
            "--pull-request",
            "7",
            "--head-sha",
            "abc",
        ]);

        fs::write(
            &plan,
            r#"{"summary": {"safe_to_publish": true, "publishable": 1},
                "operations": [{"operation": "update", "safe_to_publish": true,
                  "existing_comment_id": 9, "dedupe_key": "k", "body": "card"}]}"#,
        )
        .map_err(|err| err.to_string())?;
        let first = pr_comments_requests(&args);
        let first_wrote = publish.join("01-patch.json").is_file();
        let first_manifest = fs::read_to_string(publish.join("requests.tsv"));

        fs::write(&plan, r#"{"summary": {"safe_to_publish": false}}"#)
            .map_err(|err| err.to_string())?;
        fs::write(publish.join("notes.txt"), "mine\n").map_err(|err| err.to_string())?;
        let rerun = pr_comments_requests(&args);
        let stale = publish.join("01-patch.json").exists();
        let manifest = fs::read_to_string(publish.join("requests.tsv"));
        let kept = fs::read_to_string(publish.join("notes.txt"));
        let _ = fs::remove_dir_all(&root);

        first?;
        assert!(first_wrote, "the first run wrote no PATCH request");
        assert!(
            first_manifest
                .map_err(|err| err.to_string())?
                .starts_with("PATCH\tpulls/comments/9\t")
        );
        rerun?;
        assert!(!stale, "the rerun left 01-patch.json behind");
        assert_eq!(manifest.map_err(|err| err.to_string())?, "");
        assert_eq!(kept.map_err(|err| err.to_string())?, "mine\n");
        Ok(())
    }

    #[test]
    fn existing_reads_a_raw_file_and_writes_the_named_output() -> Result<(), String> {
        use std::fs;
        let root = scratch("existing");
        fs::create_dir_all(&root).map_err(|err| err.to_string())?;
        fs::write(
            root.join("pages.json"),
            r#"[[{"id": 4, "user": {"login": "github-actions[bot]", "type": "Bot"},
                 "path": "a.rs", "line": 3, "body": "<!-- ripr:dedupe=k -->"},
                {"id": 5, "user": {"login": "someone", "type": "User"},
                 "path": "a.rs", "line": 3, "body": "<!-- ripr:dedupe=k -->"}]]"#,
        )
        .map_err(|err| err.to_string())?;
        let result = pr_comments_existing(&strings(&[
            "--root",
            &root.display().to_string(),
            "--raw",
            "pages.json",
            "--out",
            "out/existing.json",
        ]));
        let written = fs::read_to_string(root.join("out/existing.json"));
        let default_written = root
            .join("target/ripr/review/existing-comments.json")
            .exists();
        let missing = pr_comments_existing(&strings(&[
            "--root",
            &root.display().to_string(),
            "--raw",
            "absent.json",
        ]));
        let _ = fs::remove_dir_all(&root);

        result?;
        let written: serde_json::Value =
            serde_json::from_str(&written.map_err(|err| err.to_string())?)
                .map_err(|err| err.to_string())?;
        assert_eq!(written["comments"].as_array().map(Vec::len), Some(1));
        assert_eq!(written["comments"][0]["comment_id"], 4);
        assert!(!default_written, "--out was ignored");
        assert!(
            missing
                .err()
                .is_some_and(|err| err.contains("could not read") && err.contains("absent.json"))
        );
        Ok(())
    }

    #[test]
    fn summary_refuses_a_malformed_raw_page_file() -> Result<(), String> {
        use std::fs;
        let root = scratch("summary-malformed");
        fs::create_dir_all(&root).map_err(|err| err.to_string())?;
        fs::write(
            root.join("g.json"),
            r#"{"comments": [], "summary": {"summary_only": 0}, "analysis_outcome": {"analysis_complete": true}}"#,
        )
        .map_err(|err| err.to_string())?;
        fs::write(root.join("pages.json"), "not json").map_err(|err| err.to_string())?;
        let result = super::pr_comments_summary(&strings(&[
            "--root",
            &root.display().to_string(),
            "--pr-guidance",
            "g.json",
            "--raw",
            "pages.json",
            "--pull-request",
            "7",
            "--head-sha",
            "abc",
        ]));
        let wrote = root.join("target/ripr/review/summary/summary.tsv").exists();
        let _ = fs::remove_dir_all(&root);
        assert!(
            result.err().is_some_and(|err| err.contains("pages.json")),
            "a malformed page file was accepted"
        );
        assert!(!wrote, "a request was written after a malformed page file");
        Ok(())
    }

    #[test]
    fn existing_parses_its_flags_and_refuses_unknown_ones() {
        let parsed = parse_pr_comments_existing_options(&strings(&[
            "--root", "r", "--raw", "-", "--out", "o.json",
        ]));
        assert_eq!(
            parsed.map(|options| (options.root, options.raw, options.out)),
            Ok((
                PathBuf::from("r"),
                PathBuf::from("-"),
                PathBuf::from("o.json")
            ))
        );
        let unknown = parse_pr_comments_existing_options(&strings(&["--plan", "x"]));
        assert!(
            unknown
                .err()
                .is_some_and(|err| err.contains("pr-comments existing") && err.contains("--plan")),
            "an unknown flag was accepted"
        );
        assert!(
            parse_pr_comments_existing_options(&strings(&["--out"]))
                .err()
                .is_some()
        );
        assert!(
            parse_pr_comments_existing_options(&strings(&["--raw", ""]))
                .err()
                .is_some()
        );
    }

    #[cfg(unix)]
    #[test]
    fn raw_copy_refuses_a_planted_leaf_link_and_writes_a_normal_leaf() -> Result<(), String> {
        use std::fs;
        let base = scratch("raw-leaf-link");
        let root = base.join("root");
        let review = root.join("target/ripr/review");
        fs::create_dir_all(&review).map_err(|err| err.to_string())?;
        // Positive control: a normal checkout writes the raw copy.
        store_raw_copy(&root, b"[1]")?;
        let written = fs::read_to_string(review.join("existing-comments.raw.json"))
            .map_err(|err| err.to_string())?;
        assert_eq!(written, "[1]");
        // Hostile: the leaf is a link to an outside file.
        let sentinel = base.join("outside.json");
        fs::write(&sentinel, "ORIG").map_err(|err| err.to_string())?;
        let leaf = review.join("existing-comments.raw.json");
        fs::remove_file(&leaf).map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&sentinel, &leaf).map_err(|err| err.to_string())?;
        let result = store_raw_copy(&root, b"[]");
        let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
        let _ = fs::remove_dir_all(&base);
        assert!(result.is_err(), "planted leaf link was followed");
        assert_eq!(kept?, "ORIG");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn existing_refuses_a_target_ripr_review_link_before_writing() -> Result<(), String> {
        use std::fs;
        let base = scratch("review-dir-link");
        let root = base.join("root");
        let external = base.join("external");
        fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
        fs::create_dir_all(&external).map_err(|err| err.to_string())?;
        fs::write(root.join("pages.json"), "[]").map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
            .map_err(|err| err.to_string())?;
        let result = pr_comments_existing(&strings(&[
            "--root",
            &root.display().to_string(),
            "--raw",
            "pages.json",
        ]));
        let leaked = fs::read_dir(&external)
            .map_err(|err| err.to_string())?
            .count();
        let _ = fs::remove_dir_all(&base);
        assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
        assert_eq!(leaked, 0, "output escaped through target/ripr/review");
        Ok(())
    }

    /// Unit proof of the manifest writer only: it refuses a planted leaf link.
    /// (The commands also remove their own owned manifest links before
    /// writing, so this is defense in depth, not a command-level claim.)
    #[cfg(unix)]
    #[test]
    fn manifest_writer_refuses_a_planted_link() -> Result<(), String> {
        use std::fs;
        let base = scratch("manifest-link");
        let root = base.join("root");
        let out = root.join("target/ripr/review/summary");
        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
        let sentinel = base.join("outside.tsv");
        fs::write(&sentinel, "ORIG").map_err(|err| err.to_string())?;
        // Positive control: a regular manifest is written.
        super::write_manifest(&out.join("ok.tsv"), "row\n", "test")?;
        let control = fs::read_to_string(out.join("ok.tsv")).map_err(|err| err.to_string());
        std::os::unix::fs::symlink(&sentinel, out.join("summary.tsv"))
            .map_err(|err| err.to_string())?;
        let refused = super::write_manifest(&out.join("summary.tsv"), "row\n", "test");
        let kept = fs::read_to_string(&sentinel).map_err(|err| err.to_string());
        let _ = fs::remove_dir_all(&base);
        assert_eq!(control?, "row\n");
        assert!(refused.is_err(), "planted manifest link was followed");
        assert_eq!(kept?, "ORIG");
        Ok(())
    }

    #[cfg(unix)]
    fn review_link_workspace(label: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
        let base = scratch(label);
        let root = base.join("root");
        let external = base.join("external");
        std::fs::create_dir_all(root.join("target/ripr")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(&external).map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&external, root.join("target/ripr/review"))
            .map_err(|err| err.to_string())?;
        Ok((base, root, external))
    }

    #[cfg(unix)]
    #[test]
    fn requests_refuse_a_target_ripr_review_link() -> Result<(), String> {
        let (base, root, external) = review_link_workspace("requests-review-link")?;
        let result = pr_comments_requests(&strings(&[
            "--root",
            &root.display().to_string(),
            "--pull-request",
            "1",
            "--head-sha",
            "abc123",
        ]));
        let leaked = std::fs::read_dir(&external)
            .map_err(|e| e.to_string())?
            .count();
        let _ = std::fs::remove_dir_all(&base);
        assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
        assert_eq!(leaked, 0);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn summary_refuses_a_target_ripr_review_link() -> Result<(), String> {
        let (base, root, external) = review_link_workspace("summary-review-link")?;
        let result = super::pr_comments_summary(&strings(&[
            "--root",
            &root.display().to_string(),
            "--pull-request",
            "1",
            "--head-sha",
            "abc123",
        ]));
        let leaked = std::fs::read_dir(&external)
            .map_err(|e| e.to_string())?
            .count();
        let _ = std::fs::remove_dir_all(&base);
        assert!(result.is_err_and(|err| err.contains("refusing to write ripr output")));
        assert_eq!(leaked, 0);
        Ok(())
    }
}
