//! Arg-parsing and dispatch for `ripr check`.
//!
//! This is the CLI adapter layer only. Analysis, evaluation, and rendering
//! semantics live in `crate::app`, `crate::analysis`, and `crate::output`.
//! This module owns argv parsing, output destination selection, and exit
//! mapping for the check command family.

use crate::analysis;
use crate::app::{self, CheckInput, OutputFormat};
use crate::cli::commands_context::{
    analysis_outcome_exit_result, config_load_refusal, ensure_command_root, write_stdout_chunked,
};
use crate::cli::help;
use crate::cli::parse::{
    disclose_attached_terminal_stdin_read, expect_path_value, expect_value, parse_format,
    parse_mode, reconcile_root, reconcile_value,
};
use crate::cli::suggest::unknown_argument;
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::core_error::CoreError;
use crate::git::WorkTreeRootProbe;
use crate::output;
use crate::output::human::terminal_safe;
use std::path::{Path, PathBuf};

fn repo_scope_diff_bound_warning(
    format: OutputFormat,
    base_explicitly_provided: bool,
    diff_file: Option<&Path>,
) -> Option<String> {
    if !format.is_repo_scope() || (!base_explicitly_provided && diff_file.is_none()) {
        return None;
    }
    Some(format!(
        "ripr: format {} is repo-scoped; --base/--diff does not bound it.\n\
Use --format json for diff-scoped findings, or --format repo-exposure-summary-json for a bounded repo summary.",
        format.primary_cli_name()
    ))
}

/// A repo-scoped format does not read the diff, but `--base` is still
/// recorded as snapshot provenance (`base_revision`) and `--diff` still
/// names an input. Both must exist, exactly as on the diff-scoped path,
/// so a typo exits 2 instead of producing an artifact that records a ref
/// or file that is not there (#4445).
fn validate_repo_scope_diff_inputs(
    input: &CheckInput,
    base_explicitly_provided: bool,
) -> Result<(), crate::core_error::CoreError> {
    if let Some(diff) = input.diff_file.as_deref() {
        if diff != Path::new("-") && !diff.is_file() {
            // Untyped on purpose: a missing `--diff` names no analysis
            // stage, matching the diff-scoped loader's fallback identity.
            return Err(format!(
                "check: --diff {} is not a readable file; pass an existing unified diff file, or omit --diff for repo-scoped analysis",
                diff.display()
            ).into());
        }
        return Ok(());
    }
    if !base_explicitly_provided {
        return Ok(());
    }
    let Some(base) = input.base.as_deref() else {
        return Ok(());
    };
    let commit = format!("{base}^{{commit}}");
    let output = crate::git::run_git_output_with_deadline(
        &input.root,
        &["rev-parse", "--verify", "--quiet", commit.as_str()],
        input.git_timeout,
    )?;
    if output.status.success() {
        Ok(())
    } else {
        Err(crate::core_error::CoreError::base_unresolvable(format!(
            "check: base revision {base:?} does not resolve to a commit in {}",
            crate::output::path::human_path(&input.root)
        )))
    }
}

pub(super) fn resolve_workspace_root(start: &Path) -> Result<Option<PathBuf>, String> {
    let start = std::fs::canonicalize(start).map_err(|error| {
        format!(
            "resolve implicit workspace root from {} failed: {error}",
            start.display()
        )
    })?;

    for ancestor in start.ancestors() {
        if manifest_declares_workspace(&ancestor.join("Cargo.toml")) {
            return Ok(Some(ancestor.to_path_buf()));
        }
        // Verified roots and unverified markers bound the walk: an enclosing
        // workspace must not claim a repository Git cannot inspect either.
        match implicit_git_boundary(ancestor)? {
            Some(WorkTreeRootProbe::Root | WorkTreeRootProbe::Unverified) => break,
            Some(WorkTreeRootProbe::InsideWorkTree) | None => {}
        }
    }
    Ok(None)
}

/// The Cargo package directory that encloses `root` when `root` itself holds
/// no `Cargo.toml` (#21182). A root such as `repo/src` reads a changed
/// `src/price.rs` as the loose file `price.rs`: no package owns it, no
/// production file is considered, and a diff-scoped report over it is empty.
/// The walk stops at the Git top level, like implicit root resolution, so a
/// manifest outside the repository is never named. `None` when the root is
/// its own package or repository, or when nothing above it is a package.
pub(super) fn enclosing_cargo_package_above(root: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(root).ok()?;
    if start.join("Cargo.toml").is_file() {
        return None;
    }
    for dir in start.ancestors() {
        if dir != start && dir.join("Cargo.toml").is_file() {
            return Some(dir.to_path_buf());
        }
        match implicit_git_boundary(dir) {
            Ok(Some(WorkTreeRootProbe::InsideWorkTree) | None) => {}
            Ok(Some(WorkTreeRootProbe::Root | WorkTreeRootProbe::Unverified)) | Err(_) => {
                return None;
            }
        }
    }
    None
}

/// The nearest directory at or above `start`, up to `package`, that holds a
/// `Cargo.toml`: the manifest directory that owns a Rust file in `start`.
/// `package` holds one, so the walk ends there at the latest.
pub(super) fn owning_manifest_dir<'a>(start: &'a Path, package: &'a Path) -> &'a Path {
    for dir in start.ancestors() {
        if dir == package || dir.join("Cargo.toml").is_file() {
            return dir;
        }
        if !dir.starts_with(package) {
            break;
        }
    }
    package
}

fn implicit_git_boundary(dir: &Path) -> Result<Option<WorkTreeRootProbe>, String> {
    let marker = dir.join(".git");
    if std::fs::symlink_metadata(&marker).is_err() {
        return Ok(None);
    }
    // A dangling or cyclic marker is still a boundary, but Git cannot
    // certify its target. Do not let an enclosing workspace claim this root.
    if !marker.exists() {
        return Ok(Some(WorkTreeRootProbe::Unverified));
    }
    crate::git::probe_work_tree_root(dir)
        .map(Some)
        .map_err(|error| {
            format!(
                "{error}; cannot verify implicit Git root at {}",
                dir.display()
            )
        })
}

fn manifest_declares_workspace(manifest: &Path) -> bool {
    crate::bounded_input::read_metadata_toml(manifest)
        .ok()
        .and_then(|contents| toml::from_str::<toml::Value>(&contents).ok())
        .is_some_and(|document| document.get("workspace").is_some_and(toml::Value::is_table))
}

/// Why an implicit run moved away from the current directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImplicitRootReason {
    Workspace,
    Package,
    /// #4553: JavaScript and Python workspace declarations.
    PnpmWorkspace,
    PackageJsonWorkspaces,
    UvWorkspace,
    GitTopLevel,
}

impl ImplicitRootReason {
    fn disclosure(self) -> &'static str {
        match self {
            Self::Workspace => "Cargo.toml contains [workspace]",
            Self::Package => "nearest Cargo.toml",
            Self::PnpmWorkspace => "pnpm-workspace.yaml",
            Self::PackageJsonWorkspaces => "package.json declares workspaces",
            Self::UvWorkspace => "pyproject.toml contains [tool.uv.workspace]",
            Self::GitTopLevel => "git top level; no Cargo.toml found",
        }
    }
}

/// Resolve the root an implicit run analyzes from `start`.
///
/// A `[workspace]` manifest anywhere above wins. Otherwise the nearest
/// ancestor holding a `Cargo.toml`, a JavaScript or Python workspace
/// declaration (`pnpm-workspace.yaml`, a `package.json` with `workspaces`,
/// a `pyproject.toml` with `[tool.uv.workspace]`), or a verified Git top level is the
/// root. So a run from `repo/src` of a single-crate repo analyzes the crate
/// instead of silently scoping the diff to `src/` and reporting a clean,
/// complete result (#4610), and a run from one package of a pnpm/npm/yarn/bun
/// or uv monorepo analyzes the workspace, where sibling-package tests are
/// visible (#4553). The walk stops at the git top level so a stray manifest
/// outside the repository is never adopted. An unverified `.git` entry bounds
/// traversal without becoming a root; absent a local manifest, retain `start`.
pub(super) fn resolve_project_root(
    start: &Path,
) -> Result<Option<(PathBuf, ImplicitRootReason)>, String> {
    if let Some(root) = resolve_workspace_root(start)? {
        return Ok(Some((root, ImplicitRootReason::Workspace)));
    }
    let start = std::fs::canonicalize(start).map_err(|error| {
        format!(
            "resolve implicit project root from {} failed: {error}",
            start.display()
        )
    })?;
    for ancestor in start.ancestors() {
        if ancestor.join("Cargo.toml").is_file() {
            return Ok(Some((ancestor.to_path_buf(), ImplicitRootReason::Package)));
        }
        if let Some(reason) = non_cargo_workspace_marker(ancestor) {
            return Ok(Some((ancestor.to_path_buf(), reason)));
        }
        match implicit_git_boundary(ancestor)? {
            Some(WorkTreeRootProbe::Root) => {
                return Ok(Some((
                    ancestor.to_path_buf(),
                    ImplicitRootReason::GitTopLevel,
                )));
            }
            Some(WorkTreeRootProbe::Unverified) => break,
            Some(WorkTreeRootProbe::InsideWorkTree) | None => {}
        }
    }
    Ok(None)
}

/// Read a probe file only when it is a regular file. Opening a FIFO named
/// like a manifest would block this implicit-root probe forever (#11579).
fn read_regular_file_to_string(path: &Path) -> std::io::Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    std::fs::read_to_string(path)
}

fn non_cargo_workspace_marker(dir: &Path) -> Option<ImplicitRootReason> {
    if dir.join("pnpm-workspace.yaml").is_file() {
        return Some(ImplicitRootReason::PnpmWorkspace);
    }
    if read_regular_file_to_string(&dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .as_ref()
        .is_some_and(crate::config::package_json_declares_workspace)
    {
        return Some(ImplicitRootReason::PackageJsonWorkspaces);
    }
    if crate::bounded_input::read_metadata_toml(dir.join("pyproject.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .is_some_and(|document| {
            document
                .get("tool")
                .and_then(|tool| tool.get("uv"))
                .and_then(|uv| uv.get("workspace"))
                .is_some_and(toml::Value::is_table)
        })
    {
        return Some(ImplicitRootReason::UvWorkspace);
    }
    None
}

/// An ordinary package or project manifest at or above the current directory.
/// `resolve_project_root` anchors on workspaces, Cargo packages and Git top
/// levels only, so a standalone npm or Python project without Git still reads
/// as unanchored there; it is a project, and the repair-lifecycle gate keeps
/// its ordinary answers (#12417).
pub(in crate::cli) fn package_manifest_above_current_dir() -> bool {
    const MANIFESTS: [&str; 4] = ["package.json", "pyproject.toml", "setup.py", "setup.cfg"];
    let Ok(start) = std::fs::canonicalize(".") else {
        return true;
    };
    start
        .ancestors()
        .any(|dir| MANIFESTS.iter().any(|name| dir.join(name).is_file()))
}

/// The cause an implicit repair-lifecycle run refuses with (#12417): the
/// current directory sits under no workspace, package or Git top level, and
/// no ordinary package manifest excuses it, so the directory is not a project
/// and there is no repair state to answer about. `None` when the run is
/// anchored (or the walk failed, which the ordinary resolution reports).
pub(in crate::cli) fn unanchored_implicit_root_cause() -> Option<String> {
    if !matches!(resolve_project_root(Path::new(".")), Ok(None)) {
        return None;
    }
    if package_manifest_above_current_dir() {
        return None;
    }
    Some(
        "no workspace, package or Git repository was found above the current directory, so ripr did not look for repair state; run from inside your project or pass `--root <dir>`"
            .to_string(),
    )
}

/// The repair-lifecycle root resolution (`repair`, `continue`, `status`, and
/// the `agent` spellings): the same implicit root [`resolve_implicit_command_root`]
/// resolves, but an implicit run that no project anchors refuses instead of
/// silently retaining the current directory (#12417). Retaining it made the
/// spellings read or answer about an unrelated tree as if it were a project —
/// for `continue`, by scanning that whole tree for a repair start. `check`,
/// `pilot`, `context`, `rerun`, `diff`, `explain` and `cache` keep
/// [`resolve_implicit_command_root`] (retain-start); an explicit `--root`
/// skips the gate.
pub(in crate::cli) fn resolve_implicit_command_root_refusing(
    root: &mut PathBuf,
    root_explicit: bool,
) -> Result<Option<String>, String> {
    if root_explicit {
        return resolve_implicit_command_root(root, root_explicit);
    }
    if let Some(cause) = unanchored_implicit_root_cause() {
        return Err(cause);
    }
    resolve_implicit_command_root(root, root_explicit)
}

/// Shared by every command that takes `--root` and defaults to `.`: without a
/// typed `--root`, resolve the workspace root exactly as `ripr check` does
/// (#8767), with the same stderr disclosure. A typed `--root` is kept as given.
///
/// Returns the invocation directory relative to the widened root (`crates/app`)
/// when the root moved, so callers can bind member-relative file selectors with
/// [`bind_member_selector_file`]; `None` when the root did not change.
pub(in crate::cli) fn resolve_implicit_command_root(
    root: &mut PathBuf,
    root_explicit: bool,
) -> Result<Option<String>, String> {
    if root_explicit {
        return Ok(None);
    }
    let mut input = CheckInput {
        root: root.clone(),
        ..CheckInput::default()
    };
    resolve_implicit_workspace_root(&mut input)?;
    // #7468 parity: a closer member-level ripr.toml is skipped by the walk.
    if input.root != *root
        && let Some(warning) = skipped_closer_config_warning(Path::new("."), &input.root)
    {
        eprintln!("{}", terminal_safe(warning));
    }
    let moved = input.root != *root;
    let prefix = if moved {
        // Fail closed: without the invocation prefix, relative file selectors
        // could silently resolve against a sibling member.
        let relate = || -> Option<String> {
            let cwd = std::fs::canonicalize(".").ok()?;
            let base = std::fs::canonicalize(&input.root).ok()?;
            let relative = cwd.strip_prefix(base).ok()?;
            let text = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            (!text.is_empty()).then_some(text)
        };
        Some(relate().ok_or_else(|| {
            "cannot relate the current directory to the resolved workspace root; pass --root PATH to select the analysis root explicitly"
                .to_string()
        })?)
    } else {
        None
    };
    *root = input.root;
    Ok(prefix)
}

/// #8767: when the root was implicitly widened, a relative file selector that
/// names an existing file under the invocation directory means that file, so it
/// is rewritten to its workspace-relative path before resolution; otherwise the
/// suffix matcher could pick a sibling member's `src/lib.rs`. When the selector
/// also exists workspace-relative, the invocation-directory file wins (the
/// operator typed it from that directory). A selector that is neither an
/// existing invocation-directory file nor an exact workspace-relative file is
/// refused rather than left to repo-wide suffix matching, which could land on a
/// sibling member. Absolute paths and an unmoved root pass through unchanged.
pub(in crate::cli) fn bind_member_selector_file(
    prefix: Option<&str>,
    root: &Path,
    file: &str,
) -> Result<String, String> {
    let Some(prefix) = prefix else {
        return Ok(file.to_string());
    };
    let path = Path::new(file);
    if path.is_absolute() {
        return Ok(file.to_string());
    }
    if Path::new(".").join(path).is_file() {
        return Ok(format!("{prefix}/{}", file.trim_start_matches("./")));
    }
    if root.join(path).is_file() {
        return Ok(file.to_string());
    }
    Err(format!(
        "`{file}` names no file under the invocation directory `{prefix}` or the workspace root; pass `--root .` to select this directory, or the full workspace-relative path (for example `{prefix}/{}`)",
        file.trim_start_matches("./")
    ))
}

/// [`bind_member_selector_file`] for a `file:line` repair item. Seam ids and
/// structured ids (`gap:rust:...:3`, `repo-probe:src/lib.rs:predicate:12345678`)
/// are not file selectors: a file path never contains `:`, so any item whose
/// pre-line part does is passed through unchanged for the id resolvers.
pub(super) fn bind_member_selector_item(
    prefix: Option<&str>,
    root: &Path,
    item: &str,
) -> Result<String, String> {
    match item.rsplit_once(':') {
        Some((file, line))
            if line.parse::<usize>().is_ok()
                && !file.contains(':')
                && (file.contains('/') || file.contains('.')) =>
        {
            let bound = bind_member_selector_file(prefix, root, file)?;
            if bound != file {
                refuse_root_shadowed_selector(root, &bound)?;
            }
            Ok(format!("{bound}:{line}"))
        }
        _ => Ok(item.to_string()),
    }
}

/// The shared `file:line` matcher also accepts a path suffix (`wanted` ends
/// with the stored path), so a selector bound to `pkg/src/lib.rs` would match
/// a workspace-root package's `src/lib.rs` at the same line. When a proper
/// suffix of the bound path names a real file under the root, the path cannot
/// distinguish the two, so the bound selector is refused instead of risking a
/// seam of another package. `--root .` analyzes the invocation directory alone.
pub(super) fn refuse_root_shadowed_selector(root: &Path, bound: &str) -> Result<(), String> {
    for (index, _) in bound.match_indices('/') {
        let suffix = &bound[index + 1..];
        if suffix.is_empty() || suffix.split('/').any(|part| part == "..") {
            continue;
        }
        if root.join(suffix).is_file() {
            return Err(format!(
                "`{bound}` also matches the workspace-root file `{suffix}` by path suffix, and a file:line selector cannot tell them apart; pass `--root .` to analyze this directory alone, or select the gap by its seam or gap ID"
            ));
        }
    }
    Ok(())
}

pub(super) fn resolve_implicit_workspace_root(input: &mut CheckInput) -> Result<(), String> {
    let resolved = resolve_project_root(Path::new(".")).map_err(|error| {
        format!("{error}; pass --root PATH to select the analysis root explicitly")
    })?;
    let Some((root, reason)) = resolved else {
        return Ok(());
    };
    let current = std::fs::canonicalize(".")
        .map_err(|error| format!("resolve current directory failed: {error}; run from a directory that still exists, or pass `--root <dir>`"))?;
    if root == current {
        return Ok(());
    }

    eprintln!(
        "{}",
        terminal_safe(format!(
            "ripr: resolved workspace root to {} ({})",
            crate::output::path::human_path(&root),
            reason.disclosure()
        ))
    );
    input.root = root;
    Ok(())
}

/// Stderr line when implicit root resolution skipped a closer `ripr.toml`
/// (#7468). Recovery is `--root` at the directory that holds the closer file,
/// spelled relative to the invocation directory (#17530): `.` when the file
/// sits there, `..`/`../..` from below it. `--root .` from a deeper directory
/// would load the file but analyze a narrower root, where its root-relative
/// patterns stop matching. Both spellings are shell-neutral (Bash and
/// PowerShell). Explicit `--root` skips the workspace walk, and config
/// discovery from there loads the closer file. The narrower root no longer
/// reads tests outside it, which the line says, because in a workspace those
/// are often the tests that notice the change.
fn skipped_closer_config_warning(invocation_root: &Path, analysis_root: &Path) -> Option<String> {
    let (closer, loaded) =
        crate::config::closer_config_skipped_by_analysis_root(invocation_root, analysis_root)?;
    let shown_closer = output::path::human_path(&closer);
    let shown_analysis = output::path::human_path(analysis_root);
    let governed = match loaded {
        Some(path) => format!("applied `{}`", output::path::human_path(&path)),
        None => "used built-in defaults".to_string(),
    };
    let recovery_root = closer
        .parent()
        .and_then(|directory| relative_ancestor_spelling(invocation_root, directory))
        .unwrap_or_else(|| ".".to_string());
    let target = match closer.parent() {
        Some(directory) if recovery_root != "." => {
            format!("`{}`", output::path::human_path(directory))
        }
        _ => "this directory".to_string(),
    };
    Some(format!(
        "ripr: warning: resolved analysis root `{shown_analysis}` {governed}; ignored closer `{shown_closer}`. Pass `--root {recovery_root}` to analyze {target} with the closer file; tests outside it are then not read."
    ))
}

/// `.`, `..`, `../..`, ... when `ancestor` is `directory` or one of its
/// ancestors; `None` otherwise.
fn relative_ancestor_spelling(directory: &Path, ancestor: &Path) -> Option<String> {
    let directory = std::fs::canonicalize(directory).ok()?;
    let ancestor = std::fs::canonicalize(ancestor).ok()?;
    let below = directory.strip_prefix(&ancestor).ok()?;
    let depth = below
        .components()
        .filter(|component| matches!(component, std::path::Component::Normal(_)))
        .count();
    Some(if depth == 0 {
        ".".to_string()
    } else {
        vec![".."; depth].join("/")
    })
}

/// Options that consume the next argument as a value. `help_request` skips
/// those values so `--diff --all` names a file rather than the help modifier.
/// `check_value_options_match_the_documented_value_taking_flags` derives the
/// same set from the exhaustive help and fails when this list drifts.
const CHECK_VALUE_OPTIONS: &[&str] = &[
    "--root",
    "--base",
    "--diff",
    "--candidate-tree",
    "--candidate-base",
    "--path",
    "--exclude",
    "--mode",
    "--format",
    "--gap-ledger",
    "--perl-facts",
    "--suppression-policy",
    "--output-dir",
    "--write-artifact",
    "--git-timeout",
    "--timeout",
    "--color",
];

/// Value-taking options whose values are enumerated names (never flag-shaped).
const CHECK_ENUM_OPTIONS: &[&str] = &["--mode", "--format", "--color"];

/// `Some(all)` when `--help`/`-h` is a real flag among `args` (not an option's
/// value). Help wins over every other argument, so it never fails on a later
/// option value, and `--all` (anywhere) widens it to the full reference. On its
/// own `--all` is not a flag and falls through to the unknown-argument error.
fn help_request(args: &[String]) -> Option<bool> {
    let (mut help, mut all) = (false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => help = true,
            "--all" => all = true,
            // An enumerated value never looks like a flag, so `--mode --help`
            // is a help request rather than the mode `--help`.
            option
                if CHECK_ENUM_OPTIONS.contains(&option)
                    && args.get(i + 1).is_some_and(|next| next.starts_with('-')) => {}
            option if CHECK_VALUE_OPTIONS.contains(&option) => i += 1,
            _ => {}
        }
        i += 1;
    }
    help.then_some(all)
}

fn parse_git_timeout(value: &str) -> Result<Option<std::time::Duration>, String> {
    parse_seconds_flag("--git-timeout", value)
}

/// An argv seconds flag (`--git-timeout`, `--timeout`). Only the argv path
/// notes the typed refusal (#11979): the environment-variable spellings go
/// through the check refusal envelope instead.
fn parse_seconds_flag(flag: &str, value: &str) -> Result<Option<std::time::Duration>, String> {
    parse_git_timeout_from(flag, value).inspect_err(|message| {
        crate::cli::usage_refusal::note_invalid_value(value, message);
    })
}

/// Parse a git timeout in seconds from `source` (the flag or the env var),
/// naming that source in every refusal so a typo never runs with a silently
/// different deadline (#4374).
fn parse_git_timeout_from(
    source: &str,
    value: &str,
) -> Result<Option<std::time::Duration>, String> {
    crate::app::parse_git_timeout_seconds(source, value)
}

/// `--timeout` / `RIPR_CHECK_TIMEOUT`: the whole-run analysis wall-clock
/// budget in seconds, `0` disabling it (#5369). Same shape as the git
/// deadline, so a typo never runs with a silently different bound.
fn parse_check_timeout_from(
    source: &str,
    value: &str,
) -> Result<Option<std::time::Duration>, String> {
    parse_git_timeout_from(source, value)
}

fn check_timeout_from_env(
    explicit: bool,
    env_value: Result<String, std::env::VarError>,
) -> Result<Option<Option<std::time::Duration>>, String> {
    if explicit {
        return Ok(None);
    }
    match env_value {
        Ok(value) => parse_check_timeout_from("RIPR_CHECK_TIMEOUT", &value).map(Some),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("RIPR_CHECK_TIMEOUT must be valid UTF-8; set it to a whole number of seconds, or unset it".to_string())
        }
    }
}

pub(super) fn git_timeout_from_env(
    explicit: bool,
    env_value: Result<String, std::env::VarError>,
) -> Result<Option<Option<std::time::Duration>>, String> {
    if explicit {
        return Ok(None);
    }
    crate::app::git_timeout_from_env_value(env_value)
}

/// The argv spelling of a path flag already taken. Every such slot is built
/// from a UTF-8 argv string, so the round trip is exact (#17579).
fn path_text(slot: &Option<PathBuf>) -> Option<&str> {
    slot.as_deref().and_then(Path::to_str)
}

/// Record one argv output selection, refusing a second one that disagrees
/// (#4535). Repeating the same format is accepted.
fn select_output_format(
    selection: &mut Option<String>,
    format: &mut OutputFormat,
    spelling: String,
    chosen: OutputFormat,
) -> Result<(), String> {
    if let Some(previous) = selection.as_deref()
        && *format != chosen
    {
        return Err(format!(
            "`{previous}` and `{spelling}` select different output formats; pass one"
        ));
    }
    *format = chosen;
    *selection = Some(spelling);
    Ok(())
}

/// The usage refusal for `--suppression-policy` on a format that cannot
/// apply it (#1441, #15377). It names the requested format: `agent`,
/// `json-terse` and the SARIF formats refuse too, which the old "SARIF,
/// badge, or repo formats" wording left out.
fn suppression_policy_format_refusal(format: OutputFormat) -> String {
    format!(
        "--suppression-policy applies to the findings-based check formats (human, human-full, json, json-compact, github, missed-txt, agent) and to sarif and sarif-compact; \
         --format {} does not apply it. Drop the flag, or pick one of those formats",
        format.primary_cli_name()
    )
}

/// Refusal exit for a post-argv-parse `check` failure (#6834, widened #7332).
///
/// Machine-readable formats write a refusal document to stdout first — the
/// frozen scope-guard envelope or the structural [`CoreError::check_refusal`]
/// envelope for JSON (#6834), and each machine format's own refusal shape
/// for SARIF, GitHub annotations, badge JSON, repo-exposure JSON, and
/// agent-seam-packets JSON (#7332) — then the unchanged prose error returns
/// for stderr. Human formats and formats without an honest refusal shape
/// return the prose untouched. Failures before a result is rendered route
/// through here; a rendered `unsupported_input` result keeps its original
/// report instead of appending a refusal. Argv usage errors return before
/// the envelope snapshot exists and stay prose-only.
pub(super) fn refuse_check(
    envelope_input: &CheckInput,
    format: OutputFormat,
    error: impl Into<CoreError>,
) -> String {
    let error = error.into();
    if format == OutputFormat::Agent {
        return refuse_agent(&error);
    }
    let rendered = match machine_refusal_document(envelope_input, format, &error) {
        Some(rendered) => rendered,
        // Human formats (and machine formats without an honest refusal shape)
        // stay prose-only; an analysis_timeout refusal appends the same
        // bounded recovery the JSON envelope carries (#10796).
        None => return human_refusal_prose(&error),
    };
    match rendered {
        Ok(document) => {
            if let Err(write) = write_stdout_chunked(&document) {
                return write;
            }
        }
        Err(render) => return render,
    }
    error.to_string()
}

/// The agent refusal (#14452): the stdout record, then the stderr prose. A
/// timed run consumes the stashed projection once, so its bounded retry rides
/// `next=` and stderr keeps the same requested echo and facts the human
/// format gets.
fn refuse_agent(error: &CoreError) -> String {
    let notice = error.refusal_notice(&crate::config::config_error_summary);
    let projection = if notice.identity == "analysis_timeout" {
        app::timeout_refusal::take_stashed()
    } else {
        None
    };
    let retry = projection
        .as_ref()
        .and_then(app::timeout_refusal::TimeoutRefusalProjection::replayable_recovery_command);
    let document = output::human::render_agent_refusal(&notice, retry.as_deref());
    if let Err(write) = write_stdout_chunked(&document) {
        return write;
    }
    match projection {
        Some(projection) => format!("{error}\n{}", projection.human_recovery_text()),
        None => error.to_string(),
    }
}

/// The stderr refusal for a format with no machine refusal document. A timed
/// run consumes the stashed input-context projection so native human
/// consumers get the requested echo, the published facts, and the bounded
/// retry; every other failure keeps its unchanged prose.
fn human_refusal_prose(error: &CoreError) -> String {
    if error
        .refusal_notice(&crate::config::config_error_summary)
        .identity
        == "analysis_timeout"
        && let Some(projection) = app::timeout_refusal::take_stashed()
    {
        return format!("{error}\n{}", projection.human_recovery_text());
    }
    error.to_string()
}

/// The refusal document for a machine-readable `check` format (#7332).
///
/// Every machine format named by the output contract gets a document
/// parseable as that format, carrying the same typed identity and repair
/// route; human formats and machine formats without an honest refusal shape
/// return `None` and stay prose-only (the named limitation lives in
/// `docs/EXIT_CODES.md`). Formats are matched explicitly — a new machine
/// format must decide its refusal shape here instead of silently inheriting
/// the zero-byte gap.
pub(super) fn machine_refusal_document(
    envelope_input: &CheckInput,
    format: OutputFormat,
    error: &CoreError,
) -> Option<Result<String, String>> {
    let notice = error.refusal_notice(&crate::config::config_error_summary);
    match format {
        OutputFormat::Json | OutputFormat::JsonCompact => Some(
            check_json_refusal(envelope_input, error)
                .map(|document| output::compact_json::finish(document, &format)),
        ),
        // SARIF: a schema-valid run whose only signal is a
        // tool-configuration notification — uploadable to code scanning,
        // which an empty stream is not.
        OutputFormat::Sarif => Some(Ok(output::sarif::render_refusal_sarif(
            &notice,
            &envelope_input.root,
            envelope_input.base.as_deref(),
        ))),
        OutputFormat::SarifCompact => Some(Ok(output::sarif::render_refusal_sarif_compact(
            &notice,
            &envelope_input.root,
            envelope_input.base.as_deref(),
        ))),
        // GitHub: one workflow-command error annotation, escaped like every
        // other line of the format.
        OutputFormat::Github => Some(Ok(output::github::render_refusal(&notice))),
        // missed-txt: one `# ` comment line, never zero bytes (an empty
        // gap list would read as clean) and never a parseable gap line.
        OutputFormat::MissedTxt => Some(Ok(output::missed_txt::render_refusal(&notice))),
        // Badge JSON: the degraded-state convention (warn + lightgrey,
        // zeroed counts, named message) applied to a refused run.
        OutputFormat::BadgeJson => Some(Ok(output::badge::render_native_json(
            &output::badge::refusal_badge_summary(&notice),
        ))),
        // Repo-exposure and agent-seam-packets JSON: the format's own
        // run_status/limitations envelope with `refused` and zeroed arrays.
        OutputFormat::RepoExposureJson => {
            Some(Ok(output::repo_exposure::render_refusal_json(&notice)))
        }
        OutputFormat::AgentSeamPacketsJson => {
            Some(Ok(output::agent_seam_packets::render_refusal_json(&notice)))
        }
        // json-terse and check-findings-json (#14499): the same check JSON
        // refusal envelope. check-findings-json carries no artifact identity,
        // so a verify that requires a snapshot still rejects it.
        OutputFormat::JsonTerse => Some(
            check_json_refusal(envelope_input, error)
                .and_then(|document| output::json::render_terse(&document)),
        ),
        OutputFormat::CheckFindingsJson => Some(check_json_refusal(envelope_input, error)),
        // Every other badge family: the same degraded badge under its own
        // kind and scope, in its own native or Shields projection.
        OutputFormat::BadgeShields
        | OutputFormat::BadgePlusJson
        | OutputFormat::BadgePlusShields
        | OutputFormat::RepoBadgeJson
        | OutputFormat::RepoBadgeShields
        | OutputFormat::RepoBadgePlusJson
        | OutputFormat::RepoBadgePlusShields => {
            use output::badge::{BadgeKind, BadgeScope};
            let kind = match format {
                OutputFormat::BadgePlusJson
                | OutputFormat::BadgePlusShields
                | OutputFormat::RepoBadgePlusJson
                | OutputFormat::RepoBadgePlusShields => BadgeKind::RiprPlus,
                _ => BadgeKind::Ripr,
            };
            let scope = if format.is_repo_scope() {
                BadgeScope::Repo
            } else {
                BadgeScope::Diff
            };
            let summary = output::badge::refusal_badge_summary_for(&notice, kind, scope);
            let shields = matches!(
                format,
                OutputFormat::BadgeShields
                    | OutputFormat::BadgePlusShields
                    | OutputFormat::RepoBadgeShields
                    | OutputFormat::RepoBadgePlusShields
            );
            Some(Ok(if shields {
                output::badge::render_shields_json(&summary)
            } else {
                output::badge::render_native_json(&summary)
            }))
        }
        OutputFormat::RepoSarif => Some(Ok(output::sarif::render_repo_refusal_sarif(
            &notice,
            &envelope_input.root,
            envelope_input.base.as_deref(),
        ))),
        OutputFormat::RepoSarifCompact => {
            Some(Ok(output::sarif::render_repo_refusal_sarif_compact(
                &notice,
                &envelope_input.root,
                envelope_input.base.as_deref(),
            )))
        }
        OutputFormat::RepoSeamsJson => Some(Ok(output::repo_seams::render_refusal_json(&notice))),
        OutputFormat::RepoExposureSummaryJson => {
            Some(Ok(output::repo_exposure::render_summary_refusal_json(
                &notice,
                &envelope_input.root,
                envelope_input.base.as_deref(),
                envelope_input.mode.as_str(),
            )))
        }
        // Agent: the format's own refused stop/verify record, never zero
        // bytes an agent could read as an empty result (#14452).
        OutputFormat::Agent => Some(Ok(output::human::render_agent_refusal(&notice, None))),
        _ => None,
    }
}

/// The check JSON refusal envelope every JSON-family `check` format shares:
/// a scope-guard refusal keeps its frozen `diff_scope_oversized` /
/// `repo_scope_oversized` document, and every other failure gets the typed
/// refusal (#14499 review: the guard runs first for every JSON format).
fn check_json_refusal(envelope_input: &CheckInput, error: &CoreError) -> Result<String, String> {
    match output::limited_check::render_diff_scope_limited_check_json(envelope_input, error) {
        Ok(Some(rendered)) => Ok(rendered),
        Ok(None) => output::limited_check::render_check_failure_json(envelope_input, error),
        Err(render) => Err(render),
    }
}

/// The invocation authority and failure state at the analysis-timeout site,
/// bundled so the stash helper stays one coherent input.
struct TimeoutRefusalSite<'a> {
    input: &'a CheckInput,
    error: &'a CoreError,
    budget: Option<std::time::Duration>,
    format: OutputFormat,
    /// The explicit `--format VALUE` spelling from argv, when one was given.
    format_explicit: Option<String>,
    /// The explicit `--output-dir` destination, when the invocation named one.
    output_dir: Option<PathBuf>,
    /// The requested input source the CLI established before analysis.
    source: crate::analysis::InputSource,
    worktree_explicit: bool,
    committed_explicit: bool,
    candidate_tree: Option<String>,
    candidate_base: Option<String>,
    slot: &'a crate::analysis::InputFactsSlot,
}

/// Stash the availability-aware input-context projection when the budget
/// fired (#10796), so the refusal renderer — JSON envelope or human stderr —
/// can offer the requested echo, the published facts, and one bounded retry.
/// Non-timeout failures never stash: their refusals stay byte-identical.
fn stash_timeout_refusal(site: &TimeoutRefusalSite<'_>) {
    use crate::core_error::CheckFailureKind;
    if site.error.check_failure_kind() != Some(CheckFailureKind::AnalysisTimeout) {
        return;
    }
    let Some(budget) = site.budget else {
        return;
    };
    let projection = app::timeout_refusal::build(
        site.input,
        app::timeout_refusal::RequestedSourceContext {
            source: site.source,
            worktree_explicit: site.worktree_explicit,
            committed_explicit: site.committed_explicit,
            candidate_tree: site.candidate_tree.clone(),
            candidate_base: site.candidate_base.clone(),
        },
        budget,
        site.format == OutputFormat::Json,
        site.format_explicit.clone(),
        site.output_dir.clone(),
        crate::analysis::published_input_facts(site.slot),
    );
    app::timeout_refusal::stash(projection);
}

pub(in crate::cli) fn check(args: &[String]) -> Result<(), String> {
    // #14700: one run, so each index-level analysis-limit family prints once.
    crate::analysis::IndexDisclosureRun::default().scope(|| check_inner(args, None))
}

#[cfg(unix)]
pub(in crate::cli) fn check_with_interrupt_flags(
    args: &[String],
    flags: crate::cli::interrupt::InterruptFlags,
) -> Result<(), String> {
    crate::analysis::IndexDisclosureRun::default().scope(|| check_inner(args, Some(flags)))
}

fn check_inner(
    args: &[String],
    interrupt_flags: Option<crate::cli::interrupt::InterruptFlags>,
) -> Result<(), String> {
    // #10796: one CLI invocation must never inherit a timed-out run's stashed
    // input context on this thread.
    app::timeout_refusal::clear_stashed();
    #[cfg(not(unix))]
    let _ = interrupt_flags;
    let mut input = CheckInput {
        git_timeout: Some(app::default_cli_git_timeout()),
        ..CheckInput::default()
    };
    let mut explicit = CheckInputExplicit::default();
    let mut gap_ledger: Option<PathBuf> = None;
    // RIPR-SPEC-0083: track whether the user provided any analysis scope.
    // Starts false; set true when --diff, --base, or --worktree is parsed from argv.
    // --mode is a SPEED TIER on the diff path, NOT a scope provider — a bare
    // `ripr check --mode fast` analyzes nothing and must still show the no-scope
    // disclosure. When still false at analysis time, the output discloses that
    // nothing was analyzed, preventing an empty result from being read as clean.
    let mut scope_explicitly_provided = false;
    // RIPR-SPEC-0084: track whether --base was explicitly given by the user.
    // When false, the CLI resolves the repo's real default branch before
    // running analysis. An explicit bad --base keeps its error; only the
    // default path triggers auto-resolution.
    let mut base_explicitly_provided = false;
    let mut worktree_explicitly_provided = false;
    // RIPR-SPEC-0116 amendment: `--committed` forces the committed-history
    // diff (`<base>...HEAD`) even when the working tree is dirty. Without it
    // or `--worktree`, a dirty tree is analyzed as a working tree.
    let mut committed_explicitly_provided = false;
    let mut legend_requested = false;
    let mut color_choice: Option<crate::output::style::ColorChoice> = None;
    // #4535: the output selection that argv made, spelled as the user wrote
    // it, so a second selection that disagrees is refused by name instead of
    // silently winning.
    let mut format_selection: Option<String> = None;
    // #10796: the explicit `--format VALUE` spelling, preserved for the
    // timeout refusal's bounded retry (the `--json` spelling rides the
    // resolved format instead).
    let mut format_explicit: Option<String> = None;
    let mut root_explicitly_provided = false;
    // RIPR-SPEC-0140: explicit artifact sink for the explain/context reuse
    // pair. No implicit cache: the user names the artifact path.
    let mut write_artifact: Option<PathBuf> = None;
    let mut git_timeout_explicitly_provided = false;
    let mut check_timeout = super::check_budget::default_check_timeout();
    let mut check_timeout_explicitly_provided = false;
    let mut candidate_tree: Option<String> = None;
    let mut candidate_base: Option<String> = None;
    let mut quiet = false;
    let mut scope_include: Vec<String> = Vec::new();
    // #17936: positional PATHs as typed; bound once the root is known.
    let mut scope_positional: Vec<String> = Vec::new();
    let mut scope_exclude: Vec<String> = Vec::new();
    if let Some(all) = help_request(args) {
        help::print_check_help(all);
        return Ok(());
    }
    let mut output_dir: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                let reconciled =
                    reconcile_root(&input.root, root_explicitly_provided, value, "check")?;
                input.root = reconciled;
                root_explicitly_provided = true;
            }
            "--base" => {
                i += 1;
                let value = expect_value(args, i, "--base")?;
                reconcile_value(input.base.as_deref(), "--base", value, "check")?;
                input.base = Some(value.to_string());
                scope_explicitly_provided = true;
                base_explicitly_provided = true;
            }
            "--diff" => {
                i += 1;
                let value = expect_path_value(args, i, "--diff")?;
                reconcile_value(path_text(&input.diff_file), "--diff", value, "check")?;
                input.diff_file = Some(PathBuf::from(value));
                scope_explicitly_provided = true;
            }
            // #3237/#3278: immutable Git candidate input. The subject
            // owns both identities; --diff/--base conflicts are
            // rejected at binding (app::analysis_subject).
            "--candidate-tree" => {
                i += 1;
                let value = expect_value(args, i, "--candidate-tree")?;
                reconcile_value(
                    candidate_tree.as_deref(),
                    "--candidate-tree",
                    value,
                    "check",
                )?;
                candidate_tree = Some(value.to_string());
                scope_explicitly_provided = true;
            }
            "--candidate-base" => {
                i += 1;
                let value = expect_value(args, i, "--candidate-base")?;
                reconcile_value(
                    candidate_base.as_deref(),
                    "--candidate-base",
                    value,
                    "check",
                )?;
                candidate_base = Some(value.to_string());
            }
            // #9277: repeatable file-scope narrowing. Not a scope provider: it
            // filters the diff another flag (or the default base) supplies.
            "--path" => {
                i += 1;
                scope_include.push(expect_value(args, i, "--path")?.to_string());
            }
            "--exclude" => {
                i += 1;
                scope_exclude.push(expect_value(args, i, "--exclude")?.to_string());
            }
            "--worktree" => {
                scope_explicitly_provided = true;
                worktree_explicitly_provided = true;
            }
            // #10481: print the Evidence legend even after the first run.
            "--legend" => legend_requested = true,
            "--color" => {
                i += 1;
                let value = expect_value(args, i, "--color")?;
                // An empty value names the flag as the refusal token, like
                // the other value flags; an empty unknown-value token would
                // not validate against the CLI refusal schema.
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--color",
                        "--color requires a value: auto, always, or never",
                    ));
                }
                color_choice = Some(match value {
                    "auto" => crate::output::style::ColorChoice::Auto,
                    "always" => crate::output::style::ColorChoice::Always,
                    "never" => crate::output::style::ColorChoice::Never,
                    other => {
                        return Err(crate::cli::suggest::unknown_value(
                            "color",
                            other,
                            &["auto", "always", "never"],
                        ));
                    }
                });
            }
            "--committed" => {
                // Not a scope provider: it picks how the default or explicit
                // base is diffed, not what the base is.
                committed_explicitly_provided = true;
            }
            "--mode" => {
                i += 1;
                input.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                explicit.mode = true;
                // NOTE: do NOT set scope_explicitly_provided here.
                // --mode is a speed tier on the diff path, not a scope provider.
                // `ripr check --mode fast` with no --diff/--base analyzes nothing
                // and must still trigger the no-scope disclosure (RIPR-SPEC-0083).
                // #2644: the `fast` no-op notice is NOT emitted here — argv
                // position is not the effective mode. It fires once after the
                // config merge below.
            }
            "--json" => {
                select_output_format(
                    &mut format_selection,
                    &mut input.format,
                    "--json".to_string(),
                    OutputFormat::Json,
                )?;
            }
            "--format" => {
                i += 1;
                let value = expect_value(args, i, "--format")?;
                select_output_format(
                    &mut format_selection,
                    &mut input.format,
                    format!("--format {value}"),
                    parse_format(value)?,
                )?;
                // #10796: the refusal's bounded retry must repeat the explicit
                // non-JSON format spelling the user chose, not the resolved
                // enum default.
                format_explicit = Some(value.to_string());
            }
            "--gap-ledger" => {
                i += 1;
                let value = expect_value(args, i, "--gap-ledger")?;
                reconcile_value(path_text(&gap_ledger), "--gap-ledger", value, "check")?;
                gap_ledger = Some(PathBuf::from(value));
            }
            "--no-unchanged-tests" => {
                input.include_unchanged_tests = false;
                explicit.include_unchanged_tests = true;
            }
            "--perl-facts" => {
                i += 1;
                let value = expect_value(args, i, "--perl-facts")?;
                reconcile_value(
                    path_text(&input.perl_facts_path),
                    "--perl-facts",
                    value,
                    "check",
                )?;
                input.perl_facts_path = Some(PathBuf::from(value));
            }
            "--suppression-policy" => {
                i += 1;
                let value = expect_path_value(args, i, "--suppression-policy")?;
                reconcile_value(
                    path_text(&input.suppression_policy),
                    "--suppression-policy",
                    value,
                    "check",
                )?;
                input.suppression_policy = Some(PathBuf::from(value));
            }
            "--output-dir" => {
                i += 1;
                if output_dir.is_some() {
                    return Err("pass --output-dir once".into());
                }
                output_dir = Some(PathBuf::from(expect_value(args, i, "--output-dir")?));
            }
            "--write-artifact" => {
                i += 1;
                let value = expect_path_value(args, i, "--write-artifact")?;
                reconcile_value(
                    path_text(&write_artifact),
                    "--write-artifact",
                    value,
                    "check",
                )?;
                write_artifact = Some(PathBuf::from(value));
            }
            "--git-timeout" => {
                i += 1;
                let value = expect_value(args, i, "--git-timeout")?;
                input.git_timeout = parse_git_timeout(value)?;
                git_timeout_explicitly_provided = true;
            }
            "--timeout" => {
                i += 1;
                let value = expect_value(args, i, "--timeout")?;
                check_timeout = parse_seconds_flag("--timeout", value)?;
                check_timeout_explicitly_provided = true;
            }
            "--quiet" => {
                quiet = true;
            }
            // `help_request` already consumed `--all` alongside `--help`; here
            // it has no `--help` to widen, so it is still an unknown argument.
            "--all" => return Err(unknown_argument("check", "--all")),
            // #17342: `ripr check help` is a help request in the wrong order,
            // not a path; as a scope it only failed later with
            // scope_filter_matched_nothing. `--path help` still scopes to a
            // path of that name.
            "help" => {
                return Err(
                    "`help` after `ripr check` is not a path. For check's help, run \
                            `ripr help check`; to limit the run to a path named `help`, pass \
                            `--path help`."
                        .into(),
                );
            }
            // #14307: a bare argument is a `--path` scope, like `git diff
            // PATH`; it shares --path's matching and fail-closed refusal.
            path if !path.is_empty() && !path.starts_with('-') => {
                scope_positional.push(path.to_string());
            }
            other => return Err(unknown_argument("check", other)),
        }
        i += 1;
    }
    if output_dir.is_some()
        && (input
            .diff_file
            .as_deref()
            .is_none_or(|path| path == Path::new("-"))
            || format_selection.is_some()
            || worktree_explicitly_provided
            || committed_explicitly_provided
            || candidate_tree.is_some()
            || candidate_base.is_some()
            || gap_ledger.is_some()
            || write_artifact.is_some()
            || input.suppression_policy.is_some())
    {
        return Err("--output-dir requires a named --diff file and cannot be combined with --format/--json, --worktree/--committed, --candidate-tree/--candidate-base, --gap-ledger, --write-artifact or --suppression-policy; pass a named `--diff <file>` and drop the other flags".into());
    }
    // #1441: --suppression-policy applies to the findings-based check
    // surfaces and, since #15377, to SARIF, where the explicit file replaces
    // the implicit `[suppressions] path` manifest. Badge/repo formats have
    // their own suppression projections — silently ignoring the flag there would misreport policy
    // application, so fail closed. #15377: this is a usage error decided by
    // argv alone, so it is refused here, before the refusal-envelope
    // snapshot: an agent or json-terse record would label it
    // `analysis_failed`, which reads as an analyzer failure.
    if input.suppression_policy.is_some()
        && !matches!(
            input.format,
            OutputFormat::Human
                | OutputFormat::HumanFull
                | OutputFormat::Json
                | OutputFormat::JsonCompact
                | OutputFormat::Github
                | OutputFormat::MissedTxt
                | OutputFormat::Agent
                | OutputFormat::Sarif
                | OutputFormat::SarifCompact
        )
    {
        return Err(suppression_policy_format_refusal(input.format));
    }
    // #20519: two diff sources that cannot be used together are decided by
    // argv alone, so they are refused here too. After the snapshot a JSON
    // caller would read `analysis_failed` for a run that never started.
    let diff_source_conflict = if worktree_explicitly_provided && input.diff_file.is_some() {
        Some((
            "--worktree",
            "check --worktree cannot be combined with --diff",
        ))
    } else if !committed_explicitly_provided {
        None
    } else if worktree_explicitly_provided {
        Some((
            "--committed",
            "check --committed and --worktree select different diff sources; pass one",
        ))
    } else if input.diff_file.is_some() {
        Some((
            "--committed",
            "check --committed cannot be combined with --diff",
        ))
    } else if candidate_tree.is_some() {
        Some((
            "--committed",
            "check --committed cannot be combined with --candidate-tree",
        ))
    } else {
        None
    };
    if let Some((flag, message)) = diff_source_conflict {
        return Err(crate::cli::usage_refusal::conflicting_flags(flag, message));
    }
    // #6834: refusal-envelope context for every failure below. Argv usage
    // errors above return before this snapshot exists and stay prose-only.
    // `format` never changes after this point (`apply_to_check_input`
    // touches only mode and unchanged-test inclusion), so the argv format
    // is the effective one for the whole run.
    let effective_format = input.format;
    let mut envelope_input = input.clone();
    let implicit_invocation = if root_explicitly_provided {
        None
    } else {
        std::fs::canonicalize(".").ok()
    };
    if root_explicitly_provided {
        // An explicit --root that is not a directory reached the diff loader
        // and surfaced git's spawn failure, complete with the full argv:
        // `failed to run git diff: failed to run git -C /no/such/dir ["-c",
        // "core.quotePath=true", "diff", ...]: No such file or directory`.
        // Validate it through the same authority `rerun`, `agent`, and
        // `swarm` already use, so the user is told which path is wrong rather
        // than being handed the invocation that failed on it. Only an explicit
        // root is checked: the implicit path below legitimately walks up from
        // the current directory.
        ensure_command_root(&input.root, "check").map_err(|err| {
            super::check_fanout::refuse(
                output_dir.as_deref(),
                &envelope_input,
                effective_format,
                CoreError::repository_root_unusable(err),
            )
        })?;
    } else {
        resolve_implicit_workspace_root(&mut input).map_err(|err| {
            super::check_fanout::refuse(
                output_dir.as_deref(),
                &envelope_input,
                effective_format,
                CoreError::repository_root_unusable(err),
            )
        })?;
    }
    let mut fanout_custody = output_dir
        .as_deref()
        .map(|destination| super::check_fanout::Custody::capture(&input, destination))
        .transpose()
        .map_err(|error| {
            super::check_fanout::refuse(output_dir.as_deref(), &input, effective_format, error)
        })?;
    // The root is now the effective one (resolved for implicit runs).
    envelope_input = input.clone();
    // RIPR-SPEC-0084: when no --base was explicitly given AND no --diff file
    // was provided, resolve the repo's real default branch instead of
    // hardcoding origin/main. Setting base to None here triggers
    // `load_diff` → `resolve_default_base`, which tries (in order):
    // symbolic-ref origin/HEAD → origin/main → origin/master → main → master.
    // When --diff is given, input.base is kept as-is (it appears in output for
    // informational purposes but is not used for the diff itself). When --base
    // is explicitly given, base_explicitly_provided is true and we preserve it.
    if !base_explicitly_provided && input.diff_file.is_none() {
        input.base = None;
    }
    // #2613: RIPR_GIT_TIMEOUT env var is a fallback when --git-timeout was
    // not passed on the command line. Seconds; 0 disables the deadline.
    if let Some(timeout) = git_timeout_from_env(
        git_timeout_explicitly_provided,
        std::env::var("RIPR_GIT_TIMEOUT"),
    )
    .map_err(|err| {
        super::check_fanout::refuse(
            super::check_fanout::refusal_destination(
                fanout_custody.as_ref(),
                output_dir.as_deref(),
            ),
            &envelope_input,
            effective_format,
            err,
        )
    })? {
        input.git_timeout = timeout;
    }
    if let Some(timeout) = check_timeout_from_env(
        check_timeout_explicitly_provided,
        std::env::var("RIPR_CHECK_TIMEOUT"),
    )
    .map_err(|err| {
        super::check_fanout::refuse(
            super::check_fanout::refusal_destination(
                fanout_custody.as_ref(),
                output_dir.as_deref(),
            ),
            &envelope_input,
            effective_format,
            err,
        )
    })? {
        check_timeout = timeout;
    }
    // #9277: --path/--exclude narrow a diff's changed files. A repo-scoped
    // format reads no diff, so accepting them there would claim a bound the
    // run never applied; refuse instead. Pattern shape errors surface here,
    // before any analysis starts.
    // #16956: the outside-root hint names a bare `ripr check --root <top>`,
    // so it only fits a run that chose no diff source, base or file scope.
    // #17936: a positional PATH may be absolute or relative to the current
    // directory; bind it to the repository-relative pattern --path takes.
    for typed in scope_positional {
        match super::check_positional_scope::bind_positional_scope_path(
            &typed,
            &input.root,
            Path::new("."),
        ) {
            Ok(pattern) => scope_include.push(pattern),
            Err(message) => {
                return Err(super::check_fanout::refuse(
                    super::check_fanout::refusal_destination(
                        fanout_custody.as_ref(),
                        output_dir.as_deref(),
                    ),
                    &envelope_input,
                    effective_format,
                    message,
                ));
            }
        }
    }
    let file_scope_provided = !scope_include.is_empty() || !scope_exclude.is_empty();
    if !scope_include.is_empty() || !scope_exclude.is_empty() {
        let refusal = if input.format.is_repo_scope() {
            Some(format!(
                "--path/--exclude narrow a diff and do not apply to the repo-scoped format {}; \
                 use a diff-scoped format such as --format json",
                input.format.primary_cli_name()
            ))
        } else {
            if write_artifact.is_some() || gap_ledger.is_some() || output_dir.is_some() {
                Some(
                    "--path/--exclude cannot be combined with --write-artifact, --gap-ledger or \
                     --output-dir: those outputs are reusable as a whole-diff result, and a \
                     scoped run covers only the chosen files. Drop the scope, or save the \
                     scoped result from --format json instead"
                        .to_string(),
                )
            } else {
                match crate::analysis::DiffScopeFilter::new(
                    std::mem::take(&mut scope_include),
                    std::mem::take(&mut scope_exclude),
                ) {
                    Ok(filter) => {
                        input.scope = filter;
                        None
                    }
                    Err(error) => Some(error),
                }
            }
        };
        if let Some(message) = refusal {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                message,
            ));
        }
    }
    // #3237/#3278: bind the immutable subject before the analysis
    // call. Construction runs #3276's typed validation (malformed OIDs,
    // oversized treeishes) and the binding layer rejects --diff/--base
    // combinations with named errors, so an invalid subject never
    // reaches analysis.
    if let Some(tree) = candidate_tree.as_deref() {
        let base = match candidate_base.as_deref() {
            Some(explicit) => crate::domain::GitCandidateBase::Treeish(
                crate::domain::GitTreeish::new(explicit).map_err(|error| {
                    super::check_fanout::refuse(
                        super::check_fanout::refusal_destination(
                            fanout_custody.as_ref(),
                            output_dir.as_deref(),
                        ),
                        &envelope_input,
                        effective_format,
                        error.to_string(),
                    )
                })?,
            ),
            None => crate::domain::GitCandidateBase::EmptyTree,
        };
        // #20658: `HEAD` is resolved here, so the subject only ever holds an
        // object ID. Every other spelling still has to be a full object ID.
        let resolved_head =
            if tree == crate::analysis::git_candidate_execution::HEAD_CANDIDATE_SPELLING {
                let id = crate::analysis::git_candidate_execution::resolve_head_tree(
                    &input.root,
                    input.git_timeout,
                )
                .map_err(|error| {
                    super::check_fanout::refuse(
                        super::check_fanout::refusal_destination(
                            fanout_custody.as_ref(),
                            output_dir.as_deref(),
                        ),
                        &envelope_input,
                        effective_format,
                        error,
                    )
                })?;
                Some(id)
            } else {
                None
            };
        let tree = resolved_head.as_deref().unwrap_or(tree);
        let candidate = crate::domain::GitObjectId::parse(tree).map_err(|error| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                error.to_string(),
            )
        })?;
        input.git_candidate = Some(crate::domain::GitCandidateSubject::new(
            input.root.clone(),
            base,
            candidate,
        ));
    }
    // #3278 review: --candidate-base without --candidate-tree is a
    // dangling input the run would silently ignore; fail closed.
    if candidate_base.is_some() && candidate_tree.is_none() {
        return Err(super::check_fanout::refuse(
            super::check_fanout::refusal_destination(fanout_custody.as_ref(), output_dir.as_deref()),
            &envelope_input,
            effective_format,
            "--candidate-base requires --candidate-tree: name the candidate tree the base applies to"
                .to_string(),
        ));
    }
    // #4252: a bound subject configures itself from its candidate tree
    // (#3279 R4 below), so the worktree ripr.toml is never read for it.
    // Loading it here only to feed the argv gates let a worktree file the
    // subject must ignore still decide the run: an unparseable file, or a
    // `languages.enabled` entry this binary lacks (`python` in a Rust-only
    // build), aborted it with exit 2, and a worktree `[analysis] mode`
    // carried into a subject whose tree sets none. The gates below read
    // only argv-derived state, so the pure default serves them.
    let config = if candidate_tree.is_some() {
        RiprConfig::default()
    } else {
        load_for_root(&input.root).map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                config_load_refusal(&input.root, err),
            )
        })?
    };
    // #7468: implicit root resolution walks only ancestors of the rebound
    // analysis root, so a closer ripr.toml from the invocation directory is
    // skipped. Name both paths on stderr; do not change which file governs.
    // Bound candidate trees ignore the worktree config (#4252), so they stay
    // quiet. Explicit `--root` already selected the analysis root.
    if candidate_tree.is_none()
        && let Some(start) = implicit_invocation.as_deref()
        && let Some(warning) = skipped_closer_config_warning(start, &input.root)
    {
        eprintln!("{}", terminal_safe(warning));
    }
    // #17531: the walk may also climb past a closer project of a language
    // this root does not analyze; name it and its `--root` spelling.
    if candidate_tree.is_none()
        && let Some(start) = implicit_invocation.as_deref()
        && let Ok(analysis_root) = std::fs::canonicalize(&input.root)
        && let Some(note) = closer_project::skipped_closer_project_note(
            start,
            &analysis_root,
            config.languages().enabled(),
            closer_project::analyzes_at,
        )
    {
        eprintln!("{}", terminal_safe(note));
    }
    apply_to_check_input(&mut input, &config, explicit);
    // Post-config-merge snapshot: mode may now come from ripr.toml.
    envelope_input = input.clone();
    let format = input.format;
    // #3278 review M1: repo-scope formats, repo exposure, and the gap
    // ledger analyze the LIVE repository by definition. A bound
    // immutable subject is an exact-tree contract; silently dropping it
    // would render live-repo output under a candidate-tree invocation —
    // the exact "analyzed T vs analyzed HEAD by fallback" confusion
    // this surface exists to eliminate. Fail closed with a named error.
    let subject_bound_with_live_repo_path = candidate_tree.is_some()
        && (gap_ledger.is_some()
            || matches!(format, OutputFormat::RepoExposureJson)
            || format.is_repo_scope());
    if subject_bound_with_live_repo_path {
        return Err(super::check_fanout::refuse(
            super::check_fanout::refusal_destination(
                fanout_custody.as_ref(),
                output_dir.as_deref(),
            ),
            &envelope_input,
            effective_format,
            format!(
                "--candidate-tree cannot be combined with the live-repository path (--format {}{}): the subject binds exact trees, not the live repo",
                format.primary_cli_name(),
                if gap_ledger.is_some() {
                    " with --gap-ledger"
                } else {
                    ""
                }
            ),
        ));
    }
    // RIPR-SPEC-0140: --write-artifact records a diff-scoped findings run.
    // Repo-scoped and gap-ledger paths produce no such finding set, so both
    // fail closed with a named limitation rather than silently skipping the
    // requested artifact. --worktree runs record the base-to-worktree diff
    // source, which is re-resolvable at reuse time.
    if let Some(path) = write_artifact.as_ref() {
        // #5112: analysis consumes stdin for this sentinel, but artifact
        // identity re-reads a named file. A literal '-' in the cwd must
        // never let those unrelated bytes stand in for the consumed input.
        if input.diff_file.as_deref() == Some(Path::new("-")) {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} cannot be combined with --diff -: stdin bytes are not retained in the artifact identity; save stdin to a named diff file, then pass --diff <path> with --write-artifact",
                    path.display()
                ),
            ));
        }
        // #4951/#4958: Windows strips trailing dots and spaces from EVERY
        // path component, not only the final one. `--write-artifact artifact.`
        // would silently write `artifact` (and the literal final name cannot
        // be created through the std filesystem API this artifact writer
        // uses — even a `\\?\` verbatim path is rejected), and an interior
        // `--write-artifact a./b.json` would write `a/b.json` — while the
        // completion output and the suggested `explain --from` / `context
        // --from` follow-ups keep naming the typed spelling. The literal
        // path is not addressable as typed through this writer, so the
        // substitution must not be silent: refuse, naming the normalized
        // path the platform would actually write. Elsewhere the names are
        // literal and writable, so nothing is refused.
        if !crate::cli::commands_context::windows_stripped_components(path).is_empty() {
            let written = crate::cli::commands_context::windows_normalized_path(path);
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} would be written as {written:?} on this platform \
                     (Windows strips trailing dots and spaces), so the on-disk artifact and the \
                     suggested follow-up commands would name different files; \
                     pass a name without trailing dots or spaces",
                    path.display()
                ),
            ));
        }
        // #3278 review B1: the artifact records a diff source and its
        // reuse verifier re-resolves it; a tree-to-tree subject diff is
        // not re-resolvable from the recorded shape, so the artifact
        // would misdescribe the analyzed run and pass verification
        // vacuously. Fail closed until a subject-aware diff source
        // identity exists (R4 scope).
        if candidate_tree.is_some() {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} cannot be combined with --candidate-tree: the artifact records a diff source; the subject's tree-to-tree diff is not re-resolvable yet",
                    path.display()
                ),
            ));
        }
        if gap_ledger.is_some() {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} cannot be combined with --gap-ledger: the artifact records a findings-based check run",
                    path.display()
                ),
            ));
        }
        if matches!(format, OutputFormat::RepoExposureJson) || format.is_repo_scope() {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} records a diff-scoped findings run; --format {} is repo-scoped and produces no such artifact",
                    path.display(),
                    format.primary_cli_name()
                ),
            ));
        }
        // Managed producer mode generates the Perl fact packet inside
        // `run_check`, after the CLI-level input was captured — the
        // generated packet would not be part of the recorded identity, and
        // resolving it at reuse time would re-run the producer and defeat
        // reuse, so fail closed with a named limitation. An explicit
        // --perl-facts packet is already recorded (path + content hash) and
        // remains supported.
        if input.perl_facts_path.is_none()
            && config
                .active_perl_producer()
                .is_some_and(app::is_managed_perl_producer)
        {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "--write-artifact {} does not support [perl] producer packet generation (named limitation: the generated packet is not part of the recorded identity); pass --perl-facts <path> explicitly to make the packet part of the recorded identity",
                    path.display()
                ),
            ));
        }
    }
    // #3279 R4: a bound subject configures itself — the candidate
    // tree's own ripr.toml (or the pure default when the tree carries
    // none) replaces the worktree file, so a dirty worktree config
    // cannot change a subject run. Applied AFTER the argv conflict
    // gates so an input conflict never depends on a Git object read
    // (the R3 conflict tests pin the error text, not the ordering;
    // #3279 review m1). The worktree `config` value above fed only
    // gates that reject subject combinations outright.
    let mut config = config;
    if let Some(subject) = input.git_candidate.as_ref() {
        config = crate::config::config_for_candidate(subject, &config, input.git_timeout).map_err(
            |err| {
                // #6956: a stalled candidate-tree config read is a timeout,
                // not a broken config file; only genuine load/parse failures
                // take `config_invalid`.
                let refusal = match err {
                    crate::config::CandidateConfigError::Timeout {
                        operation,
                        timeout_ms,
                        spawned,
                    } => CoreError::git_invocation_timeout(operation, timeout_ms, spawned),
                    crate::config::CandidateConfigError::Other(message) => {
                        CoreError::config_invalid(message)
                    }
                };
                super::check_fanout::refuse(
                    super::check_fanout::refusal_destination(
                        fanout_custody.as_ref(),
                        output_dir.as_deref(),
                    ),
                    &envelope_input,
                    effective_format,
                    refusal,
                )
            },
        )?;
        apply_to_check_input(&mut input, &config, explicit);
        // Post-subject-config snapshot: the candidate tree's config won.
        envelope_input = input.clone();
    }
    for warning in &config.load_warnings {
        eprintln!("ripr: warning: {warning}");
    }
    if let Some(custody) = fanout_custody.as_mut() {
        custody.bind_config(&config).map_err(|error| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                error,
            )
        })?;
    }
    // Blocking diff readers and separate file/fanout publication paths retain
    // native interruption. Only ordinary resolved regular-file/live-Git input
    // opts into cooperative analysis settlement (#7618).
    #[cfg(unix)]
    let _interrupt = if output_dir.is_none()
        && write_artifact.is_none()
        && gap_ledger.is_none()
        && input.diff_file.as_deref().is_none_or(|path| {
            path != Path::new("-") && std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
        }) {
        interrupt_flags
            .map(crate::cli::interrupt::SignalRegistration::create)
            .transpose()?
    } else {
        None
    };
    // #2644: `fast` is currently behaviorally identical to `draft`. The notice
    // fires on the EFFECTIVE mode after `apply_to_check_input`, not on argv
    // position, so a repo `ripr.toml` with `mode = "fast"` is disclosed too,
    // `--mode fast --mode deep` stays silent, and a repeated `--mode fast`
    // discloses once. stderr only: stdout and every machine format are
    // unchanged. This sits before the gap-ledger and repo-exposure-json early
    // returns below so repo-scoped formats keep the notice.
    if input.mode == app::Mode::Fast {
        eprintln!(
            "ripr: mode fast is currently identical to mode draft; there is no behavioral difference. \
             Use draft or deep (--mode on the command line, or [analysis] mode in ripr.toml)."
        );
    }
    // #4946(a): restate the unchanged-tests tradeoff where the user waits.
    // Fires on the EFFECTIVE setting after `apply_to_check_input`, and only
    // on the paths that actually consume it: the diff-scoped pipeline
    // narrows the index from `input.include_unchanged_tests`
    // (`analysis/workspace/select.rs` narrows every mode when it is false),
    // while repo-scoped formats run their own corpus walks that never read
    // this setting, so a smaller/faster-index claim there would be false
    // (#4946 review). The repair route names the knob that owns the value —
    // the CLI flag when it was passed, `[analysis] include_unchanged_tests`
    // otherwise — because there is no positive CLI counterpart, so "drop
    // the flag" is unreachable advice for the config-driven case (#4946
    // review). stderr only: stdout and every machine format are unchanged.
    if !input.include_unchanged_tests && !format.is_repo_scope() {
        let (knob, repair) = if explicit.include_unchanged_tests {
            (
                "--no-unchanged-tests",
                "Drop the flag to restore default test recall.",
            )
        } else {
            (
                "[analysis] include_unchanged_tests = false",
                "Set it to true or remove it from ripr.toml to restore default test recall.",
            )
        };
        eprintln!(
            "ripr: unchanged tests are excluded from the index ({knob}): Reach evidence \
             cannot name tests the diff does not touch, in exchange for a much smaller, \
             faster index. {repair}"
        );
    }
    // #2901: OraclePolicy (snapshot_strength, mock_expectation_strength,
    // broad_error_strength) is consumed only by the Rust adapter. Python,
    // Perl, and TypeScript silently ignore it. Warn when a non-Rust language
    // is enabled and the policy is non-default, so the config-identity hash
    // change (which invalidates caches for all languages) is not mistaken for
    // a behavioral change in the preview adapters.
    let oracle_customized = config.oracles != crate::config::OraclePolicy::default();
    let has_preview_language = config
        .languages
        .enabled
        .iter()
        .any(|lang| !matches!(lang, crate::domain::LanguageId::Rust));
    if oracle_customized && has_preview_language {
        eprintln!(
            "ripr: [oracles] policy applies to Rust only; TypeScript/Python/Perl adapters use \
             hardcoded oracle strengths. The config-identity hash changes for all languages but \
             analysis behavior changes only for Rust."
        );
    }
    if let Some(warning) =
        repo_scope_diff_bound_warning(format, base_explicitly_provided, input.diff_file.as_deref())
    {
        eprintln!("{}", terminal_safe(warning));
    }
    if format.is_repo_scope() {
        validate_repo_scope_diff_inputs(&input, base_explicitly_provided).map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            )
        })?;
    }
    if committed_explicitly_provided {
        if gap_ledger.is_some() {
            return Err(super::check_fanout::refuse(
            super::check_fanout::refusal_destination(fanout_custody.as_ref(), output_dir.as_deref()),
                &envelope_input,
                effective_format,
                "check --committed selects a diff source; --gap-ledger renders a supplied ledger and reads no diff"
                    .to_string(),
            ));
        }
        if format.is_repo_scope() || matches!(format, OutputFormat::RepoExposureJson) {
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                format!(
                    "check --committed selects a diff source; --format {} is repo-scoped and reads no diff",
                    format.primary_cli_name()
                ),
            ));
        }
    }
    if let Some(gap_ledger) = gap_ledger.as_ref() {
        write_stdout_chunked(
            &render_check_gap_ledger_badge(gap_ledger, &format, &config).map_err(|err| {
                super::check_fanout::refuse(
                    super::check_fanout::refusal_destination(
                        fanout_custody.as_ref(),
                        output_dir.as_deref(),
                    ),
                    &envelope_input,
                    effective_format,
                    err,
                )
            })?,
        )
        .map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            )
        })?;
        return Ok(());
    }
    // #4945: the sink is wired BEFORE every repo-format path so the
    // longest-running surfaces project the same producer stages the
    // diff-scoped path promises (`ripr progress: <stage> [<scope>]`,
    // throttled heartbeats included). Both the audit-path disclosure and the
    // stage lines are stderr-only and cannot change machine stdout.
    // #11879: a first `check` in a project whose git ignore rules do not cover
    // ripr's artifact root says so once, with the exact entry; `doctor` gives
    // the same verdict. stderr only, so stdout and machine formats are
    // unchanged, and silent when `--quiet` or when git cannot establish it.
    // The output guard gives an existing `target/ripr` its self-ignore file
    // before the verdict, so a tree an older ripr left unignored is judged as
    // this run leaves it; it creates nothing. A refusal here is reported by
    // the guard on the write path.
    let _ = crate::atomic_file::ensure_report_output_contained(&input.root);
    if !quiet && let Some(note) = super::doctor::first_check_artifact_ignore_note(&input.root) {
        eprintln!("{}", terminal_safe(note));
    }
    let progress = (!crate::cli::progress::progress_silenced(quiet, format.is_machine_readable()))
        .then(|| {
            std::sync::Arc::new(crate::cli::progress::CliProgressSink::for_stderr(
                crate::cli::progress::stderr_interactive(),
                crate::cli::progress::ProgressPolicy::STANDARD,
            ))
        });
    let progress_sink = progress
        .as_ref()
        .map(|sink| &**sink as &dyn crate::app::AnalysisProgressSink);
    // #4945: invocation-time cost disclosure for the full-repo audit-path
    // formats. One line, before the run begins, naming the expected cost
    // class (cold full-corpus walk; the warm-rerun clause is honest per
    // format — see `repo_audit_path_disclosure`) — like the repo-scope
    // --base/--diff warning above, this is an advisory notice, so it is not
    // part of the --quiet-suppressed progress stream.
    if let Some(disclosure) = format.repo_audit_path_disclosure(&input.root) {
        eprintln!("{disclosure}");
        // The audit-path formats also say when the cache has no usable entry
        // and the full walk runs (#12505).
        crate::analysis::announce_seam_facts_cache_misses();
    }
    if check_timeout_explicitly_provided
        && let Some(disclosure) = super::check_budget::explicit_check_timeout_disclosure(
            check_timeout,
            format.is_repo_seam_inventory(),
        )
    {
        eprintln!("{disclosure}");
    }
    if matches!(format, OutputFormat::RepoExposureJson) {
        // #7781: this path never reaches `check_with_progress`, so it needs
        // its own containment check before the inventory caches write.
        crate::atomic_file::ensure_default_output_contained(&input.root)?;
        // #4945: this early return renders straight from the inventory, so it
        // brackets the walk itself with repo-scope stage boundaries instead of
        // relying on `check_with_progress` (which this path never reaches).
        app::repo_inventory_with_progress(
            progress_sink,
            || analysis::inventory_classified_seams_report_at_with_config(&input.root, &config),
            |mut report| {
                // #14139: the same withholding `render.rs` applies to every
                // classified `repo-*` format.
                let owner_opt_outs =
                    output::render::withhold_repo_classified_owner_opt_outs(&mut report.classified);
                let ts_guidance = output::render::detect_ts_full_repo_guidance_pub(
                    &input.root,
                    &report.classified,
                );
                let python_guidance = output::render::detect_python_repo_exposure_guidance_pub(
                    &input.root,
                    &report.classified,
                );
                let generated_skip = output::repo_exposure::GeneratedRustSkip::from_parts(
                    report.skipped_generated,
                    report.naming_only_skips,
                    report.declined_rust_files,
                );
                let artifact_context =
                    crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
                        input.root.clone(),
                        input.mode.as_str().to_string(),
                        input.base.clone(),
                        &config,
                    )?
                    .with_rust_inventory(
                        report.corpus_key.as_ref(),
                        report.portable_workspace_identity.as_deref(),
                        &report.analyzed_production_files,
                    );
                analysis::cancellation::begin_cli_publication()?;
                // Test builds buffer the document and publish it through the
                // capture-aware `print!` path (see `write_stdout_chunked`):
                // raw Write-handle bytes bypass libtest capture and interleave
                // with concurrent `test NAME ... ok` rows, which the
                // fail-closed windows-advisory summarizer rejects as an
                // unrecognized observation (nightly 41778491177, #9272).
                // Production keeps the streaming stdout handle: repo documents
                // are bounded by the stream, not held in memory.
                #[cfg(test)]
                let mut handle = Vec::<u8>::new();
                #[cfg(not(test))]
                let mut handle = std::io::stdout().lock();
                output::repo_exposure::write_repo_exposure_json_with_context(
                    &report.classified,
                    report.limit_info.as_ref(),
                    ts_guidance.as_ref(),
                    python_guidance.as_ref(),
                    generated_skip.as_ref(),
                    &report.evidence_limitations,
                    owner_opt_outs,
                    &artifact_context,
                    &mut handle,
                )?;
                #[cfg(test)]
                print!("{}", String::from_utf8_lossy(&handle));
                Ok(())
            },
        )
        .map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            )
        })?;
        // Producer `completed` was held until the streaming stdout write
        // finished; a failed write already dropped the sink, which projected
        // `failed` instead.
        if let Some(sink) = &progress {
            sink.commit_success();
        }
        return Ok(());
    }
    // Capture diff_file before input is moved into the analysis call; the
    // RIPR-SPEC-0112 disclosure gate after the analysis needs it.
    let input_diff_file_is_some = input.diff_file.is_some();
    let diff_from_stdin = input.diff_file.as_deref() == Some(Path::new("-"));
    let mut limited_check_input = input.clone();
    // Analysis-phase snapshot: identical to the scope-guard input, so guard
    // envelopes and refusal envelopes echo the same invocation context.
    envelope_input = limited_check_input.clone();
    // #4319: `--diff -` reads the diff from stdin. On an attached terminal
    // that blocks until EOF with no visible sign of why, so the cli adapter
    // discloses the read before dispatching; the analysis loader itself
    // stays silent for library callers. Only the diff-scoped pipeline path
    // consumes the stdin read — repo-scoped and seam-inventory formats
    // ignore `--diff` entirely (see the zero-findings warning below), so
    // they must not claim to be reading it.
    if !format.is_repo_scope() && !format.is_repo_seam_inventory() {
        disclose_attached_terminal_stdin_read(input.diff_file.as_deref());
    }
    // RIPR-SPEC-0116 amendment: a live-repository diff run reads the working
    // tree by default when it holds uncommitted work. The decision has one
    // owner (`app::diff_source`), shared with `ripr pilot`. Explicit
    // `--worktree` keeps its prior meaning everywhere; the default applies
    // only where a live diff source exists to choose.
    let diff_source_request = if worktree_explicitly_provided {
        app::diff_source::DiffSourceRequest::WorkingTree
    } else if committed_explicitly_provided {
        app::diff_source::DiffSourceRequest::CommittedOnly
    } else {
        app::diff_source::DiffSourceRequest::Default
    };
    let live_diff_source =
        !input_diff_file_is_some && candidate_tree.is_none() && !format.is_repo_scope();
    let worktree_run = worktree_explicitly_provided
        || (live_diff_source
            && app::diff_source::select_live_diff_source(
                &input.root,
                diff_source_request,
                input.git_timeout,
            )
            .is_working_tree());
    let progress_scope = if format.is_repo_scope() {
        app::AnalysisProgressScope::Repo
    } else if worktree_run {
        app::AnalysisProgressScope::Worktree
    } else {
        app::AnalysisProgressScope::Diff
    };
    // #10796: the capture slot a deadline refusal reads. The budget owner
    // registers it on the worker thread and stamps the deadline when the
    // budget starts, so the refusal retains only what producers published
    // before that stamp. A run with no budgeted worker (repo seam formats)
    // leaves the slot empty — the early-timeout case.
    let input_facts_slot: crate::analysis::InputFactsSlot =
        std::sync::Arc::new(std::sync::Mutex::new(None));
    // #13644: the last-commit fallback below spends only what remains of
    // this budget.
    let analysis_started = std::time::Instant::now();
    let output_result = if format.is_repo_seam_inventory() {
        // Repo seam-driven formats do not consume legacy repo `Findings`,
        // so skip `run_repo_analysis` and let `render_check` drive the
        // seam walker directly from `output.root`. The synthesized
        // `CheckOutput` carries only the fields these renderers read.
        Ok(app::repo_seam_inventory_input(input))
    } else {
        // #5369: bound the diff/worktree analysis by the wall-clock budget.
        // The budget owner registers the input-facts capture on the worker
        // thread and stamps the deadline, so a producer finishing inside the
        // cancel grace is recorded post-deadline (#10796).
        let worker_config = config.clone();
        let worker_sink = progress.clone();
        let abandon_sink = progress.clone();
        super::check_budget::run_with_budget(
            check_timeout,
            Some(&input_facts_slot),
            move || {
                if let Some(sink) = &abandon_sink {
                    sink.abandon();
                }
            },
            move || {
                app::check_with_progress_core(
                    input,
                    &worker_config,
                    progress_scope,
                    worker_sink
                        .as_ref()
                        .map(|sink| &**sink as &dyn crate::app::AnalysisProgressSink),
                )
            },
        )
    };
    let pr_target = (!base_explicitly_provided
        && !input_diff_file_is_some
        && candidate_tree.is_none()
        && !format.is_repo_scope())
    .then(|| super::check_pr_target::ci_review_target(|name| std::env::var(name).ok()))
    .flatten();
    let mut output = match output_result {
        Ok(output) => output,
        Err(err) => {
            // #17756/#18115: in a CI review job, name the branch it merges into.
            let err = match (err, pr_target.as_ref()) {
                (
                    crate::core_error::CoreError::CheckFailure {
                        kind: crate::core_error::CheckFailureKind::BaseUnresolvable,
                        detail,
                    },
                    Some(target),
                ) => crate::core_error::CoreError::base_unresolvable(format!(
                    "{detail}{}",
                    super::check_pr_target::unresolved_default_base_hint(target)
                )),
                (err, _) => err,
            };
            // The requested source selection the CLI established; the
            // analysis effort mode rides separately in the projection and is
            // never confused with it.
            let source = if candidate_tree.is_some() {
                crate::analysis::InputSource::GitCandidate
            } else if input_diff_file_is_some {
                crate::analysis::InputSource::SuppliedDiff
            } else if worktree_run {
                crate::analysis::InputSource::WorkingTree
            } else {
                crate::analysis::InputSource::Committed
            };
            stash_timeout_refusal(&TimeoutRefusalSite {
                input: &envelope_input,
                error: &err,
                budget: check_timeout,
                format: effective_format,
                format_explicit: format_explicit.clone(),
                output_dir: output_dir.clone(),
                source,
                worktree_explicit: worktree_explicitly_provided,
                committed_explicit: committed_explicitly_provided,
                candidate_tree: candidate_tree.clone(),
                candidate_base: candidate_base.clone(),
                slot: &input_facts_slot,
            });
            return Err(super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            ));
        }
    };
    // #13644: a bare human `ripr check` on a clean checkout of the comparison
    // base has an empty range by construction; the usual intent is the commit
    // just made. Analyze it instead of costing a caller a dead-end call, and
    // say so. Human format only: gate, JSON, SARIF and GitHub formats keep
    // their empty-range contract.
    let mut last_commit_held_nothing = false;
    if matches!(format, OutputFormat::Human)
        && !scope_explicitly_provided
        && !base_explicitly_provided
        && !input_diff_file_is_some
        && !worktree_run
        && candidate_tree.is_none()
        && output_dir.is_none()
        && write_artifact.is_none()
        && app::diff_source::last_commit_fallback_applies(
            &output,
            &limited_check_input.root,
            limited_check_input.git_timeout,
        )
    {
        let mut retry = limited_check_input.clone();
        retry.base = Some(app::diff_source::LAST_COMMIT_BASE.to_string());
        let retry_config = config.clone();
        // Below this, a retry worker would only time out after its cancel
        // grace; keep the original empty result instead.
        const MIN_RETRY_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
        let remaining =
            check_timeout.map(|budget| budget.saturating_sub(analysis_started.elapsed()));
        // The first run already held its success terminal on the shared
        // progress sink; a second producer there could project `failed` or
        // `cancelled` over a successful check. Run it without a sink and
        // disclose it on stderr only once its result replaces the output, so
        // a retry that fails or finds nothing leaves no claim of a rescope.
        let retried = remaining
            .is_none_or(|left| left >= MIN_RETRY_BUDGET)
            .then(|| {
                super::check_budget::run_with_budget(
                    remaining,
                    None,
                    || {},
                    move || {
                        // Buffer the run's stderr disclosures (for example the
                        // deletion-only note): they describe the retry's diff,
                        // so they print only if the retry replaces the output
                        // (#15330).
                        let (result, disclosures) = crate::analysis::capture_disclosures(|| {
                            app::check_with_progress_core(
                                retry,
                                &retry_config,
                                progress_scope,
                                None,
                            )
                        });
                        result.map(|retried| (retried, disclosures))
                    },
                )
            });
        if let Some(Ok((retried, disclosures))) = retried
            && retried
                .analysis_outcome
                .as_ref()
                .is_some_and(|outcome| outcome.counts.changed_file_count > 0)
        {
            for message in last_commit_fallback_notes(disclosures) {
                eprintln!("{message}");
            }
            output = retried;
            // Drill-in, stub and repair routes rebuild their commands from
            // this input; keep them on the range that was actually shown.
            limited_check_input.base = Some(app::diff_source::LAST_COMMIT_BASE.to_string());
            last_commit_held_nothing = output
                .analysis_outcome
                .as_ref()
                .is_some_and(|outcome| outcome.counts.probe_count == 0);
        }
    }
    // #17756/#18115: a CI review job whose default base is not the branch it
    // merges into. The base is unchanged; stderr names the `--base` to use.
    if let (Some(target), Some(base)) = (pr_target.as_ref(), output.base.as_deref())
        && base != app::diff_source::LAST_COMMIT_BASE
    {
        let root = &limited_check_input.root;
        let timeout = limited_check_input.git_timeout;
        let target_ref = format!("origin/{}", target.branch);
        let target_fetched =
            analysis::resolve_base_commit(root, Some(&target_ref), timeout).is_some();
        // Only a clone that tracks `origin` can be on the wrong remote
        // branch; a local-only repository keeps its own default.
        if (target_fetched || base.starts_with("origin/"))
            && let Some(note) =
                super::check_pr_target::default_base_mismatch_note(target, base, target_fetched)
        {
            eprintln!("{}", terminal_safe(note));
        }
    }
    // The findings formats apply suppression only through the explicit flag.
    // Disclose a detected default without parsing it or changing stdout/exit
    // semantics. Implicit policy consumers retain their existing authority.
    if limited_check_input.suppression_policy.is_none()
        && matches!(
            format,
            OutputFormat::Human
                | OutputFormat::HumanFull
                | OutputFormat::Json
                | OutputFormat::JsonCompact
                | OutputFormat::Github
                | OutputFormat::MissedTxt
        )
        && output
            .root
            .join(output::suppressions::SUPPRESSIONS_PATH)
            .is_file()
    {
        eprintln!(
            "ripr: detected .ripr/suppressions.toml under the analyzed root; it was not applied to this check. Rerun this check with --suppression-policy .ripr/suppressions.toml to apply it."
        );
    }
    // RIPR-SPEC-0140: persist the full-fidelity finding set plus the input
    // identity for a later `explain --from` / `context --from`. A failed
    // write fails the command: the user explicitly requested the artifact.
    // Unsupported input retains its advisory report, but the artifact has
    // no outcome field and would lose that refusal on reuse (#8212). Use
    // the existing exit decision for publication and drill-in navigation.
    let outcome_exit = analysis_outcome_exit_result("check", output.analysis_outcome.as_ref());
    let reusable_artifact = write_artifact.as_deref().filter(|_| outcome_exit.is_ok());
    if let Some(path) = reusable_artifact {
        app::check_artifact::write_check_artifact(
            path,
            &limited_check_input,
            &config,
            &output.findings,
            &output.owner_opt_outs,
            worktree_run,
        )
        .map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            )
        })?;
    }
    // #17771: say where a configured base came from. Only when the run
    // actually used `analysis.base_ref` (no explicit --base/--diff and the
    // resolved base is the configured ref); stderr only, so stdout and
    // machine formats are unchanged.
    if !quiet
        && !base_explicitly_provided
        && !input_diff_file_is_some
        && candidate_tree.is_none()
        && !format.is_repo_scope()
        && let Some(base) = output.base.as_deref()
        && crate::config::configured_base_ref(&limited_check_input.root)
            .ok()
            .flatten()
            .as_deref()
            == Some(base)
    {
        eprintln!(
            "{}",
            terminal_safe(format!(
                "ripr: base `{base}` (from analysis.base_ref in ripr.toml). Pass `--base <ref>` to compare against another ref."
            ))
        );
    }
    // RIPR-SPEC-0083: disclose when no scope was provided and the result is empty.
    // #4012: gate on what was actually analyzed, not on what was typed. A
    // resolved default branch that analyzed changed files is a real
    // analyzed-empty result (ordinary no_behavioral_candidates), not
    // missing scope — so the producer outcome's changed_file_count is the
    // discriminator. Repo-scope formats analyze the whole repo by
    // definition, so the diff-scope disclosure never applies to them.
    let analyzed_changed_files = output
        .analysis_outcome
        .as_ref()
        .is_some_and(|outcome| outcome.counts.changed_file_count > 0);
    if !scope_explicitly_provided
        && output.findings.is_empty()
        && !analyzed_changed_files
        && !format.is_repo_scope()
    {
        output.no_scope_provided = true;
        // A default base that resolves to HEAD's own commit (for example
        // `origin/HEAD` tracking the checked-out branch in a clone of a
        // feature branch) leaves nothing to compare. These two resolutions
        // run after the diff was loaded, so they are later observations, not
        // the analyzed snapshot; the hint states them as such and names the
        // repair.
        if let Some(base) = output.base.as_deref() {
            let root = &limited_check_input.root;
            let timeout = limited_check_input.git_timeout;
            let base_commit = analysis::resolve_base_commit(root, Some(base), timeout);
            let head_commit = analysis::resolve_base_commit(root, Some("HEAD"), timeout);
            // The candidate probe spawns Git subprocesses; only an equal
            // resolution can use its answer (#7644). Name the probed
            // candidate, never the current base itself.
            let candidate = (base_commit.is_some() && base_commit == head_commit)
                .then(|| analysis::another_base_candidate(root, timeout))
                .flatten()
                .filter(|candidate| candidate != base);
            if let Some(hedge) = default_base_is_head_hedge(
                base,
                base_commit.as_deref(),
                head_commit.as_deref(),
                candidate.as_deref(),
            ) {
                eprintln!("{}", terminal_safe(hedge));
            }
        }
    }
    // #16956: an empty diff at a nested root hides edits made elsewhere in the
    // same repository. #17537: a root with findings still leaves those edits
    // out of the result, so it gets the same fact worded as a partial scope.
    // Computed once here; the human render formats it (next action when the
    // root is unchanged, scope note otherwise), other formats get the same fact
    // as one stderr note. Only a default-scope run gets it: the suggested
    // `ripr check --root <top> --base <base>` keeps the default source and this
    // run's base, so after an explicit --base, --worktree, --committed or
    // --path it would analyze a different file set.
    if !scope_explicitly_provided
        && !committed_explicitly_provided
        && !file_scope_provided
        && !input_diff_file_is_some
        && candidate_tree.is_none()
        && !format.is_repo_scope()
    {
        let root_has_changes = !output.findings.is_empty() || analyzed_changed_files;
        output.outside_root_changes = crate::git::outside_root_changes(
            &limited_check_input.root,
            output.base.as_deref(),
            limited_check_input.git_timeout,
        )
        .map(|changes| changes.with_root_changes(root_has_changes));
        // The human render prints the unchanged-root case in its next action;
        // both human renders print the partial-scope case as a scope note.
        let rendered_on_stdout = matches!(format, OutputFormat::Human)
            || (root_has_changes && matches!(format, OutputFormat::HumanFull));
        if !rendered_on_stdout && let Some(changes) = output.outside_root_changes.as_ref() {
            eprintln!("{}", terminal_safe(changes.note()));
        }
    }
    // #2425: when --diff was explicitly provided but produced zero findings
    // on a diff-scoped format, disclose on stderr why the result is empty.
    // This does NOT change the exit code or the JSON contract — stderr
    // advisory only. Repo-scoped formats (repo-exposure-json, etc.)
    // intentionally ignore --diff for their analysis scope, so the hedge is
    // gated to diff-scoped formats only. #4376(a)/#4395(c): the hedge runs
    // before stdout is rendered, so it must name the typed cause when one
    // exists instead of guessing at diff validity.
    if input_diff_file_is_some
        && output.findings.is_empty()
        && !format.is_repo_scope()
        && let Some(hedge) =
            zero_findings_diff_hedge(output.analysis_outcome.as_ref(), diff_from_stdin)
    {
        eprintln!("{}", terminal_safe(hedge));
    }
    // #2642: surface expired suppression entries as a stderr warning so they
    // are visible even in --json mode (the human output already shows them as
    // "policy warning:" lines). Expired suppressions are not applied, but a
    // stale suppressions.toml indicates the policy needs maintenance.
    if let Some(suppression) = &output.suppression
        && !suppression.warnings.is_empty()
    {
        // #20604: a human report already lists each one as a `policy
        // warning:` line, so sending the reader to "`ripr check` (human
        // format)" from that same run points at the command they just ran.
        if matches!(format, OutputFormat::Human | OutputFormat::HumanFull) {
            eprintln!(
                "ripr: {} suppression policy warning(s). See the `policy warning:` lines in this \
                 report, and review the suppression policy file for expired or \
                 unmatched entries.",
                suppression.warnings.len()
            );
        } else {
            eprintln!(
                "ripr: {} suppression policy warning(s). Run `ripr check` (human format) for details, \
                 or review the suppression policy file for expired or unmatched entries.",
                suppression.warnings.len()
            );
        }
    }
    // RIPR-SPEC-0112: the analysis sets `unanalyzed_working_tree` when a
    // committed-history diff (an explicit --base or the resolved default base;
    // both run `git diff <base>...HEAD`) read the HEAD content of tracked
    // source or test files that have uncommitted edits. Those edits were NOT
    // analyzed, so a zero-finding result must not read as a clean pass. It
    // stays off for --diff, --worktree, --candidate-tree and repo-scope
    // formats, none of which is a committed-history diff of the live tree.
    let committed_history_diff = !worktree_run
        && !input_diff_file_is_some
        && candidate_tree.is_none()
        && !format.is_repo_scope();
    if !committed_history_diff {
        output.unanalyzed_working_tree = false;
        // #5258: the untracked list drives the same disclosure family; a
        // mode that is neither committed history nor a working-tree read
        // must not inherit it. A working-tree read keeps it: its diff covers
        // tracked files only, so the untracked routed files are named in a
        // note of their own (RIPR-SPEC-0116). #7467: the gitignored list
        // drives the same family and follows the same rule — neither diff
        // analyzes it.
        if !worktree_run {
            output.untracked_working_tree_source_paths.clear();
            output.ignored_working_tree_source_paths.clear();
        }
    }
    // A working-tree run (explicit `--worktree`, or the dirty-tree default)
    // carries `--worktree` into its drill-in commands, so `explain` and
    // `context` analyze the same uncommitted edits and the block never needs
    // an artifact to stay executable (#4321).
    let navigation = app::finding_navigation_with_worktree(
        &limited_check_input,
        reusable_artifact,
        explicit.mode,
        worktree_run,
    );
    // #11976: `explain` cannot replay a candidate tree, so a command naming
    // the live checkout would present the wrong subject. Withhold the JSON
    // `finding_routes` projection for that subject.
    let navigation = if candidate_tree.is_some() {
        navigation.with_finding_routes_withheld()
    } else {
        navigation
    };
    // #5471: only the default human render prints the `ripr agent stub`
    // route, and only as the stub resolver decides it for that finding. The
    // resolver reads the files on disk, so a check of other bytes (a
    // candidate tree, or HEAD content behind uncommitted edits) prints no
    // route: it could stub an expression the finding never saw.
    let analyzed_live_files = candidate_tree.is_none() && !output.unanalyzed_working_tree;
    let machine_drill_in = output_dir
        .as_ref()
        .map(|_| app::FindingDrillIn::Commands(navigation.clone()));
    // #13599: the compact agent format names the repair start from the same
    // decision, so it computes the route too.
    // #11976: the JSON `finding_routes` projection reads the same decisions as
    // the human screen, so the default JSON formats compute them under the
    // same live-files gate. The output-directory members (`human.txt` and
    // `detail.json`) share this one navigation, keeping fanout parity.
    let routed_format = matches!(
        format,
        OutputFormat::Human | OutputFormat::Agent | OutputFormat::Json | OutputFormat::JsonCompact
    );
    let navigation = if routed_format && analyzed_live_files {
        // #8547: both routes read seams of the selected finding's file
        // (the repair route adds its related-test evidence files); they
        // share a bounded seam index, repair first. Selected and listed
        // hidden stub subjects reuse covered files; an uncovered file may
        // replace the index. Hidden work is bounded by the displayed window.
        // The analysis above already looked up (and, for a broken cache,
        // reported) these cache entries once; the route passes below are
        // secondary builds that must not repeat that warning.
        let _secondary_pass = crate::analysis::SecondaryPassGuard::enter();
        // Both lookups classify every spot in the finding's file. They spend
        // only what the analysis left of the check budget (as the last-commit
        // fallback does, #13644), so a file with thousands of spots cannot
        // hold a finished check past `--timeout`.
        let route_budget = check_timeout.map(|budget| {
            let elapsed = analysis_started.elapsed();
            #[cfg(test)]
            let elapsed = route_budget_tests::elapsed(elapsed);
            budget.saturating_sub(elapsed)
        });
        let (repair_route, stub_routes) =
            super::check_budget::run_routes_within(route_budget, || {
                #[cfg(test)]
                route_budget_tests::observe_lookup_entry();
                let mut seam_index = None;
                let repair_route = crate::app::task_first::check_repair_route(
                    &limited_check_input.root,
                    &config,
                    &output,
                    &mut seam_index,
                );
                let stub_routes = app::test_stub::check_stub_routes(
                    &limited_check_input.root,
                    &config,
                    &output,
                    &mut seam_index,
                );
                (repair_route, stub_routes)
            });
        navigation
            .with_stub_routes(stub_routes)
            // #8166 Slice C: the repair line reuses the producer-owned
            // admission gate over the live seam inventory, for the same
            // live-files reason as the stub route above. Other formats
            // keep their existing next-step contracts unchanged. #8729:
            // the outcome carries the named refusal so a finding offered
            // no repair start renders one advisory line naming why,
            // instead of a silent gap on the triage screen.
            .with_repair_route_outcome(repair_route)
    } else {
        navigation
    };
    let drill_in = app::FindingDrillIn::Commands(navigation);
    // #4945: repo seam-driven formats run their walks inside the render arms,
    // so the sink threads through rendering to bracket those walks with
    // repo-scope stage boundaries; diff-scoped arms ignore it.
    // The canonical triage adapter binds its diff-source mode from this
    // declared provenance (#6304/#7257): the effective analysis source,
    // never the `--worktree` flag alone and never base presence. A dirty
    // default shares `worktree_run` with explicit `--worktree`.
    let provenance = app::CheckDiffProvenance::from_effective_source(
        worktree_run,
        input_diff_file_is_some || candidate_tree.is_some(),
    );
    if let (Some(_destination), Some(custody)) = (output_dir.as_deref(), fanout_custody.as_ref()) {
        custody.verify().map_err(|error| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                error,
            )
        })?;
        let mut documents = Vec::new();
        for (member_format, name) in super::check_fanout::MEMBERS {
            // Only the two members that read routes see the routed
            // navigation; the badge keeps the unrouted next-step contract.
            let navigation = if member_format == OutputFormat::BadgeJson {
                machine_drill_in.as_ref()
            } else {
                Some(&drill_in)
            };
            let document = app::render_check_with_config_and_navigation_and_progress(
                &output,
                &member_format,
                &config,
                navigation,
                progress_sink,
                provenance,
            )
            .map_err(|error| {
                super::check_fanout::refuse(
                    super::check_fanout::refusal_destination(
                        fanout_custody.as_ref(),
                        output_dir.as_deref(),
                    ),
                    &envelope_input,
                    effective_format,
                    error,
                )
            })?;
            documents.push((name, document));
        }
        let exit = analysis_outcome_exit_result("check", output.analysis_outcome.as_ref());
        super::check_fanout::publish(
            custody.destination(),
            &documents,
            custody.identity(&limited_check_input, &config),
            true,
            exit.is_ok(),
            exit.as_ref().err().map(String::as_str),
            || custody.verify(),
        )?;
        note_unsupported_input_refusal(progress.as_deref(), &exit);
        exit?;
        if let Some(sink) = &progress {
            sink.commit_success();
        }
        return Ok(());
    }
    // #10481: the ten-line Evidence legend explains the digest to a first-time
    // reader; later runs keep one pointer line. "Seen" is a marker beside the
    // reports, so a clean build tree sees the legend again.
    let legend_marker = matches!(format, OutputFormat::Human)
        .then(|| human_legend_marker(&limited_check_input.root))
        .flatten();
    let legend_seen = legend_marker
        .as_ref()
        .is_some_and(|marker| marker.is_file());
    if legend_seen && !legend_requested {
        config.reports.human_legend = crate::config::HumanLegend::Pointer;
    }
    let rendered = app::render_check_with_config_and_navigation_and_progress(
        &output,
        &format,
        &config,
        Some(&drill_in),
        progress_sink,
        provenance,
    )
    .map_err(|err| {
        super::check_fanout::refuse(
            super::check_fanout::refusal_destination(
                fanout_custody.as_ref(),
                output_dir.as_deref(),
            ),
            &envelope_input,
            effective_format,
            err,
        )
    })?;
    // Presentation-only styling for the human surface, applied after the
    // report's terminal escaping so trusted structural tokens can carry
    // ANSI while repository text stays escaped. Machine formats and the
    // first-run legend accounting below read the unstylized render.
    let rendered_for_write;
    let rendered = if matches!(format, OutputFormat::Human | OutputFormat::HumanFull) {
        // Precedence: the --color flag wins over RIPR_COLOR; NO_COLOR
        // suppresses styling under every choice (ADR 0029).
        let choice = color_choice.unwrap_or_else(|| {
            std::env::var("RIPR_COLOR")
                .map(|value| crate::output::style::ColorChoice::parse(&value))
                .unwrap_or_default()
        });
        let enabled = choice.enabled_for_stdout();
        rendered_for_write = crate::output::style::style_human_report(&rendered, enabled);
        rendered_for_write.as_str()
    } else {
        rendered.as_str()
    };
    write_stdout_chunked(rendered)
        .inspect_err(|err| {
            if let Some(sink) = &progress
                && crate::cli::is_closed_stdout_error(err)
            {
                // #17037: the reader closed stdout early; `main` stops quietly
                // with exit 2 (docs/EXIT_CODES.md), so dropping the held-success
                // progress sink must not leave a bare `ripr progress: failed`
                // line on stderr with no accompanying error.
                sink.suppress_held_failure();
            }
        })
        .map_err(|err| {
            super::check_fanout::refuse(
                super::check_fanout::refusal_destination(
                    fanout_custody.as_ref(),
                    output_dir.as_deref(),
                ),
                &envelope_input,
                effective_format,
                err,
            )
        })?;
    // #20332: code scanning does not read the run properties that record a
    // byte-bounded results array, so the person running the command is told
    // too. stderr only; printed under `--quiet` as other completeness
    // warnings are.
    if matches!(
        format,
        OutputFormat::Sarif
            | OutputFormat::SarifCompact
            | OutputFormat::RepoSarif
            | OutputFormat::RepoSarifCompact
    ) && let Some(warning) = crate::output::sarif::sarif_results_cut_warning(rendered)
    {
        eprintln!("{warning}");
    }
    // Record only a legend that was actually printed: a root whose name echoes
    // a legend line must not count, so match the renderer's whole block.
    // An explicit `--legend` is a lookup, not a first run: it must not write
    // state, which also keeps pinned fixture workspaces free of `target/`.
    if !legend_seen
        && !legend_requested
        && rendered.contains(crate::output::human::HUMAN_EVIDENCE_LEGEND)
        && let Some(marker) = legend_marker.as_ref()
    {
        record_human_legend_seen(&limited_check_input.root, marker);
    }
    // #20297: after the report, because this is the reader's next step.
    if last_commit_held_nothing
        && let Some(note) =
            earlier_source_commit_note(&output.root, &config, limited_check_input.git_timeout)
    {
        eprintln!("{}", terminal_safe(note));
    }
    // The producer's unsupported result is already on stdout. Keep that
    // report, including retained findings and coverage identity; appending a
    // refusal here would corrupt machine output. Genuine partial reports
    // remain advisory, so completeness or zero findings cannot own this exit.
    if !format.is_repo_scope() {
        note_unsupported_input_refusal(progress.as_deref(), &outcome_exit);
        outcome_exit?;
    }
    if let Some(sink) = &progress {
        sink.commit_success();
    }
    Ok(())
}

/// An `unsupported_input` exit refuses input the user can fix (a malformed,
/// combined or conflict-marked diff), so the held progress run must not end in
/// a `failed` line beside that error (#17342). Call it only where the refusal
/// is the error about to be returned, after the report was delivered: an
/// earlier mark would also silence a later artifact or stdout failure.
fn note_unsupported_input_refusal(
    progress: Option<&crate::cli::progress::CliProgressSink>,
    exit: &Result<(), String>,
) {
    if exit.is_err()
        && let Some(sink) = progress
    {
        crate::app::AnalysisProgressSink::user_fixable_failure(sink);
    }
}

/// Where `check` records that the Evidence legend was shown. `None` when the
/// workspace output tree is not safe to write (a link resolving outside it).
fn human_legend_marker(root: &Path) -> Option<PathBuf> {
    crate::atomic_file::ensure_report_output_contained(root).ok()?;
    Some(root.join("target/ripr/legend-seen"))
}

/// Best effort: a read-only tree just shows the legend again.
fn record_human_legend_seen(root: &Path, marker: &Path) {
    if crate::atomic_file::ensure_report_output_contained(root).is_err() {
        return;
    }
    let _ = crate::atomic_file::write(marker, b"1\n", "legend marker");
}

/// The stderr warning for an empty default-base result when the default base
/// and HEAD each resolve to the same commit after analysis. It states those
/// two later observations only; it does not attribute the analyzed range.
/// `None` unless both commits resolved and are equal, and the probed
/// `candidate` could actually serve as the advised `--base` (#7644): in a
/// single-branch repository the Start-here action (commit a change, or
/// `--worktree`) is the only actionable remediation, so the `--base`
/// advice stays silent. The candidate is the ref
/// `analysis::another_base_candidate` actually probed — never a hardcoded
/// example and never the current `base`, which would loop to the same
/// empty result. Its `--base {candidate}` remediation is the same one
/// the human Start-here line names for this state, so stderr and stdout
/// do not diverge.
fn default_base_is_head_hedge(
    base: &str,
    base_commit: Option<&str>,
    head_commit: Option<&str>,
    candidate: Option<&str>,
) -> Option<String> {
    match (base_commit, head_commit, candidate) {
        (Some(base_commit), Some(head_commit), Some(candidate))
            if base_commit == head_commit && !candidate.is_empty() && candidate != base =>
        {
            Some(format!(
                "ripr: after analysis, the default base `{base}` and HEAD each resolved to the same commit. This empty result alone is not a clean pass. Pass `--base {candidate}` to compare against `{candidate}` instead."
            ))
        }
        _ => None,
    }
}

/// The stderr hedge for an explicit `--diff` run that produced zero findings
/// (#2425, #2491). The first stderr line a user reads must be the true cause
/// of the empty result (#4376(a), #4395(c)):
///
/// - when the producer outcome records a language adapter that was disabled
///   by config or unavailable in this binary, name that typed cause;
/// - when the diff parsed to at least one changed file, the diff was valid
///   and the analysis outcome on stdout already explains the empty result,
///   so no diff-validity guess is printed;
/// - only when nothing parsed (or no outcome exists) print the generic
///   "may not be a valid unified diff" hint.
fn zero_findings_diff_hedge(
    outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    from_stdin: bool,
) -> Option<String> {
    use crate::analysis_outcome::AnalysisLimitationKind;
    let generic = if from_stdin {
        "ripr: --diff produced zero findings. If the diff piped on stdin is not a valid unified diff, this result is empty because nothing was parsed — not because all behavior is covered."
    } else {
        "ripr: --diff produced zero findings. If the diff file is not a valid unified diff, this result is empty because nothing was parsed — not because all behavior is covered."
    };
    let Some(outcome) = outcome else {
        return Some(generic.to_string());
    };
    // A well-formed binary- or mode-only diff already got its own stderr note
    // from the pipeline; the generic "may not be a valid diff" hedge would
    // contradict it. Reports from before #17359 carry it as a limitation.
    if outcome
        .limitations
        .iter()
        .any(crate::analysis_outcome::AnalysisLimitation::is_non_text_only)
    {
        return None;
    }
    // #17359: a complete empty-scope outcome means the diff parsed. Garbage
    // input carries a `malformed_diff` limitation, so it never lands here.
    // The pipeline already named why nothing was analyzed (deleted files,
    // binary or mode-only sections, submodule pointers, an empty input), and
    // "may not be a valid diff" would contradict a well-formed patch.
    if outcome.limitations.is_empty() && outcome.kind.is_empty_scope() {
        return None;
    }
    let causes = outcome
        .limitations
        .iter()
        .filter(|limitation| limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable)
        .map(|limitation| {
            limitation
                .bounded_detail
                .clone()
                .unwrap_or_else(|| limitation.recovery.detail.trim_end_matches('.').to_string())
        })
        .collect::<Vec<_>>();
    if !causes.is_empty() {
        return Some(format!(
            "ripr: --diff produced zero findings because changed files were not analyzed: {}. \
             This empty result is not a clean pass; see the analysis outcome for the recovery.",
            causes.join("; ")
        ));
    }
    if outcome.counts.changed_file_count > 0
        || outcome
            .limitations
            .iter()
            .any(crate::analysis::names_parsed_file_limitation)
    {
        return None;
    }
    Some(generic.to_string())
}

fn render_check_gap_ledger_badge(
    gap_ledger: &Path,
    format: &OutputFormat,
    config: &RiprConfig,
) -> Result<String, String> {
    // #19227: refuse a FIFO, device or socket before the read below opens it.
    // Only for the badge formats, so a non-badge format keeps its own refusal.
    if matches!(
        format,
        OutputFormat::RepoBadgeJson
            | OutputFormat::RepoBadgeShields
            | OutputFormat::RepoBadgePlusJson
            | OutputFormat::RepoBadgePlusShields
    ) {
        // A missing or unreadable path falls through to the read, which names it.
        if crate::bounded_input::refuse_non_regular_input(gap_ledger)
            .is_err_and(|err| err.kind() == std::io::ErrorKind::InvalidInput)
        {
            return Err(format!(
                "failed to read gap ledger {}: it is not a regular file (FIFO, device or socket); pass a regular file to `--gap-ledger`",
                gap_ledger.display()
            ));
        }
    }
    let (kind, shields) = match format {
        OutputFormat::RepoBadgeJson => (output::badge::BadgeKind::Ripr, false),
        OutputFormat::RepoBadgeShields => (output::badge::BadgeKind::Ripr, true),
        OutputFormat::RepoBadgePlusJson => (output::badge::BadgeKind::RiprPlus, false),
        OutputFormat::RepoBadgePlusShields => (output::badge::BadgeKind::RiprPlus, true),
        _ => {
            return Err(
                "check --gap-ledger is only supported with repo-badge-* formats".to_string(),
            );
        }
    };
    let text = crate::bounded_input::read_artifact_text(gap_ledger)
        .map_err(|err| format!("failed to read gap ledger {}: {}; check the path passed to `--gap-ledger` exists and you can read it", gap_ledger.display(), crate::bounded_input::read_failure_detail(&err)))?;
    let policy = output::badge::BadgePolicy {
        suppressions_path: config.suppressions().display_path(),
        ..output::badge::BadgePolicy::default()
    };
    let mut summary = output::badge::repo_gap_ledger_badge_summary_from_json(&text, kind, policy)?;
    output::badge::attach_public_projection(&mut summary, &gap_ledger.display().to_string());
    if shields {
        Ok(output::badge::render_shields_json(&summary))
    } else {
        Ok(output::badge::render_native_json(&summary))
    }
}

/// The diff-scoped check run behind a gap-bound repair start (#9103,
/// RIPR-SPEC-0311): the analyzed output, whose findings the gap id resolves
/// against, and its `check-findings-json` rendering.
pub(super) struct GapCheckSnapshot {
    pub(super) output: app::CheckOutput,
    pub(super) rendered: String,
}

/// Run the same diff-scoped analysis `ripr check --base <base>` runs for the
/// default human report (the live diff source selection included) and render
/// it through the same `check-findings-json` producer `ripr check --format
/// check-findings-json` uses, so the before snapshot of a gap-bound attempt
/// is byte-comparable with the artifact `ripr agent verify --gap-id` reads.
pub(super) fn gap_check_findings_snapshot(
    root: &Path,
    base: &str,
) -> Result<GapCheckSnapshot, String> {
    let config = load_for_root(root).map_err(|error| config_load_refusal(root, error))?;
    let output = app::gap_bound_repair::default_check_output(root, Some(base), &config)?;
    let rendered = output::render::render_check_with_config_and_progress(
        &output,
        &OutputFormat::CheckFindingsJson,
        &config,
        None,
    )?;
    Ok(GapCheckSnapshot { output, rendered })
}

// ── tests ─────────────────────────────────────────────────────────────────────

/// The last commit held nothing to check: name the newest earlier commit that
/// did change source, as the command that checks it.
fn earlier_source_commit_note(
    root: &Path,
    config: &crate::config::RiprConfig,
    git_timeout: Option<std::time::Duration>,
) -> Option<String> {
    let found =
        app::diff_source::earlier_source_commit(root, config.languages().enabled(), git_timeout)?;
    Some(format!(
        "ripr: to check an earlier change, run ripr check --root {} --base {} ({} is the newest earlier commit that changed source)",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::root_display(
            &root.display().to_string()
        )),
        found.base,
        found.commit
    ))
}

/// #16960: stderr notes for an adopted clean-tree `--base HEAD~1` fallback.
/// When the last commit contained only non-source or unanalyzed files, its
/// buffered disclosure already says nothing was analyzed; printing
/// `"analyzed the last commit"` right after it contradicts that line. State
/// one coherent outcome instead.
fn last_commit_fallback_notes(disclosures: Vec<String>) -> Vec<String> {
    let nothing_analyzed = disclosures.iter().any(|message| {
        message.contains("Nothing was analyzed")
            || message.contains("were not analyzed")
            || message.contains("no analyzable ")
    });
    if !nothing_analyzed {
        let mut notes = disclosures;
        notes.push(
            "ripr: analyzed the last commit (--base HEAD~1). Pass --base to choose another range."
                .to_string(),
        );
        return notes;
    }
    if disclosures.len() == 1
        && let Some(body) = disclosures[0].strip_prefix("ripr: ")
    {
        return vec![format!(
            "ripr: checked the last commit (--base HEAD~1) because the working tree is clean: {body} Pass --base to choose another range."
        )];
    }
    let mut notes = Vec::with_capacity(disclosures.len() + 1);
    notes.push(
        "ripr: checked the last commit (--base HEAD~1) because the working tree is clean. Pass --base to choose another range."
            .to_string(),
    );
    notes.extend(disclosures);
    notes
}

#[path = "check_closer_project.rs"]
mod closer_project;

#[cfg(test)]
#[path = "check_argv_refusal_tests.rs"]
mod argv_refusal_tests;

#[cfg(test)]
#[path = "check_json_compact_tests.rs"]
mod json_compact_tests;

#[cfg(test)]
#[path = "check_gap_ledger_legend_tests.rs"]
mod gap_ledger_legend_tests;

#[cfg(test)]
#[path = "check_member_selector_tests.rs"]
mod member_selector_tests;

#[cfg(test)]
#[path = "check_route_budget_tests.rs"]
mod route_budget_tests;

#[cfg(test)]
#[path = "check_candidate_tree_tests.rs"]
mod candidate_tree_tests;

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

// #4951/#4958: on Windows trailing dots and spaces are stripped from every
// path component, so an artifact name carrying one — final or interior —
// cannot land on disk as typed and must be refused with the normalized path
// the platform would actually write.
#[cfg(all(test, windows))]
#[path = "check_write_artifact_stripped_name_tests.rs"]
mod write_artifact_stripped_name_tests;

#[cfg(test)]
#[path = "check_closer_config_warning_tests.rs"]
mod closer_config_warning_tests;
