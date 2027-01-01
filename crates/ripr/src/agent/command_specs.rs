//! Producer-owned typed descriptions for the canonical agent routes.

use super::loop_commands::{
    agent_brief_command, agent_packet_command, agent_receipt_command, agent_verify_command,
    bound_root_path, clean_bound_path, root_display, shell_arg,
};
use crate::domain::{
    CancellationPolicy, CommandAuthorityBoundary, CommandCostClass, CommandExecutionMode,
    CommandId, CommandPlatform, CommandRole, CommandSpec, EnvironmentPolicy, ExpectedResultParser,
    NetworkPolicy, StdinPolicy,
};
use std::path::{Component, Path};

/// Compatibility command displays are usable only when they carry content.
///
/// Typed [`CommandSpec`] validation remains the execution authority. This
/// predicate owns the narrower legacy-display readiness contract shared by
/// producers and consumers that still carry compatibility strings.
/// The portable `--root` role a typed route carries (#3999). A
/// [`CommandSpec`] runs with `cwd` at the selected repository root, so its
/// argv names that root as `.`; the concrete checkout path appears only in
/// the human display (see `loop_commands::bound_root`) and never in argv or
/// expected writes. Equivalent checkouts therefore share argv, working
/// directory, and expected writes while their displays differ.
pub(crate) const PORTABLE_ROOT: &str = ".";

pub(crate) fn command_display_is_nonblank(display: &str) -> bool {
    !display.trim().is_empty()
}

/// A legacy command-display list is complete only when every entry is usable.
/// Rejecting mixed blank/nonblank lists avoids letting a valid first entry
/// hide a content-free route later in the same producer-owned collection.
pub(crate) fn command_displays_are_complete(displays: &[String]) -> bool {
    !displays.is_empty()
        && displays
            .iter()
            .all(|display| command_display_is_nonblank(display))
}

pub(crate) fn agent_verify_command_spec(
    root: &str,
    before_path: &str,
    after_path: &str,
    out_path: Option<&str>,
) -> CommandSpec {
    let display = agent_verify_command(root, before_path, after_path, out_path);
    let expected_writes = out_path.into_iter().map(ToOwned::to_owned).collect();
    command_spec(
        "ripr:agent:verify",
        CommandRole::Verify,
        if out_path.is_some() {
            CommandExecutionMode::ShellRequired
        } else {
            CommandExecutionMode::Direct
        },
        vec![
            "agent".to_string(),
            "verify".to_string(),
            "--root".to_string(),
            PORTABLE_ROOT.to_string(),
            "--before".to_string(),
            before_path.to_string(),
            "--after".to_string(),
            after_path.to_string(),
            "--json".to_string(),
        ],
        expected_writes,
        display,
    )
}

pub(crate) fn agent_receipt_command_spec(
    root: &str,
    verify_json: &str,
    seam_id: &str,
    out_path: Option<&str>,
) -> CommandSpec {
    let display = agent_receipt_command(root, verify_json, seam_id, out_path);
    let mut args = vec![
        "agent".to_string(),
        "receipt".to_string(),
        "--root".to_string(),
        PORTABLE_ROOT.to_string(),
        "--verify-json".to_string(),
        verify_json.to_string(),
        "--seam-id".to_string(),
        seam_id.to_string(),
        "--json".to_string(),
    ];
    let expected_writes = out_path
        .map(|path| {
            args.extend(["--out".to_string(), path.to_string()]);
            vec![path.to_string()]
        })
        .unwrap_or_default();
    command_spec(
        "ripr:agent:receipt",
        CommandRole::Receipt,
        CommandExecutionMode::Direct,
        args,
        expected_writes,
        display,
    )
}

/// Typed form of the canonical `ripr receipt write` route (RIPR-SPEC-0079,
/// #16329). The caller supplies the rendered `display` (the output layer's
/// `receipt_write_command`) and the cwd-relative default receipt path the
/// command writes, so this agent-layer helper does not import either owner.
pub(crate) fn receipt_write_command_spec(
    canonical_gap_id: &str,
    verify_command: &str,
    expected_write: String,
    display: String,
) -> CommandSpec {
    command_spec(
        "ripr:receipt:write",
        CommandRole::Receipt,
        CommandExecutionMode::Direct,
        vec![
            "receipt".to_string(),
            "write".to_string(),
            "--gap".to_string(),
            canonical_gap_id.to_string(),
            "--verify-command".to_string(),
            verify_command.to_string(),
            "--status".to_string(),
            "not_run".to_string(),
        ],
        vec![expected_write],
        display,
    )
}

/// The retained-artifact routes a regeneration command rebuilds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentArtifactRoute {
    /// `ripr agent packet` — the seam packet document.
    Packet,
    /// `ripr agent brief` — the seam brief document.
    Brief,
}

impl AgentArtifactRoute {
    fn command_word(self) -> &'static str {
        match self {
            AgentArtifactRoute::Packet => "packet",
            AgentArtifactRoute::Brief => "brief",
        }
    }

    fn command_id(self) -> &'static str {
        match self {
            AgentArtifactRoute::Packet => "ripr:agent:packet",
            AgentArtifactRoute::Brief => "ripr:agent:brief",
        }
    }
}

/// FIX #1617: the regeneration route rebuilds a retained artifact document
/// into a file — the `> <out>` redirect is shell semantics, so the route is
/// `ShellRequired` and names the file as its expected write.
pub(crate) fn agent_regeneration_command_spec(
    route: AgentArtifactRoute,
    root: &str,
    seam_id: &str,
    out_path: &str,
) -> CommandSpec {
    let display = match route {
        AgentArtifactRoute::Packet => agent_packet_command(root, seam_id, out_path),
        AgentArtifactRoute::Brief => agent_brief_command(root, seam_id, out_path),
    };
    command_spec(
        route.command_id(),
        CommandRole::Regeneration,
        CommandExecutionMode::ShellRequired,
        vec![
            "agent".to_string(),
            route.command_word().to_string(),
            "--root".to_string(),
            PORTABLE_ROOT.to_string(),
            "--seam-id".to_string(),
            seam_id.to_string(),
            "--json".to_string(),
        ],
        vec![out_path.to_string()],
        display,
    )
}

/// FIX #1617: the inspection route reads the same document on stdout — no
/// redirect, no writes, directly executable.
/// Consumed by the #1617 follow-up slices (hover/protocol surfaces) once
/// they carry the inspection route; the stdout display and recovery are
/// Typed inspection-route command spec for one agent artifact. #4667 wires
/// the first live caller: the repair card names this route as its one next
/// action, so the spec is no longer a staged contract.
pub(crate) fn agent_inspection_command_spec(
    route: AgentArtifactRoute,
    root: &str,
    seam_id: &str,
) -> CommandSpec {
    // The display is formatted here rather than in loop_commands: the
    // inspection producer is the only consumer until its surface slice
    // wires it, and loop_commands is for builders with live callers.
    let display = format!(
        "ripr agent {} --root {} --seam-id {} --json",
        route.command_word(),
        shell_arg(&root_display(root)),
        shell_arg(seam_id)
    );
    command_spec(
        route.command_id(),
        CommandRole::Inspection,
        CommandExecutionMode::Direct,
        vec![
            "agent".to_string(),
            route.command_word().to_string(),
            "--root".to_string(),
            PORTABLE_ROOT.to_string(),
            "--seam-id".to_string(),
            seam_id.to_string(),
            "--json".to_string(),
        ],
        Vec::new(),
        display,
    )
}

/// Typed task-first repair-start route for one bound seam (#6305). The
/// `ripr repair` producer offers this spec only when it binds exactly one
/// eligible subject. Argv stays portable (`--root .`, #3999) while the
/// display binds the selected root for copy/paste, like the inspection
/// route above.
pub(crate) fn repair_start_command_spec(root: &str, seam_id: &str) -> CommandSpec {
    let display = format!(
        "ripr repair {} --root {}",
        shell_arg(seam_id),
        shell_arg(&root_display(root))
    );
    let mut spec = command_spec(
        "ripr:repair:start",
        CommandRole::RepairStart,
        CommandExecutionMode::Direct,
        vec![
            "repair".to_string(),
            seam_id.to_string(),
            "--root".to_string(),
            PORTABLE_ROOT.to_string(),
        ],
        vec![
            "target/ripr/workflow".to_string(),
            crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY.to_string(),
        ],
        display,
    );
    // The start prints human summaries, not a JSON document: the façade has
    // no `--json` flag, and the packet/card artifacts stay in their files.
    spec.expected_result_parser = ExpectedResultParser::DeclaredText;
    spec.cost_class = CommandCostClass::FullRepoAnalysis;
    spec
}

/// The artifact-input flags `pr-review front-panel` accepts. FIX (round-2
/// review): mirrors `parse_pr_review_front_panel_options` — the panel
/// requires at least one of these, so a display without any input flag is
/// not a runnable front-panel command and must not gain typed authority.
const FRONT_PANEL_INPUT_FLAGS: [&str; 12] = [
    "--pr-guidance",
    "--first-action",
    "--assistant-proof",
    "--assistant-health",
    "--ledger",
    "--baseline-delta",
    "--zero-status",
    "--gate-decision",
    "--recommendation-calibration",
    "--mutation-calibration",
    "--coverage-frontier",
    "--receipt",
];

/// The report-regeneration routes whose displays the ledger carries:
/// strict per-route flag templates owned here, so recovery is producer
/// knowledge rather than token guessing (FIX #1617 slice 2).
const REPORT_REGENERATION_ROUTES: [(&str, &[&str]); 2] = [
    (
        "front-panel",
        &[
            "--root",
            "--pr-guidance",
            "--first-action",
            "--assistant-proof",
            "--assistant-health",
            "--ledger",
            "--baseline-delta",
            "--zero-status",
            "--gate-decision",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--coverage-frontier",
            "--receipt",
            "--out",
            "--out-md",
        ],
    ),
    (
        "index",
        &[
            "--root",
            "--reports-dir",
            "--review-dir",
            "--receipts-dir",
            "--workflow-dir",
            "--agent-dir",
            "--pilot-dir",
            "--ci-dir",
            "--out",
            "--out-md",
        ],
    ),
];

/// The loop-template facts for one report-regeneration route. FIX (round-1
/// review): the lookup is by route word — never by table position — so
/// reordering `REPORT_REGENERATION_ROUTES` cannot silently swap a route's
/// template. FIX (round-2 review): a route may require all of one flag set
/// (`required`) and at least one of another (`requires_any`).
struct ReportRouteTemplate {
    command_id: &'static str,
    allowed: &'static [&'static str],
    required: &'static [&'static str],
    requires_any: &'static [&'static str],
}

fn report_route_template(command_word: &str) -> Option<ReportRouteTemplate> {
    let allowed = REPORT_REGENERATION_ROUTES
        .iter()
        .find(|(route, _)| *route == command_word)
        .map(|(_, allowed)| *allowed)?;
    let no_flags: &[&str] = &[];
    let (command_id, required, requires_any) = match command_word {
        "front-panel" => (
            "ripr:pr-review:front-panel",
            no_flags,
            &FRONT_PANEL_INPUT_FLAGS[..],
        ),
        "index" => (
            "ripr:reports:index",
            &["--root", "--reports-dir"][..],
            no_flags,
        ),
        _ => return None,
    };
    Some(ReportRouteTemplate {
        command_id,
        allowed,
        required,
        requires_any,
    })
}

/// FIX #1617 slice 2: recover a typed regeneration spec for the canonical
/// report-regeneration routes (`ripr pr-review front-panel`, `ripr reports
/// index`, `ripr reports gap-ledger`, and the `ripr check …
/// --format repo-exposure-json` redirect). Loop-template routes accept
/// their closed flag set in any order without repeats and require the
/// route's mandatory flags; the gap-ledger and check routes match their
/// exact token shape. Values are taken positionally exactly as the CLI
/// parses them. The report routes write their `--out`/`--out-md` outputs
/// themselves (`Direct`); the check route writes through a shell redirect
/// (`ShellRequired`, redirect target as the expected write).
///
/// `selected_root` is the repository the consumer selected (#3999): an
/// absolute `--root` in the display gains typed authority only when it names
/// that root, and root-relative expected writes are derived against it —
/// never against the consumer process working directory.
pub(crate) fn report_regeneration_command_spec_from_display(
    command: &str,
    selected_root: &Path,
) -> Option<CommandSpec> {
    // Bind the selected root once per recovery (#3999): every helper below
    // compares and anchors against this one resolution.
    let selected_root = bound_root_path(selected_root);
    let selected_root = selected_root.as_path();
    let words = shell_words(command)?;
    if words.first().map(String::as_str) != Some("ripr") {
        return None;
    }
    match words.get(1).map(String::as_str) {
        // Route word at index 1: the repo-exposure check route.
        Some("check") => recover_check_repo_exposure_spec(&words, command, selected_root),
        Some("reports") => match words.get(2).map(String::as_str) {
            Some("gap-ledger") => recover_gap_ledger_spec(&words, command, selected_root),
            Some("index") => recover_loop_template_spec(&words, command, "index", selected_root),
            _ => None,
        },
        Some("pr-review") if words.get(2).map(String::as_str) == Some("front-panel") => {
            recover_loop_template_spec(&words, command, "front-panel", selected_root)
        }
        _ => None,
    }
}

/// Loop-template recovery: flags must belong to the route's closed
/// template, may appear in any order, must not repeat, and the route's
/// mandatory flags (all of `required`, at least one of `requires_any`)
/// must be present. Values are taken positionally exactly as the CLI
/// parses them; a flag-shaped token where a value belongs means the value
/// is missing, so recovery fails closed. FIX (round-1 review): the
/// recovered spec passes the same validation a producer spec must, so a
/// traversing or absolute output path stays legacy-string-only.
fn recover_loop_template_spec(
    words: &[String],
    command: &str,
    command_word: &str,
    selected_root: &Path,
) -> Option<CommandSpec> {
    let template = report_route_template(command_word)?;
    let mut args = vec![words[1].to_string(), words[2].to_string()];
    let mut expected_writes = Vec::new();
    let mut seen = Vec::new();
    let mut index = 3;
    while index < words.len() {
        let token = words.get(index)?;
        if !template.allowed.contains(&token.as_str()) {
            return None;
        }
        if seen.contains(&token.as_str()) {
            return None;
        }
        seen.push(token.as_str());
        args.push(token.clone());
        let value = words.get(index + 1)?;
        if value.starts_with("--") && template.allowed.contains(&value.as_str()) {
            return None;
        }
        if token == "--root" {
            args.push(portable_root_arg(value, selected_root)?);
        } else {
            args.push(value.clone());
        }
        if token == "--out" || token == "--out-md" {
            expected_writes.push(value.clone());
        }
        index += 2;
    }
    for required in template.required {
        if !seen.contains(required) {
            return None;
        }
    }
    if !template.requires_any.is_empty()
        && !template
            .requires_any
            .iter()
            .any(|required| seen.contains(required))
    {
        return None;
    }
    let spec = command_spec(
        template.command_id,
        CommandRole::Regeneration,
        CommandExecutionMode::Direct,
        args,
        expected_writes,
        command.to_string(),
    );
    if spec.validate().is_err() {
        return None;
    }
    Some(spec)
}

/// The check `--mode` vocabulary, mirroring `cli/parse/mode.rs`.
const CHECK_MODE_VALUES: [&str; 5] = ["instant", "draft", "fast", "deep", "ready"];

/// Exact-shape recovery for `ripr check --root R --mode M --format
/// repo-exposure-json > OUT` (10 tokens). The redirect is shell semantics,
/// so the recovered spec is `ShellRequired` and names the redirect target
/// as its expected write; argv stops before the redirect.
fn recover_check_repo_exposure_spec(
    words: &[String],
    command: &str,
    selected_root: &Path,
) -> Option<CommandSpec> {
    if words.len() != 10
        || words[2] != "--root"
        || words[4] != "--mode"
        || words[6] != "--format"
        || words[7] != "repo-exposure-json"
        || words[8] != ">"
    {
        return None;
    }
    // FIX (round-2 review): the mode value must be one the CLI actually
    // accepts (`cli/parse/mode.rs`) — an unsupported mode must not gain
    // typed authority. This also fails closed on a flag-shaped token where
    // the mode value belongs.
    if !CHECK_MODE_VALUES.contains(&words[5].as_str()) {
        return None;
    }
    // Issue #3872: the rendered redirect target is absolute; recovery keeps
    // the root-relative expected write when it falls under --root.
    let expected_write = relativize_write_against_root(&words[3], &words[9], selected_root)?;
    let spec = command_spec(
        "ripr:check:repo-exposure",
        CommandRole::Regeneration,
        CommandExecutionMode::ShellRequired,
        portable_root_args(&words[1..8], selected_root)?,
        vec![expected_write],
        command.to_string(),
    );
    // A traversing or otherwise unvalidatable redirect target fails
    // validation, so the route stays legacy-string-only (same fail-closed
    // rule as the agent artifact routes).
    if spec.validate().is_err() {
        return None;
    }
    Some(spec)
}

/// Map a display's `--root` value onto the portable argv role (#3999).
///
/// A relative value is a historical display shape (`--root .`, or a
/// root-relative subdirectory) and is kept verbatim for compatibility unless
/// it traverses upward (`..`), which fails closed. An
/// absolute value is the concrete root a current producer binds; it gains
/// typed authority only when it names the consumer's selected root, and then
/// becomes [`PORTABLE_ROOT`] so the checkout path never enters argv. Any
/// other absolute root — a display whose root was substituted after it was
/// rendered — fails closed. `selected_root` is already bound by the public
/// recovery entry point.
fn portable_root_arg(value: &str, selected_root: &Path) -> Option<String> {
    let value_path = Path::new(value);
    if !value_path.is_absolute() {
        // A parent-directory segment would walk out of the selected root, so
        // a traversing relative value fails closed like a substituted
        // absolute root.
        // Recovery keeps backslashes literal, so a Windows-shaped `..\x` is one
        // component on Unix; split on both separators.
        let escapes = value_path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
            || value.split(['/', '\\']).any(|part| part == "..");
        return (!escapes).then(|| value.to_string());
    }
    (clean_bound_path(value_path) == selected_root).then(|| PORTABLE_ROOT.to_string())
}

/// Apply [`portable_root_arg`] to the value of every `--root` flag in `args`.
/// A trailing `--root` with no value is copied through unchanged; the route
/// shape checks own that refusal.
fn portable_root_args(args: &[String], selected_root: &Path) -> Option<Vec<String>> {
    let mut portable = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        portable.push(arg.clone());
        if arg == "--root"
            && let Some(value) = iter.next()
        {
            portable.push(portable_root_arg(value, selected_root)?);
        }
    }
    Some(portable)
}

/// Relativize an absolute funnel write target against the command's own
/// `--root` value (issues #3872, #3999): guidance renders redirect targets
/// rooted at the bound root as absolute paths, but typed recovery keeps
/// root-relative expected writes under the shared validator. A relative
/// `--root` value resolves under the consumer's selected root — never the
/// consumer process working directory. When the absolute target falls under
/// that anchor, the relative remainder is the expected write; anything else
/// (unaligned roots, traversal) stays legacy-string-only. Relative targets
/// pass through untouched.
fn relativize_write_against_root(root: &str, target: &str, selected_root: &Path) -> Option<String> {
    if !Path::new(target).is_absolute() {
        return Some(target.to_string());
    }
    // Review #3938: the rendered target is lexically cleaned, so the anchor
    // is cleaned the same way — otherwise a `--root` carrying traversal
    // segments can never prefix-match its own rendered target. `join` keeps
    // an absolute `--root` as-is and nests a relative one under the
    // selected root.
    let anchor = clean_bound_path(&selected_root.join(root));
    let relative = Path::new(target).strip_prefix(&anchor).ok()?;
    if relative.as_os_str().is_empty()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        })
    {
        return None;
    }
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// The exact `ripr reports gap-ledger` shapes the first-pr recovery
/// surfaces emit. The route writes its own `--out` JSON document plus the
/// Markdown output, so the recovered spec is `Direct` and names both actual
/// writes. FIX (round-3 review): when the display carries only `--out`, the
/// CLI defaults `--out-md` independently to
/// DEFAULT_GAP_DECISION_LEDGER_MD_OUT — not a with_extension derivation of
/// `--out` — so the default constant is what the expected writes name.
fn recover_gap_ledger_spec(
    words: &[String],
    command: &str,
    selected_root: &Path,
) -> Option<CommandSpec> {
    // `ripr reports gap-ledger` followed by exact flag/value pairs.
    let pairs = words.get(3..)?;
    if pairs.len() % 2 != 0 {
        return None;
    }
    let flags = pairs
        .iter()
        .step_by(2)
        .map(String::as_str)
        .collect::<Vec<_>>();
    // Other shapes (including a display with no output flag at all) fail
    // closed: the exact positional contract cannot state the route's writes.
    if !matches!(
        flags.as_slice(),
        ["--repo-exposure", "--out"]
            | ["--repo-exposure", "--out", "--out-md"]
            | ["--root", "--repo-exposure", "--out"]
            | ["--root", "--repo-exposure", "--out", "--out-md"]
            | ["--check-output", "--root", "--out"]
            | ["--check-output", "--root", "--out", "--out-md"]
    ) {
        return None;
    }
    // #4287: current producers anchor every path value at the bound
    // `--root`, because the CLI resolves them against its working directory.
    // Recovery maps each anchored value back to its root-relative form under
    // the same rule as a redirect target, so argv stays portable; a value
    // outside the root, or a root that is not the selected root, stays
    // legacy-string-only.
    let root = pairs
        .chunks(2)
        .find(|pair| pair[0] == "--root")
        .map_or(PORTABLE_ROOT, |pair| pair[1].as_str());
    let mut args = words[1..3].to_vec();
    let mut out = None;
    let mut out_md = None;
    for pair in pairs.chunks(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        let portable = if flag == "--root" {
            portable_root_arg(value, selected_root)?
        } else {
            relativize_write_against_root(root, value, selected_root)?
        };
        match flag {
            "--out" => out = Some(portable.clone()),
            "--out-md" => out_md = Some(portable.clone()),
            _ => {}
        }
        args.push(flag.to_string());
        args.push(portable);
    }
    let markdown_out = out_md.unwrap_or_else(|| {
        crate::output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_MD_OUT.to_string()
    });
    let spec = command_spec(
        "ripr:reports:gap-ledger",
        CommandRole::Regeneration,
        CommandExecutionMode::Direct,
        args,
        vec![out?, markdown_out],
        command.to_string(),
    );
    if spec.validate().is_err() {
        return None;
    }
    Some(spec)
}

/// Recover a typed spec only for canonical agent routes. Arbitrary
/// user-supplied test commands remain legacy advisory text until a producer
/// supplies their executable and argument boundary. `selected_root` binds
/// the display's `--root` exactly as in
/// [`report_regeneration_command_spec_from_display`] (#3999).
pub(crate) fn agent_command_spec_from_display(
    command: &str,
    selected_root: &Path,
) -> Option<CommandSpec> {
    // Bind the selected root once per recovery (#3999); see
    // `report_regeneration_command_spec_from_display`.
    let selected_root = bound_root_path(selected_root);
    let selected_root = selected_root.as_path();
    let words = shell_words(command)?;
    if words.iter().any(|word| {
        word.chars()
            .any(|character| matches!(character, ';' | '&' | '|' | '<' | '`' | '$'))
    }) {
        return None;
    }
    if words.first().map(String::as_str) != Some("ripr")
        || words.get(1).map(String::as_str) != Some("agent")
    {
        return None;
    }
    match words.get(2).map(String::as_str) {
        Some("verify") => {
            let redirect = words.iter().position(|word| word == ">");
            let (args, execution_mode, expected_writes) = match redirect {
                Some(redirect) => {
                    if redirect + 2 != words.len() {
                        return None;
                    }
                    let out_path = words.get(redirect + 1)?.as_str();
                    // Issue #3872: the rendered redirect target is absolute;
                    // recovery keeps the root-relative write when it falls
                    // under the command's own --root value.
                    // Review #3938: the value must sit strictly before the
                    // redirect — a `--root` with no value falls back to `.`
                    // instead of parsing `>` as the root.
                    let root = words
                        .get(1..redirect)?
                        .iter()
                        .position(|word| word == "--root")
                        .and_then(|at| {
                            if 1 + at + 1 < redirect {
                                words.get(1 + at + 1)
                            } else {
                                None
                            }
                        })
                        .map(String::as_str)
                        .unwrap_or(".");
                    let expected_write =
                        relativize_write_against_root(root, out_path, selected_root)?;
                    (
                        portable_root_args(words.get(1..redirect)?, selected_root)?,
                        CommandExecutionMode::ShellRequired,
                        vec![expected_write],
                    )
                }
                None => (
                    portable_root_args(words.get(1..)?, selected_root)?,
                    CommandExecutionMode::Direct,
                    Vec::new(),
                ),
            };
            if args.is_empty() {
                return None;
            }
            Some(command_spec(
                "ripr:agent:verify",
                CommandRole::Verify,
                execution_mode,
                args,
                expected_writes,
                command.to_string(),
            ))
        }
        Some("packet") | Some("brief") => {
            let route = if words[2] == "packet" {
                AgentArtifactRoute::Packet
            } else {
                AgentArtifactRoute::Brief
            };
            // FIX (round-1 review): the display is only granted typed
            // authority when it is byte-canonically shaped — exactly the
            // producer argv (stdout form, or the redirect form) with no
            // missing, extra, or reordered flags.
            // Values are matched positionally — exactly how the agent CLI
            // parses them (cli/parse::expect_value accepts any token,
            // dash-prefixed included) — so dash-prefixed roots, seam ids,
            // and output paths keep typed recovery (round-3 review).
            let flags_in_position = words.len() >= 8
                && words[3] == "--root"
                && words[5] == "--seam-id"
                && words[7] == "--json";
            let stdout_shape = words.len() == 8 && flags_in_position;
            let redirect_shape = words.len() == 10 && flags_in_position && words[8] == ">";
            if !stdout_shape && !redirect_shape {
                return None;
            }
            let redirect = words.iter().position(|word| word == ">");
            let (role, execution_mode, args, expected_writes) = match redirect {
                Some(redirect) => {
                    if redirect + 2 != words.len() {
                        return None;
                    }
                    let out_path = words.get(redirect + 1)?.as_str();
                    // Issue #3872: the rendered redirect target is absolute;
                    // recovery keeps the root-relative write when it falls
                    // under the command's own --root value.
                    // Review #3938: the value must sit strictly before the
                    // redirect — a `--root` with no value falls back to `.`
                    // instead of parsing `>` as the root.
                    let root = words
                        .get(1..redirect)?
                        .iter()
                        .position(|word| word == "--root")
                        .and_then(|at| {
                            if 1 + at + 1 < redirect {
                                words.get(1 + at + 1)
                            } else {
                                None
                            }
                        })
                        .map(String::as_str)
                        .unwrap_or(".");
                    let expected_write =
                        relativize_write_against_root(root, out_path, selected_root)?;
                    (
                        CommandRole::Regeneration,
                        CommandExecutionMode::ShellRequired,
                        portable_root_args(words.get(1..redirect)?, selected_root)?,
                        vec![expected_write],
                    )
                }
                None => (
                    CommandRole::Inspection,
                    CommandExecutionMode::Direct,
                    portable_root_args(words.get(1..)?, selected_root)?,
                    Vec::new(),
                ),
            };
            if args.is_empty() || args.iter().any(|arg| arg == "--out") {
                return None;
            }
            // FIX (round-4 review): a recovered spec passes the same
            // validation a producer spec must - a traversing or absolute
            // expected write stays legacy-string-only instead of gaining
            // typed authority.
            let spec = command_spec(
                route.command_id(),
                role,
                execution_mode,
                args,
                expected_writes,
                command.to_string(),
            );
            if spec.validate().is_err() {
                return None;
            }
            Some(spec)
        }
        Some("receipt") => {
            let args = portable_root_args(words.get(1..)?, selected_root)?;
            if args.is_empty() || args.iter().any(|arg| arg == ">") {
                return None;
            }
            let mut expected_writes = Vec::new();
            let mut out_seen = false;
            for (index, arg) in args.iter().enumerate() {
                if arg != "--out" {
                    continue;
                }
                if out_seen {
                    return None;
                }
                let out_path = args.get(index + 1)?;
                if out_path.is_empty() || out_path == ">" {
                    return None;
                }
                expected_writes.push(out_path.clone());
                out_seen = true;
            }
            Some(command_spec(
                "ripr:agent:receipt",
                CommandRole::Receipt,
                CommandExecutionMode::Direct,
                args,
                expected_writes,
                command.to_string(),
            ))
        }
        _ => None,
    }
}

fn command_spec_id(value: &str) -> CommandId {
    CommandId::parse(value)
        .unwrap_or_else(|_| CommandId::from_stored(format!("ripr:producer:wire-rejected:{value}")))
}

fn command_spec(
    command_id: &str,
    role: CommandRole,
    execution_mode: CommandExecutionMode,
    args: Vec<String>,
    expected_writes: Vec<String>,
    display: String,
) -> CommandSpec {
    CommandSpec {
        schema_version: CommandSpec::SCHEMA_VERSION.to_string(),
        command_id: command_spec_id(command_id),
        role,
        execution_mode,
        program: "ripr".to_string(),
        args,
        cwd: ".".to_string(),
        env_set: Vec::new(),
        env_passthrough: Vec::new(),
        environment_policy: EnvironmentPolicy::Clean,
        stdin: StdinPolicy::Null,
        timeout_ms: 120_000,
        cancellation: CancellationPolicy::Allowed,
        network_policy: NetworkPolicy::Forbidden,
        expected_result_parser: ExpectedResultParser::DeclaredJson,
        expected_exit_codes: vec![0],
        expected_writes,
        cost_class: CommandCostClass::Unknown,
        platforms: vec![
            CommandPlatform::Linux,
            CommandPlatform::Macos,
            CommandPlatform::Windows,
        ],
        display,
        authority_boundary: match role {
            CommandRole::Verify => CommandAuthorityBoundary::VerificationRouteOnly,
            CommandRole::Receipt => CommandAuthorityBoundary::ReceiptRouteOnly,
            CommandRole::Regeneration => CommandAuthorityBoundary::RegenerationRouteOnly,
            CommandRole::Inspection => CommandAuthorityBoundary::InspectionRouteOnly,
            CommandRole::TargetedRerun => CommandAuthorityBoundary::TargetedRerunRouteOnly,
            CommandRole::RepairStart => CommandAuthorityBoundary::RepairStartRouteOnly,
        },
    }
}

/// The one value `text` spells, when `text` is exactly what
/// `loop_commands::shell_arg` writes for it. Unlike [`shell_words_for`] this
/// also reads a quoted `;`, `&` or `$`, which a directory name can hold.
pub(crate) fn rendered_shell_arg(text: &str) -> Option<String> {
    let value = if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        inner.replace(r"'\''", "'")
    } else if let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        inner.replace("\"\"", "\"")
    } else {
        text.to_string()
    };
    (crate::agent::loop_commands::shell_arg(&value) == text).then_some(value)
}

fn shell_words(command: &str) -> Option<Vec<String>> {
    shell_words_for(command, cfg!(windows))
}

/// Pure host-parameterised core of [`shell_words`], so both hosts' parse
/// semantics are testable on any machine. The recovery parser must agree with
/// the renderer (`loop_commands::shell_arg`) on the host ripr runs on, or a
/// rendered token cannot round-trip (#3231, #7729). `pub(crate)` so test
/// helpers measuring rendered commands against the same contract do not fork
/// a third parser (#8152 review).
pub(crate) fn shell_words_for(command: &str, windows: bool) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut chars = command.chars().peekable();
    while let Some(character) = chars.next() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match (quote, character) {
            // #3231: inside single quotes a backslash is literal — the
            // renderer (`loop_commands::shell_arg`) documents bash
            // single-quote semantics, and the recovery parser must agree or
            // a single-quoted Windows-like token cannot round-trip. Outside
            // single quotes the backslash keeps its escape meaning on bash
            // (unquoted and double-quoted behavior); on Windows the
            // unquoted form is a literal separator (see below).
            (Some('\''), '\\') => current.push(character),
            // #7729: on Windows the renderer quotes with double quotes, in
            // which cmd.exe and PowerShell keep a backslash literal; the
            // parser must agree or a rendered Windows-path token loses its
            // separators to escape consumption. #8152 review: the renderer
            // doubles a trailing backslash run before the closing quote
            // (the native argv parser would else read `\"` as an escaped
            // quote), so an even run immediately before a quote decodes to
            // half as many literal separators and the quote closes; any
            // other backslash stays literal.
            (Some('"'), '\\') if windows => {
                let mut run = 1;
                while chars.peek() == Some(&'\\') {
                    let _ = chars.next();
                    run += 1;
                }
                if chars.peek() == Some(&'"') && run % 2 == 0 {
                    current.push_str(&"\\".repeat(run / 2));
                    quote = None;
                    let _ = chars.next();
                } else {
                    current.push_str(&"\\".repeat(run));
                }
            }
            // #7729: cmd.exe escapes an interior double quote by doubling
            // it; the pair is one literal quote in the argument, not a
            // close-then-reopen of the quoting region.
            (Some('"'), '"') if windows && chars.peek() == Some(&'"') => {
                current.push('"');
                let _ = chars.next();
            }
            // Unquoted backslash is a bash escape, but on the Windows
            // console it is a literal separator: cmd.exe and PowerShell
            // keep it (only backtick escapes there), and the #7729
            // renderer emits it literally. Treating it as an escape on
            // Windows mangles a pasted native root (a drive-letter root with
            // backslash separators becomes one `Prefix`-carrying relative
            // token), so the safety check cannot tell an inside root from a
            // foreign one. Bash keeps the escape meaning, including inside
            // double quotes.
            (None, '\\') if windows => current.push(character),
            (_, '\\') => escaped = true,
            (Some(active), value) if value == active => quote = None,
            (Some(_), ';' | '&' | '|' | '<' | '>' | '`' | '$') => {
                return None;
            }
            (Some(_), value) => current.push(value),
            (None, '\'' | '"') => quote = Some(character),
            (None, value) if value.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            (None, '>') => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                words.push(">".to_string());
            }
            (None, value) => current.push(value),
        }
    }
    if escaped || quote.is_some() {
        return None;
    }
    if !current.is_empty() {
        words.push(current);
    }
    Some(words)
}

/// Shared role/boundary coherence assertion for the route specs.
#[cfg(test)]
fn ensure_role(
    spec: &crate::domain::CommandSpec,
    role: crate::domain::CommandRole,
    boundary: crate::domain::CommandAuthorityBoundary,
) -> Result<(), String> {
    if spec.role != role || spec.authority_boundary != boundary {
        return Err(format!(
            "spec `{}` carried role/boundary {:?}/{:?}, expected {:?}/{:?}",
            spec.command_id, spec.role, spec.authority_boundary, role, boundary
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
