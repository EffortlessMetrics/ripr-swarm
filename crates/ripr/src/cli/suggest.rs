//! Shared "did you mean" support for unrecognized CLI arguments.
//!
//! `ripr` already suggested the nearest command for an unknown *command*
//! (`ripr chekc` -> "Did you mean `check`?"), but an unknown *flag* produced a
//! bare `unknown check argument "--forma"` with no suggestion and no pointer to
//! the command's help. A mistyped flag is the more common slip, because there
//! are far more flags than commands.
//!
//! The candidate flags are read out of the command's own help text rather than
//! from a hand-maintained list, so a suggestion can never name a flag that
//! `ripr <command> --help` does not document, and adding a flag to help makes
//! it suggestible with no second edit.

use crate::accepted_value::closest;
use crate::cli::help;
use crate::cli::usage_refusal;

/// The help route an argument error for `command` points at. `check`'s
/// default help is a one-screen summary that omits advanced flags, so a
/// mistyped option there is sent to the exhaustive reference.
///
/// Shared owner for every CLI pointer: hand-written argument errors route
/// through this too (#13237), so a command can never name `ripr help` (the
/// top-level overview) where its own options live behind
/// `ripr <command> --help`.
pub(crate) fn help_pointer(command: &str) -> String {
    if command == "check" {
        "ripr check --help --all".to_string()
    } else {
        format!("ripr {command} --help")
    }
}

/// Build the error for an unrecognized argument to `command`.
///
/// `command` is the space-separated command path as the user would type it
/// (`"check"`, `"agent brief"`, `"policy readiness"`), which is also what the
/// help pointer names. Every `ripr` command path accepts `--help` directly;
/// `check` points at `--help --all` (see [`help_pointer`]).
pub(crate) fn unknown_argument(command: &str, arg: &str) -> String {
    let pointer = help_pointer(command);
    let message = unknown_argument_message(command, arg, &pointer);
    // #11584: the typed code and token travel to the JSON-requested boundary.
    usage_refusal::note_unknown_argument(arg, &message, &pointer);
    message
}

fn unknown_argument_message(command: &str, arg: &str, pointer: &str) -> String {
    // `--version` is a process-level identity query scoped to the top level
    // (`parse.rs`); a subcommand that does not implement its own version
    // contract rejects it. Naming the spelling that works (#4318) beats
    // pointing only at the command's help, and no flag suggestion competes:
    // the user asked for the version, not a similar flag.
    if matches!(arg, "--version" | "-V") && !implements_local_version(command) {
        return format!(
            "unknown {command} argument {arg:?}. `ripr --version` reports the binary version. Run `{pointer}`."
        );
    }
    // `git diff --staged`/`--cached` muscle memory: `ripr check` has no
    // index-only mode and no near flag, so the bare refusal named nothing.
    // Name what check already reads and the exact staged-only spelling.
    if command == "check" && matches!(arg, "--staged" | "--cached") {
        return format!(
            "unknown {command} argument {arg:?}. `ripr check` already reads staged and \
             unstaged changes together; to limit findings to the staged lines run \
             `git diff --cached | ripr check --diff -` (source is still read from the \
             working tree). Run `{pointer}`."
        );
    }
    // `ripr explain` prints prose only; its JSON twin is `ripr context` with
    // the same selector (#17342). The bare refusal named no route to JSON.
    if command == "explain" && arg == "--json" {
        return format!(
            "unknown {command} argument {arg:?}. `ripr explain` prints prose; for the same \
             finding as JSON run `ripr context --at <finding-id>` (output is always JSON). \
             Run `{pointer}`."
        );
    }
    // A switch given a value (`--quiet=false`, `--json=true`) is refused, but
    // "unknown argument" reads as if the flag did not exist. Say that it is a
    // switch and which two spellings work.
    if let Some(switch) = switch_given_value(command, arg) {
        return format!(
            "unknown {command} argument {arg:?}. `{switch}` is a switch and takes no value: \
             write `{switch}` alone; a switch is on when present and off when absent. Run `{pointer}`."
        );
    }
    // Two spellings for one idea across commands (`--pr-number` on
    // pr-ledger, `--pull-request` on pr-comments): edit distance cannot link
    // them, so the bare refusal named nothing (#17342).
    if let Some(synonym) = synonym_flag(command, arg) {
        return format!(
            "unknown {command} argument {arg:?}. This command spells it `{synonym}`. Run `{pointer}`."
        );
    }
    match closest_flag(command, arg) {
        Some(suggestion) => format!(
            "unknown {command} argument {arg:?}. Did you mean `{suggestion}`?{} Run `{pointer}`.",
            timeout_unit_note(arg, &suggestion)
        ),
        None => format!("unknown {command} argument {arg:?}. Run `{pointer}`."),
    }
}

/// Flag pairs that mean the same thing on different commands. Each command
/// documents one spelling; a user carrying the other over is told the
/// spelling this command takes. Only a pair member the command actually
/// documents is ever suggested.
const FLAG_SYNONYMS: &[(&str, &str)] = &[
    ("--pull-request", "--pr-number"),
    ("--head-sha", "--head"),
    ("--finding", "--at"),
];

fn synonym_flag(command: &str, arg: &str) -> Option<&'static str> {
    let typed = flag_name(arg);
    let mut candidates = FLAG_SYNONYMS.iter().filter_map(|(left, right)| {
        if typed == *left {
            Some(*right)
        } else if typed == *right {
            Some(*left)
        } else {
            None
        }
    });
    let owner = flag_owner(command);
    let help_text = help::help_text_for(owner)?;
    let documented = known_flags(owner, help_text);
    candidates.find(|candidate| documented.contains(candidate))
}

/// `check` takes its deadlines in seconds (`--timeout`, `--git-timeout`)
/// while `pilot`, `gate` and `review-comments` take `--timeout-ms`. A user
/// who carries `--timeout-ms 5000` over to `check` and follows the bare
/// suggestion would ask for 5000 seconds, so name the unit when the
/// suggestion crosses between the two spellings.
fn timeout_unit_note(arg: &str, suggestion: &str) -> &'static str {
    const SECONDS_FLAGS: [&str; 2] = ["--timeout", "--git-timeout"];
    let typed = arg.split_once('=').map_or(arg, |(flag, _)| flag);
    if typed.ends_with("-ms") && SECONDS_FLAGS.contains(&suggestion) {
        " It takes seconds, not milliseconds."
    } else if SECONDS_FLAGS.contains(&typed) && suggestion.ends_with("-ms") {
        " It takes milliseconds, not seconds."
    } else {
        ""
    }
}

/// Commands whose `--version` is a command-local contract, so the top-level
/// hint would be wrong. `ripr lsp --version` reports the sidecar server's
/// own version and is accepted by that command's parser.
fn implements_local_version(command: &str) -> bool {
    command == "lsp"
}

/// Build the error for an unrecognized enum-style *value* (`--format yaml`).
///
/// Delegates to the shared [`crate::accepted_value`] authority so `output` and
/// `app` parsers produce identical wording without importing this adapter.
pub(crate) fn unknown_value(label: &str, value: &str, accepted: &[&str]) -> String {
    let message = crate::accepted_value::unknown_value(label, value, accepted);
    usage_refusal::note_unknown_value(value, &message, None);
    message
}

/// Build the error for an unrecognized `ripr check --format` value.
///
/// The check format catalog carries 23 entries; a first-run typo should meet
/// the handful of formats that answer "how do I read the output" plus a
/// pointer to the exhaustive reference, not a wall of badge/repo report
/// names (#9359). The near-miss suggestion still names the fix when one
/// format is close enough (#4318).
pub(in crate::cli) fn unknown_format_value(value: &str, accepted: &[&str]) -> String {
    let message = unknown_format_message(value, accepted);
    usage_refusal::note_unknown_value(value, &message, Some("ripr check --help --all"));
    message
}

fn unknown_format_message(value: &str, accepted: &[&str]) -> String {
    match closest(value, accepted.iter().copied()) {
        Some(suggestion) => format!(
            "unknown format {value:?}. Did you mean `{suggestion}`? \
             Run `ripr check --help --all` for every accepted format."
        ),
        None => format!(
            "unknown format {value:?}. Common analysis formats: \
             human, human-full, json, github, sarif. \
             Run `ripr check --help --all` for every accepted format."
        ),
    }
}

/// How a flag typed where a command belongs (`ripr --base main`) relates to
/// the flags `command` documents. The top-level error uses this so its
/// placement example never names a spelling `command` would then reject.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FlagPlacement {
    /// `command` documents the flag as typed.
    Documented,
    /// `command` documents a near spelling; the payload is that flag.
    Near(String),
    /// `command` documents nothing close to it.
    Unknown,
}

/// Flags a command documents only as a modifier of `--help`. The parser
/// rejects them on their own (`ripr check --all`), so a placement example
/// must not name one.
pub(crate) const HELP_ONLY_FLAGS: &[&str] = &["--all"];

/// The flag name of a typed option: `--root=.` names `--root`
/// (RIPR-SPEC-0438 accepts the `--name=value` spelling after a command).
pub(crate) fn flag_name(arg: &str) -> &str {
    match arg.split_once('=') {
        Some((name, _)) if name.starts_with("--") => name,
        _ => arg,
    }
}

pub(crate) fn flag_placement(command: &str, arg: &str) -> FlagPlacement {
    let arg = flag_name(arg);
    let Some(help_text) = help::help_text_for(command) else {
        return FlagPlacement::Unknown;
    };
    let runnable: Vec<&str> = known_flags(command, help_text)
        .into_iter()
        .filter(|flag| !HELP_ONLY_FLAGS.contains(flag))
        .collect();
    if runnable.contains(&arg) {
        return FlagPlacement::Documented;
    }
    // Only flag-shaped input gets a flag suggestion (see `closest_flag`).
    if !arg.starts_with('-') {
        return FlagPlacement::Unknown;
    }
    match closest(arg, runnable.into_iter()) {
        Some(flag) => FlagPlacement::Near(flag.to_string()),
        None => FlagPlacement::Unknown,
    }
}

/// The switch `arg` names when it is `--switch=value` and `--switch` is one
/// `command` itself accepts bare: the global `--verbose`, or a flag the
/// command's own help section lists and documents as taking no value.
///
/// A help body shared by a family (`baseline`) documents sibling flags, so
/// the name must also be in [`known_flags`], which is scoped to this
/// command's section and usage lines. A help-only modifier (`--all`) is not
/// accepted on its own, so it is never offered as a bare spelling.
fn switch_given_value<'a>(command: &str, arg: &'a str) -> Option<&'a str> {
    let (name, _) = arg.split_once('=')?;
    if !name.starts_with("--") {
        return None;
    }
    if name == "--verbose" {
        return Some(name);
    }
    if HELP_ONLY_FLAGS.contains(&name) {
        return None;
    }
    let command = flag_owner(command);
    let help_text = help::help_text_for(command)?;
    let own = known_flags(command, help_text).contains(&name);
    let is_switch = super::help_flags::flags_for(command, help_text)
        .iter()
        .any(|flag| flag.name == name && !flag.takes_value);
    (own && is_switch).then_some(name)
}

/// Flags on a bare `ripr gate` are `gate evaluate`'s (#7740), and its
/// errors keep the `gate` label. Mining under that label would own both
/// usage lines and so propose `gate check`'s `--base` to a parser that
/// rejects it (#14086).
fn flag_owner(command: &str) -> &str {
    match command {
        "gate" => "gate evaluate",
        "start-here" => "first-pr",
        _ => command,
    }
}

fn closest_flag(command: &str, arg: &str) -> Option<String> {
    // Only flag-shaped input gets a flag suggestion. A stray positional value
    // is a different mistake, and proposing `--out` for `report.json` would be
    // noise.
    if !arg.starts_with('-') {
        return None;
    }
    let command = flag_owner(command);
    let help_text = help::help_text_for(command)?;
    // #2583 review: never answer a rejected flag with itself. Section scoping
    // removes the known way this happened (a shared help body offering a
    // sibling subcommand's flag), but "did you mean the thing you just typed?"
    // is nonsense from any source, so it is excluded structurally rather than
    // left to depend on the scoping tables staying correct.
    //
    // A help-only modifier is no answer either: `ripr check --al` once
    // suggested `--all`, which check then rejects without `--help` (#15201).
    // The help pointer already names the working `--help --all` spelling.
    closest(
        arg,
        known_flags(command, help_text)
            .into_iter()
            .filter(|flag| *flag != arg && !HELP_ONLY_FLAGS.contains(flag)),
    )
    .map(str::to_string)
}

/// Scan a help text for the flags it documents.
///
/// A flag is documented when it opens an Options line (e.g.
/// `  --format FORMAT    Output format. ...`) or appears on a usage line owned
/// by this command (`Usage: ripr explain [--base REV|--diff PATH] ...`). That
/// is the same documented-surface definition the flag/help parity gate's
/// `extract_flags` applies in `help.rs`, so a flag the gate counts as
/// documented is suggestible here with no second edit. Prose and examples
/// document nothing: a mention inside another option's essay (`--perl-facts`
/// inside check's `--write-artifact` entry) stays undiscoverable, in both
/// miners.
///
/// Usage candidates are scoped to the command's own usage lines so shared
/// help bodies (baseline, policy, reports, assistant-loop) keep sibling flags
/// out of each other's candidate sets: the parser rejects a sibling's flag,
/// so proposing it would be a wrong suggestion. The Options mining below
/// keeps its existing section scoping for the same reason.
pub(in crate::cli) fn known_flags<'a>(command: &str, help_text: &'a str) -> Vec<&'a str> {
    let section = option_section(command);
    let mut in_section = section.is_none();
    let mut in_usage_block = false;
    let mut form_owned = false;
    let mut flags = Vec::new();
    for line in help_text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("Usage:") {
            in_usage_block = true;
            form_owned = usage_line_belongs_to_command(line, command);
            if form_owned {
                collect_usage_flags(line, &mut flags);
            }
            continue;
        }
        // Wrapped usage blocks list one `ripr <command>` line per sibling
        // until the first line that is neither — the same block discipline
        // the parity gate's extractor applies.
        if in_usage_block && trimmed.starts_with("ripr ") {
            form_owned = usage_line_belongs_to_command(line, command);
            if form_owned {
                collect_usage_flags(line, &mut flags);
            }
            continue;
        }
        // A long form wraps onto indented continuation lines that belong to
        // the form above (#17342).
        if in_usage_block && is_usage_continuation(line) {
            if form_owned {
                collect_usage_flags(line, &mut flags);
            }
            continue;
        }
        in_usage_block = false;
        if let Some(section) = section {
            if line == section {
                in_section = true;
                continue;
            }
            if in_section && line.ends_with(" options:") {
                break;
            }
        }
        if !in_section {
            continue;
        }
        if !line.starts_with(' ') {
            continue;
        }
        if !trimmed.starts_with("--") {
            continue;
        }
        // One flag opens the line; a comma after it continues a list of
        // flags that share one description (`--root, --label, --out`), so
        // every member is documented, not only the first (#14086).
        for token in trimmed.split_whitespace() {
            if !token.starts_with("--") {
                break;
            }
            let flag = token.split(['=', ',']).next().unwrap_or(token);
            // `--` alone is the end-of-options separator, not a suggestible flag.
            if flag.len() > 2 && !flags.contains(&flag) {
                flags.push(flag);
            }
            if !token.ends_with(',') {
                break;
            }
        }
    }
    flags
}

/// Collect `--flag` tokens from a usage-block line owned by `command`.
///
/// The line must name the command path as the user types it (`ripr explain`,
/// `ripr baseline create`) with a name boundary after it, so a shared body's
/// sibling usage lines (`ripr agent verify-execute` next to
/// `ripr agent verify`) do not leak flags into each other's candidate sets.
/// Token rules mirror the parity gate's usage scanner in `help.rs`: `--`
/// preceded by the line start, whitespace, `[`, `(`, or `|`, so bracketed and
/// alternation forms like `[--base REV|--diff PATH]` are covered.
/// The caller has already checked, with [`usage_line_belongs_to_command`],
/// that the line (or the form a continuation line wraps) is the command's own.
fn collect_usage_flags<'a>(line: &'a str, flags: &mut Vec<&'a str>) {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        if bytes[index] != b'-' || bytes[index + 1] != b'-' {
            index += 1;
            continue;
        }
        let previous_ok =
            index == 0 || matches!(bytes[index - 1], b' ' | b'\t' | b'[' | b'(' | b'|');
        if !previous_ok {
            index += 1;
            continue;
        }
        let mut end = index + 2;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
        {
            end += 1;
        }
        let token = &line[index..end];
        // `--` alone ends options; it is not a suggestible flag.
        if token.len() > 2 && !flags.contains(&token) {
            flags.push(token);
        }
        index = end;
    }
}

/// Whether a usage-block line continues the wrapped form above it: indented,
/// and opening with an optional group, alternation, placeholder or flag
/// rather than a new `ripr …` form (#17342).
pub(in crate::cli) fn is_usage_continuation(line: &str) -> bool {
    let trimmed = line.trim_start();
    line.starts_with(' ') && trimmed.starts_with(['[', '(', '<', '|', '-'])
}

/// Whether a usage-block line carries this command's own syntax.
///
/// Whole-body mining passes an empty command (a test aid that deliberately
/// sweeps every Options line); with no owner to scope to, no usage line
/// qualifies.
pub(in crate::cli) fn usage_line_belongs_to_command(line: &str, command: &str) -> bool {
    if command.is_empty() {
        return false;
    }
    let needle = format!("ripr {command}");
    let mut from = 0usize;
    while let Some(relative) = line[from..].find(&needle) {
        let after = from + relative + needle.len();
        let boundary_ok = after >= line.len()
            || line[after..]
                .chars()
                .next()
                .is_none_or(|next| !(next.is_alphanumeric() || next == '-' || next == '_'));
        if boundary_ok {
            return true;
        }
        from = after;
    }
    false
}

/// Return the options heading for help bodies shared by sibling commands.
///
/// The shared body is still useful for rendering `--help`, but mining the
/// whole body would let one sibling suggest another sibling's flag. Commands
/// with a single options section keep the existing full-body scan.
pub(in crate::cli) fn option_section(command: &str) -> Option<&'static str> {
    match command {
        "assistant-loop proof" => Some("Proof options:"),
        "assistant-loop health" => Some("Health options:"),
        "gate check" => Some("Check options:"),
        "gate" | "gate evaluate" => Some("Evaluate options:"),
        "baseline create" => Some("Create options:"),
        "baseline diff" => Some("Diff options:"),
        "baseline update" => Some("Update options:"),
        "policy readiness" => Some("Readiness options:"),
        "policy operations" => Some("Operations options:"),
        "policy history" => Some("History options:"),
        "policy promote" => Some("Promotion options:"),
        "policy preview-promote" => Some("Preview promotion options:"),
        "policy waiver-aging" => Some("Waiver aging options:"),
        "policy suppression-health" => Some("Suppression health options:"),
        "pr-comments existing" => Some("Existing options:"),
        "pr-comments plan" => Some("Plan options:"),
        "pr-comments requests" => Some("Requests options:"),
        "pr-comments summary" => Some("Summary options:"),
        "reports index" => Some("Index options:"),
        "reports ci-packet" => Some("CI packet options:"),
        "reports ci-summary" => Some("CI summary options:"),
        "reports gap-ledger" => Some("Gap ledger options:"),
        "reports kani" => Some("Kani result options:"),
        "reports ts-limitations" => Some("TypeScript limitation options:"),
        "reports ts-false-actionable" => Some("TypeScript false-actionable audit options:"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
