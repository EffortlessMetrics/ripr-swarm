use crate::agent::loop_commands::shell_arg;
use crate::config::{
    CONFIG_FILE_NAME, TYPESCRIPT_PROJECT_MARKERS, detect_python_project, detect_typescript_project,
};
use crate::domain::LanguageId;
use crate::output::path::human_path;
use serde_json::{Value, json};
use std::path::Path;

use super::git_support::{
    base_fetch_refspec, command_problem, diff_range_command, doctor_command, fetch_base_command,
    fetch_base_deep_command, git_args, git_diff_range_valid, git_rev_exists,
    git_worktree_available_with_ceiling, missing_base_command, run_git, unshallow_command,
    verify_ref_command,
};
use super::options::FirstPrOptions;
use super::{Selection, resolve_path};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FirstPrPreflight {
    status: &'static str,
    mode: &'static str,
    root: String,
    resolved_root: String,
    base: String,
    head: String,
    next_command: Option<String>,
    recovery_commands: Vec<String>,
    recovery_guidance: Option<String>,
    checks: Vec<PreflightCheck>,
}

impl FirstPrPreflight {
    pub(super) fn warnings(&self) -> impl Iterator<Item = String> + '_ {
        self.checks
            .iter()
            .filter(|check| {
                check.status != "ok" && check.status != "defaulted" && check.status != "will_create"
            })
            .map(|check| check.message.clone())
    }

    pub(super) fn to_json(&self) -> Value {
        let mut value = json!({
            "status": self.status,
            "mode": self.mode,
            "root": self.root,
            "resolved_root": self.resolved_root,
            "base": self.base,
            "head": self.head,
            "next_command": self.next_command,
            "checks": self.checks.iter().map(PreflightCheck::to_json).collect::<Vec<_>>()
        });
        if !self.recovery_commands.is_empty() {
            value["recovery_commands"] = json!(self.recovery_commands);
        }
        if let Some(guidance) = &self.recovery_guidance {
            value["recovery_guidance"] = json!(guidance);
        }
        value
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreflightCheck {
    id: &'static str,
    label: &'static str,
    status: &'static str,
    message: String,
    path: Option<String>,
    next_command: Option<String>,
    recovery_commands: Vec<String>,
    recovery_guidance: Option<String>,
}

impl PreflightCheck {
    fn ok(id: &'static str, label: &'static str, message: impl Into<String>) -> Self {
        Self {
            id,
            label,
            status: "ok",
            message: message.into(),
            path: None,
            next_command: None,
            recovery_commands: Vec::new(),
            recovery_guidance: None,
        }
    }

    fn defaulted(id: &'static str, label: &'static str, message: impl Into<String>) -> Self {
        Self {
            id,
            label,
            status: "defaulted",
            message: message.into(),
            path: None,
            next_command: None,
            recovery_commands: Vec::new(),
            recovery_guidance: None,
        }
    }

    fn needs_attention(
        id: &'static str,
        label: &'static str,
        message: impl Into<String>,
        next_command: Option<String>,
    ) -> Self {
        Self {
            id,
            label,
            status: "needs_attention",
            message: message.into(),
            path: None,
            next_command,
            recovery_commands: Vec::new(),
            recovery_guidance: None,
        }
    }

    fn no_action(
        id: &'static str,
        label: &'static str,
        message: impl Into<String>,
        next_command: Option<String>,
    ) -> Self {
        Self {
            id,
            label,
            status: "no_action",
            message: message.into(),
            path: None,
            next_command,
            recovery_commands: Vec::new(),
            recovery_guidance: None,
        }
    }

    fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    fn with_recovery_commands(mut self, commands: Vec<String>) -> Self {
        self.recovery_commands = commands;
        self
    }

    fn with_recovery_guidance(mut self, guidance: impl Into<String>) -> Self {
        self.recovery_guidance = Some(guidance.into());
        self
    }

    fn to_json(&self) -> Value {
        let mut value = json!({
            "id": self.id,
            "label": self.label,
            "status": self.status,
            "message": self.message,
            "path": self.path,
            "next_command": self.next_command
        });
        if !self.recovery_commands.is_empty() {
            value["recovery_commands"] = json!(self.recovery_commands);
        }
        if let Some(guidance) = &self.recovery_guidance {
            value["recovery_guidance"] = json!(guidance);
        }
        value
    }
}

pub(super) fn first_pr_preflight(root: &Path, options: &FirstPrOptions) -> FirstPrPreflight {
    let command = options.command;
    let mut checks = Vec::new();
    // #5252 item 4: every renderer-owned preflight spelling renders through
    // the shared human-path rule (#4378) so one document never mixes the
    // verbatim `display` form with the slash-spelled `next_command` lines.
    // `options.root` echoes still carry the caller's own spelling.
    let resolved_root = human_path(root);
    checks.push(preflight_root_check(root, options));
    let git_available = matches!(checks.last().map(|check| check.status), Some("ok"))
        && preflight_git_repo_check(root, &mut checks);
    let mut base_ok = false;
    let mut head_ok = false;
    if git_available {
        base_ok = preflight_git_ref_check(
            root,
            &mut checks,
            "git_base",
            "Git base",
            &options.base,
            Some(missing_base_command(options)),
            missing_base_recovery_commands(options),
        );
        head_ok = preflight_git_ref_check(
            root,
            &mut checks,
            "git_head",
            "Git head",
            &options.head,
            Some(format!(
                "Check --head `{}` or fetch the branch, then rerun `ripr {command} --root {} --base {} --head {}`.",
                options.head,
                shell_arg(&options.command_root()),
                shell_arg(&options.base),
                shell_arg(&options.head)
            )),
            vec![rerun_command(options)],
        );
    }
    if git_available && base_ok && head_ok {
        preflight_diff_check(root, options, &mut checks);
    }
    checks.push(preflight_project_check(root));
    checks.push(preflight_config_check(root, command));
    checks.push(preflight_output_check(root, options));
    checks.push(PreflightCheck::ok(
        "mode",
        "Mode",
        if options.check {
            "Check mode validates the existing start-here packet without rewriting it."
        } else {
            "Write mode composes start-here.json and start-here.md from explicit artifacts."
        },
    ));
    let next_command = checks.iter().find_map(|check| check.next_command.clone());
    let recovery_commands = checks
        .iter()
        .find(|check| check.next_command.is_some())
        .map(|check| check.recovery_commands.clone())
        .unwrap_or_default();
    let recovery_guidance = checks
        .iter()
        .find(|check| check.next_command.is_some())
        .and_then(|check| check.recovery_guidance.clone());
    let status = if checks
        .iter()
        .any(|check| check.status == "needs_attention" || check.status == "no_action")
    {
        "needs_attention"
    } else {
        "ready"
    };
    FirstPrPreflight {
        status,
        mode: if options.check { "check" } else { "write" },
        root: options.root.clone(),
        resolved_root,
        base: options.base.clone(),
        head: options.head.clone(),
        next_command,
        recovery_commands,
        recovery_guidance,
        checks,
    }
}

/// Executable display commands are carried separately from recovery prose.
/// Renderers can pair their shell forms without extracting code from a sentence.
fn rerun_command(options: &FirstPrOptions) -> String {
    let command = options.command;
    format!(
        "ripr {command} --root {} --base {} --head {}",
        shell_arg(&options.command_root()),
        shell_arg(&options.base),
        shell_arg(&options.head)
    )
}

fn missing_base_recovery_commands(options: &FirstPrOptions) -> Vec<String> {
    let mut commands = Vec::new();
    if let Some(branch) = options
        .base
        .strip_prefix("origin/")
        .filter(|branch| !branch.trim().is_empty())
    {
        let refspec = base_fetch_refspec(branch);
        commands.push(format!(
            "git -C {} fetch origin -- {}",
            shell_arg(&options.command_root()),
            shell_arg(&refspec)
        ));
    }
    commands.push(rerun_command(options));
    commands
}

fn preflight_root_check(root: &Path, options: &FirstPrOptions) -> PreflightCheck {
    if root.is_dir() {
        PreflightCheck::ok(
            "root",
            "Workspace root",
            format!("Workspace root `{}` exists.", options.root),
        )
        .with_path(human_path(root))
    } else {
        PreflightCheck::needs_attention(
            "root",
            "Workspace root",
            format!(
                "Workspace root `{}` does not exist or is not a directory.",
                options.root
            ),
            Some("Run from a repository root or pass --root <path>.".to_string()),
        )
        .with_path(human_path(root))
    }
}

fn preflight_git_repo_check(root: &Path, checks: &mut Vec<PreflightCheck>) -> bool {
    match run_git(root, &git_args(&["rev-parse", "--is-inside-work-tree"])) {
        Ok(output) if output.success() && output.stdout.trim() == "true" => {
            checks.push(PreflightCheck::ok(
                "git_repo",
                "Git repository",
                "The root is inside a Git worktree.",
            ));
            true
        }
        Ok(output) => {
            checks.push(PreflightCheck::needs_attention(
                "git_repo",
                "Git repository",
                command_problem(
                    "The root is not a Git worktree.",
                    &output,
                    "Run from a Git worktree or pass --root <repo>.",
                ),
                Some("Run from a Git worktree or pass --root <repo>.".to_string()),
            ));
            false
        }
        Err(message) => {
            checks.push(PreflightCheck::needs_attention(
                "git_repo",
                "Git repository",
                format!("Could not run git preflight: {message}."),
                Some(
                    "Install git or run first-pr from an environment where git is available."
                        .to_string(),
                ),
            ));
            false
        }
    }
}

fn preflight_git_ref_check(
    root: &Path,
    checks: &mut Vec<PreflightCheck>,
    id: &'static str,
    label: &'static str,
    rev: &str,
    next_command: Option<String>,
    recovery_commands: Vec<String>,
) -> bool {
    let commit = format!("{rev}^{{commit}}");
    match run_git(
        root,
        &[
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            commit,
        ],
    ) {
        Ok(output) if output.success() => {
            checks.push(PreflightCheck::ok(
                id,
                label,
                format!("Resolved `{rev}` to a commit."),
            ));
            true
        }
        Ok(output) => {
            // #5252 item 4: `rev-parse --verify --quiet` emits no detail, so
            // both refs used to fall back to one shared string and warn
            // twice, byte-identical, naming neither ref. The fallback keeps
            // the summary so each warning names its role and rev; the role
            // parallels the check id at the two call sites.
            let role = match id {
                "git_base" => "--base",
                "git_head" => "--head",
                unknown => unknown,
            };
            let summary = format!("Could not resolve {role} `{rev}` to a commit.");
            checks.push(
                PreflightCheck::needs_attention(
                    id,
                    label,
                    command_problem(
                        &summary,
                        &output,
                        &format!(
                            "{summary} Fetch the missing ref or pass a resolvable --base/--head."
                        ),
                    ),
                    next_command,
                )
                .with_recovery_commands(recovery_commands)
                .with_recovery_guidance(
                    "Fetch the missing ref or pass a resolvable --base/--head before rerunning.",
                ),
            );
            false
        }
        Err(message) => {
            checks.push(
                PreflightCheck::needs_attention(
                    id,
                    label,
                    format!("Could not run git ref preflight for `{rev}`: {message}."),
                    next_command,
                )
                .with_recovery_commands(recovery_commands)
                .with_recovery_guidance(
                    "Restore Git availability and resolve --base/--head before rerunning.",
                ),
            );
            false
        }
    }
}

fn preflight_diff_check(root: &Path, options: &FirstPrOptions, checks: &mut Vec<PreflightCheck>) {
    let command = options.command;
    let range = format!("{}..{}", options.base, options.head);
    match run_git(
        root,
        &[
            "diff".to_string(),
            "--quiet".to_string(),
            range.clone(),
            "--".to_string(),
        ],
    ) {
        Ok(output) if matches!(output.code, Some(0)) => {
            // #7372: an empty `base..head` is the default outcome on a local
            // checkout where the work is committed on the base branch
            // itself. "Commit PR work" misdiagnoses that cause and the
            // reprinted command loops with the same empty diff; name the
            // real fix (pass the commit before the work) instead.
            checks.push(PreflightCheck::no_action(
                "git_diff",
                "Git diff",
                format!("No file diff was found for `{range}`."),
                Some(format!(
                    "Pass the real PR base and rerun: `ripr {command} --root {} --base {} --head {}` (replace `{}~1` with the commit before the work).",
                    shell_arg(&options.command_root()),
                    shell_arg(&format!("{}~1", options.head)),
                    shell_arg(&options.head),
                    options.head
                )),
            ).with_recovery_commands(vec![rerun_command(options)])
             .with_recovery_guidance(format!("HEAD has no changes against the base; if the work is committed on the base branch itself, pass the commit before the work (for example `--base {}~1` for one local commit) before rerunning.", options.head)));
        }
        Ok(output) if matches!(output.code, Some(1)) => {
            checks.push(PreflightCheck::ok(
                "git_diff",
                "Git diff",
                format!("Found a file diff for `{range}`."),
            ));
        }
        Ok(output) => {
            checks.push(PreflightCheck::needs_attention(
                "git_diff",
                "Git diff",
                command_problem(
                    &format!("Could not inspect diff range `{range}`."),
                    &output,
                    &format!("Check --base and --head, then rerun {command}."),
                ),
                Some(format!(
                    "Check --base and --head, then rerun `ripr {command} --root {} --base {} --head {}`.",
                    shell_arg(&options.command_root()),
                    shell_arg(&options.base),
                    shell_arg(&options.head)
                )),
            ).with_recovery_commands(vec![rerun_command(options)])
             .with_recovery_guidance("Check --base and --head and restore the Git objects needed for the diff before rerunning."));
        }
        Err(message) => {
            checks.push(PreflightCheck::needs_attention(
                "git_diff",
                "Git diff",
                format!("Could not run git diff preflight: {message}."),
                Some(
                    "Install git or rerun from an environment where git is available.".to_string(),
                ),
            ));
        }
    }
}

/// The project check's id, label and message, for tests (#17787).
#[cfg(test)]
pub(crate) fn preflight_project_check_text(root: &Path) -> (&'static str, &'static str, String) {
    let check = preflight_project_check(root);
    (check.id, check.label, check.message)
}

fn preflight_project_check(root: &Path) -> PreflightCheck {
    let manifest = root.join("Cargo.toml");
    if manifest.is_file() {
        PreflightCheck::ok(
            "cargo_workspace",
            "Cargo workspace",
            "Cargo.toml was found at the workspace root.",
        )
        .with_path(human_path(&manifest))
    } else if let Some(project) = preview_project(root) {
        let (id, label, detail) = match project {
            PreviewProject::Python => (
                "python_project",
                "Python project",
                "Python project markers were found; first-pr can consume Python preview gap-ledger records.",
            ),
            // #17787: a `package.json` beside JavaScript source only is a
            // JavaScript project; the check id keeps the adapter name.
            PreviewProject::TypeScript
                if crate::config::language_detection::detect_languages_with_outcome(root)
                    .languages
                    .contains(&crate::domain::LanguageId::JavaScript) =>
            {
                (
                    "typescript_project",
                    "JavaScript project",
                    "JavaScript project markers were found; first-pr can consume JavaScript preview gap-ledger records.",
                )
            }
            PreviewProject::TypeScript => (
                "typescript_project",
                "TypeScript project",
                "TypeScript project markers were found; first-pr can consume TypeScript preview gap-ledger records.",
            ),
            PreviewProject::ConfiguredPython => (
                "python_project",
                "Python project",
                "ripr.toml enables Python and Python source was found below the root; first-pr can consume Python preview gap-ledger records.",
            ),
            PreviewProject::ConfiguredTypeScript => (
                "typescript_project",
                "TypeScript project",
                "ripr.toml enables TypeScript and TypeScript or JavaScript source was found below the root; first-pr can consume TypeScript preview gap-ledger records.",
            ),
        };
        PreflightCheck::ok(id, label, detail).with_path(human_path(root))
    } else {
        PreflightCheck::needs_attention(
            "cargo_workspace",
            "Cargo workspace",
            "No Cargo.toml was found at the workspace root.",
            Some(
                "Run from a Rust/Cargo workspace, a Python or TypeScript project root, or pass --root <repo>."
                    .to_string(),
            ),
        )
        .with_path(human_path(&manifest))
    }
}

fn preflight_config_check(root: &Path, command: &str) -> PreflightCheck {
    let config = root.join(CONFIG_FILE_NAME);
    match std::fs::metadata(&config) {
        Ok(meta) if meta.is_file() => match crate::bounded_input::read_to_string(&config) {
            Ok(_) => PreflightCheck::ok(
                "ripr_config",
                "RIPR config",
                format!("{CONFIG_FILE_NAME} was found."),
            )
            .with_path(human_path(&config)),
            Err(_) => unreadable_ripr_config(&config, command),
        },
        Ok(_) => unreadable_ripr_config(&config, command),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && !crate::config::config_present_at_root(root) =>
        {
            PreflightCheck::defaulted(
                "ripr_config",
                "RIPR config",
                format!("No {CONFIG_FILE_NAME} was found; built-in advisory defaults apply."),
            )
            .with_path(human_path(&config))
        }
        Err(_) => unreadable_ripr_config(&config, command),
    }
}

fn unreadable_ripr_config(config: &Path, command: &str) -> PreflightCheck {
    PreflightCheck::needs_attention(
        "ripr_config",
        "RIPR config",
        format!("{CONFIG_FILE_NAME} is present but unreadable."),
        Some(format!(
            "Replace the unreadable {CONFIG_FILE_NAME} with a readable file, then rerun {command}."
        )),
    )
    .with_path(human_path(config))
}

fn preflight_output_check(root: &Path, options: &FirstPrOptions) -> PreflightCheck {
    let out_dir = resolve_path(root, &options.out_dir);
    if out_dir.exists() && !out_dir.is_dir() {
        return PreflightCheck::needs_attention(
            "output_dir",
            "Output directory",
            format!(
                "Output path `{}` exists but is not a directory.",
                options.out_dir
            ),
            Some("Choose a directory for --output-dir, then rerun first-pr.".to_string()),
        )
        .with_path(human_path(&out_dir));
    }
    if out_dir.is_dir() {
        PreflightCheck::ok(
            "output_dir",
            "Output directory",
            format!("Output directory `{}` exists.", options.out_dir),
        )
        .with_path(human_path(&out_dir))
    } else {
        PreflightCheck {
            id: "output_dir",
            label: "Output directory",
            status: "will_create",
            message: format!(
                "Output directory `{}` will be created if needed.",
                options.out_dir
            ),
            path: Some(human_path(&out_dir)),
            next_command: None,
            recovery_commands: Vec::new(),
            recovery_guidance: None,
        }
    }
}

/// The preview-language project a first-pr root without `Cargo.toml` holds.
/// Root admission, the packet's project row and the check-output ledger
/// route all read this one decision, so they cannot disagree (#15573).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewProject {
    /// Python project markers or source at the root.
    Python,
    /// TypeScript or JavaScript project markers at the root.
    TypeScript,
    /// The configuration resolved for the root enables Python and Python source
    /// sits below the root (a nested `py/pyproject.toml` monorepo layout).
    ConfiguredPython,
    /// The `ripr.toml` resolved for the root enables TypeScript and TypeScript or
    /// JavaScript source sits below the root.
    ConfiguredTypeScript,
}

pub(super) fn preview_project(root: &Path) -> Option<PreviewProject> {
    if root.join("Cargo.toml").is_file() {
        return None;
    }
    if detect_python_project(root) {
        return Some(PreviewProject::Python);
    }
    if detect_typescript_project(root) {
        return Some(PreviewProject::TypeScript);
    }
    configured_nested_preview_project(root)
}

/// A nested project counts only when the configuration `ripr check` resolves
/// for this root enables its language: the root's own `ripr.toml`, one
/// inherited from an ancestor inside the repository, or detection of Python
/// packages below a root no other language claims (#20828). `ripr check`
/// analyzes the nested project on exactly that evidence, so first-pr admits
/// the root on the same evidence. A `tools/pyproject.toml` below a root
/// another language claims is not enough, and source of that language must
/// sit below the root.
fn configured_nested_preview_project(root: &Path) -> Option<PreviewProject> {
    let config = crate::config::load_for_root(root).ok()?;
    if !crate::config::languages_enabled_is_explicit(&config)
        && crate::config::language_detection::nested_python_packages_unclaimed(root).is_empty()
    {
        return None;
    }
    let enabled = |language: LanguageId| {
        language.is_available() && config.languages.enabled.contains(&language)
    };
    let python = enabled(LanguageId::Python);
    let typescript = enabled(LanguageId::TypeScript) || enabled(LanguageId::JavaScript);
    if !python && !typescript {
        return None;
    }
    let files = crate::analysis::workspace_preview_language_files(root);
    if python
        && files
            .iter()
            .any(|(language, _)| *language == LanguageId::Python)
    {
        return Some(PreviewProject::ConfiguredPython);
    }
    if typescript
        && files.iter().any(|(language, _)| {
            matches!(language, LanguageId::TypeScript | LanguageId::JavaScript)
        })
    {
        return Some(PreviewProject::ConfiguredTypeScript);
    }
    None
}

pub(super) fn root_preflight_recovery(root: &Path, options: &FirstPrOptions) -> Option<Selection> {
    if !root.is_dir() {
        return Some(Selection::blocked(
            "wrong_root",
            format!(
                "The first-pr root `{}` is not a directory. Pass an existing Rust/Cargo workspace with `--root` before assigning repair work.",
                options.root
            ),
            Some(doctor_command(&options.command_root())),
        ));
    }
    if !root.join("Cargo.toml").is_file() {
        if preview_project(root).is_some() {
            return None;
        }
        // `doctor` detects TypeScript or JavaScript from a `package.json` or
        // shallow source files, but the no-config rule above enables the
        // adapter from a supported project marker, detectable source, or a
        // `package.json` beside JavaScript or TypeScript source at the root or
        // in `src`/`test`/`tests` (`package.json` alone is deliberately not a
        // marker). The root is the right one in that case, so name the
        // missing marker instead of calling it a wrong root and looping back
        // to `doctor` (#10713). A root `doctor` also detects as Python keeps
        // `wrong_root` (its `package.json` is likely tooling), and Rust below
        // the root still means a wrong root.
        let doctor_outcome = crate::config::language_detection::detect_languages_with_outcome(root);
        let doctor_languages = &doctor_outcome.languages;
        let doctor_javascript = doctor_languages.contains(&LanguageId::JavaScript);
        if LanguageId::TypeScript.is_available()
            && (doctor_javascript || doctor_languages.contains(&LanguageId::TypeScript))
            && !doctor_languages.contains(&LanguageId::Python)
            && !doctor_languages.contains(&LanguageId::Rust)
            && !crate::analysis::workspace_has_rust_source(root)
        {
            let (kind, marker) = if doctor_javascript {
                ("JavaScript", "jsconfig.json")
            } else {
                ("TypeScript", "tsconfig.json")
            };
            let project_markers = TYPESCRIPT_PROJECT_MARKERS.join("` or `");
            return Some(Selection::blocked_with_reason(
                "blocked_artifact",
                "typescript_project_marker_missing",
                format!(
                    "The first-pr root `{}` looks like a {kind} project, but first-pr needs a `{project_markers}` at the root, or a `package.json` with JavaScript or TypeScript files at the root or under `src/`, `lib/`, `test/`, `tests/`, `__tests__/` or `resources/`; a `package.json` alone is not enough. This root is not necessarily wrong: add a `{marker}` (an empty `{{}}` is enough) and rerun `ripr first-pr`.",
                    options.root
                ),
                None,
            ));
        }
        // A Go or Java repository is the right root; sending it to `--root`
        // and doctor loops. Name the languages ripr cannot analyze instead.
        // Rust or preview source below the root (a nested crate) means the
        // root really is wrong, so that case keeps `wrong_root`.
        let analyzable_below = crate::analysis::workspace_has_rust_source(root)
            || !crate::analysis::workspace_preview_language_files(root).is_empty();
        let unanalyzed = crate::analysis::workspace_unanalyzed_source_languages(root);
        if !analyzable_below && !unanalyzed.is_empty() {
            let found = unanalyzed
                .iter()
                .map(|(language, count)| format!("{language} ({count} file(s))"))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(Selection::no_action(
                "no_action",
                format!(
                    "The first-pr root `{}` has {found} source and no Rust, Python or TypeScript project. ripr does not analyze these languages, so there is no gap to assign; review their changes with their own tests.",
                    options.root
                ),
                0,
            ));
        }
        // #15573: Python packages below a root whose `ripr.toml` does not
        // enable Python are named, instead of reporting that no markers
        // exist. The hint names the two routes `ripr check` itself accepts.
        let nested = crate::config::language_detection::nested_python_packages_unclaimed(root);
        if !nested.is_empty() {
            let names = nested
                .iter()
                .map(|package| format!("`{}`", package.display()))
                .collect::<Vec<_>>()
                .join(", ");
            return Some(Selection::blocked(
                "wrong_root",
                format!(
                    "The first-pr root `{}` has no Cargo.toml and no Python or TypeScript project markers at the root, but Python packages were found below it: {names}. Pass the package with the changes as `--root`, or enable Python for this root with `[languages] enabled = [\"python\"]` in its ripr.toml, then rerun `ripr check` and `ripr first-pr`.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
        // A partial detection walk cannot prove markers absent (#16387):
        // disclose the incomplete scan instead of asserting none were found.
        let marker_claim = if doctor_outcome.partial {
            "and no Python or TypeScript project markers were found in the scanned portion (language detection stopped at its entry budget)"
        } else {
            "and no Python or TypeScript project markers were found"
        };
        return Some(Selection::blocked(
            "wrong_root",
            format!(
                "The first-pr root `{}` is not a Rust/Cargo workspace because Cargo.toml is missing, {marker_claim}. Pass the repository root with `--root` before assigning repair work.",
                options.root
            ),
            Some(doctor_command(&options.command_root())),
        ));
    }
    None
}

pub(super) fn git_preflight_recovery(root: &Path, options: &FirstPrOptions) -> Option<Selection> {
    match git_worktree_available_with_ceiling(root, options.git_ceiling.as_deref()) {
        Ok(true) => {}
        Ok(false) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr root `{}` is not a git worktree. Run setup checks before assigning repair work.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr git preflight could not run for root `{}`: {message}. Run setup checks before assigning repair work.",
                    options.root
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    match git_rev_exists(root, &options.base) {
        Ok(true) => {}
        Ok(false) => {
            // A shallow clone (actions/checkout's default `fetch-depth: 1`)
            // is a likely cause in CI: the base branch is usually not
            // fetched. A mistyped `--base` lands here too, so the wording
            // stays conditional. The command fetches the base branch with
            // full history; a bare `fetch --unshallow` would not create
            // `origin/<base>` in a single-branch clone.
            if crate::analysis::is_shallow_repository(root, None) {
                return Some(Selection::blocked(
                    "blocked_artifact",
                    format!(
                        "The first-pr base `{}` does not resolve to a commit. This is a shallow clone, which usually means the base branch was not fetched (in GitHub Actions, set `fetch-depth: 0` on actions/checkout); if you passed `--base`, also check its spelling. Fix the base before assigning repair work.",
                        options.base
                    ),
                    Some(fetch_base_deep_command(options)),
                ));
            }
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr base `{}` does not resolve to a commit. Fetch the base ref or pass a valid `--base` before assigning repair work.",
                    options.base
                ),
                Some(fetch_base_command(options)),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr base `{}` could not be checked: {message}. Run setup checks before assigning repair work.",
                    options.base
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    match git_rev_exists(root, &options.head) {
        Ok(true) => {}
        Ok(false) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr head `{}` does not resolve to a commit. Pass a valid `--head` before assigning repair work.",
                    options.head
                ),
                Some(verify_ref_command(options, &options.head)),
            ));
        }
        Err(message) => {
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr head `{}` could not be checked: {message}. Run setup checks before assigning repair work.",
                    options.head
                ),
                Some(doctor_command(&options.command_root())),
            ));
        }
    }

    if let Err(message) = git_diff_range_valid(root, &options.base, &options.head) {
        // #4538: a range with no merge base names its cause (shallow clone or
        // unrelated histories) like `ripr check` does, and a shallow clone's
        // next command is the unshallow repair, not the same failing diff.
        if message.contains("no merge base") {
            let (diagnosis, shallow) =
                crate::analysis::no_merge_base_diagnosis(root, &options.base, &options.head, None);
            let command = if shallow {
                unshallow_command(options)
            } else {
                diff_range_command(options)
            };
            return Some(Selection::blocked(
                "blocked_artifact",
                format!(
                    "The first-pr diff range `{}...{}` has no merge base: {diagnosis}",
                    options.base, options.head
                ),
                Some(command),
            ));
        }
        return Some(Selection::blocked(
            "blocked_artifact",
            format!(
                "The first-pr diff range `{}...{}` could not be checked: {message}. Refresh the base/head inputs before assigning repair work.",
                options.base, options.head
            ),
            Some(diff_range_command(options)),
        ));
    }

    None
}

// Every test below is unix-only (symlink/FIFO semantics), so on Windows the
// module compiles empty and the glob import would be unused under
// `-D warnings`. Gate the module itself; Linux compilation is unchanged.
// Inherited Windows-only clippy repair, reproduced on the untouched base.
#[cfg(all(test, unix))]
mod tests;
