#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{
    CliCommand, closest_command, known_commands, unknown_command_error, unknown_help_topic_error,
};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// `--all` selects the exhaustive reference on both help spellings, and
/// nothing else changes: a bare help request still gets the short screen,
/// `help <command>` still routes to that command's own help (#1613), and
/// a trailing argument after `--all` is a usage error rather than a
/// silently discarded token (#9867).
#[test]
fn help_all_is_reachable_from_both_help_spellings() {
    let all = args(&["--all"]);
    assert_eq!(
        CliCommand::from_parts(Some("help"), all.clone()),
        Ok(CliCommand::HelpAll),
        "`ripr help {all:?}` should select the full reference"
    );
    assert_eq!(
        CliCommand::from_parts(Some("--help"), all.clone()),
        Ok(CliCommand::HelpAll),
        "`ripr --help {all:?}` should select the full reference"
    );
    assert_eq!(
        CliCommand::from_parts(Some("-h"), all),
        Ok(CliCommand::HelpAll)
    );

    // Unchanged behavior: bare help, and `help <command>`.
    assert_eq!(
        CliCommand::from_parts(Some("help"), Vec::new()),
        Ok(CliCommand::Help)
    );
    assert_eq!(
        CliCommand::from_parts(None, Vec::new()),
        Ok(CliCommand::Help)
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check"])),
        CliCommand::from_parts(Some("check"), args(&["--help"]))
    );
    // `--all` is a help selector, not a command: it must not fall through
    // to the unknown-command error.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--all"])),
        Ok(CliCommand::HelpAll)
    );
}

/// #9867: `ripr help --all <extra>` used to print the full reference and
/// exit 0 with the extra token silently discarded (`ripr help --all check`
/// meant `ripr help check` and got 200 lines instead). The route is now as
/// strict as `help --json`: exactly one flag, any trailing argument is a
/// usage error naming the accepted form.
#[test]
fn help_all_rejects_trailing_arguments() {
    let usage = "usage: ripr help --all (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands";
    for bad in [
        args(&["--all", "check"]),
        args(&["--all", "foo", "bar"]),
        args(&["--all", "--quiet"]),
    ] {
        assert_eq!(
            CliCommand::from_parts(Some("help"), bad),
            Err(usage.to_string())
        );
    }
    let flag_usage = "usage: ripr --help --all (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands";
    assert_eq!(
        CliCommand::from_parts(Some("--help"), args(&["--all", "check"])),
        Err(flag_usage.to_string())
    );
    assert_eq!(
        CliCommand::from_parts(Some("-h"), args(&["--all", "extra"])),
        Err(flag_usage.to_string())
    );
    // The bare selector still works on both spellings.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--all"])),
        Ok(CliCommand::HelpAll)
    );
    assert_eq!(
        CliCommand::from_parts(Some("--help"), args(&["--all"])),
        Ok(CliCommand::HelpAll)
    );
}

/// #9867: `--help --all` is a real extended-help grammar only on `check`
/// (#8163). Every other command sees the pair rejected with exit 2 and a
/// message naming the supported routes, instead of printing ordinary help
/// while silently discarding `--all`.
#[test]
fn help_all_flag_pair_is_rejected_outside_check() {
    assert_eq!(
        CliCommand::from_parts(Some("repair"), args(&["--help", "--all"])),
        Err(
            "`ripr repair --help --all` is not supported; extended help is available \
                 via `ripr help --all` (or `ripr check --help --all` for check)"
                .to_string()
        )
    );
    // Subcommand words are part of the named route.
    assert_eq!(
        CliCommand::from_parts(Some("gate"), args(&["evaluate", "--help", "--all"])),
        Err(
            "`ripr gate evaluate --help --all` is not supported; extended help is \
                 available via `ripr help --all` (or `ripr check --help --all` for check)"
                .to_string()
        )
    );
    // `check` keeps its documented progressive-help grammar, and a bare
    // `--all` without `--help` is still an ordinary parse matter for
    // check's own parser, not this gate.
    assert_eq!(
        CliCommand::from_parts(Some("check"), args(&["--help", "--all"])),
        Ok(CliCommand::Check(args(&["--help", "--all"])))
    );
    assert_eq!(
        CliCommand::from_parts(Some("check"), args(&["--diff", "--all"])),
        Ok(CliCommand::Check(args(&["--diff", "--all"])))
    );
    // `ripr help check --all` rewrites to check's own grammar and stays.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "--all"])),
        CliCommand::from_parts(Some("check"), args(&["--help", "--all"]))
    );
}

/// A trailing `--all` must not capture the help request away from the
/// command it was asked about, or away from the unknown-command error.
///
/// The first version of `wants_all` scanned every argument, so both of these
/// silently became the global catalog — and `ripr help <typo> --all` exited
/// 0, contradicting the `help` arm's documented promise that a typo is not
/// swallowed. `help_all_is_reachable_from_both_help_spellings` did not catch
/// it because every case there puts `--all` first, which is the one position
/// where scanning and first-arg agree.
#[test]
fn trailing_all_does_not_capture_command_local_or_unknown_help() {
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "--all"])),
        CliCommand::from_parts(Some("check"), args(&["--help", "--all"])),
        "`ripr help check --all` should still dispatch to check's own help"
    );
    assert_ne!(
        CliCommand::from_parts(Some("help"), args(&["check", "--all"])),
        Ok(CliCommand::HelpAll),
        "a command-local `--all` must not select the global catalog"
    );

    let typo = CliCommand::from_parts(Some("help"), args(&["chekc", "--all"]));
    assert_eq!(
        typo,
        Err(unknown_help_topic_error("chekc").unwrap_or_default()),
        "`ripr help <typo> --all` should still report the typo (as a help topic, #16374)"
    );
}

#[test]
fn cli_command_from_parts_maps_current_command_surface() {
    for (arg, expected) in [
        (None, CliCommand::Help),
        (Some("--help"), CliCommand::Help),
        (Some("-h"), CliCommand::Help),
        (Some("--version"), CliCommand::Version),
        (Some("-V"), CliCommand::Version),
        (Some("init"), CliCommand::Init(Vec::new())),
        (Some("config"), CliCommand::Config(Vec::new())),
        (Some("pilot"), CliCommand::Pilot(Vec::new())),
        (Some("outcome"), CliCommand::Outcome(Vec::new())),
        (Some("rerun"), CliCommand::Rerun(Vec::new())),
        (
            Some("evidence-health"),
            CliCommand::EvidenceHealth(Vec::new()),
        ),
        (
            Some("review-comments"),
            CliCommand::ReviewComments(Vec::new()),
        ),
        (Some("gate"), CliCommand::Gate(Vec::new())),
        (Some("baseline"), CliCommand::Baseline(Vec::new())),
        (Some("zero"), CliCommand::Zero(Vec::new())),
        (Some("policy"), CliCommand::Policy(Vec::new())),
        (Some("pr-ledger"), CliCommand::PrLedger(Vec::new())),
        (Some("pr-comments"), CliCommand::PrComments(Vec::new())),
        (Some("pr-review"), CliCommand::PrReview(Vec::new())),
        (Some("coverage-grip"), CliCommand::CoverageGrip(Vec::new())),
        (
            Some("assistant-loop"),
            CliCommand::AssistantLoop(Vec::new()),
        ),
        (Some("first-pr"), CliCommand::FirstPr(Vec::new())),
        (Some("start-here"), CliCommand::StartHere(Vec::new())),
        (Some("first-action"), CliCommand::FirstAction(Vec::new())),
        (Some("reports"), CliCommand::Reports(Vec::new())),
        (Some("calibrate"), CliCommand::Calibrate(Vec::new())),
        (Some("receipt"), CliCommand::Receipt(Vec::new())),
        (Some("feedback"), CliCommand::Feedback(Vec::new())),
        (Some("agent"), CliCommand::Agent(Vec::new())),
        (Some("swarm"), CliCommand::Swarm(Vec::new())),
        (Some("diff"), CliCommand::Diff(Vec::new())),
        (Some("check"), CliCommand::Check(Vec::new())),
        (Some("explain"), CliCommand::Explain(Vec::new())),
        (Some("context"), CliCommand::Context(Vec::new())),
        (Some("doctor"), CliCommand::Doctor(Vec::new())),
        (Some("lsp"), CliCommand::Lsp(Vec::new())),
        (Some("pr-summary"), CliCommand::PrSummary(Vec::new())),
        (Some("annotations"), CliCommand::Annotations(Vec::new())),
        (Some("pr-evidence"), CliCommand::PrEvidence(Vec::new())),
        (
            Some("impacted-evidence"),
            CliCommand::ImpactedEvidence(Vec::new()),
        ),
        (Some("plus"), CliCommand::RiprPlus(Vec::new())),
        (Some("cache"), CliCommand::Cache(Vec::new())),
    ] {
        assert_eq!(CliCommand::from_parts(arg, Vec::new()), Ok(expected));
    }
}

#[test]
fn cli_command_from_parts_preserves_subcommand_args() {
    assert_eq!(
        CliCommand::from_parts(Some("check"), args(&["--format", "json"])),
        Ok(CliCommand::Check(args(&["--format", "json"])))
    );
}

#[test]
fn flag_in_command_position_says_options_go_after_the_command() {
    assert_eq!(
        CliCommand::from_parts(Some("--root"), args(&["."])),
        Err(
            "unknown command \"--root\"; options go after the command, e.g. `ripr check --root .`"
                .to_string()
        )
    );
    assert_eq!(
        unknown_command_error("--base", false),
        "unknown command \"--base\"; options go after the command, e.g. `ripr check --base ...`"
    );
}

/// #15985: an empty or whitespace-only command name is named as empty
/// instead of echoed back as `unknown command ""`.
#[test]
fn an_empty_command_name_is_named_as_empty() {
    for typed in ["", " ", "\t"] {
        assert_eq!(
            CliCommand::from_parts(Some(typed), Vec::new()),
            Err("the command name is empty, which usually means an unset shell variable. Run `ripr --help` to list commands.".to_string()),
            "{typed:?}"
        );
    }
}

#[test]
fn cli_command_from_parts_preserves_unknown_command_error() {
    assert_eq!(
        CliCommand::from_parts(Some("unknown"), Vec::new()),
        Err("unknown command \"unknown\". Run `ripr --help`.".to_string())
    );
}

#[test]
fn cli_command_from_parts_suggests_the_nearest_top_level_flag() {
    assert_eq!(
        CliCommand::from_parts(Some("--versoin"), Vec::new()),
        Err(
            "unknown command \"--versoin\". Did you mean `--version`? Run `ripr --help`."
                .to_string()
        )
    );
    assert_eq!(
        CliCommand::from_parts(Some("-version"), Vec::new()),
        Err(
            "unknown command \"-version\". Did you mean `--version`? Run `ripr --help`."
                .to_string()
        )
    );
    assert_eq!(
        CliCommand::from_parts(Some("--hepl"), Vec::new()),
        Err("unknown command \"--hepl\". Did you mean `--help`? Run `ripr --help`.".to_string())
    );
    // An option `check` does not take is never offered as a `ripr check`
    // example: the suggested command would fail on the same token.
    for option in ["--reason", "--bogus", "-x"] {
        assert_eq!(
            CliCommand::from_parts(Some(option), Vec::new()),
            Err(format!(
                "unknown option {option}; run `ripr --help` to list commands and options"
            ))
        );
    }
    // With a command typed after the stray option, `ripr check` is the
    // command the user meant, so the placement advice stays.
    assert_eq!(
        CliCommand::from_parts(Some("--bogus"), vec!["check".to_string()]),
        Err("unknown command \"--bogus\"; options go after the command, and `ripr check` has no `--bogus` option. Run `ripr --help`.".to_string())
    );
}

#[test]
fn leading_flag_near_a_check_flag_names_the_spelling_check_accepts() {
    for (typed, accepted) in [
        ("-q", "--quiet"),
        ("--quite", "--quiet"),
        ("--bsae", "--base"),
    ] {
        assert_eq!(
            CliCommand::from_parts(Some(typed), Vec::new()),
            Err(format!(
                "unknown command {typed:?}; options go after the command. Did you mean `ripr check {accepted}`? Run `ripr --help`."
            ))
        );
    }
}

#[test]
fn cli_command_from_parts_points_version_subcommand_at_the_flag() {
    assert_eq!(
        CliCommand::from_parts(Some("version"), Vec::new()),
        Err(
            "unknown command \"version\". Did you mean `--version`? Run `ripr --help`.".to_string()
        )
    );
}

#[test]
fn cli_command_from_parts_suggests_nearest_known_command_for_typos() {
    assert_eq!(
        CliCommand::from_parts(Some("chekc"), Vec::new()),
        Err("unknown command \"chekc\". Did you mean `check`? Run `ripr --help`.".to_string())
    );
    assert_eq!(
        CliCommand::from_parts(Some("review-comment"), Vec::new()),
        Err(
            "unknown command \"review-comment\". Did you mean `review-comments`? Run `ripr --help`."
                .to_string()
        )
    );
}

#[test]
fn closest_command_suggests_previously_missing_commands() {
    // These commands were missing from KNOWN_COMMANDS before #1769; verify
    // they now produce typo suggestions instead of a bare "unknown" error.
    assert_eq!(closest_command("firts-pr"), Some("first-pr"));
    assert_eq!(closest_command("start-hear"), Some("start-here"));
    assert_eq!(closest_command("pr-sumary"), Some("pr-summary"));
    assert_eq!(closest_command("annotatons"), Some("annotations"));
    assert_eq!(closest_command("pr-evdence"), Some("pr-evidence"));
    assert_eq!(
        closest_command("impacted-evdence"),
        Some("impacted-evidence")
    );
    assert_eq!(closest_command("pls"), Some("plus"));
}

#[test]
fn nested_subcommand_at_top_level_suggests_full_path() {
    assert_eq!(
        unknown_command_error("ci-summary", false),
        "unknown command \"ci-summary\". Did you mean `ripr reports ci-summary`? Run `ripr --help`."
    );
    assert_eq!(
        unknown_command_error("ci-packet", false),
        "unknown command \"ci-packet\". Did you mean `ripr reports ci-packet`? Run `ripr --help`."
    );
}

#[test]
fn closest_command_ignores_unrelated_short_names() {
    assert_eq!(closest_command("bogus"), None);
    assert_eq!(closest_command("chekc"), Some("check"));
}

#[test]
fn known_commands_covers_every_parser_spelling() {
    // Every command spelling accepted by from_parts must appear in
    // the catalog-derived known-command list so typo suggestions work.
    // Help/Version flags stay outside that list except the `help` command.
    for known in known_commands() {
        assert!(
            CliCommand::from_parts(Some(known), Vec::new()).is_ok(),
            "known command {known:?} is not accepted by from_parts"
        );
    }
}

#[test]
fn help_with_no_subcommand_returns_top_level_help() {
    // `ripr help` is identical to `ripr --help`.
    assert_eq!(
        CliCommand::from_parts(Some("help"), Vec::new()),
        Ok(CliCommand::Help)
    );
}

#[test]
fn help_with_known_subcommand_dispatches_to_that_command_help() {
    // `ripr help check` should dispatch the same way as `ripr check --help`,
    // i.e. parse to CliCommand::Check carrying `["--help"]`. We pick a few
    // representative commands to cover the surface.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check"])),
        Ok(CliCommand::Check(args(&["--help"])))
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["outcome"])),
        Ok(CliCommand::Outcome(args(&["--help"])))
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["gate"])),
        Ok(CliCommand::Gate(args(&["--help"])))
    );
    // start-here alias should also work via help.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["start-here"])),
        Ok(CliCommand::StartHere(args(&["--help"])))
    );
}

#[test]
fn help_preserves_extra_args_after_the_subcommand() {
    // `ripr help check --root .` keeps --root . so the command's --help
    // branch fires (each command checks args.iter().any(... == "--help")).
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "--root", "."])),
        Ok(CliCommand::Check(args(&["--help", "--root", "."])))
    );
}

/// `ripr help agent repair` must reach the repair subcommand's help, not
/// the parent `agent` overview (#4378). A prepended `--help` is matched by
/// the `agent` parser's first-argument branch before `repair` is seen.
#[test]
fn help_places_help_flag_after_subcommand_words() {
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["agent", "repair"])),
        Ok(CliCommand::Agent(args(&["repair", "--help"])))
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["swarm", "queue", "--json"])),
        Ok(CliCommand::Swarm(args(&["queue", "--help", "--json"])))
    );
    // Flags right after the command keep the old shape.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["agent", "--json"])),
        Ok(CliCommand::Agent(args(&["--help", "--json"])))
    );
}

/// #17342: a word after a leaf command's help path was dropped and the
/// request exited 0. Families keep their own subcommand refusal, and a
/// flag after the path keeps the old shape.
#[test]
fn help_refuses_extra_words_after_a_leaf_command() {
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "extra"])),
        Err("`ripr help check` takes no further words; got \"extra\". Run `ripr help check`, or `ripr check --help`.".to_string())
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["agent", "brief", "extra", "more"])),
        Err("`ripr help agent brief` takes no further words; got \"extra more\". Run `ripr help agent brief`, or `ripr agent brief --help`.".to_string())
    );
    // A family with an unknown word still reaches the family's own refusal.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["agent", "nosuch"])),
        Ok(CliCommand::Agent(args(&["nosuch", "--help"])))
    );
    // A flag ends the word scan, as before.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "--all"])),
        Ok(CliCommand::Check(args(&["--help", "--all"])))
    );
}

#[test]
fn help_with_unknown_subcommand_returns_unknown_help_topic_error() {
    // A typo after `help` is a help-topic refusal (#16374), with the typo
    // suggestion kept.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["nonexistent"])),
        Err("unknown help topic \"nonexistent\". Run `ripr help` to list commands, or `ripr help workflow` to list workflows.".to_string())
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["chekc"])),
        Err("unknown help topic \"chekc\". Did you mean `ripr help check`? Run `ripr help` to list commands, or `ripr help workflow` to list workflows.".to_string())
    );
    // A bare unknown command keeps the command wording.
    assert_eq!(
        CliCommand::from_parts(Some("chekc"), Vec::new()),
        Err("unknown command \"chekc\". Did you mean `check`? Run `ripr --help`.".to_string())
    );
}

/// `ripr help` owns two options. A near miss on one names it, instead of
/// the command-position advice to move the flag behind `check`.
#[test]
fn help_option_typos_name_the_help_option() {
    for (typo, option) in [
        ("--al", "--all"),
        ("--alll", "--all"),
        ("-all", "--all"),
        ("--jsn", "--json"),
        ("--jsno", "--json"),
        ("-json", "--json"),
    ] {
        assert_eq!(
            CliCommand::from_parts(Some("help"), args(&[typo])),
            Err(format!(
                "unknown help argument {typo:?}. Did you mean `{option}`? Run `ripr --help`."
            )),
            "{typo}"
        );
    }
    // The exact spellings still select their routes.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--all"])),
        Ok(CliCommand::HelpAll)
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--json"])),
        Ok(CliCommand::HelpJson)
    );
    // A top-level flag slip keeps its own suggestion, and help flags
    // themselves still work after `help`.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--hlep"])),
        Err("unknown command \"--hlep\". Did you mean `--help`? Run `ripr --help`.".to_string())
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--help"])),
        Ok(CliCommand::Help)
    );
    // A flag close to neither option keeps the command-position message.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--root"])),
        Err(
            "unknown command \"--root\"; options go after the command, e.g. `ripr check --root .`"
                .to_string()
        )
    );
    // Outside `help`, the same token is not a help option.
    assert_eq!(
        unknown_command_error("--al", false),
        "unknown option --al; run `ripr --help` to list commands and options"
    );
}

/// Workflows have no command of their own; a reach for one is sent to
/// the route that lists them.
#[test]
fn a_reach_for_a_workflow_command_names_help_workflow() {
    let expected = |typed: &str| {
        Err(format!(
            "unknown command {typed:?}. Did you mean `ripr help workflow`? Run `ripr --help`."
        ))
    };
    for typed in ["workflow", "workflows", "workflw"] {
        assert_eq!(
            CliCommand::from_parts(Some(typed), Vec::new()),
            expected(typed),
            "{typed}"
        );
    }
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["workflows"])),
        expected("workflows")
    );
    // The real route is untouched, and an unrelated word gets no hint.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["workflow"])),
        Ok(CliCommand::HelpWorkflow(None))
    );
    assert_eq!(
        CliCommand::from_parts(Some("works"), Vec::new()),
        Err("unknown command \"works\". Run `ripr --help`.".to_string())
    );
}

/// `ripr help workflow [name]` parses to the bounded workflow-discovery
/// route: no name lists the identities, one bare name renders one
/// workflow, and any flag shape or extra argument is a usage error, not
/// an unknown-workflow lookup (#4824).
#[test]
fn help_workflow_parses_the_bounded_discovery_route() {
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["workflow"])),
        Ok(CliCommand::HelpWorkflow(None))
    );
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["workflow", "repair-gap"])),
        Ok(CliCommand::HelpWorkflow(Some("repair-gap".to_string())))
    );
    // An alias resolves at render time, so the parser keeps the spelling.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["workflow", "adoption"])),
        Ok(CliCommand::HelpWorkflow(Some("adoption".to_string())))
    );
    // Flag-shaped names and extra arguments are usage errors, keeping the
    // failure family distinct from the unknown-workflow family.
    let usage = "usage: ripr help workflow [<workflow-name>] (this route accepts no flags); drop the flags, or run `ripr help workflow` to list workflows";
    for bad in [
        args(&["workflow", "--json"]),
        args(&["workflow", "repair-gap", "extra"]),
    ] {
        assert_eq!(
            CliCommand::from_parts(Some("help"), bad),
            Err(usage.to_string())
        );
    }
}

/// `ripr help --json` parses to the versioned machine-discovery route:
/// exactly the one flag, any extra argument is a usage error, and the
/// route intercepts before the `help <command>` rewrite (#4825).
#[test]
fn help_json_parses_the_machine_discovery_route() {
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["--json"])),
        Ok(CliCommand::HelpJson)
    );
    let usage = "usage: ripr help --json (this route accepts no other arguments); drop the extra arguments, or run `ripr --help` to list commands";
    for bad in [
        args(&["--json", "extra"]),
        args(&["--json", "--quiet"]),
        args(&["--json", "--all"]),
    ] {
        assert_eq!(
            CliCommand::from_parts(Some("help"), bad),
            Err(usage.to_string())
        );
    }
    // `help --json` wins over the `help <command>` rewrite only at the
    // first argument; a later `--json` still belongs to the subcommand.
    assert_eq!(
        CliCommand::from_parts(Some("help"), args(&["check", "--json"])),
        Ok(CliCommand::Check(args(&["--help", "--json"])))
    );
}
