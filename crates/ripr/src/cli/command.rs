#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CliCommand {
    Help,
    /// `ripr help --all`: the exhaustive command reference.
    HelpAll,
    /// `ripr help workflow [name]`: bounded, non-executing workflow
    /// guidance (RIPR-SPEC-0189 / #4824). `None` lists the workflow
    /// identities; `Some(name)` renders one workflow.
    HelpWorkflow(Option<String>),
    /// `ripr help --json`: the versioned machine-readable command and
    /// workflow discovery document (RIPR-SPEC-0190 / #4825). Serializes the
    /// accepted typed catalogs only; never executes or inspects anything.
    HelpJson,
    Version,
    Init(Vec<String>),
    Config(Vec<String>),
    Pilot(Vec<String>),
    Outcome(Vec<String>),
    EvidenceHealth(Vec<String>),
    ReviewComments(Vec<String>),
    Gate(Vec<String>),
    Baseline(Vec<String>),
    Zero(Vec<String>),
    Policy(Vec<String>),
    PrLedger(Vec<String>),
    PrComments(Vec<String>),
    PrReview(Vec<String>),
    CoverageGrip(Vec<String>),
    AssistantLoop(Vec<String>),
    FirstPr(Vec<String>),
    /// The `start-here` alias of `first-pr`: same behavior, but refusals name
    /// the command the caller actually ran (#15249).
    StartHere(Vec<String>),
    FirstAction(Vec<String>),
    Reports(Vec<String>),
    Calibrate(Vec<String>),
    Receipt(Vec<String>),
    Feedback(Vec<String>),
    Agent(Vec<String>),
    Swarm(Vec<String>),
    Diff(Vec<String>),
    Check(Vec<String>),
    Explain(Vec<String>),
    Context(Vec<String>),
    Doctor(Vec<String>),
    Capabilities(Vec<String>),
    Completions(Vec<String>),
    Lsp(Vec<String>),
    PrSummary(Vec<String>),
    Annotations(Vec<String>),
    PrEvidence(Vec<String>),
    ImpactedEvidence(Vec<String>),
    RiprPlus(Vec<String>),
    Cache(Vec<String>),
    Rerun(Vec<String>),
    /// Catalog-visible spelling for the MCP stdio server. Startup routes
    /// `ripr mcp ...` to the MCP runtime before general CLI parsing so the
    /// server never runs CLI initialization; the variant exists so the
    /// command catalog stays exhaustive (#3525 review).
    Mcp(Vec<String>),
    /// Task-first repair façade (#6305): thin top-level commands over the
    /// RepairAttempt authority and the #6304 canonical next action.
    Repair(Vec<String>),
    Continue(Vec<String>),
    Status(Vec<String>),
}

impl CliCommand {
    pub(super) fn from_parts(arg: Option<&str>, command_args: Vec<String>) -> Result<Self, String> {
        match arg {
            // `--all` after a help request selects the exhaustive reference
            // rather than the one-screen overview (#1613). Accepted on both
            // spellings so neither `ripr --help --all` nor `ripr help --all`
            // is a surprising error; both routes are strict about trailing
            // arguments so an extra token is never silently discarded (#9867).
            Some("--help" | "-h") if wants_all(&command_args) => match command_args.len() {
                1 => Ok(Self::HelpAll),
                _ => Err(strict_route_usage("--help --all", &command_args[1..])),
            },
            None | Some("--help" | "-h") => Ok(Self::Help),
            // `ripr help` (no subcommand) prints the top-level help, identical
            // to `ripr --help`. `ripr help <command> [args...]` is the standard
            // CLI convention (git, cargo, kubectl) and is dispatched as
            // `ripr <command> --help [args...]` — i.e. the rest of the args are
            // preserved with `--help` prepended, so each command's existing
            // `--help` branch prints its own help. `help` followed by an
            // unknown topic still refuses, as an unknown help topic, so a
            // typo is not silently swallowed.
            Some("help") => {
                if wants_all(&command_args) {
                    return match command_args.len() {
                        1 => Ok(Self::HelpAll),
                        _ => Err(strict_route_usage("help --all", &command_args[1..])),
                    };
                }
                // `ripr help --json` is the versioned machine-discovery route
                // (RIPR-SPEC-0190 / #4825): strict grammar, exactly one flag.
                if command_args.first().is_some_and(|arg| arg == "--json") {
                    return match command_args.len() {
                        1 => Ok(Self::HelpJson),
                        _ => Err(strict_route_usage("help --json", &command_args[1..])),
                    };
                }
                // `ripr help workflow [name]` is the bounded workflow-discovery
                // route (RIPR-SPEC-0189): it intercepts before the
                // command-local rewrite because `workflow` is not a command.
                if command_args.first().is_some_and(|arg| arg == "workflow") {
                    return help_workflow_command(&command_args[1..]);
                }
                // A flag here is a slip on one of help's own two options. The
                // command-position rewrite below would answer `help --al`
                // with "options go after the command, e.g. `ripr check --al`",
                // advice that names a flag `check` does not have.
                if let Some(first) = command_args.first()
                    && let Some(error) = help_option_typo_error(first)
                {
                    return Err(error);
                }
                let (target, rest) = match command_args.split_first() {
                    Some((target, rest)) => (target.clone(), rest.to_vec()),
                    None => return Ok(Self::Help),
                };
                if let Some(error) = unknown_help_topic_error(&target) {
                    return Err(error);
                }
                if let Some(error) = help_leaf_extra_words_error(&target, &rest) {
                    return Err(error);
                }
                Self::from_parts(Some(&target), help_request_args(rest))
            }
            Some("--version" | "-V") => Ok(Self::Version),
            // Top-level command identity and aliases are owned by the catalog
            // (RIPR-SPEC-0184). Help/version stay here because they are flag
            // spellings and `help <command>` rewrites, not catalog rows.
            Some(command) => match crate::cli::command_catalog::resolve_top_level(command) {
                Some(entry) => {
                    reject_unsupported_extended_help(entry.dispatch, command, &command_args)?;
                    Ok(
                        match cli_command_from_dispatch(entry.dispatch, command_args) {
                            CliCommand::FirstPr(args) if command == "start-here" => {
                                CliCommand::StartHere(args)
                            }
                            other => other,
                        },
                    )
                }
                None => {
                    // `ripr --bogus check` typed a command after the stray
                    // option; `ripr --bogus` typed none (#15257).
                    let command_typed = command_args
                        .iter()
                        .any(|arg| crate::cli::command_catalog::resolve_top_level(arg).is_some());
                    Err(unknown_command_error(command, command_typed))
                }
            },
        }
    }
}

/// Whether a help request selects the exhaustive reference.
///
/// Deliberately only the **first** argument. Scanning all of them makes `--all`
/// swallow the rest of the help grammar: `ripr help check --all` would print the
/// global catalog instead of dispatching to `check --help`, and
/// `ripr help <typo> --all` would exit 0 with the catalog instead of the
/// unknown-command error the `from_parts` `help` arm promises. `--all` is a
/// modifier on *bare* help, so it has to be in the position bare help occupies;
/// the strict trailing-argument checks beside each `wants_all` call keep the
/// modifier from discarding anything after it (#9867).
fn wants_all(args: &[String]) -> bool {
    args.first().is_some_and(|arg| arg == "--all")
}

/// `--help --all` widens only `ripr check --help` to the exhaustive reference
/// (#8163): `check` parses the pair itself and owns that grammar. On every
/// other command the pair is a usage error naming the supported routes
/// (#9867), not a silent no-op that prints ordinary help while discarding
/// the flag. `command` is the top-level spelling and `args` the remaining
/// argv, so the error can name the exact route the user typed.
fn reject_unsupported_extended_help(
    dispatch: crate::cli::command_catalog::CommandDispatch,
    command: &str,
    args: &[String],
) -> Result<(), String> {
    use crate::cli::command_catalog::CommandDispatch;
    if dispatch == CommandDispatch::Check
        || !args.iter().any(|arg| arg == "--help" || arg == "-h")
        || !args.iter().any(|arg| arg == "--all")
    {
        return Ok(());
    }
    let words = args
        .iter()
        .take_while(|arg| !arg.starts_with('-'))
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let path = if words.is_empty() {
        command.to_string()
    } else {
        format!("{command} {words}")
    };
    Err(format!(
        "`ripr {path} --help --all` is not supported; extended help is available via \
         `ripr help --all` (or `ripr check --help --all` for check)"
    ))
}

/// `ripr help workflow [name]`: no flags are accepted on this route, the name
/// is optional, and a flag-shaped name is a usage error rather than an
/// unknown-workflow lookup so the two failure families stay distinct.
fn help_workflow_command(args: &[String]) -> Result<CliCommand, String> {
    match args {
        [] => Ok(CliCommand::HelpWorkflow(None)),
        [name] if !name.starts_with('-') => Ok(CliCommand::HelpWorkflow(Some(name.clone()))),
        _ => Err(
            "usage: ripr help workflow [<workflow-name>] (this route accepts no flags); drop the flags, or run `ripr help workflow` to list workflows".to_string(),
        ),
    }
}

/// The options `ripr help` itself accepts in first position.
const HELP_OPTIONS: &[&str] = &["--all", "--json"];

/// The error for a near miss on one of [`HELP_OPTIONS`], or `None` when the
/// token is not flag-shaped, is a top-level flag slip (`--hlep` keeps its
/// `--help` suggestion), or is close to neither option.
fn help_option_typo_error(arg: &str) -> Option<String> {
    if !arg.starts_with('-') || closest_flag(arg).is_some() {
        return None;
    }
    let option = crate::accepted_value::closest(arg, HELP_OPTIONS.iter().copied())?;
    let message =
        format!("unknown help argument {arg:?}. Did you mean `{option}`? Run `ripr --help`.");
    crate::cli::usage_refusal::note_unknown_argument(arg, &message, "ripr --help");
    Some(message)
}

/// Arguments for `ripr help <command> [words...] [flags...]` (#4378).
///
/// `--help` goes after the leading subcommand words, so `help agent repair`
/// dispatches as `agent repair --help` and reaches the subcommand's own help
/// instead of the parent overview. A subcommand-bearing parser matches its
/// first argument, so a prepended `--help` would always win there; an unknown
/// word now reaches that parser's unknown-subcommand error rather than
/// printing unrelated help. Flags keep their order after `--help`.
fn help_request_args(rest: Vec<String>) -> Vec<String> {
    let words = rest.iter().take_while(|arg| !arg.starts_with('-')).count();
    let mut injected = Vec::with_capacity(rest.len() + 1);
    let mut rest = rest.into_iter();
    injected.extend(rest.by_ref().take(words));
    injected.push("--help".to_string());
    injected.extend(rest);
    injected
}

/// Every top-level spelling the parser accepts. Derived from the command
/// catalog so typo suggestions cannot drift into a second list.
pub(super) fn known_commands() -> Vec<&'static str> {
    crate::cli::command_catalog::typo_suggestable_spellings()
}

fn cli_command_from_dispatch(
    dispatch: crate::cli::command_catalog::CommandDispatch,
    command_args: Vec<String>,
) -> CliCommand {
    use crate::cli::command_catalog::CommandDispatch;
    match dispatch {
        CommandDispatch::Help => CliCommand::Help,
        CommandDispatch::Init => CliCommand::Init(command_args),
        CommandDispatch::Config => CliCommand::Config(command_args),
        CommandDispatch::Pilot => CliCommand::Pilot(command_args),
        CommandDispatch::Outcome => CliCommand::Outcome(command_args),
        CommandDispatch::EvidenceHealth => CliCommand::EvidenceHealth(command_args),
        CommandDispatch::ReviewComments => CliCommand::ReviewComments(command_args),
        CommandDispatch::Gate => CliCommand::Gate(command_args),
        CommandDispatch::Baseline => CliCommand::Baseline(command_args),
        CommandDispatch::Zero => CliCommand::Zero(command_args),
        CommandDispatch::Policy => CliCommand::Policy(command_args),
        CommandDispatch::PrLedger => CliCommand::PrLedger(command_args),
        CommandDispatch::PrComments => CliCommand::PrComments(command_args),
        CommandDispatch::PrReview => CliCommand::PrReview(command_args),
        CommandDispatch::CoverageGrip => CliCommand::CoverageGrip(command_args),
        CommandDispatch::AssistantLoop => CliCommand::AssistantLoop(command_args),
        CommandDispatch::FirstPr => CliCommand::FirstPr(command_args),
        CommandDispatch::FirstAction => CliCommand::FirstAction(command_args),
        CommandDispatch::Reports => CliCommand::Reports(command_args),
        CommandDispatch::Calibrate => CliCommand::Calibrate(command_args),
        CommandDispatch::Receipt => CliCommand::Receipt(command_args),
        CommandDispatch::Feedback => CliCommand::Feedback(command_args),
        CommandDispatch::Agent => CliCommand::Agent(command_args),
        CommandDispatch::Swarm => CliCommand::Swarm(command_args),
        CommandDispatch::Diff => CliCommand::Diff(command_args),
        CommandDispatch::Check => CliCommand::Check(command_args),
        CommandDispatch::Explain => CliCommand::Explain(command_args),
        CommandDispatch::Context => CliCommand::Context(command_args),
        CommandDispatch::Doctor => CliCommand::Doctor(command_args),
        CommandDispatch::Capabilities => CliCommand::Capabilities(command_args),
        CommandDispatch::Completions => CliCommand::Completions(command_args),
        CommandDispatch::Lsp => CliCommand::Lsp(command_args),
        CommandDispatch::PrSummary => CliCommand::PrSummary(command_args),
        CommandDispatch::Annotations => CliCommand::Annotations(command_args),
        CommandDispatch::PrEvidence => CliCommand::PrEvidence(command_args),
        CommandDispatch::ImpactedEvidence => CliCommand::ImpactedEvidence(command_args),
        CommandDispatch::RiprPlus => CliCommand::RiprPlus(command_args),
        CommandDispatch::Cache => CliCommand::Cache(command_args),
        CommandDispatch::Rerun => CliCommand::Rerun(command_args),
        CommandDispatch::Mcp => CliCommand::Mcp(command_args),
        CommandDispatch::Repair => CliCommand::Repair(command_args),
        CommandDispatch::Continue => CliCommand::Continue(command_args),
        CommandDispatch::Status => CliCommand::Status(command_args),
    }
}

/// The usage refusal of a strict one-flag route (`--help --all`, `help --all`,
/// `help --json`). `extras` are the arguments after the route's own flag; the
/// first is recorded as a stray argument, so a JSON-requested run gets the
/// `cli_refusal` document the contract promises for that class (#16072).
pub(super) fn strict_route_usage(route: &str, extras: &[String]) -> String {
    let message = format!(
        "usage: ripr {route} (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands"
    );
    if let Some(extra) = extras.first() {
        crate::cli::usage_refusal::note_unknown_argument(extra, &message, "ripr --help");
    }
    message
}

fn unknown_command_error(command: &str, command_typed: bool) -> String {
    let message = unknown_command_message(command, command_typed);
    // #11584: typed code and token for a JSON-requested boundary. A stray
    // option with no command typed (`ripr --bogus`, `ripr help --bogus`) is an
    // unknown argument, not an unknown command: the prose already says
    // "unknown option", so the typed code must agree with it.
    if is_unplaced_unknown_option(command, command_typed) {
        crate::cli::usage_refusal::note_unknown_argument(command, &message, "ripr --help");
    } else {
        crate::cli::usage_refusal::note_unknown_command(command, &message);
    }
    message
}

/// The `unknown option` branch of [`unknown_command_message`]: a flag in
/// command position that is no top-level flag slip, no option `check` takes,
/// and is not followed by a typed command.
fn is_unplaced_unknown_option(command: &str, command_typed: bool) -> bool {
    !command_typed
        && command.starts_with('-')
        && closest_flag(command).is_none()
        && matches!(
            crate::cli::suggest::flag_placement("check", command),
            crate::cli::suggest::FlagPlacement::Unknown
        )
}

/// `ripr help <topic>` where the topic is a plain word that is neither a
/// command nor a near miss the command-position message already answers
/// (`version`, the workflow route). The request was for
/// help, so the refusal says so instead of claiming the user ran an unknown
/// command (#16374). `ripr help` with no topic prints the same overview as
/// `ripr --help`, and `ripr help workflow` lists workflows.
fn unknown_help_topic_error(topic: &str) -> Option<String> {
    if topic.trim().is_empty()
        || topic.starts_with('-')
        || topic == "version"
        || crate::cli::command_catalog::resolve_top_level(topic).is_some()
        || closest_of(topic, &["workflow"]).is_some()
    {
        return None;
    }
    let suggestion = crate::cli::command_catalog::nested_route_for_subcommand(topic)
        .or_else(|| closest_command(topic));
    let hint = match suggestion {
        Some(suggestion) => format!(" Did you mean `ripr help {suggestion}`?"),
        None => String::new(),
    };
    let message = format!(
        "unknown help topic {topic:?}.{hint} Run `ripr help` to list commands, or `ripr help workflow` to list workflows."
    );
    crate::cli::usage_refusal::note_unknown_help_topic(topic, &message);
    Some(message)
}

/// `ripr help <command path> <word>` where the path is already a leaf
/// command. The `help` rewrite passes leading words on as positionals, and a
/// leaf's `--help` branch ignores them, so `ripr help check extra` used to
/// print check's help and exit 0 with `extra` silently dropped (#17342).
/// A family path keeps its own unknown-subcommand refusal downstream.
fn help_leaf_extra_words_error(target: &str, rest: &[String]) -> Option<String> {
    let catalog = crate::cli::command_catalog::catalog();
    let mut path = crate::cli::command_catalog::resolve_top_level(target)?
        .path
        .to_string();
    let has_children = |path: &str| {
        let prefix = format!("{path} ");
        catalog.iter().any(|entry| entry.path.starts_with(&prefix))
    };
    for (index, word) in rest.iter().enumerate() {
        if word.starts_with('-') {
            return None;
        }
        let nested = format!("{path} {word}");
        if catalog.iter().any(|entry| {
            entry.path == nested
                || (entry.path.rsplit_once(' ').map(|(parent, _)| parent) == Some(path.as_str())
                    && entry.aliases.contains(&word.as_str()))
        }) {
            path = nested;
            continue;
        }
        if has_children(&path) {
            return None;
        }
        let extras = &rest[index..];
        let message = format!(
            "`ripr help {path}` takes no further words; got {:?}. Run `ripr help {path}`, or `ripr {path} --help`.",
            extras.join(" ")
        );
        crate::cli::usage_refusal::note_unknown_argument(
            word,
            &message,
            &format!("ripr help {path}"),
        );
        return Some(message);
    }
    None
}

fn unknown_command_message(command: &str, command_typed: bool) -> String {
    // An empty command name is nearly always an unset shell variable
    // (`ripr $CMD`). Echoing `""` back says nothing about that (#15985).
    if command.trim().is_empty() {
        return "the command name is empty, which usually means an unset shell variable. Run `ripr --help` to list commands."
            .to_string();
    }
    // A flag in command position means options were put before the command.
    if command.starts_with('-') {
        if let Some(flag) = closest_flag(command) {
            return format!(
                "unknown command {command:?}. Did you mean `{flag}`? Run `ripr --help`."
            );
        }
        // The example names `ripr check`, so only a spelling `check` accepts
        // may appear in it: `ripr -q check` used to be told to run
        // `ripr check -q ...`, which `check` then rejects.
        use crate::cli::suggest::FlagPlacement;
        return match crate::cli::suggest::flag_placement("check", command) {
            FlagPlacement::Documented => {
                let example = if command == "--root" {
                    "--root .".to_string()
                } else {
                    format!("{command} ...")
                };
                format!(
                    "unknown command {command:?}; options go after the command, e.g. `ripr check {example}`"
                )
            }
            FlagPlacement::Near(flag) => format!(
                "unknown command {command:?}; options go after the command. Did you mean `ripr check {flag}`? Run `ripr --help`."
            ),
            // No command was typed, so naming `ripr check` would claim a
            // command the user never ran (#15257).
            // Keep in step with `is_unplaced_unknown_option`.
            FlagPlacement::Unknown if !command_typed => {
                format!("unknown option {command}; run `ripr --help` to list commands and options")
            }
            FlagPlacement::Unknown => format!(
                "unknown command {command:?}; options go after the command, and `ripr check` has no `{}` option. Run `ripr --help`.",
                crate::cli::suggest::flag_name(command)
            ),
        };
    }
    // Version is a flag here, not a subcommand; say so instead of a bare refusal.
    if command == "version" {
        return "unknown command \"version\". Did you mean `--version`? Run `ripr --help`."
            .to_string();
    }
    // A word that is exactly a family's subcommand (`ripr ci-summary`) is that
    // nested command typed without its family; name the full path.
    if let Some(path) = crate::cli::command_catalog::nested_route_for_subcommand(command) {
        return format!(
            "unknown command {command:?}. Did you mean `ripr {path}`? Run `ripr --help`."
        );
    }
    match closest_command(command) {
        Some(suggestion) => {
            format!("unknown command {command:?}. Did you mean `{suggestion}`? Run `ripr --help`.")
        }
        // Workflows are listed by `ripr help workflow`, not by a command of
        // their own, so `ripr workflow` and `ripr help workflows` are sent
        // there instead of to the bare command list.
        None if closest_of(command, &["workflow"]).is_some() => format!(
            "unknown command {command:?}. Did you mean `ripr help workflow`? Run `ripr --help`."
        ),
        None => format!("unknown command {command:?}. Run `ripr --help`."),
    }
}

fn closest_command(command: &str) -> Option<&'static str> {
    closest_of(command, &known_commands())
}

fn closest_of(command: &str, candidates: &[&'static str]) -> Option<&'static str> {
    // Scale the budget with length so short unrelated names (`bogus`) do not
    // match a command three edits away.
    let typo_budget = match command.chars().count() {
        0..=4 => 1,
        5..=7 => 2,
        _ => 3,
    };
    candidates
        .iter()
        .copied()
        .map(|known| (known, edit_distance(command, known)))
        .filter(|(_, distance)| *distance <= typo_budget)
        .min_by_key(|(known, distance)| (*distance, *known))
        .map(|(known, _)| known)
}

/// A top-level flag typo is one slip away (a dropped, doubled or swapped
/// character). A wider budget would call valid command-local options such as
/// `--head` or `--reason` typos of `--help` or `--version`.
fn closest_flag(command: &str) -> Option<&'static str> {
    ["--version", "--help"]
        .into_iter()
        .find(|flag| is_single_slip(command, flag))
}

fn is_single_slip(left: &str, right: &str) -> bool {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left == right {
        return false;
    }
    if left.len().abs_diff(right.len()) > 1 {
        return false;
    }
    let common = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    let (left_rest, right_rest) = (&left[common..], &right[common..]);
    match left.len().cmp(&right.len()) {
        std::cmp::Ordering::Equal => {
            left_rest[1..] == right_rest[1..]
                || (left_rest.len() >= 2
                    && left_rest[0] == right_rest[1]
                    && left_rest[1] == right_rest[0]
                    && left_rest[2..] == right_rest[2..])
        }
        std::cmp::Ordering::Less => left_rest == &right_rest[1..],
        std::cmp::Ordering::Greater => &left_rest[1..] == right_rest,
    }
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right_chars: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right_chars.len()).collect();
    let mut current = vec![0; right_chars.len() + 1];

    for (left_idx, left_char) in left.chars().enumerate() {
        current[0] = left_idx + 1;
        for (right_idx, right_char) in right_chars.iter().enumerate() {
            let substitution_cost = usize::from(left_char != *right_char);
            let deletion = previous[right_idx + 1] + 1;
            let insertion = current[right_idx] + 1;
            let substitution = previous[right_idx] + substitution_cost;
            current[right_idx + 1] = deletion.min(insertion).min(substitution);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[right_chars.len()]
}

#[cfg(test)]
mod tests;
