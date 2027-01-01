mod format;
mod mode;
mod value;

use crate::cli::command::CliCommand;
use std::io::IsTerminal;

pub(crate) use format::parse_format;
pub(crate) use mode::parse_mode;
pub(crate) use value::{
    default_output_under_root, expect_path_value, expect_value, missing_value, reconcile_root,
    reconcile_value, refuse_conflicting_repeats, refuse_conflicting_repeats_aliased,
};

/// The parse-time conflict error for a command whose synopsis offers
/// `[--base REV|--diff PATH]` when both flags are given explicitly (#4319).
///
/// The diff loader gives `--diff` precedence and never validates `--base`
/// beside it, so both flags on one command line analyzed one input while
/// appearing to assert the other. The phrasing follows `check`'s existing
/// conflict errors (`commands/check.rs`): name the command and both flags,
/// then say to pass one. Only the fresh-run path raises this; beside
/// `--from`, both flags are assertions verified against the recording
/// (RIPR-SPEC-0140), not alternative diff sources.
pub(crate) fn base_with_diff_conflict_error(command: &str) -> String {
    crate::cli::usage_refusal::conflicting_flags(
        "--base",
        &format!(
            "{command} --base cannot be combined with --diff: --base and --diff are alternative diff sources; pass one"
        ),
    )
}

/// One-line stderr disclosure printed by the CLI adapters before ripr blocks
/// reading a diff from an attached terminal (`--diff -` typed at a prompt
/// rather than piped) (#4319). The documented example is `git diff
/// origin/main | ripr check --diff -`; running the right half alone used to
/// look like a silent hang.
///
/// This lives at the cli boundary on purpose: the analysis loader
/// (`analysis::diff::load`) must stay silent so a library caller of
/// `check_workspace` with `diff_file: Some("-")` never receives CLI-branded
/// text on the host's stderr. The piped or captured path must also stay
/// silent and byte-identical, hence the `IsTerminal` gate at the one
/// emission site below.
pub(crate) const ATTACHED_TERMINAL_STDIN_NOTE: &str = "ripr: reading the diff from the attached terminal; paste the diff and press Ctrl+Z then Enter on Windows, or Ctrl+D on Unix, to end input";

/// The pure disclosure decision for `--diff -` (#4319): the note is emitted
/// only when the process's stdin is an attached terminal. Keeping the
/// predicate pure lets the exact phrasing and both arms be pinned without a
/// tty; the piped arm additionally carries an end-to-end subprocess
/// guarantee in `tests/cli_smoke.rs`.
pub(crate) fn attached_terminal_stdin_note(stdin_is_terminal: bool) -> Option<&'static str> {
    stdin_is_terminal.then_some(ATTACHED_TERMINAL_STDIN_NOTE)
}

/// The one thin emission site shared by `check`, `explain`, and `context`:
/// each calls this right before dispatching a run that accepted `--diff -`.
/// Silent unless stdin is an attached terminal, so piped, redirected, and
/// captured stdin keep byte-identical output.
pub(crate) fn disclose_attached_terminal_stdin_read(diff_file: Option<&std::path::Path>) {
    emit_attached_terminal_stdin_note(diff_file, std::io::stdin().is_terminal(), |note| {
        eprintln!("{note}");
    });
}

fn emit_attached_terminal_stdin_note(
    diff_file: Option<&std::path::Path>,
    stdin_is_terminal: bool,
    mut emit: impl FnMut(&str),
) {
    if diff_file != Some(std::path::Path::new("-")) {
        return;
    }
    if let Some(note) = attached_terminal_stdin_note(stdin_is_terminal) {
        emit(note);
    }
}

/// Split every `--name=value` token into `--name` and `value` (#14292).
///
/// Each command parser matches whole tokens, so without this boundary
/// rewrite the near-universal `--format=json` spelling was refused as an
/// unknown argument on every command. The rewrite has one owner and runs
/// once on argv before global `--verbose` extraction, the JSON-refusal
/// request check and command dispatch, so every command family accepts
/// both spellings with identical meaning.
///
/// Only long flags whose name is ASCII alphanumerics and hyphens split, at
/// the first `=`; the value keeps any later `=`. An empty value
/// (`--root=`) becomes an empty value token, which the owning parser
/// refuses as it would `--root ""`. `argv[0]`, short flags, positional
/// values and every token after a literal `--` are left unchanged.
///
/// A documented switch is never split (`--quiet=false`, `--json=true`):
/// switches take no value, and splitting would turn `--quiet=false` into
/// `--quiet` plus a stray `false` that a command with a positional item
/// reads as that item, the opposite of what was typed. The intact token
/// reaches the command parser, which refuses it as an unknown argument
/// naming exactly what was typed. Whether a name is a switch comes from the
/// command help the `ripr help --json` flag inventory is built from, so the
/// rule follows the documented options rather than a second list.
///
/// A token right after a bare documented value-taking flag is that flag's
/// value and is never split: `--base --output=x` keeps `--output=x` as the
/// base, so the base owner refuses the option-shaped revision by name
/// instead of a stray `x` surfacing as an unknown argument.
#[doc(hidden)]
pub fn split_long_flag_values(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut literal = false;
    // The previous token when it was a bare long flag that may own this
    // token as its value. Its arity is looked up only when this token is
    // `--name=value`-shaped, so ordinary argv never pays for the help scan.
    let mut pending_flag: Option<String> = None;
    // Tokens before the command word are top-level flags (`--version`,
    // `--help`), which the version-precedence scan reads as a dash-led run;
    // splitting `--format=json` there would end that run early.
    let mut seen_command = false;
    for (index, arg) in args.into_iter().enumerate() {
        let previous = pending_flag.take();
        if !seen_command && index > 0 && !arg.starts_with('-') {
            seen_command = true;
        }
        if index == 0 || literal || !seen_command {
            out.push(arg);
            continue;
        }
        let value_position = long_flag_shape(&arg).is_some()
            && previous.is_some_and(|flag| documented_arity(&flag) == Some(true));
        if value_position {
            out.push(arg);
            continue;
        }
        if arg == "--" {
            literal = true;
            out.push(arg);
            continue;
        }
        match long_flag_value(&arg) {
            Some((name, value)) => {
                out.push(name.to_string());
                out.push(value.to_string());
            }
            None => {
                if arg.starts_with("--") && !arg.contains('=') {
                    pending_flag = Some(arg.clone());
                }
                out.push(arg);
            }
        }
    }
    out
}

fn long_flag_value(arg: &str) -> Option<(&str, &str)> {
    let (name, value) = long_flag_shape(arg)?;
    // Global switches are not in per-command option lists, so they are named
    // here: `--verbose=check` must not become `--verbose check` and run check.
    if GLOBAL_SWITCHES.contains(&name) {
        return None;
    }
    (documented_arity(name) != Some(false)).then_some((name, value))
}

/// Switches every command accepts outside its own documented options.
const GLOBAL_SWITCHES: [&str; 3] = ["--verbose", "--help", "--version"];

/// `--name=value` with a name of ASCII alphanumerics and hyphens, split at
/// the first `=`.
fn long_flag_shape(arg: &str) -> Option<(&str, &str)> {
    let (name, value) = arg.split_once('=')?;
    let bare = name.strip_prefix("--")?;
    let mut chars = bare.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || c == '-');
    (first_ok && rest_ok).then_some((name, value))
}

/// How the command helps document `name`: `Some(true)` when any help
/// documents it as taking a value, `Some(false)` when every help that
/// documents it documents a switch, `None` when no help documents it. Only
/// consulted around `--name=value` tokens, so ordinary argv never pays for
/// the help scan.
fn documented_arity(name: &str) -> Option<bool> {
    let mut documented = None;
    for entry in super::command_catalog::catalog() {
        let Some(body) = super::help::help_text_for(entry.path) else {
            continue;
        };
        for flag in super::help_flags::flags_for(entry.path, body) {
            if flag.name == name {
                if flag.takes_value {
                    return Some(true);
                }
                documented = Some(false);
            }
        }
    }
    documented
}

/// Extract every global `-v`/`--verbose` occurrence from argv, reporting
/// whether at least one was present (#5009).
///
/// This is the single owner of the global-flag stripping rule. The CLI
/// dispatch (`cli::run`) and the binary startup route (`startup.rs`, which
/// must strip before MCP routing) both call it, so the same global flag
/// obeys one rule on every command family: all occurrences are removed in
/// one pass and a repeat is idempotent (`ripr -v -v check` behaves exactly
/// like `ripr -v check`, matching the MCP route's long-standing behavior).
///
/// Value-position boundary, disclosed on the exhaustive help reference
/// (`ripr help --all`): extraction runs before every command parser and is
/// deliberately flag-arity blind — routing the global flag through each
/// command's parser is a non-goal — so a `-v`/`--verbose` token is always
/// the global flag and can never be consumed as another flag's value.
/// `ripr check --base -v` therefore enables verbose and lets `check`
/// report its own `missing value for --base`. Inferring arity from the
/// previous token instead would break the appended-position contract for
/// boolean flags (`ripr check --quiet -v`, `ripr mcp --stdio -v`), which
/// is the common real usage; the documented limitation is the honest
/// boundary.
#[doc(hidden)]
pub fn extract_global_verbose(args: &mut Vec<String>) -> bool {
    let before = args.len();
    args.retain(|arg| arg != "--verbose" && arg != "-v");
    args.len() != before
}

/// Whether argv requests the package version before a top-level command.
///
/// Only leading flags participate. A command-local contract such as
/// `ripr lsp --version` must continue to reach that command.
#[doc(hidden)]
pub fn top_level_version_requested(args: &[String]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|arg| arg.starts_with('-'))
        .any(|arg| matches!(arg.as_str(), "--version" | "-V"))
}

pub(super) fn parse_args(args: Vec<String>) -> Result<CliCommand, String> {
    // Version is a process-level identity query. Resolve it before dispatch so
    // an output-looking flag (or a help-looking flag) cannot turn a version
    // request into analysis/help output. The CLI dispatch handles `--verbose`
    // separately; keeping this precedence in the parser makes the same rule
    // hold for library callers and installed-binary invocations.
    if top_level_version_requested(&args) {
        // Leading flags keep that precedence, but a word after them is a
        // command or a slip the version query would silently discard
        // (#15985), as `--help --all` refuses extras (#9867).
        if let Some(extra) = args.iter().skip(1).find(|arg| !arg.starts_with('-')) {
            let message = format!(
                "usage: ripr --version (this route accepts no other arguments, and {extra:?} follows it); drop {extra:?} to print the version, or run `ripr --help` to list commands"
            );
            // A JSON-requested run gets the stray-positional document.
            super::usage_refusal::note_unknown_argument(extra, &message, "ripr --help");
            return Err(message);
        }
        return Ok(CliCommand::Version);
    }

    let command = args.get(1).map(|s| s.as_str());
    let command_args = args.get(2..).map_or_else(Vec::new, <[String]>::to_vec);
    CliCommand::from_parts(command, command_args)
}

#[cfg(test)]
mod tests;
