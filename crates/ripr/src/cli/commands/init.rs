use super::init_agents;
use crate::cli::commands_options::{InitCi, InitOptions};
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::{CONFIG_FILE_NAME, generated_init_config_for_root};
use crate::output;
use std::path::{Path, PathBuf};

use super::init_workflow::{generated_ci_workflow, workflow_install_version};

pub(in crate::cli) fn init(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_init_help();
        return Ok(());
    }
    let options = parse_init_options(args)?;
    // #2572: `--dry-run` and the real run resolve the SAME plan, so a preview
    // can never disagree with the run it previews. Previously `--dry-run`
    // returned before every precondition check and printed file bodies
    // unconditionally, so it reported success for two runs that actually fail:
    // an existing `ripr.toml` without `--force`, and a root that is not a
    // directory.
    let plan = init_plan(&options)?;
    // #7465: `init` writes `./ripr.toml` at `--root` (default `.`) with no
    // workspace walk, while `ripr check` from the same path resolves to the
    // enclosing workspace and never loads this file. Say so before the user
    // treats the write as the policy `check` will apply.
    let plans_config = plan.iter().any(|target| {
        target
            .path
            .file_name()
            .is_some_and(|name| name == CONFIG_FILE_NAME)
    });
    if let Some(warning) = check_ignores_init_config_warning(&options.root).filter(|_| plans_config)
    {
        eprintln!("{warning}");
    }
    if let Some(warning) = unanalyzed_root_warning(&options.root) {
        eprintln!("{warning}");
    }
    // #9604 batch F: `init` writes `enabled = ["rust"]` even when the project
    // has Python or TypeScript markers, silently disabling the preview
    // analysis no-config detection would have enabled. The generated file
    // comments on the pin in general; this names the concrete project, in
    // both dry-run and real runs like the sibling warnings.
    if let Some(warning) = detected_preview_language_warning(&options.root, &plan) {
        eprintln!("{warning}");
    }
    // #5252 item 7: `init` into a non-repo wrote branch-based configuration
    // with no hint that no branch exists there. Advisory like the root
    // warning, in both dry-run and real runs.
    let work_tree = output::doctor::work_tree_probe(&options.root);
    // #15297: a bare repository has no checked-out source to configure, and
    // `git init` there is a no-op. Refuse before anything is written (a
    // dry run reports the same refusal) and name the repair.
    if matches!(work_tree, Some(output::doctor::WorkTreeProbe::Bare)) {
        return Err(bare_root_refusal(&options.root));
    }
    if let Some(warning) = non_git_root_warning_for_probe(&options.root, work_tree) {
        eprintln!("{warning}");
    }
    // #5208: an unreleased generator cannot pin itself — that version does
    // not exist on crates.io, so the install step would fail. The workflow
    // pins the latest release instead; say so calmly, on stderr like the
    // root warning, in both dry-run and real runs.
    if let Some(ci) = options.ci {
        let generator = env!("CARGO_PKG_VERSION");
        let pinned = workflow_install_version(generator);
        if pinned != generator {
            let refresh = workflow_refresh_guidance(&options.root, ci);
            let follow_up = if refresh.starts_with("refresh command omitted") {
                format!("upgrade ripr and refresh the workflow ({refresh})")
            } else {
                format!("upgrade ripr, then {refresh}")
            };
            let note = match ci {
                InitCi::Github => format!(
                    "ripr: note: this build of ripr ({generator}) is a development version, so the generated workflow installs ripr {pinned}, the latest published release. That release lacks what this workflow uses (its `ripr-check` action's `install-only` input, `ripr reports ci-packet`, `ripr pr-comments summary`), so its CI run fails until {generator} is published: hold off committing the workflow, or use it only to review the template. Once {generator} is published, {follow_up}"
                ),
                InitCi::Gitlab => format!(
                    "ripr: note: this build of ripr ({generator}) is a development version, so the generated pipeline installs ripr {pinned}, the latest published release, and runs `ripr review-comments` without `--check-output`, which that release may not accept (ripr 0.10.0 rejects it), so `review-comments` analyzes the diff again itself. Once {generator} is published, {follow_up}"
                ),
            };
            eprintln!("{note}");
        }
    }
    if options.dry_run {
        print_init_dry_run(&plan);
        return Ok(());
    }
    apply_init_plan(&plan, &options.root)
}

/// Warn when the planned `ripr.toml` sits where implicit `ripr check` will
/// not load it.
///
/// `init` keeps `--root` as given (default `.`). Implicit `check` calls
/// `resolve_project_root` from the current directory and rebinds to an
/// enclosing `[workspace]` (or other project root) when that path differs.
/// Config discovery then walks only ancestors of *that* resolved root, so a
/// file written in a workspace member is skipped with no other signal. This
/// warning reuses that resolver read-only; it does not retarget the write
/// (#7468 owns check/doctor/pilot config identity).
fn check_ignores_init_config_warning(root: &Path) -> Option<String> {
    let (resolved_root, reason) = super::check::resolve_project_root(root).ok()??;
    let current = std::fs::canonicalize(root).ok()?;
    if resolved_root == current {
        return None;
    }
    let shown_root = output::path::human_path(root);
    let shown_resolved = output::path::human_path(&resolved_root);
    let shown_config = output::path::human_path(&root.join(CONFIG_FILE_NAME));
    let quoted_root = crate::agent::loop_commands::shell_arg(&shown_root);
    let quoted_resolved = crate::agent::loop_commands::shell_arg(&shown_resolved);
    let resolved_as = match reason {
        super::check::ImplicitRootReason::Workspace => {
            format!("the workspace root `{shown_resolved}`")
        }
        super::check::ImplicitRootReason::Package => {
            format!("the nearest crate root `{shown_resolved}`")
        }
        super::check::ImplicitRootReason::PnpmWorkspace
        | super::check::ImplicitRootReason::PackageJsonWorkspaces
        | super::check::ImplicitRootReason::UvWorkspace => {
            format!("the workspace root `{shown_resolved}`")
        }
        super::check::ImplicitRootReason::GitTopLevel => {
            format!("the git top level `{shown_resolved}`")
        }
    };
    let resolved_config = resolved_root.join(CONFIG_FILE_NAME);
    let init_recovery = match path_is_occupied(&resolved_config) {
        Ok(true) => {
            let shown_resolved_config = output::path::human_path(&resolved_config);
            format!(
                "The file check will load is `{shown_resolved_config}`; review or edit that file (`ripr init --root {quoted_resolved} --force` resets customizations)."
            )
        }
        Ok(false) | Err(_) => format!(
            "Re-run `ripr init --root {quoted_resolved}` to write the file check will load."
        ),
    };
    // #20825: a subdirectory of a Cargo package analyzes nothing as a root,
    // so it is not offered as one.
    let narrow = if crate::analysis::rust_subdirectory_of_cargo_package(root).is_some() {
        String::new()
    } else {
        format!(
            " Or pass `ripr check --root {quoted_root}` to analyze this directory with this file."
        )
    };
    Some(format!(
        "ripr: warning: `ripr check` from `{shown_root}` resolves to {resolved_as} and will ignore `{shown_config}`. {init_recovery}{narrow}"
    ))
}

/// Warn before configuring ripr for a repository it cannot analyze: a Go or
/// Java repository got a workflow and "run `ripr check`" with no hint that
/// every change would be reported as not analyzed.
fn unanalyzed_root_warning(root: &Path) -> Option<String> {
    if crate::analysis::workspace_has_rust_source(root)
        || !crate::analysis::workspace_preview_language_files(root).is_empty()
    {
        return None;
    }
    let unanalyzed = crate::analysis::workspace_unanalyzed_source_languages(root);
    if unanalyzed.is_empty() {
        // A root with no manifest and no source at all (a brand-new
        // repository, or the parent of the real project) got `enabled =
        // ["rust"]` and "run `ripr check`" in silence, and `ripr doctor` then
        // failed on the missing Cargo.toml. The shared verdict `pilot` and
        // `status` use decides; a bare Cargo.toml stays quiet.
        return crate::analysis::root_has_no_inspectable_workspace(root).then(|| {
            format!(
                "ripr: warning: the root `{}` has no Cargo.toml and no source file ripr reads yet, so `ripr check` has nothing to analyze here. If the project lives in a subdirectory, run init there with `--root <dir>`. The generated configuration enables only the languages detected now; after adding source in another language, rerun init for this root with `--force`.",
                output::path::human_path(root)
            )
        });
    }
    let found = unanalyzed
        .iter()
        .map(|(language, count)| format!("{language} ({count} file(s))"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "ripr: warning: the root `{}` has {found} source and no Rust, TypeScript/JavaScript or Python source. ripr does not analyze these languages, so `ripr check` and this configuration will report their changes as not analyzed.",
        output::path::human_path(root)
    ))
}

/// Warn when the generated `ripr.toml` cannot carry a preview language the
/// project's markers indicate. `init` enables detected Python and TypeScript
/// itself, so the only remaining case is Python markers in a build without
/// `lang-python`: the pin to `["rust"]` is then deliberate, and the warning
/// names the missing feature instead of promising analysis the binary
/// cannot run.
fn detected_preview_language_warning(root: &Path, plan: &[InitTarget]) -> Option<String> {
    let writes_generated_config = plan.iter().any(|target| {
        target
            .path
            .file_name()
            .is_some_and(|name| name == CONFIG_FILE_NAME)
            && matches!(target.action, InitAction::Create | InitAction::Overwrite)
    });
    if !writes_generated_config
        || !crate::config::init_detects_python(root)
        || crate::domain::LanguageId::Python.is_available()
    {
        return None;
    }
    let shown = output::path::human_path(root);
    let enabled = crate::config::init_enabled_languages(root)
        .iter()
        .map(|language| format!("\"{}\"", language.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "ripr: warning: the root `{shown}` looks like a Python project, but this ripr build has no `lang-python` Cargo feature, so the generated ripr.toml sets `languages.enabled = [{enabled}]` and Python preview analysis stays off. Use a Python-enabled ripr build to analyze it."
    ))
}

/// Warn before configuring a directory that is not a Git work tree: the
/// generated workflow and Next steps assume branch-based analysis, which has
/// no branch to compare outside a repository. The verdict is doctor's
/// three-way work-tree probe: only an established outside is named as one.
/// A refused repository keeps its repair instead of being told it lies
/// outside a repository, and a probe that never answered says Git could
/// not confirm the state. Advisory either way: the configuration is
/// written regardless.
#[cfg(test)]
fn non_git_root_warning(root: &Path) -> Option<String> {
    non_git_root_warning_for_probe(root, output::doctor::work_tree_probe(root))
}

/// The refusal for `init` at a bare repository (#15297). The work-tree route
/// has one owner, bound to the repository and aware of an empty repository.
fn bare_root_refusal(root: &Path) -> String {
    format!(
        "ripr init: the root `{}` is a bare Git repository with no work tree, so there is no source to configure and nothing was written. {}, then run `ripr init --root <path>`.",
        output::path::human_path(root),
        crate::work_tree_route::bare_root_work_tree_route_or_plain(root)
    )
}

/// The warning dispatch, split from the probe call so every wording branch
/// pins without arranging a refused Git or a missing binary.
fn non_git_root_warning_for_probe(
    root: &Path,
    probe: Option<output::doctor::WorkTreeProbe>,
) -> Option<String> {
    use output::doctor::WorkTreeProbe;
    let shown = output::path::human_path(root);
    match probe {
        Some(WorkTreeProbe::Inside) => None,
        Some(WorkTreeProbe::Outside) => Some(format!(
            "ripr: warning: the root `{shown}` is not inside a Git work tree. The generated configuration analyzes branches against their default branch, so `ripr check` has no branch to compare until this directory is inside a repository."
        )),
        Some(WorkTreeProbe::Bare) => Some(bare_root_refusal(root)),
        Some(WorkTreeProbe::GitMissing) => Some(format!(
            "ripr: warning: Git was not found on PATH, so ripr cannot confirm the root `{shown}` is inside a work tree. Install Git: the generated configuration analyzes branches against their default branch, which `ripr check` reads through Git."
        )),
        Some(WorkTreeProbe::Refused(repair)) => Some(format!(
            "ripr: warning: Git could not confirm the root `{shown}` is inside a work tree ({repair}). The generated configuration analyzes branches against their default branch, so confirm the directory is inside a repository or `ripr check` has no branch to compare."
        )),
        None => Some(format!(
            "ripr: warning: Git could not confirm the root `{shown}` is inside a work tree (the probe did not answer; Git may be unavailable or the spawn timed out). The generated configuration analyzes branches against their default branch, so confirm the directory is inside a repository or `ripr check` has no branch to compare."
        )),
    }
}

/// What `ripr init` would do to one file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InitAction {
    /// The path does not exist; it would be created.
    Create,
    /// The path exists and `--force` was given; it would be replaced.
    Overwrite,
    /// The path exists and is the user's own file; only ripr's entry is added
    /// or replaced and the rest of its content is kept.
    Update,
    /// The config exists and `--ci` has work to do, so the config is left as
    /// the user wrote it, with or without `--force`.
    LeaveUnchanged,
}

impl InitAction {
    /// Fixed-width so a multi-target plan lines up in a terminal.
    fn label(self) -> &'static str {
        match self {
            Self::Create => "create        ",
            Self::Overwrite => "overwrite     ",
            Self::Update => "update        ",
            Self::LeaveUnchanged => "leave existing",
        }
    }
}

/// One file in the resolved plan, with the body that would be written.
pub(super) struct InitTarget {
    pub(super) path: PathBuf,
    pub(super) action: InitAction,
    pub(super) body: String,
}

/// The CI file only runs from the repository root: GitHub reads workflows from
/// `<toplevel>/.github/workflows` and GitLab reads `<toplevel>/.gitlab-ci.yml`,
/// and the generated commands analyze `--root .` from the checkout root with
/// repo-root `target/ripr` paths. A `--root` below the Git top level would
/// plan a file that never runs (or, moved, analyzes the wrong directory), so
/// refuse instead of writing it. A root outside Git has no top level to
/// compare and keeps its advisory warning.
fn ci_subdirectory_root_refusal(root: &Path, ci: &InitCi) -> Result<(), String> {
    let Ok(canonical) = std::fs::canonicalize(root) else {
        return Ok(());
    };
    let Some(toplevel) =
        crate::git::discovered_work_tree_toplevel(&canonical, std::time::Duration::from_secs(5))
    else {
        return Ok(());
    };
    if toplevel == canonical {
        return Ok(());
    }
    let provider = ci.as_str();
    let (reads, file) = match ci {
        InitCi::Github => ("GitHub Actions", ".github/workflows/ripr.yml"),
        InitCi::Gitlab => ("GitLab CI", ".gitlab-ci.yml"),
    };
    let shown_root = output::path::human_path(root);
    let shown_top = output::path::human_path(&toplevel);
    let top_arg = crate::agent::loop_commands::shell_arg(&shown_top);
    Err(format!(
        "init --ci {provider} cannot use the root `{shown_root}`: it is inside the repository at `{shown_top}`, {reads} reads `{file}` only from the repository root, and the generated workflow analyzes the checkout root, not a subdirectory. Run `ripr init --ci {provider} --root {top_arg}` at the repository root (or drop --ci to write only `ripr.toml` here)"
    ))
}

/// Resolve what the run would do, or fail with the reason it cannot run.
///
/// This is the single authority for `ripr init` preconditions: both
/// `--dry-run` and the real run go through it, so the two always agree on
/// whether the run is possible and on which files it touches.
fn init_plan(options: &InitOptions) -> Result<Vec<InitTarget>, String> {
    if !options.root.is_dir() {
        return Err(format!(
            "init root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            options.root.display()
        ));
    }
    if let Some(ci) = options.ci.as_ref() {
        ci_subdirectory_root_refusal(&options.root, ci)?;
    }
    let config_path = options.root.join(CONFIG_FILE_NAME);
    let workflow_path = options
        .ci
        .as_ref()
        .map(|ci| init_ci_workflow_path(&options.root, ci));

    // #2576 review: the plan must reject a parent the real run cannot create,
    // not just a target that already exists. If `<root>/.github` is a regular
    // file, nothing exists at `.github/workflows/ripr.yml`, so the target reads
    // as `create` while `create_dir_all` will fail — and because the config is
    // written first, the run would half-initialize the repo before failing.
    // Checking every target up front also means a doomed run writes nothing.
    let mcp_path = options.mcp.then(|| options.root.join(MCP_CONFIG_FILE_NAME));
    let cursor_mcp_path = (options.mcp && init_agents::wants_cursor(&options.agents))
        .then(|| options.root.join(init_agents::CURSOR_MCP_FILE));
    let codex_mcp_path = (options.mcp && init_agents::wants_codex(&options.agents))
        .then(|| options.root.join(super::init_codex_mcp::CODEX_MCP_FILE));
    let agent_paths: Vec<PathBuf> = options
        .agents
        .iter()
        .map(|agent| options.root.join(init_agents::instruction_file(*agent)))
        .collect();

    for path in std::iter::once(&config_path)
        .chain(workflow_path.as_ref())
        .chain(mcp_path.as_ref())
        .chain(cursor_mcp_path.as_ref())
        .chain(codex_mcp_path.as_ref())
        .chain(agent_paths.iter())
    {
        ensure_creatable_parent(path)?;
        ensure_parent_inside_root(&options.root, path)?;
    }

    // A directory squatting on a target can never be overwritten, so
    // "rerun --force" would only fail later with an atomic-write message.
    for path in std::iter::once(&config_path).chain(workflow_path.as_ref()) {
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
            return Err(format!(
                "{} is a directory, not a file; move or remove it, then rerun init",
                output::path::human_path(path)
            ));
        }
    }

    // `--ci` and `--mcp` add files; they keep an existing ripr.toml rather
    // than refusing because it is already there.
    let config_only = options.ci.is_none() && !options.mcp && options.agents.is_empty();
    if path_is_occupied(&config_path)? && !options.force && config_only {
        return Err(existing_target_error(&config_path, &options.root, None));
    }
    if let Some(path) = workflow_path.as_ref().filter(|_| !options.force)
        && path_is_occupied(path)?
    {
        return Err(existing_target_error(
            path,
            &options.root,
            options.ci.as_ref(),
        ));
    }

    // With `--ci`, `--force` only lets the workflow be replaced. Refreshing a
    // workflow after an upgrade (`ripr init --ci github --force`, which
    // `ripr doctor` recommends) must not reset a customized `ripr.toml`;
    // `ripr init --force` without `--ci` still resets the config.
    let config_action = if path_is_occupied(&config_path)? {
        if options.force && config_only {
            Some(InitAction::Overwrite)
        } else {
            Some(InitAction::LeaveUnchanged)
        }
    } else if agents_only(options) {
        // #17342: `--agents` alone wires up agent instructions; it does not
        // ask for repo policy, so a missing ripr.toml stays missing and
        // `ripr check` keeps its built-in defaults and language detection
        // (which the agent block below then describes).
        None
    } else {
        Some(InitAction::Create)
    };
    let mut targets = Vec::new();
    if let Some(action) = config_action {
        targets.push(InitTarget {
            path: config_path,
            action,
            body: generated_init_config_for_root(&options.root),
        });
    }
    if let (Some(path), Some(ci)) = (workflow_path, options.ci.as_ref()) {
        let action = if path_is_occupied(&path)? {
            InitAction::Overwrite
        } else {
            InitAction::Create
        };
        targets.push(InitTarget {
            path,
            action,
            body: generated_ci_workflow(ci),
        });
    }
    if let Some(path) = mcp_path {
        targets.push(plan_mcp_target(path, options.force)?);
    }
    // Cursor reads its own project MCP file; reuse the same merge so the
    // user's other servers are kept.
    if let Some(path) = cursor_mcp_path {
        targets.push(plan_mcp_target(path, options.force)?);
    }
    // Codex reads `.codex/config.toml` in a trusted project (#17573).
    if let Some(path) = codex_mcp_path {
        targets.push(super::init_codex_mcp::plan_codex_mcp_target(path)?);
    }
    // The instructions promise analysis only for languages `ripr check` will
    // run: the config this run writes, else the one it keeps, else the
    // no-config resolution. A config that cannot be read enables nothing
    // here (fail closed: no preview promise).
    let written_config = targets.iter().find(|target| {
        target
            .path
            .file_name()
            .is_some_and(|name| name == CONFIG_FILE_NAME)
            && matches!(target.action, InitAction::Create | InitAction::Overwrite)
    });
    let enabled_languages = match written_config {
        Some(config) => crate::config::parse_config_diagnostic(&config.body)
            .map(|config| config.languages().enabled().to_vec())
            .unwrap_or_default(),
        None => crate::config::load_for_root(&options.root)
            .map(|config| config.languages().enabled().to_vec())
            .unwrap_or_default(),
    };
    let agent_languages = init_agents::AgentLanguages::detect(&options.root, &enabled_languages);
    for (agent, path) in options.agents.iter().zip(agent_paths) {
        targets.push(init_agents::plan_agent_target(
            *agent,
            path,
            options.force,
            agent_languages,
        )?);
    }
    Ok(targets)
}

/// `--agents` with no `--ci` or `--mcp`: the run only adds agent
/// instructions, so it does not create a missing `ripr.toml` (#17342).
fn agents_only(options: &InitOptions) -> bool {
    !options.agents.is_empty() && options.ci.is_none() && !options.mcp
}

/// Project-scoped MCP client config that Claude Code reads from the repository
/// root. Codex reads its own `.codex/config.toml`, written only with
/// `--agents codex` (see `init_codex_mcp`).
const MCP_CONFIG_FILE_NAME: &str = ".mcp.json";
const MCP_SERVER_NAME: &str = "ripr";

fn ripr_mcp_server_entry() -> serde_json::Value {
    // #13050: `tools/list` rides every session start and about two thirds of it
    // was `outputSchema` documents a coding agent never reads. Slim is the
    // server default since #13803; the explicit value keeps an older ripr
    // binary slim too (docs/interop/mcp.md). Results still carry
    // `structuredContent`; set the value to `full` to get the schemas back.
    serde_json::json!({
        "command": "ripr",
        "args": ["mcp", "--stdio"],
        "env": { "RIPR_MCP_TOOLS_LIST": "slim" }
    })
}

/// Plan the `.mcp.json` write: create it, add the `ripr` server beside the
/// user's other servers, or leave an existing `ripr` entry alone unless
/// `--force`. A file that is not a JSON object with an object `mcpServers`
/// fails closed rather than being rewritten.
fn plan_mcp_target(path: PathBuf, force: bool) -> Result<InitTarget, String> {
    let shown = output::path::human_path(&path);
    let render = |document: &serde_json::Value| {
        let mut body = serde_json::to_string_pretty(document).map_err(|err| {
            format!(
                "render {shown} failed: {err}; report this as a ripr bug with the command you ran"
            )
        })?;
        body.push('\n');
        Ok::<String, String>(body)
    };
    if !path_is_occupied(&path)? {
        let document = serde_json::json!({
            "mcpServers": { MCP_SERVER_NAME: ripr_mcp_server_entry() }
        });
        return Ok(InitTarget {
            path,
            action: InitAction::Create,
            body: render(&document)?,
        });
    }
    // The atomic write replaces the directory entry, so a symlinked file
    // (a shared or dotfiles-managed config) would be swapped for a plain
    // copy and the real target never updated.
    if std::fs::symlink_metadata(&path)
        .map_err(|err| {
            format!("cannot inspect {shown}: {err}; check permissions on that path, then rerun")
        })?
        .file_type()
        .is_symlink()
    {
        return Err(format!(
            "existing {shown} is a symlink; add the `ripr` server to its target by hand, nothing was written"
        ));
    }
    // A FIFO (or other special file) passes the symlink check and would block
    // `open` forever (#19017); refuse it by name like the agent files do.
    if !path.is_file() {
        return Err(format!(
            "existing {shown} is not a regular file; remove it or pass another --root, nothing was written"
        ));
    }
    let text = std::fs::read_to_string(&path).map_err(|err| {
        format!("cannot read existing {shown}: {err}; check you can read that file, then rerun")
    })?;
    let mut document: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
        format!(
            "existing {shown} is not valid JSON ({err}); fix it or remove it, nothing was written"
        )
    })?;
    let servers = document
        .as_object_mut()
        .ok_or_else(|| format!("existing {shown} is not a JSON object; nothing was written; fix the file so it is a JSON object, or move it aside, then rerun"))?
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| {
            format!(
                "existing {shown} has a `mcpServers` that is not an object; nothing was written; fix that key so it is an object, then rerun"
            )
        })?;
    if servers.contains_key(MCP_SERVER_NAME) && !force {
        return Ok(InitTarget {
            path,
            action: InitAction::LeaveUnchanged,
            body: text,
        });
    }
    servers.insert(MCP_SERVER_NAME.to_string(), ripr_mcp_server_entry());
    Ok(InitTarget {
        path,
        action: InitAction::Update,
        body: render(&document)?,
    })
}

/// Refusal retries must target the same directory as the refused plan, even
/// when pasted elsewhere. Share successful init's lossless root authority.
fn existing_target_error(path: &Path, root: &Path, ci: Option<&InitCi>) -> String {
    let path_display = output::path::human_path(path);
    let root_display = match init_command_root(root) {
        Ok(root) => root,
        Err(error) => {
            return format!("{path_display} already exists; recovery commands omitted: {error}.");
        }
    };
    let root_arg = crate::agent::loop_commands::shell_arg(&root_display);
    let provider = ci.map(InitCi::as_str).unwrap_or("github");
    let workflow = format!("ripr init --ci {provider} --force --root {root_arg}");
    let overwrite = format!("ripr init --force --root {root_arg}");
    let preview = format!("ripr init --force --dry-run --root {root_arg}");
    let job_preview = format!("ripr init --ci {provider} --force --dry-run --root {root_arg}");
    let (mut message, commands) = if ci == Some(&InitCi::Gitlab)
        && !super::init_workflow::is_generated_gitlab_ci(path)
    {
        // GitLab reads one pipeline file, so this one holds the repository's
        // own jobs. Name the route that keeps them first (#20386).
        (
            format!(
                "{path_display} already exists and ripr did not generate it; nothing was written. To keep it, print the ripr job with `{job_preview}` (it writes nothing), save the lines after its `.gitlab-ci.yml` heading, without the closing `Rerun without --dry-run` line, as `.gitlab/ripr.yml`, and add `- local: .gitlab/ripr.yml` to the `include:` list of your pipeline. If your pipeline sets `stages:` without `test`, give the job one of your stages. `{workflow}` replaces the whole file, including your jobs"
            ),
            vec![&job_preview, &workflow],
        )
    } else if ci.is_some() {
        (
            format!("{path_display} already exists; rerun `{workflow}` to overwrite it"),
            vec![&workflow],
        )
    } else {
        (
            format!(
                "{path_display} already exists; rerun `{overwrite}` to overwrite it (resets customizations). Preview with `{preview}`; `{workflow}` refreshes the workflow and keeps the config"
            ),
            vec![&overwrite, &preview, &workflow],
        )
    };
    for command in commands {
        if let Some(powershell) = output::markdown::powershell_text_variant(command) {
            message.push_str(&format!("\n(PowerShell) {powershell}"));
        }
    }
    message
}

/// Preserve lossless aliases and filesystem traversal; only resolve the
/// physical path if the supplied absolute spelling cannot be represented.
fn init_command_root(root: &Path) -> Result<String, String> {
    output::path::absolute_command_root_display(root)
        .or_else(|error| {
            let resolved = root.canonicalize().map_err(|resolve_error| {
                format!("{error}; cannot resolve selected root: {resolve_error}")
            })?;
            output::path::command_root_display(root, &resolved)
        })
        .map(|display| without_current_dir_suffix(&display))
}

/// Joining the selected root `.` onto the working directory leaves a trailing
/// `/.` ("/work/demo/."). It names the same directory as "/work/demo", so every
/// root init prints in a command or a note drops it (#9244). A bare filesystem
/// root ("/") and a bare drive root keep their spelling: stripping would
/// leave an empty or drive-relative argument.
fn without_current_dir_suffix(display: &str) -> String {
    match display.strip_suffix("/.") {
        Some(rest) if !rest.is_empty() && !rest.ends_with(':') => rest.to_string(),
        _ => display.to_string(),
    }
}

/// Init and doctor prescribe the same workflow write. Bind it to the selected
/// root just like init's successful follow-ups and existing-file retries.
pub(super) fn workflow_refresh_guidance(root: &Path, ci: InitCi) -> String {
    let root_display = match init_command_root(root) {
        Ok(root) => root,
        Err(error) => return format!("refresh command omitted: {error}."),
    };
    let root_arg = if root_display.chars().any(|ch| matches!(ch, '\n' | '\t')) {
        // Doctor sanitizes raw LF/TAB. Encode the complete directory spelling
        // as one argument; `/.` prevents POSIX command substitution from
        // stripping trailing newlines while selecting the same directory.
        // Keep this directory-only projection with init's root authority:
        // appending `/.` would be incorrect for an arbitrary file argument.
        let octal: String = root_display
            .bytes()
            .chain(b"/.".iter().copied())
            .map(|byte| format!("\\{byte:03o}"))
            .collect();
        format!("\"$(printf '{octal}')\"")
    } else {
        crate::agent::loop_commands::shell_arg(&root_display)
    };
    let command = format!("ripr init --ci {} --force --root {root_arg}", ci.as_str());
    let mut guidance = format!("refresh with `{command}` and review the diff before committing.");
    if let Some(powershell) = output::markdown::powershell_text_variant(&command) {
        // Doctor escapes control characters in advisory evidence. Keep both
        // copyable spellings inline rather than inserting a rendered escape.
        guidance.push_str(&format!(" (PowerShell) `{powershell}`"));
    }
    guidance
}

fn ci_next_guidance(
    ci: InitCi,
    path: &str,
    generator_version: &str,
    development_pin_fallback: bool,
) -> String {
    // A development GitHub workflow cannot run against its fallback release
    // pin; match the stderr warning instead of telling the user to commit it.
    match ci {
        InitCi::Github if development_pin_fallback => format!(
            "CI next: review `{path}` (advisory by default; blocking gates are opt-in via the RIPR_GATE_MODE repository variable), but hold off committing the generated files until ripr {generator_version} is published and the workflow is refreshed; then open or update a pull request and read the workflow's job summary."
        ),
        InitCi::Github => format!(
            "CI next: review `{path}` (advisory by default; blocking gates are opt-in via the RIPR_GATE_MODE repository variable), commit the generated files, then open or update a pull request and read the workflow's job summary."
        ),
        InitCi::Gitlab => format!(
            "CI next: review `{path}` (advisory: `allow_failure: true`), commit the generated files, then open or update a merge request and download the `target/ripr/**` job artifacts."
        ),
    }
}

/// Is anything at all sitting at `path`?
///
/// This deliberately does not use `Path::exists()`, which follows symlinks and
/// so reports `false` for a dangling symlink. The write path opens with
/// `create_new`, which fails when *any* entry occupies the path — including a
/// dangling symlink — so planning has to ask the same question the write asks.
/// `symlink_metadata` also surfaces permission errors instead of silently
/// reading as "absent, will create".
pub(super) fn path_is_occupied(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!(
            "cannot inspect {}: {err}; check permissions on that path, then rerun",
            path.display()
        )),
    }
}

/// Fail when a target's parent directory cannot be created.
///
/// `create_dir_all` fails if an existing ancestor is not a directory, so the
/// nearest existing ancestor decides whether the write is possible at all.
/// Ancestors are followed through symlinks, matching what `create_dir_all`
/// itself does.
fn ensure_creatable_parent(path: &Path) -> Result<(), String> {
    let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        return Ok(());
    };
    for ancestor in parent.ancestors() {
        match std::fs::metadata(ancestor) {
            Ok(metadata) if metadata.is_dir() => return Ok(()),
            Ok(_) => {
                return Err(format!(
                    "cannot write {}: {} exists and is not a directory; move or remove it, then rerun",
                    path.display(),
                    ancestor.display()
                ));
            }
            // `NotFound` means this level would simply be created. `NotADirectory`
            // means a *shallower* ancestor is the real culprit, so keep walking
            // up until the offending entry itself is found and can be named.
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(err) => {
                return Err(format!(
                    "cannot write {}: inspecting {} failed: {err}",
                    path.display(),
                    ancestor.display()
                ));
            }
        }
    }
    Ok(())
}

/// Refuse a target whose existing parent directory resolves outside `root`.
/// The workflow and agent configuration directories are repository content: a
/// link checked in there would make init write a workflow, or merge a server entry into an
/// agent configuration, somewhere else. The target itself is not judged, since
/// the write replaces a link at that name instead of following it.
fn ensure_parent_inside_root(root: &Path, path: &Path) -> Result<(), String> {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && parent != root => {
            crate::atomic_file::ensure_path_within_root(root, parent, "ripr init output")
        }
        _ => Ok(()),
    }
}

fn apply_init_plan(plan: &[InitTarget], root: &Path) -> Result<(), String> {
    let mut wrote_any = false;
    for target in plan {
        match target.action {
            InitAction::LeaveUnchanged => {
                println!(
                    "Left existing {} unchanged",
                    output::path::human_path(&target.path)
                );
            }
            InitAction::Create => {
                write_init_target(target)?;
                wrote_any = true;
            }
            InitAction::Update => {
                write_init_target(target)?;
                println!(
                    "Updated existing {} (your other content is kept)",
                    output::path::human_path(&target.path)
                );
                wrote_any = true;
            }
            InitAction::Overwrite => {
                write_init_target(target)?;
                println!(
                    "Overwrote existing {}",
                    output::path::human_path(&target.path)
                );
                wrote_any = true;
            }
        }
    }
    if wrote_any {
        // #7830: a UTF-8 argument can select a non-UTF-8 cwd. Never render
        // a lossy root as an executable command for a different repository.
        let root_display = match init_command_root(root) {
            Ok(root) => root,
            Err(error) => {
                println!();
                println!("Init completed; follow-up commands omitted: {error}.");
                return Ok(());
            }
        };
        // Init in the current directory needs no `--root`; otherwise name the
        // directory without the `/.` that joining onto the cwd leaves behind.
        let in_cwd = match (root.canonicalize(), std::env::current_dir()) {
            (Ok(selected), Ok(cwd)) => {
                cwd.canonicalize().is_ok_and(|cwd| cwd == selected)
                    // An implicit `ripr check` widens from a workspace member
                    // to its workspace root and would skip the config just
                    // written here, so keep `--root` unless it resolves to cwd.
                    && match super::check::resolve_project_root(Path::new(".")) {
                        Ok(Some((resolved, _))) => resolved == selected,
                        Ok(None) => true,
                        Err(_) => false,
                    }
            }
            _ => false,
        };
        let root_flag = if in_cwd {
            String::new()
        } else {
            format!(
                " --root {}",
                crate::agent::loop_commands::shell_arg(&root_display)
            )
        };
        // #20825: `ripr.toml` stays where it was asked for, but the analysis
        // commands name the root that analyzes this Cargo package.
        let enclosing = crate::analysis::rust_subdirectory_of_cargo_package(root)
            .and_then(|found| Some((init_command_root(&found.analysis_root).ok()?, found.noun())));
        let analysis_flag = enclosing.as_ref().map_or_else(
            || root_flag.clone(),
            |(analysis_root, _)| {
                format!(
                    " --root {}",
                    crate::agent::loop_commands::shell_arg(analysis_root)
                )
            },
        );
        let doctor = format!("ripr doctor{analysis_flag}");
        let check = format!("ripr check{analysis_flag}");
        let work_tree = output::doctor::work_tree_probe(root);
        let inside_git = matches!(work_tree, Some(output::doctor::WorkTreeProbe::Inside));
        let project_mcp_planned = plan.iter().any(|target| {
            target
                .path
                .file_name()
                .is_some_and(|name| name == MCP_CONFIG_FILE_NAME)
        });
        if project_mcp_planned {
            println!();
            // Offer the Cursor route only when this run does not already
            // plan `.cursor/mcp.json` (for example `--agents all`).
            let cursor_planned = plan
                .iter()
                .any(|target| target.path.ends_with(".cursor/mcp.json"));
            let cursor_hint = if cursor_planned {
                ""
            } else {
                " For Cursor add `--agents cursor --mcp`, which also writes `.cursor/mcp.json`."
            };
            let codex_planned = plan
                .iter()
                .any(|target| target.path.ends_with(super::init_codex_mcp::CODEX_MCP_FILE));
            let codex_hint = if codex_planned {
                " Codex reads `.codex/config.toml` once you trust the project in Codex.".to_string()
            } else {
                format!(
                    " For Codex add `--agents codex --mcp`, which also writes `.codex/config.toml`, or run `codex mcp add {MCP_SERVER_NAME} -- ripr mcp --stdio` for every project."
                )
            };
            println!(
                "Claude Code reads `{MCP_CONFIG_FILE_NAME}` and asks you to approve the project server before its tools appear.{codex_hint}{cursor_hint}"
            );
        }
        if plan.iter().any(|target| {
            init_agents::is_instruction_file(&target.path)
                && target.action != InitAction::LeaveUnchanged
        }) {
            println!();
            println!("Commit the agent instruction file(s) so every session sees them.");
            if !project_mcp_planned {
                let claude_mcp = format!("ripr init --mcp{root_flag}");
                let cursor_mcp = format!("ripr init --agents cursor --mcp{root_flag}");
                let codex_mcp = format!("ripr init --agents codex --mcp{root_flag}");
                println!(
                    "MCP is optional. For Claude Code run `{claude_mcp}`; for Codex run `{codex_mcp}`, or `codex mcp add {MCP_SERVER_NAME} -- ripr mcp --stdio` for every project; for Cursor run `{cursor_mcp}`."
                );
                for command in [&claude_mcp, &codex_mcp, &cursor_mcp] {
                    if let Some(powershell) = output::markdown::powershell_text_variant(command) {
                        println!("(PowerShell) {powershell}");
                    }
                }
            }
        }
        if let Some((workflow, ci)) = plan.iter().find_map(|target| {
            [InitCi::Github, InitCi::Gitlab]
                .into_iter()
                .find(|ci| target.path == init_ci_workflow_path(root, ci))
                .map(|ci| (target, ci))
        }) {
            println!();
            let path = output::path::human_path(&workflow.path);
            let generator = env!("CARGO_PKG_VERSION");
            let development_pin_fallback = workflow_install_version(generator) != generator;
            println!(
                "{}",
                ci_next_guidance(ci, &path, generator, development_pin_fallback)
            );
        }
        println!();
        let next = if inside_git {
            // Only an established unborn HEAD changes the advice; an
            // unanswered or damaged-ref probe keeps the ordinary route and
            // leaves the diagnosis to `ripr doctor`.
            match crate::analysis::probe_head_ref_state(
                root,
                Some(output::doctor::DOCTOR_TOOL_TIMEOUT),
            ) {
                crate::analysis::HeadRefState::Unborn => InitNextStep::NoCommits,
                // `check` and `doctor` share one default-base search, so a
                // repository whose default branch is neither `main` nor
                // `master` (and has no `origin/HEAD`) is told here, not
                // promised a comparison `check` will refuse.
                crate::analysis::HeadRefState::Resolved
                    if crate::analysis::default_base_unresolved_message(
                        root,
                        Some(output::doctor::DOCTOR_TOOL_TIMEOUT),
                    )
                    .is_some() =>
                {
                    InitNextStep::NoDefaultBase
                }
                _ => InitNextStep::Ready,
            }
        } else if matches!(work_tree, Some(output::doctor::WorkTreeProbe::GitMissing)) {
            InitNextStep::GitMissing
        } else {
            InitNextStep::NoGit
        };
        if let Some((analysis_root, noun)) = &enclosing {
            println!(
                "Note: this is a subdirectory of a {noun}; the analysis root is `{analysis_root}`, and `ripr check` there does not load a ripr.toml from this subdirectory."
            );
        }
        println!("{}", init_next_step_line(next, &doctor, &check));
        // #16959: the unborn-HEAD runnable check is the first-commit `--worktree`
        // form the Next line names; a bare `ripr check` refuses there.
        let first_commit_check = init_first_commit_check(&check);
        let commands: &[&String] = match next {
            InitNextStep::Ready => &[&doctor, &check],
            InitNextStep::NoCommits => &[&doctor, &first_commit_check],
            InitNextStep::NoGit | InitNextStep::NoDefaultBase | InitNextStep::GitMissing => {
                &[&doctor]
            }
        };
        for command in commands.iter().copied() {
            if let Some(powershell) = output::markdown::powershell_text_variant(command) {
                println!("(PowerShell) {powershell}");
            }
        }
    }
    Ok(())
}

/// What `init` can truthfully recommend after writing files. `ripr check`
/// only runs once the root is inside a repository that has a commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InitNextStep {
    /// Inside a work tree whose `HEAD` resolves (or could not be diagnosed).
    Ready,
    /// Inside a work tree with an unborn `HEAD`: the state right after
    /// `git init`, where `ripr check` has no base and exits 2.
    NoCommits,
    /// Inside a work tree whose `HEAD` resolves but where a bare `ripr check`
    /// finds no default base (default branch not `main`/`master`, no
    /// `origin/HEAD`; a shallow CI checkout): it exits 2 until one is named.
    NoDefaultBase,
    /// Not established as inside a work tree.
    NoGit,
    /// `git` is not on `PATH`, so `git init` cannot run either (#15297).
    GitMissing,
}

/// The first-commit `--worktree` check for an unborn `HEAD` (#16959), bound to the
/// root `check` (`ripr check` or `ripr check --root <quoted root>`) carries.
fn init_first_commit_check(check: &str) -> String {
    let root = check.strip_prefix("ripr check --root ").unwrap_or(".");
    crate::domain::unborn_first_commit_check_command(root)
}

/// The closing `Next:` line. Split from the probes so every state's wording
/// pins without arranging a repository.
fn init_next_step_line(next: InitNextStep, doctor: &str, check: &str) -> String {
    // `git init` acts on the caller's directory, so a configured `--root`
    // binds it too (#15297). `check` carries the already shell-quoted root.
    let git_init = check.strip_prefix("ripr check --root ").map_or_else(
        || "git init".to_string(),
        |root| format!("git -C {root} init"),
    );
    match next {
        InitNextStep::Ready => format!(
            "Next: run `{doctor}` to verify your setup, then `{check}` to analyze your branch against its default branch."
        ),
        InitNextStep::NoCommits => {
            // #16959: the one first-commit route doctor, check and pilot print,
            // bound to the same root `check` carries.
            let route = crate::domain::unborn_first_commit_route(&init_first_commit_check(check));
            format!(
                "Next: run `{doctor}` to verify your setup. This repository has no commits yet, so `ripr check` has no base to compare: {route}."
            )
        }
        InitNextStep::NoDefaultBase => format!(
            "Next: run `{doctor}` to verify your setup. `ripr check` cannot find a default branch to compare against here (no origin/HEAD, origin/main, origin/master, main or master): run `git remote set-head origin --auto` if `origin` has a default branch (offline: `git remote set-head origin <branch>`), or run `{check} --base <ref>`."
        ),
        InitNextStep::NoGit => format!(
            "Next: run `{doctor}` to verify your setup. `ripr check` needs a Git repository, so run `{git_init}` or choose a root inside one first."
        ),
        InitNextStep::GitMissing => format!(
            "Next: run `{doctor}` to verify your setup. Git was not found on PATH, so `ripr check` cannot run: install Git (then `{git_init}` if the root is not a repository), or analyze a saved patch with `{check} --diff PATH`."
        ),
    }
}

fn write_init_target(target: &InitTarget) -> Result<(), String> {
    if let Some(parent) = target
        .path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|err| {
            format!(
                "create {} failed: {err}; check you can create directories there, then rerun",
                parent.display()
            )
        })?;
    }
    if matches!(target.action, InitAction::Overwrite | InitAction::Update) {
        // --force replaces the config atomically (#4883): the old file stays
        // until a complete, fsynced temporary file is renamed over it, so a
        // failed write (a full disk, a size limit) never leaves the user
        // without their config. The rename replaces the directory entry
        // itself, so a pre-placed symlink is not followed (#2101).
        return crate::atomic_file::write(&target.path, target.body.as_bytes(), "ripr init");
    }
    // A new file is staged and fsynced beside the destination, then
    // hard-linked into place (#4883). The link fails if anything, including
    // a planted or dangling symlink, appeared at the path after planning
    // (#1948, #2101), and a failed write never leaves a partial config at the
    // destination for a rerun to refuse.
    use crate::atomic_file::CreateNewError;
    match crate::atomic_file::create_new(&target.path, target.body.as_bytes()) {
        Ok(()) => {}
        // A filesystem without hard links: write the destination directly.
        Err(CreateNewError::Link(err)) if err.kind() != std::io::ErrorKind::AlreadyExists => {
            write_new_file_in_place(&target.path, target.body.as_bytes())?;
        }
        Err(CreateNewError::Staging(err) | CreateNewError::Link(err)) => {
            return Err(format!(
                "write {} failed: {err}; check you can write there, then rerun",
                target.path.display()
            ));
        }
    }
    println!("Wrote {}", output::path::human_path(&target.path));
    Ok(())
}

/// Direct `create_new` write, for filesystems where the staged hard link is
/// unavailable. Writing through the `create_new` handle avoids a swap window
/// where a planted symlink is followed (#2101 review, CWE-367).
fn write_new_file_in_place(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|err| {
            format!(
                "write {} failed: {err}; check you can write there, then rerun",
                path.display()
            )
        })?;
    if let Err(err) = file.write_all(body).and_then(|()| file.sync_all()) {
        // Remove the file this call created rather than leave a truncated
        // config (#4883). Unlike the staged path, this unlinks by name.
        drop(file);
        return Err(match std::fs::remove_file(path) {
            Ok(()) => format!(
                "write {} failed: {err}; check you can write there, then rerun",
                path.display()
            ),
            Err(cleanup) => format!(
                "write {} failed: {err}; removing the partial file also failed: {cleanup}",
                path.display()
            ),
        });
    }
    Ok(())
}

pub(super) fn parse_init_options(args: &[String]) -> Result<InitOptions, String> {
    let mut options = InitOptions {
        root: PathBuf::from("."),
        dry_run: false,
        force: false,
        ci: None,
        mcp: false,
        agents: Vec::new(),
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &options.root,
                    root_explicit,
                    init_flag_value(args, i, "--root")?,
                    "init",
                )?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--ci" => {
                i += 1;
                let provider = init_flag_value(args, i, "--ci")?;
                if options.ci.is_some() {
                    // `init` generates one CI provider per run, so a repeat
                    // would silently drop the first (#15259).
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        "--ci",
                        "init --ci takes one provider per run; pass --ci github or --ci gitlab, then rerun init for the other",
                    ));
                }
                options.ci = Some(parse_init_ci(provider)?);
            }
            "--mcp" => options.mcp = true,
            "--agents" => {
                i += 1;
                init_agents::parse_agents(
                    init_flag_value(args, i, "--agents")?,
                    &mut options.agents,
                )?;
            }
            "--dry-run" => options.dry_run = true,
            "--force" => options.force = true,
            other => return Err(unknown_argument("init", other)),
        }
        i += 1;
    }
    Ok(options)
}

/// A following flag is a missing value, not an unknown provider/target
/// (`init --ci --root X`).
fn init_flag_value<'a>(args: &'a [String], idx: usize, flag: &str) -> Result<&'a str, String> {
    match args.get(idx) {
        Some(value) if !value.starts_with("--") => Ok(value.as_str()),
        _ => Err(crate::cli::parse::missing_value(flag)),
    }
}

fn parse_init_ci(value: &str) -> Result<InitCi, String> {
    match value {
        "github" => Ok(InitCi::Github),
        "gitlab" => Ok(InitCi::Gitlab),
        _ => Err(unknown_value(
            "init --ci provider",
            value,
            &["github", "gitlab"],
        )),
    }
}

/// Render the resolved plan, then the body of each file that would be written.
///
/// The plan block goes first so the reader learns which paths are involved and
/// what would happen to each before scrolling through a multi-hundred-line
/// generated workflow. Previously this printed bodies only, so `--dry-run`
/// never named its targets or said that nothing had been written.
fn print_init_dry_run(plan: &[InitTarget]) {
    print!("{}", render_init_dry_run(plan, cfg!(windows)));
}

/// The dry-run text, pure over the host separator rule so the Windows
/// rendering is testable anywhere (#4378): a forward-slash `--root` argv
/// prefix and the joined `\ripr.toml` suffix render as one slash path.
fn render_init_dry_run(plan: &[InitTarget], windows: bool) -> String {
    let path = |target: &InitTarget| {
        output::path::human_path_text(&target.path.to_string_lossy(), windows)
    };
    let mut text = String::from("ripr init plan (dry run — nothing was written)\n");
    for target in plan {
        text.push_str(&format!("  {} {}\n", target.action.label(), path(target)));
    }
    for target in plan {
        if target.action == InitAction::LeaveUnchanged {
            continue;
        }
        text.push_str(&format!("\n# {}\n", path(target)));
        text.push_str(&target.body);
    }
    text.push_str("\nRerun without --dry-run to apply.\n");
    text
}

fn init_ci_workflow_path(root: &Path, ci: &InitCi) -> PathBuf {
    match ci {
        InitCi::Github => root.join(".github/workflows/ripr.yml"),
        InitCi::Gitlab => root.join(".gitlab-ci.yml"),
    }
}

#[cfg(test)]
#[path = "init_tests.rs"]
mod tests;
