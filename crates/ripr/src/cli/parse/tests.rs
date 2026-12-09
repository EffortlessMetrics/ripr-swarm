#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;
use crate::app::{Mode, OutputFormat};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn split_long_flag_values_rewrites_only_long_flag_assignments() {
    assert_eq!(
        split_long_flag_values(args(&[
            "ripr",
            "check",
            "--format=json",
            "--base=origin/main",
            "--path=src/a=b.rs",
            "--root=",
            "--quiet",
            "-v",
            "positional=1",
            "-x=1",
            "--=x",
            "--bad name=x",
            "--quiet=false",
            "--json=yes",
            "--base=a=b",
            "--root=no",
        ])),
        args(&[
            "ripr",
            "check",
            "--format",
            "json",
            "--base",
            "origin/main",
            "--path",
            "src/a=b.rs",
            "--root",
            "",
            "--quiet",
            "-v",
            "positional=1",
            "-x=1",
            "--=x",
            "--bad name=x",
            "--quiet=false",
            "--json=yes",
            "--base",
            "a=b",
            "--root",
            "no",
        ])
    );
}

#[test]
fn split_long_flag_values_keeps_a_value_position_token_whole() {
    // `--base` takes a value, so `--output=x` is the base, refused by its
    // owner as option-shaped; a switch before it does not hold a value.
    assert_eq!(
        split_long_flag_values(args(&[
            "ripr",
            "check",
            "--base",
            "--output=x",
            "--quiet",
            "--format=json",
        ])),
        args(&[
            "ripr",
            "check",
            "--base",
            "--output=x",
            "--quiet",
            "--format",
            "json"
        ])
    );
}

#[test]
fn split_long_flag_values_splits_a_choice_list_flag_and_not_a_split_off_value() {
    // `--phase before|after|verify` takes a value (#14292 review), and a
    // value split off `--output=--base` does not own the next token.
    assert_eq!(
        split_long_flag_values(args(&[
            "ripr",
            "agent",
            "repair",
            "--phase=after",
            "--output=--base",
            "--root=.",
        ])),
        args(&[
            "ripr", "agent", "repair", "--phase", "after", "--output", "--base", "--root", "."
        ])
    );
}

#[test]
fn split_long_flag_values_keeps_global_switch_assignments_whole() {
    for global in ["--verbose=check", "--help=check", "--version=1"] {
        assert_eq!(
            split_long_flag_values(args(&["ripr", "check", global, "--format=json"])),
            args(&["ripr", "check", global, "--format", "json"])
        );
    }
}

#[test]
fn split_long_flag_values_leaves_flags_before_the_command_alone() {
    // `ripr --format=json --version` stays a version request (#14292
    // review): the dash-led run before the command is not rewritten.
    let leading = args(&["ripr", "--format=json", "--version"]);
    assert_eq!(split_long_flag_values(leading.clone()), leading);
    assert!(top_level_version_requested(&split_long_flag_values(
        leading
    )));
}

#[test]
fn split_long_flag_values_leaves_argv0_and_tokens_after_double_dash() {
    assert_eq!(
        split_long_flag_values(args(&[
            "--root=.",
            "check",
            "--base=main",
            "--",
            "--format=json",
            "--quiet",
        ])),
        args(&[
            "--root=.",
            "check",
            "--base",
            "main",
            "--",
            "--format=json",
            "--quiet",
        ])
    );
}

#[test]
fn split_long_flag_values_feeds_the_same_command_as_the_spaced_spelling() {
    assert_eq!(
        parse_args(split_long_flag_values(args(&[
            "ripr",
            "check",
            "--format=json",
            "--base=main"
        ]))),
        Ok(CliCommand::Check(args(&[
            "--format", "json", "--base", "main"
        ])))
    );
}

#[test]
fn parse_args_returns_top_level_command_shape() {
    assert_eq!(parse_args(args(&["ripr"])), Ok(CliCommand::Help));
    assert_eq!(
        parse_args(args(&["ripr", "--version"])),
        Ok(CliCommand::Version)
    );
    assert_eq!(
        parse_args(args(&["ripr", "check", "--format", "json"])),
        Ok(CliCommand::Check(args(&["--format", "json"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "pilot", "--max-seams", "3"])),
        Ok(CliCommand::Pilot(args(&["--max-seams", "3"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "outcome", "--format", "json"])),
        Ok(CliCommand::Outcome(args(&["--format", "json"])))
    );
    assert_eq!(
        parse_args(args(&[
            "ripr",
            "rerun",
            "--changed-test",
            "tests/pricing.rs"
        ])),
        Ok(CliCommand::Rerun(args(&[
            "--changed-test",
            "tests/pricing.rs"
        ])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "review-comments", "--base", "main"])),
        Ok(CliCommand::ReviewComments(args(&["--base", "main"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "gate", "evaluate"])),
        Ok(CliCommand::Gate(args(&["evaluate"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "pr-ledger", "record"])),
        Ok(CliCommand::PrLedger(args(&["record"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "pr-comments", "plan"])),
        Ok(CliCommand::PrComments(args(&["plan"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "coverage-grip", "frontier"])),
        Ok(CliCommand::CoverageGrip(args(&["frontier"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "assistant-loop", "proof"])),
        Ok(CliCommand::AssistantLoop(args(&["proof"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "first-action", "--root", "."])),
        Ok(CliCommand::FirstAction(args(&["--root", "."])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "reports", "index"])),
        Ok(CliCommand::Reports(args(&["index"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "calibrate", "cargo-mutants"])),
        Ok(CliCommand::Calibrate(args(&["cargo-mutants"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "agent", "brief", "--json"])),
        Ok(CliCommand::Agent(args(&["brief", "--json"])))
    );
    assert_eq!(
        parse_args(args(&["ripr", "swarm", "queue", "--language", "python"])),
        Ok(CliCommand::Swarm(args(&["queue", "--language", "python"])))
    );
    assert_eq!(
        parse_args(args(&[
            "ripr",
            "swarm",
            "ingest",
            "--result",
            "agent-result.json"
        ])),
        Ok(CliCommand::Swarm(args(&[
            "ingest",
            "--result",
            "agent-result.json"
        ])))
    );
}

#[test]
fn top_level_version_predicate_stops_at_command_boundary() {
    for argv in [
        args(&["ripr", "--version"]),
        args(&["ripr", "--help", "--version"]),
        args(&["ripr", "-v", "--version"]),
        args(&["ripr", "--version", "-v"]),
    ] {
        assert!(
            top_level_version_requested(&argv),
            "leading version flags should be top-level: {argv:?}"
        );
    }
    for argv in [
        args(&["ripr", "check", "--version"]),
        args(&["ripr", "lsp", "--version"]),
    ] {
        assert!(
            !top_level_version_requested(&argv),
            "command-local version flags must not be intercepted: {argv:?}"
        );
    }
}

/// #15985: a word after the version flag is refused, never discarded.
/// The refused set includes a real command name and an empty argument.
#[test]
fn version_refuses_a_trailing_word() {
    for (argv, extra) in [
        (args(&["ripr", "--version", "extra"]), "extra"),
        (args(&["ripr", "-V", "check"]), "check"),
        (
            args(&["ripr", "--json", "--version", "check", "--json"]),
            "check",
        ),
        (args(&["ripr", "--version", ""]), ""),
    ] {
        assert_eq!(
            parse_args(argv.clone()),
            Err(format!(
                "usage: ripr --version (this route accepts no other arguments, and {extra:?} follows it); drop {extra:?} to print the version, or run `ripr --help` to list commands"
            )),
            "{argv:?}"
        );
    }
}

#[test]
fn version_precedes_help_and_output_looking_flags() {
    for argv in [
        args(&["ripr", "--version", "--json"]),
        args(&["ripr", "--json", "--version"]),
        args(&["ripr", "--version", "--help"]),
        args(&["ripr", "--verbose", "--version"]),
    ] {
        assert_eq!(
            parse_args(argv),
            Ok(CliCommand::Version),
            "version must be resolved before other top-level-looking flags"
        );
    }

    assert_eq!(
        parse_args(args(&["ripr", "lsp", "--version"])),
        Ok(CliCommand::Lsp(args(&["--version"]))),
        "command-local LSP version remains distinct from top-level version"
    );
}

#[test]
fn extract_global_verbose_removes_every_occurrence_in_any_position() {
    let mut argv = args(&["ripr", "-v", "check", "--quiet", "--verbose", "-v"]);
    assert!(extract_global_verbose(&mut argv));
    assert_eq!(argv, args(&["ripr", "check", "--quiet"]));
}

#[test]
fn extract_global_verbose_is_idempotent_for_a_repeated_flag() {
    // #5009: the chosen rule is "all occurrences removed", so a repeat
    // must reduce to the same argv as a single flag on every command
    // family, the MCP route included.
    let mut single = args(&["ripr", "-v", "check"]);
    let mut repeated = args(&["ripr", "-v", "-v", "check"]);
    assert!(extract_global_verbose(&mut single));
    assert!(extract_global_verbose(&mut repeated));
    assert_eq!(single, repeated);
}

#[test]
fn extract_global_verbose_keeps_lookalike_and_plain_tokens() {
    let mut argv = args(&["ripr", "check", "--verbose-extra", "-vv", "--base", "main"]);
    assert!(!extract_global_verbose(&mut argv));
    assert_eq!(
        argv,
        args(&["ripr", "check", "--verbose-extra", "-vv", "--base", "main"])
    );
}

#[test]
fn parse_args_preserves_unknown_command_error() {
    assert_eq!(
        parse_args(args(&["ripr", "unknown"])),
        Err("unknown command \"unknown\". Run `ripr --help`.".to_string())
    );
}

struct ModeScenario {
    given_mode: &'static str,
    then_result: Result<Mode, String>,
}

#[test]
fn given_mode_strings_when_parse_mode_then_returns_expected_result() {
    let scenarios = [
        ModeScenario {
            given_mode: "instant",
            then_result: Ok(Mode::Instant),
        },
        ModeScenario {
            given_mode: "draft",
            then_result: Ok(Mode::Draft),
        },
        ModeScenario {
            given_mode: "fast",
            then_result: Ok(Mode::Fast),
        },
        ModeScenario {
            given_mode: "deep",
            then_result: Ok(Mode::Deep),
        },
        ModeScenario {
            given_mode: "ready",
            then_result: Ok(Mode::Ready),
        },
        ModeScenario {
            given_mode: "slow",
            then_result: Err(
                "unknown mode \"slow\". Accepted: instant, draft, fast, deep, ready."
                    .to_string(),
            ),
        },
        ModeScenario {
            given_mode: "redy",
            then_result: Err(
                "unknown mode \"redy\". Did you mean `ready`? Accepted: instant, draft, fast, deep, ready."
                    .to_string(),
            ),
        },
        ModeScenario {
            given_mode: "fats",
            then_result: Err(
                "unknown mode \"fats\". Did you mean `fast`? Accepted: instant, draft, fast, deep, ready."
                    .to_string(),
            ),
        },
    ];

    for scenario in scenarios {
        let actual = parse_mode(scenario.given_mode);
        assert_eq!(
            actual, scenario.then_result,
            "mode scenario failed for given={:?}",
            scenario.given_mode
        );
    }
}

#[test]
fn given_format_strings_when_parse_format_then_returns_expected_result() {
    assert_eq!(parse_format("human"), Ok(OutputFormat::Human));
    assert_eq!(parse_format("text"), Ok(OutputFormat::Human));
    assert_eq!(parse_format("json"), Ok(OutputFormat::Json));
    assert_eq!(
        parse_format("agent-seam-packets-json"),
        Ok(OutputFormat::AgentSeamPacketsJson)
    );
    assert_eq!(
        parse_format("repo-exposure-summary-json"),
        Ok(OutputFormat::RepoExposureSummaryJson)
    );
    assert_eq!(
        parse_format("xml"),
        Err(
            "unknown format \"xml\". Common analysis formats: human, human-full, json, github, sarif. Run `ripr check --help --all` for every accepted format."
                .to_string()
        )
    );
    // The accepted list comes with a near-miss suggestion (#4318): a
    // dropped letter resolves to the format the user meant.
    assert_eq!(
        parse_format("jsn"),
        Err(
            "unknown format \"jsn\". Did you mean `json`? Run `ripr check --help --all` for every accepted format."
                .to_string()
        )
    );
}

#[test]
fn given_args_and_index_when_expect_value_then_returns_value_or_missing_error() {
    let values = args(&["--diff", "sample.diff"]);

    let when_value_is_present = expect_value(&values, 1, "--diff");
    assert_eq!(when_value_is_present, Ok("sample.diff"));

    let when_value_is_missing = expect_value(&values, 2, "--diff");
    assert_eq!(
        when_value_is_missing,
        Err("missing value for --diff; pass a value right after it".to_string())
    );
}

/// #4319: the conflict error names the command, both flags, and the
/// pass-one repair, matching `check`'s conflict style. Pinned verbatim
/// for both consumers so a wording change is a visible contract change.
#[test]
fn base_and_diff_conflict_error_names_the_command_and_both_flags() {
    assert_eq!(
        base_with_diff_conflict_error("explain"),
        "explain --base cannot be combined with --diff: --base and --diff are alternative diff sources; pass one"
    );
    assert_eq!(
        base_with_diff_conflict_error("context"),
        "context --base cannot be combined with --diff: --base and --diff are alternative diff sources; pass one"
    );
}

/// #4319: the note is a constant behind a pure predicate at the cli
/// boundary, so the exact phrasing is pinned without a tty. The `false`
/// arm is the piped or captured-stdin path, which must stay silent; its
/// end-to-end guarantee lives in the cli_smoke subprocess test. The
/// shared emitter's positive callback is tested below with an injected
/// terminal state; actual terminal detection and stderr remain a runtime
/// terminal spot-check.
#[test]
fn attached_terminal_stdin_note_fires_only_for_a_terminal() {
    // Pinned as a literal, not via the const, so a wording change is a
    // visible contract change.
    assert_eq!(
        attached_terminal_stdin_note(true),
        Some(
            "ripr: reading the diff from the attached terminal; paste the diff and press Ctrl+Z then Enter on Windows, or Ctrl+D on Unix, to end input"
        )
    );
    assert_eq!(attached_terminal_stdin_note(false), None);
}

#[test]
fn terminal_stdin_disclosure_emits_once_only_for_a_terminal_diff_source() {
    let mut emitted = Vec::new();
    for (path, terminal) in [(None, true), (Some("file.diff"), true), (Some("-"), false)] {
        emit_attached_terminal_stdin_note(path.map(std::path::Path::new), terminal, |note| {
            emitted.push(note.to_owned());
        });
    }
    assert!(
        emitted.is_empty(),
        "non-terminal or file sources emitted {emitted:?}"
    );
    emit_attached_terminal_stdin_note(Some(std::path::Path::new("-")), true, |note| {
        emitted.push(note.to_owned());
    });
    assert_eq!(
        emitted,
        [
            "ripr: reading the diff from the attached terminal; paste the diff and press Ctrl+Z then Enter on Windows, or Ctrl+D on Unix, to end input"
        ]
    );
}
