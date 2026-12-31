use std::path::{Component, Path, PathBuf};

/// How a builder renders its shell-redirect target from `(root, out_path)`.
type RedirectTarget = fn(&str, &str) -> String;

pub(crate) const AGENT_LOOP_COMMAND_TEMPLATE_VERSION: &str = "0.1";

pub(crate) const WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT: &str =
    "target/ripr/workflow/before.repo-exposure.json";
pub(crate) const WORKFLOW_AFTER_SNAPSHOT_ARTIFACT: &str =
    "target/ripr/workflow/after.repo-exposure.json";
pub(crate) const WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT: &str =
    "target/ripr/workflow/analysis-outcome.json";
pub(crate) const WORKFLOW_MANIFEST_ARTIFACT: &str = "target/ripr/workflow/workflow.json";
pub(crate) const WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT: &str = "target/ripr/workflow/commands.md";
pub(crate) const WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT: &str =
    "target/ripr/workflow/agent-seam-packets.json";
pub(crate) const WORKFLOW_AGENT_PACKET_ARTIFACT: &str = "target/ripr/workflow/agent-packet.json";
pub(crate) const WORKFLOW_AGENT_BRIEF_ARTIFACT: &str = "target/ripr/workflow/agent-brief.json";
pub(crate) const WORKFLOW_AGENT_VERIFY_ARTIFACT: &str = "target/ripr/workflow/agent-verify.json";
pub(crate) const WORKFLOW_AGENT_RECEIPT_ARTIFACT: &str = "target/ripr/reports/agent-receipt.json";

pub(crate) const PILOT_BEFORE_SNAPSHOT_ARTIFACT: &str = "target/ripr/pilot/repo-exposure.json";
pub(crate) const PILOT_AFTER_SNAPSHOT_ARTIFACT: &str = "target/ripr/pilot/after.repo-exposure.json";
pub(crate) const EDITOR_AGENT_PACKET_ARTIFACT: &str = "target/ripr/agent/agent-packet.json";
pub(crate) const EDITOR_AGENT_BRIEF_ARTIFACT: &str = "target/ripr/agent/agent-brief.json";
pub(crate) const EDITOR_AGENT_VERIFY_ARTIFACT: &str = "target/ripr/agent/agent-verify.json";
pub(crate) const EDITOR_AGENT_RECEIPT_ARTIFACT: &str = "target/ripr/agent/agent-receipt.json";

pub(crate) const WORKFLOW_AGENT_STATUS_ARTIFACT: &str = "target/ripr/workflow/agent-status.json";
pub(crate) const WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT: &str =
    "target/ripr/workflow/agent-status.md";
pub(crate) const WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT: &str =
    "target/ripr/workflow/agent-review-summary.json";
pub(crate) const WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT: &str =
    "target/ripr/workflow/agent-review-summary.md";

pub(crate) fn agent_start_command(root: &str, seam_id: &str, out_dir: &str) -> String {
    format!(
        "ripr agent start --root {} --seam-id {} --out {}",
        shell_arg(&root_display(root)),
        shell_arg(seam_id),
        shell_arg(out_dir)
    )
}

/// Bind a producer's selected repository root for generated commands
/// (#3999).
///
/// Product-generated copy/paste commands must analyze the repository that was
/// selected when they were rendered, not the directory they are later pasted
/// into. A producer that renders copy/paste guidance calls this once, at the
/// boundary that selected the repository, and passes the result to the
/// builders below: an absolute root passes through; a relative root is
/// resolved exactly once against the producing process working directory —
/// the same directory the producer's own `--root` argument resolved against.
/// The result is one absolute, lexically cleaned path rendered with
/// [`root_path_display`] (stable separators on Windows, native characters on
/// Unix), and the redirect anchor ([`anchored_redirect_target`]) uses
/// the same rule, so the analyzed subject and the written artifact cannot
/// name different repositories. User-authored `--root .` keeps its ordinary
/// meaning.
pub(crate) fn bound_root(root: &str) -> String {
    root_path_display(&bound_root_path(Path::new(root)))
}

/// Render a selected root without rewriting its characters (#4287). On
/// Windows `\` is a separator and renders as `/`, like every other command
/// path. On Unix `\` is an ordinary filename character, so rewriting it would
/// name a different directory; the root renders exactly as the filesystem
/// spells it. Literal percent signs are never identity-encoded (#10116).
/// Reducible Windows verbatim roots fold through the existing command-path rule.
pub(crate) fn root_path_display(path: &Path) -> String {
    root_path_text_for_host(&path.to_string_lossy(), cfg!(windows))
}

/// Executable command arguments preserve literal `%`, unlike encoded path
/// identities. Keep the host explicit so Windows rendering is tested on Unix.
/// This module is dependency-free because xtask includes it without the
/// product crate; the verbatim fold has one local owner.
pub(crate) fn root_path_text_for_host(text: &str, windows: bool) -> String {
    if text.is_empty() {
        return ".".to_string();
    }
    if !windows {
        return text.to_string();
    }
    fold_verbatim_for_host(text.replace('\\', "/"), true)
}

/// [`bound_root`] as a path: the one resolution rule shared by redirect
/// anchoring and typed recovery (`agent::command_specs`).
pub(crate) fn bound_root_path(root_path: &Path) -> PathBuf {
    if root_path.is_absolute() {
        clean_bound_path(root_path)
    } else {
        let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        clean_bound_path(&base.join(root_path))
    }
}

/// Render a builder's `--root` value. An absolute root is a selected
/// repository a producer bound with [`bound_root`] and renders cleaned with
/// stable separators. A relative root is rendered verbatim: `.` is the
/// portable route an artifact-internal record carries (its typed
/// `CommandSpec` runs with the working directory at its own repository
/// root), and a builder never re-resolves it against the renderer's working
/// directory (#3999).
pub(crate) fn root_display(root: &str) -> String {
    let root_path = Path::new(root);
    if root_path.is_absolute() {
        // An absolute root binds to itself, lexically cleaned.
        bound_root(root)
    } else {
        root.to_string()
    }
}

/// Render a shell-redirect target rooted at the bound `--root` (issues
/// #3872, #3999). The root and already-absolute output keep native Unix spelling
/// and stable Windows separators; relative remainders use stable separators.
/// A pasted funnel command reproduces the validated write location from any
/// working directory under both shells and both .NET/provider resolution rules. An
/// already absolute target passes through (lexically cleaned); a relative target
/// joins [`bound_root`].
pub(crate) fn anchored_redirect_target(root: &str, out_path: &str) -> String {
    let out = Path::new(out_path);
    if out.is_absolute() {
        return root_path_display(&clean_bound_path(out));
    }
    // The root keeps its native characters (#4287); only the root-relative
    // remainder is rendered with stable separators.
    let root = bound_root_path(Path::new(root));
    let target = clean_bound_path(&root.join(out));
    match target.strip_prefix(&root) {
        Ok(rest) if rest.as_os_str().is_empty() => root_path_display(&root),
        Ok(rest) => format!(
            "{}/{}",
            root_path_display(&root).trim_end_matches('/'),
            display_path(rest)
        ),
        Err(_) => display_path(&target),
    }
}

/// Render a shell-redirect target for a portable command (#4000): one whose
/// relative `--root` deliberately means the reader's own checkout, such as a
/// review card published into a pull request. A relative root keeps the
/// target relative to that same root, so the command analyzes and writes
/// one repository wherever it is pasted. [`anchored_redirect_target`] would
/// instead resolve the target against the renderer's working directory (often
/// a CI runner), splitting analysis and write across two machines. An
/// absolute root or target is anchored exactly as there.
pub(crate) fn portable_redirect_target(root: &str, out_path: &str) -> String {
    let root_path = Path::new(root);
    if root_path.is_absolute() || Path::new(out_path).is_absolute() {
        return anchored_redirect_target(root, out_path);
    }
    root_path_display(&lexically_clean(&root_path.join(out_path)))
}

/// [`lexically_clean`] for a path a generated command will hand to the
/// operating system (#6960): the bound root and its redirect targets. On Unix
/// the kernel follows a symlink before it applies the next `..`, so
/// `link/../repo` names the sibling of the link's target, not of the link.
/// A `..` that follows an existing symlink is therefore kept, and every later
/// `..` with it, so the printed path resolves to the directory the producer
/// read. Only an existing path is inspected; a component that does not exist
/// yet (a redirect target) cannot be a symlink and cleans lexically. Windows
/// resolves `..` lexically before the filesystem sees the path, so there this
/// is exactly [`lexically_clean`].
pub(crate) fn clean_bound_path(path: &Path) -> PathBuf {
    let mut cleaned = PathBuf::new();
    let is_absolute = path.is_absolute();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match cleaned.components().next_back() {
                Some(Component::Normal(_)) if !is_symlink(&cleaned) => {
                    cleaned.pop();
                }
                Some(Component::Normal(_) | Component::ParentDir) => {
                    cleaned.push(component.as_os_str());
                }
                _ if !is_absolute => cleaned.push(component.as_os_str()),
                _ => {}
            },
            Component::Normal(_) | Component::RootDir | Component::Prefix(_) => {
                cleaned.push(component.as_os_str());
            }
        }
    }
    if cleaned.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        cleaned
    }
}

/// Whether `path` is an existing symlink the kernel would follow before a
/// later `..` (Unix only; see [`clean_bound_path`]).
pub(crate) fn is_symlink(path: &Path) -> bool {
    cfg!(unix)
        && std::fs::symlink_metadata(path)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(false)
}

/// Drop `.` segments and resolve `..` lexically (no filesystem I/O: the
/// target usually does not exist yet when guidance is rendered). Keeps the
/// anchored target free of `/./` noise when `--root` is `.`. A leading
/// `..` on a relative path is preserved (there is nothing to pop); an
/// absolute path never carries one past the root.
pub(crate) fn lexically_clean(path: &Path) -> PathBuf {
    let mut cleaned = PathBuf::new();
    let is_absolute = path.is_absolute();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(cleaned.components().next_back(), Some(Component::Normal(_))) {
                    cleaned.pop();
                } else if !is_absolute {
                    cleaned.push(component.as_os_str());
                }
            }
            Component::Normal(_) | Component::RootDir | Component::Prefix(_) => {
                cleaned.push(component.as_os_str());
            }
        }
    }
    if cleaned.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        cleaned
    }
}

pub(crate) fn check_repo_exposure_command(root: &str, mode: &str, out_path: &str) -> String {
    check_repo_exposure_command_with_program_and_base("ripr", root, None, mode, out_path)
}

/// The repo-exposure producer command bound to an explicit `program`
/// (#9500): a recovery that tells the user to rerun `ripr` from `PATH` loops
/// when a stale binary wins `PATH` resolution, so a refusal names the
/// running executable instead. Shared with the PATH-form builder above.
pub(crate) fn check_repo_exposure_command_with_program_and_base(
    program: &str,
    root: &str,
    base: Option<&str>,
    mode: &str,
    out_path: &str,
) -> String {
    let base_arg = base
        .map(|base| format!(" --base {}", shell_arg(base)))
        .unwrap_or_default();
    format!(
        "{} check --root {}{} --mode {} --format repo-exposure-json > {}",
        shell_arg(program),
        shell_arg(&root_display(root)),
        base_arg,
        shell_arg(mode),
        shell_arg(&anchored_redirect_target(root, out_path))
    )
}

pub(crate) fn agent_seam_packets_command(root: &str, mode: &str, out_path: &str) -> String {
    format!(
        "ripr check --root {} --mode {} --format agent-seam-packets-json > {}",
        shell_arg(&root_display(root)),
        shell_arg(mode),
        shell_arg(&anchored_redirect_target(root, out_path))
    )
}

pub(crate) fn check_analysis_outcome_command(root: &str, mode: &str, out_path: &str) -> String {
    check_analysis_outcome_command_with_base(root, None, mode, out_path)
}

pub(crate) fn check_analysis_outcome_command_with_base(
    root: &str,
    base: Option<&str>,
    mode: &str,
    out_path: &str,
) -> String {
    analysis_outcome_command(root, base, mode, out_path, anchored_redirect_target)
}

/// [`check_analysis_outcome_command_with_base`] for a portable root; see
/// [`portable_redirect_target`].
pub(crate) fn portable_check_analysis_outcome_command_with_base(
    root: &str,
    base: Option<&str>,
    mode: &str,
    out_path: &str,
) -> String {
    analysis_outcome_command(root, base, mode, out_path, portable_redirect_target)
}

fn analysis_outcome_command(
    root: &str,
    base: Option<&str>,
    mode: &str,
    out_path: &str,
    redirect_target: RedirectTarget,
) -> String {
    let base_arg = base
        .map(|base| format!(" --base {}", shell_arg(base)))
        .unwrap_or_default();
    format!(
        "ripr check --root {}{} --mode {} --format json > {}",
        shell_arg(&root_display(root)),
        base_arg,
        shell_arg(mode),
        shell_arg(&redirect_target(root, out_path))
    )
}

pub(crate) fn agent_packet_command(root: &str, seam_id: &str, out_path: &str) -> String {
    format!(
        "ripr agent packet --root {} --seam-id {} --json > {}",
        shell_arg(&root_display(root)),
        shell_arg(seam_id),
        shell_arg(&anchored_redirect_target(root, out_path))
    )
}

pub(crate) fn agent_brief_command(root: &str, seam_id: &str, out_path: &str) -> String {
    brief_command(root, seam_id, out_path, anchored_redirect_target)
}

/// [`agent_brief_command`] for a portable root; see
/// [`portable_redirect_target`].
pub(crate) fn portable_agent_brief_command(root: &str, seam_id: &str, out_path: &str) -> String {
    brief_command(root, seam_id, out_path, portable_redirect_target)
}

fn brief_command(
    root: &str,
    seam_id: &str,
    out_path: &str,
    redirect_target: RedirectTarget,
) -> String {
    format!(
        "ripr agent brief --root {} --seam-id {} --json > {}",
        shell_arg(&root_display(root)),
        shell_arg(seam_id),
        shell_arg(&redirect_target(root, out_path))
    )
}

pub(crate) fn agent_verify_command(
    root: &str,
    before_path: &str,
    after_path: &str,
    out_path: Option<&str>,
) -> String {
    let command = verify_command_head(root, before_path, after_path);
    append_redirect(root, command, out_path)
}

/// [`agent_verify_command`] for a portable root; see
/// [`portable_redirect_target`].
pub(crate) fn portable_agent_verify_command(
    root: &str,
    before_path: &str,
    after_path: &str,
    out_path: Option<&str>,
) -> String {
    let command = verify_command_head(root, before_path, after_path);
    match out_path {
        Some(path) => format!(
            "{command} > {}",
            shell_arg(&portable_redirect_target(root, path))
        ),
        None => command,
    }
}

/// The editor's agent-loop commands for one seam, shared by the seam hover,
/// the copy actions and the repair-packet payload.
pub(crate) struct EditorAgentCommands {
    pub(crate) packet: String,
    pub(crate) brief: String,
    pub(crate) before_snapshot: String,
    pub(crate) after_snapshot: String,
    pub(crate) verify: String,
    pub(crate) receipt: String,
}

/// Render [`EditorAgentCommands`] so that each one runs as pasted and the
/// verify step can compare what the earlier steps wrote:
///
/// - The packet, brief and verify documents go through `--out`, which creates
///   `target/ripr/agent/`. A shell redirect fails before ripr starts when that
///   directory is missing (#20525).
/// - The before snapshot is `ripr pilot`, which writes
///   [`PILOT_BEFORE_SNAPSHOT_ARTIFACT`] under the root and creates
///   `target/ripr/pilot/` for the after snapshot's redirect. Without it the
///   verify step reads a file no offered command writes.
/// - The after snapshot names no `--base`. `ripr pilot` writes the before
///   snapshot without one, the format is repo-scoped, and `agent verify`
///   refuses a pair whose recorded bases differ (#20524).
pub(crate) fn editor_agent_commands(root: &str, seam_id: &str, mode: &str) -> EditorAgentCommands {
    let with_out = |command: String, path: &str| format!("{command} --out {}", shell_arg(path));
    let seam_document = |document: &str| {
        format!(
            "ripr agent {document} --root {} --seam-id {} --json",
            shell_arg(&root_display(root)),
            shell_arg(seam_id)
        )
    };
    EditorAgentCommands {
        packet: with_out(seam_document("packet"), EDITOR_AGENT_PACKET_ARTIFACT),
        brief: with_out(seam_document("brief"), EDITOR_AGENT_BRIEF_ARTIFACT),
        before_snapshot: format!(
            "ripr pilot --root {} --mode {}",
            shell_arg(&root_display(root)),
            shell_arg(mode)
        ),
        after_snapshot: check_repo_exposure_command(root, mode, PILOT_AFTER_SNAPSHOT_ARTIFACT),
        verify: with_out(
            verify_command_head(
                root,
                PILOT_BEFORE_SNAPSHOT_ARTIFACT,
                PILOT_AFTER_SNAPSHOT_ARTIFACT,
            ),
            EDITOR_AGENT_VERIFY_ARTIFACT,
        ),
        receipt: agent_receipt_command(
            root,
            EDITOR_AGENT_VERIFY_ARTIFACT,
            seam_id,
            Some(EDITOR_AGENT_RECEIPT_ARTIFACT),
        ),
    }
}

fn verify_command_head(root: &str, before_path: &str, after_path: &str) -> String {
    format!(
        "ripr agent verify --root {} --before {} --after {} --json",
        shell_arg(&root_display(root)),
        shell_arg(before_path),
        shell_arg(after_path)
    )
}

pub(crate) fn agent_receipt_command(
    root: &str,
    verify_json: &str,
    seam_id: &str,
    out_path: Option<&str>,
) -> String {
    let command = format!(
        "ripr agent receipt --root {} --verify-json {} --seam-id {} --json",
        shell_arg(&root_display(root)),
        shell_arg(verify_json),
        shell_arg(seam_id)
    );
    match out_path {
        Some(path) => format!("{command} --out {}", shell_arg(path)),
        None => command,
    }
}

pub(crate) fn agent_status_command(root: &str, out_path: Option<&str>) -> String {
    append_redirect(
        root,
        format!(
            "ripr agent status --root {} --json",
            shell_arg(&root_display(root))
        ),
        out_path,
    )
}

pub(crate) fn agent_status_markdown_command(root: &str, out_path: Option<&str>) -> String {
    append_redirect(
        root,
        format!(
            "ripr agent status --root {}",
            shell_arg(&root_display(root))
        ),
        out_path,
    )
}

pub(crate) fn agent_review_summary_command(root: &str, out_path: Option<&str>) -> String {
    append_redirect(
        root,
        format!(
            "ripr agent review-summary --root {} --json",
            shell_arg(&root_display(root))
        ),
        out_path,
    )
}

pub(crate) fn agent_review_summary_markdown_command(root: &str, out_path: Option<&str>) -> String {
    append_redirect(
        root,
        format!(
            "ripr agent review-summary --root {}",
            shell_arg(&root_display(root))
        ),
        out_path,
    )
}

pub(crate) fn outcome_command(
    before_path: &str,
    after_path: &str,
    out_path: Option<&str>,
) -> String {
    match out_path {
        Some(path) => {
            format!(
                "ripr outcome --before {} --after {} --format json --out {}",
                shell_arg(before_path),
                shell_arg(after_path),
                shell_arg(path)
            )
        }
        None => format!(
            "ripr outcome --before {} --after {}",
            shell_arg(before_path),
            shell_arg(after_path)
        ),
    }
}

/// The `output::path::fold_verbatim_on_host` rule, restated because xtask
/// includes this file by path without the rest of the crate (#9660): on
/// Windows a slash-unified `//?/<drive>:` or `//?/UNC/` root prints in its
/// plain spelling.
fn fold_verbatim(unified: String) -> String {
    fold_verbatim_for_host(unified, cfg!(windows))
}

fn fold_verbatim_for_host(unified: String, windows: bool) -> String {
    if !windows {
        return unified;
    }
    let Some(rest) = unified.strip_prefix("//?/") else {
        return unified;
    };
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return rest.to_string();
    }
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(b"UNC/") {
        return format!("//{}", &rest[4..]);
    }
    unified
}

pub(crate) fn display_path(path: &Path) -> String {
    let text = fold_verbatim(path.to_string_lossy().replace('\\', "/"));
    if text.is_empty() {
        ".".to_string()
    } else {
        text
    }
}

pub(crate) fn workflow_artifact_path(out_dir: &Path, file_name: &str) -> String {
    let out_dir = root_path_display(out_dir);
    if out_dir == "." {
        file_name.to_string()
    } else {
        format!("{}/{}", out_dir.trim_end_matches('/'), file_name)
    }
}

pub(crate) fn shell_path(path: &Path) -> String {
    shell_arg(&display_path(path))
}

/// Render `value` as one argv token for an advisory command string, quoted
/// for the shell family of the host ripr runs on (#7729).
///
/// These strings are published for a human or an agent to copy into a shell, so
/// every value must survive the copy as exactly one argument with exactly its
/// original bytes (#2347).
///
/// Values made only of unambiguous characters pass through unquoted on every
/// host. Everything else follows the host's quoting form:
///
/// - non-Windows: single-quoted, with an embedded `'` rendered as `'\''`
///   (close, escaped quote, reopen). Single quotes are the only bash quoting
///   form with no interior interpretation at all: `$`, backtick, `!`, `\`,
///   newline, and redirect characters are all literal inside them. That makes
///   one rule total over every possible value, which double quotes cannot be:
///   inside double quotes bash still expands `$VAR`, `$(cmd)`, and `` `cmd` ``;
///   `\!` inside double quotes is literally backslash-bang in a non-interactive
///   shell, so escaping `!` that way corrupts the value instead of protecting
///   it; and a bare `\` cannot be left unquoted, because bash consumes it as an
///   escape.
/// - Windows: double-quoted, with an embedded `"` doubled (`""`) and a
///   trailing backslash run doubled before the closing quote
///   (`windows_console_quote`). Double quotes are the only quoting form
///   honored by every Windows console shell: cmd.exe, PowerShell, and Git
///   Bash all keep a double-quoted spaced path as one argument. Values
///   carrying `$` or backtick keep the single-quote form instead: Git Bash
///   expands `$VAR`, `$(cmd)`, and `` `cmd` `` inside double quotes, and so
///   does PowerShell — pasting `"$(...)"` into either executes the embedded
///   expression (#8152 review, security), while single quotes stay literal
///   in both. cmd.exe does not treat `'` as a quote: the quotes arrive as
///   literal characters, a space inside the value still splits it, and a
///   `>`, `<`, `&`, `|` or `^` inside it still acts as a cmd.exe operator,
///   so those values paste in Git Bash or
///   PowerShell, not cmd.exe (#9738; the editor refuses such a span on
///   Windows). No form is literal in all three shells for a value holding
///   both `$` and a cmd.exe operator, so PowerShell, the VS Code and Windows
///   Terminal default, decides. PowerShell would escape an
///   interior quote with a backtick instead of doubling, and Git Bash drops
///   an interior quote in the `""` form; an interior `"` cannot occur in a
///   Windows filename, so the `""` doubling is the conservative choice for
///   the paths this form exists to quote. One limit is accepted rather than
///   encoded (#9659): cmd.exe expands `%NAME%` inside double quotes (and
///   `!NAME!` when delayed expansion is on), and no quoting form prevents
///   that on an interactive cmd.exe line, so a value carrying `%` or `!`
///   pastes literally in PowerShell and Git Bash but not in cmd.exe. An
///   interactive Git Bash likewise rewrites a `!` event designator inside
///   double quotes (`"!!"`, `"a!-1"`), and Windows PowerShell 5.1 (and 7.3+
///   when the target is a `.bat`/`.cmd` file) re-splits a value holding `"`
///   (printed as `""`) when it passes it to a native program;
///   both alter the argument without starting another command, so they are
///   accepted limits too (#9738). The VS Code terminal and Windows Terminal
///   default to PowerShell.
///
/// The empty string must be quoted (`''` or `""`), or the argument disappears
/// from the command line entirely.
///
/// Values carrying control (line feed and tab included) or bidi characters keep the explicit
/// `"$(printf '\ooo')"` escape form on both hosts: terminal safety owns that
/// policy, and the escape is bash source even when emitted on Windows (no
/// Windows console shell can rebuild those bytes), which
/// `output::markdown::powershell_command` already lifts and rebuilds.
pub(crate) fn shell_arg(value: &str) -> String {
    shell_arg_for(value, cfg!(windows))
}

/// Pure host-parameterised core of [`shell_arg`], so both hosts' quoting forms
/// are testable on any machine (the `human_path_text` pattern, #4378).
pub(crate) fn shell_arg_for(value: &str, windows: bool) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '/' | '_' | '-' | ':'))
    {
        return value.to_string();
    }
    if value.chars().any(needs_argument_escape) {
        return ansi_c_quote(value);
    }
    if windows && !value.chars().any(|ch| matches!(ch, '$' | '`')) {
        return windows_console_quote(value);
    }
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Quote one argument in the Windows console form: double quotes, interior
/// `"` doubled (`""`), and a trailing backslash run doubled before the
/// closing quote. Verified against the native argv parser, cmd.exe, Git
/// Bash, and Windows PowerShell (#8152 review):
///
/// - Interior doubling: `"a""b"` parses as `a"b` in cmd (native argv), in
///   PowerShell, and — losing the quote — in Git Bash; `\"` would be the
///   argv/Git Bash form but closes the string early in PowerShell, so `""`
///   is the conservative choice. Interior `"` cannot occur in a Windows
///   filename, so this diverges only for exotic non-path arguments.
/// - Trailing separator: a root ending in a separator corrupts under the
///   native argv rules (`\"` escapes the closing quote, swallowing the rest
///   of the line), in Git Bash, and in PowerShell 5.1; doubling the run
///   before the closing quote round-trips in all four. A path ending in a
///   separator is routine, so this is encoder policy, not a documented
///   limitation.
///
/// Values containing `$` or backtick never reach this form: both PowerShell
/// and Git Bash expand them inside double quotes, so they keep the
/// single-quote form (`shell_arg_for`).
fn windows_console_quote(value: &str) -> String {
    let mut body = value.replace('"', "\"\"");
    let trailing_backslashes = value.chars().rev().take_while(|ch| *ch == '\\').count();
    body.push_str(&"\\".repeat(trailing_backslashes));
    format!("\"{body}\"")
}

/// Which characters must not reach a terminal raw: every control character
/// except `\n` and `\t`, plus the bidi formatting characters and invisible
/// text (tag block, zero-width space, BOM, U+2028/2029). One owner for the
/// policy; `output::human::terminal_safe` escapes the same set in reports. It
/// lives here, dependency-free, because `xtask` includes this file by path.
pub(crate) fn needs_terminal_escape(ch: char) -> bool {
    match ch {
        '\n' | '\t' => false,
        c if c.is_control() => true,
        // Arabic letter mark, LRM/RLM, embeddings/overrides (LRE..RLO), and
        // isolates (LRI..PDI): they reorder text without any visible glyph.
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
            true
        }
        // Invisible text that survives a terminal, a log or an agent reading
        // the output: the Unicode tag block (an ASCII payload that renders as
        // nothing), the variation-selector supplement, zero-width space, word
        // joiner and invisible operators, the byte-order mark, the Mongolian
        // vowel separator, line/paragraph separators, and interlinear
        // annotation marks. ZWNJ/ZWJ (U+200C/U+200D) stay literal: scripts and
        // emoji sequences need them.
        '\u{180e}'
        | '\u{200b}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{2060}'..='\u{2064}'
        | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e007f}'
        | '\u{e0100}'..='\u{e01ef}' => true,
        _ => false,
    }
}

/// A printed command is one line, so line feed and tab, which a report keeps,
/// take the escaped argument form too.
fn needs_argument_escape(ch: char) -> bool {
    matches!(ch, '\n' | '\t') || needs_terminal_escape(ch)
}

/// Control and bidi characters cannot be printed raw in a report, and the
/// report escape would change them inside `'...'` so the pasted command named a
/// different argument. Each such character becomes an adjacent
/// `"$(printf '\ooo')"` segment, one octal escape per UTF-8 byte; everything
/// else stays in `'...'` runs. Unlike `$'...'` this is POSIX, so `sh`, dash, bash
/// and zsh all rebuild the exact bytes; the one exception is a value that ends
/// in a line feed. `output::markdown::powershell_command`
/// lifts each such argument and rebuilds it as a `[char]` expression.
fn ansi_c_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    let mut in_run = false;
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if needs_argument_escape(ch) {
            if in_run {
                out.push('\'');
                in_run = false;
            }
            // `$(...)` drops trailing line feeds, so a line feed shares its
            // substitution with the character after it.
            let mut segment = String::from(ch);
            let mut last = ch;
            while last == '\n' {
                let Some(next) = chars.next() else { break };
                segment.push(next);
                last = next;
            }
            if last == '\n' {
                // Nothing follows: only `$'...'` can spell a final line feed.
                out.push_str("$'");
                out.push_str(&"\\n".repeat(segment.len()));
                out.push('\'');
                continue;
            }
            out.push_str("\"$(printf '");
            for byte in segment.bytes() {
                out.push_str(&format!("\\{byte:03o}"));
            }
            out.push_str("')\"");
            continue;
        }
        if !in_run {
            out.push('\'');
            in_run = true;
        }
        if ch == '\'' {
            out.push_str(r"'\''");
        } else {
            out.push(ch);
        }
    }
    if in_run {
        out.push('\'');
    }
    out
}

fn append_redirect(root: &str, command: String, out_path: Option<&str>) -> String {
    match out_path {
        Some(path) => format!(
            "{command} > {}",
            shell_arg(&anchored_redirect_target(root, path))
        ),
        None => command,
    }
}

#[cfg(test)]
#[path = "loop_commands_tests.rs"]
mod tests;
