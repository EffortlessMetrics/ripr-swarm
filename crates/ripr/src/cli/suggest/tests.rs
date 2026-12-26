#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

/// #14086: `gate check` and `gate evaluate` share one help body. Each
/// mines only its own options section and usage line, so a typo is
/// answered with a flag that subcommand's parser accepts.
#[test]
fn gate_subcommand_typos_are_scoped_to_the_subcommand() {
    for (typo, expected) in [
        ("--bse", "--base"),
        ("--hed", "--head"),
        ("--timeout", "--timeout-ms"),
        ("--guidance-ou", "--guidance-out"),
        // Members of the `--root, --label, ...` list shared with evaluate,
        // including ones past the first and on the wrapped second line.
        ("--labels-jsn", "--labels-json"),
        ("--exception-polcy", "--exception-policy"),
        ("--out-m", "--out-md"),
    ] {
        let message = unknown_argument("gate check", typo);
        assert!(
            message.contains(&format!("Did you mean `{expected}`?")),
            "gate check {typo}: {message}"
        );
        assert!(
            message.ends_with("Run `ripr gate check --help`."),
            "{message}"
        );
    }
    // Evaluate-only inputs are named in gate check's prose as rejected;
    // they must not come back as suggestions.
    for typo in ["--pr-guidanc", "--gap-ledgr", "--agent-verfy"] {
        let message = unknown_argument("gate check", typo);
        assert!(
            !message.contains("Did you mean"),
            "gate check {typo}: {message}"
        );
    }
    // The bare `gate` label is the evaluate parser's (#7740 alias).
    for command in ["gate", "gate evaluate"] {
        for typo in ["--bse", "--hed", "--timeout-m", "--guidance-ou"] {
            let message = unknown_argument(command, typo);
            for check_only in ["--base`", "--head`", "--timeout-ms`", "--guidance-out`"] {
                assert!(
                    !message.contains(check_only),
                    "{command} {typo} suggested a gate check flag: {message}"
                );
            }
        }
        for (typo, expected) in [
            ("--mde", "--mode"),
            ("--pr-guidanc", "--pr-guidance"),
            ("--baselin", "--baseline"),
        ] {
            let message = unknown_argument(command, typo);
            assert!(
                message.contains(&format!("Did you mean `{expected}`?")),
                "{command} {typo}: {message}"
            );
        }
    }
}

#[test]
fn unknown_argument_suggests_the_nearest_documented_flag() {
    let message = unknown_argument("check", "--forma");
    assert_eq!(
        message,
        "unknown check argument \"--forma\". Did you mean `--format`? Run `ripr check --help --all`."
    );
}

/// #15162: `--out-dir`, the hidden alias `first-pr` and `pr-comments`
/// keep for old scripts, names `check`'s `--output-dir`.
#[test]
fn the_out_dir_alias_spelling_names_check_output_dir() {
    let message = unknown_argument("check", "--out-dir");
    assert_eq!(
        message,
        "unknown check argument \"--out-dir\". Did you mean `--output-dir`? Run `ripr check --help --all`."
    );
}

/// #8158 item 2: the default `check --help` is a short summary, but typo
/// suggestions keep mining the exhaustive reference, so a mistyped
/// advanced flag is still named even though the summary omits it (the
/// omission itself is pinned in `cli_help_hierarchy`).
#[test]
fn advanced_flag_typos_are_suggested_from_the_exhaustive_reference() {
    let message = unknown_argument("check", "--candidate-tre");
    assert!(
        message.contains("Did you mean `--candidate-tree`?"),
        "{message}"
    );
}

/// #15898: `--quiet=false` names a flag that exists. The refusal says it
/// is a switch and which spellings work, for a per-command switch, a
/// nested command path and the global `--verbose`.
#[test]
fn a_switch_given_a_value_is_named_as_a_switch() {
    for (command, arg, switch, pointer) in [
        (
            "check",
            "--quiet=false",
            "--quiet",
            "ripr check --help --all",
        ),
        ("doctor", "--json=1", "--json", "ripr doctor --help"),
        (
            "agent status",
            "--json=false",
            "--json",
            "ripr agent status --help",
        ),
        // The owning sibling of the shared baseline help still gets it.
        (
            "baseline create",
            "--dry-run=true",
            "--dry-run",
            "ripr baseline create --help",
        ),
        (
            "check",
            "--verbose=1",
            "--verbose",
            "ripr check --help --all",
        ),
    ] {
        assert_eq!(
            unknown_argument(command, arg),
            format!(
                "unknown {command} argument {arg:?}. `{switch}` is a switch and takes no value: \
                     write `{switch}` alone; a switch is on when present and off when absent. Run `{pointer}`."
            ),
        );
    }
}

/// Only a switch the command itself documents is named: a sibling
/// command's switch, an undocumented name and a value-taking flag keep
/// the plain refusal.
#[test]
fn a_value_on_a_flag_that_is_not_this_commands_switch_is_not_named_a_switch() {
    for (command, arg) in [
        ("gate", "--quiet=1"),
        ("check", "--bogus=1"),
        ("check", "--format=json"),
        ("check", "-q=1"),
        // `--dry-run` is `baseline create`'s; the family shares one help
        // body, and `baseline diff` refuses the bare spelling too.
        ("baseline diff", "--dry-run=true"),
        // `--all` only modifies `--help`; `check --all` is refused.
        ("check", "--all=true"),
    ] {
        let message = unknown_argument(command, arg);
        assert!(
            !message.contains("is a switch"),
            "{command} {arg}: {message}"
        );
    }
}

#[test]
fn unknown_argument_still_points_at_help_without_a_near_match() {
    let message = unknown_argument("check", "--totally-unrelated-flag");
    assert_eq!(
        message,
        "unknown check argument \"--totally-unrelated-flag\". Run `ripr check --help --all`."
    );
}

/// #17342: a wrapped `Usage:` form keeps its continuation-line flags for
/// the owning command only; a sibling's continuation lines do not leak.
#[test]
fn known_flags_read_wrapped_usage_continuation_lines() {
    let body = "Usage: ripr demo alpha [--root PATH]\n                       [--wrapped-flag PATH]\n       ripr demo beta [--root PATH]\n                      [--beta-only PATH]\n\nOptions:\n  --root PATH  Root.\n";
    let flags = known_flags("demo alpha", body);
    assert!(flags.contains(&"--wrapped-flag"), "{flags:?}");
    assert!(!flags.contains(&"--beta-only"), "{flags:?}");
    assert!(is_usage_continuation(
        "                       [--wrapped-flag PATH]"
    ));
    assert!(!is_usage_continuation(
        "       ripr demo beta [--root PATH]"
    ));
}

/// #15201: `--all` only widens `--help`, and check rejects it alone, so a
/// near miss on it must not be answered with it. The pointer already
/// names the `--help --all` spelling that works.
#[test]
fn unknown_argument_never_suggests_a_help_only_modifier() {
    let message = unknown_argument("check", "--al");
    assert_eq!(
        message,
        "unknown check argument \"--al\". Run `ripr check --help --all`."
    );
    // Ordinary near misses on check keep their suggestion.
    assert!(
        unknown_argument("check", "--quite").contains("Did you mean `--quiet`?"),
        "--quite"
    );
}

/// #17342: one idea, two spellings across commands. The refusal names the
/// spelling this command documents, and never a pair member it lacks.
#[test]
fn unknown_argument_names_this_commands_spelling_of_a_synonym() {
    assert_eq!(
        unknown_argument("pr-ledger record", "--pull-request"),
        "unknown pr-ledger record argument \"--pull-request\". This command spells it `--pr-number`. Run `ripr pr-ledger record --help`."
    );
    assert_eq!(
        unknown_argument("pr-comments summary", "--pr-number=7"),
        "unknown pr-comments summary argument \"--pr-number=7\". This command spells it `--pull-request`. Run `ripr pr-comments summary --help`."
    );
    assert!(
        unknown_argument("explain", "--finding").contains("This command spells it `--at`."),
        "explain --finding"
    );
    // `check` documents neither --pr-number nor --pull-request.
    assert!(
        !unknown_argument("check", "--pull-request").contains("spells it"),
        "check --pull-request"
    );
}

/// #4318: version is a top-level query, so a subcommand rejecting it must
/// name the spelling that works instead of only pointing at the
/// subcommand's help.
#[test]
fn a_rejected_version_argument_points_at_the_top_level_version() {
    for arg in ["--version", "-V"] {
        let message = unknown_argument("check", arg);
        assert_eq!(
            message,
            format!(
                "unknown check argument {arg:?}. `ripr --version` reports the binary version. Run `ripr check --help --all`."
            )
        );
    }
}

/// A command with a command-local version contract (`ripr lsp --version`)
/// must not be sent to the top level.
#[test]
fn lsp_keeps_its_own_version_contract() {
    let message = unknown_argument("lsp", "--version");
    assert!(!message.contains("`ripr --version`"), "{message}");
}

/// A wrong suggestion is worse than none. `--wat` shares only the `--`
/// with every flag `check` accepts, and an earlier revision answered
/// "did you mean `--base`?" because the shared prefix inflated similarity.
#[test]
fn unknown_argument_does_not_invent_a_match_for_an_unrelated_short_flag() {
    let message = unknown_argument("check", "--wat");
    assert_eq!(
        message,
        "unknown check argument \"--wat\". Run `ripr check --help --all`."
    );
}

/// A typed prefix is an abbreviation, not a typo: `--sea` means
/// `--seam-id`. Edit distance alone ranked `--base` (distance 2) above
/// `--seam-id` (distance 4) here.
#[test]
fn unknown_argument_prefers_an_abbreviation_over_a_closer_edit_distance() {
    let message = unknown_argument("agent brief", "--sea");
    assert!(message.contains("Did you mean `--seam-id`?"), "{message}");
}

#[test]
fn closest_prefers_the_shortest_completion_among_prefix_matches() {
    let candidates = ["--out", "--out-md", "--output-directory"];
    assert_eq!(closest("--out", candidates.into_iter()), Some("--out"));
    assert_eq!(closest("--out-", candidates.into_iter()), Some("--out-md"));
}

#[test]
fn closest_scales_the_typo_budget_to_the_dash_stripped_name() {
    // Three characters buy one edit, so an unrelated four-letter flag is
    // out of range even though both are short.
    assert_eq!(closest("--wat", ["--base"].into_iter()), None);
    // A single transposition in a longer name still resolves.
    assert_eq!(closest("--corss", ["--cross"].into_iter()), Some("--cross"));
}

#[test]
fn closest_ignores_a_bare_dash_run_with_no_name() {
    assert_eq!(closest("--", ["--base", "--root"].into_iter()), None);
}

/// A stray positional is not a mistyped flag, so it gets the pointer but no
/// flag suggestion.
#[test]
fn unknown_argument_does_not_suggest_a_flag_for_a_positional() {
    let message = unknown_argument("check", "report.json");
    assert!(!message.contains("Did you mean"), "{message}");
    assert!(
        message.contains("Run `ripr check --help --all`."),
        "{message}"
    );
}

/// Command paths whose flags live in a parent help body still resolve.
#[test]
fn unknown_argument_resolves_flags_for_nested_command_paths() {
    let message = unknown_argument("policy readiness", "--ou");
    assert!(
        message.contains("Run `ripr policy readiness --help`."),
        "{message}"
    );
}

#[test]
fn unknown_argument_does_not_suggest_a_sibling_baseline_flag() {
    let message = unknown_argument("baseline create", "--out-md");
    assert!(!message.contains("Did you mean"), "{message}");
    assert!(message.contains("ripr baseline create --help"), "{message}");
}

#[test]
fn unknown_argument_does_not_suggest_a_sibling_report_flag() {
    let message = unknown_argument("reports index", "--records");
    assert!(!message.contains("Did you mean"), "{message}");
    assert!(message.contains("ripr reports index --help"), "{message}");
}

#[test]
fn unknown_value_lists_accepted_values_and_suggests() {
    let message = unknown_value("format", "jsonn", &["human", "json", "sarif"]);
    assert_eq!(
        message,
        "unknown format \"jsonn\". Did you mean `json`? Accepted: human, json, sarif."
    );
}

#[test]
fn unknown_value_lists_accepted_values_without_a_near_match() {
    let message = unknown_value("format", "yaml", &["human", "json", "sarif"]);
    assert_eq!(
        message,
        "unknown format \"yaml\". Accepted: human, json, sarif."
    );
}

#[test]
fn unknown_value_does_not_suggest_a_shorter_token_for_a_compound_spelling() {
    let message = unknown_value("init --ci provider", "gitlab-ci", &["github", "gitlab"]);
    assert_eq!(
        message,
        "unknown init --ci provider \"gitlab-ci\". Accepted: github, gitlab."
    );
}

#[test]
fn known_flags_reads_the_option_list_and_the_owning_usage_line() {
    let help_text = "Summary line.\n\nUsage: ripr thing [--diff PATH]\n\nOptions:\n  --root PATH    Workspace root.\n  --json         Shortcut.\n  --            End of options.\n";
    assert_eq!(
        known_flags("thing", help_text),
        vec!["--diff", "--root", "--json"]
    );
}

/// `explain` and `context` had documented help bodies but no entry in
/// `help_text_for`, so `closest_flag` returned `None` at its very first
/// step and every mistyped flag on the two drill-down commands fell to the
/// bare no-suggestion branch. They are the commands the human digest tells
/// the reader to run next, so the slip is likely there.
///
/// The guard test below could not catch this: it iterates
/// `REGISTERED_COMMAND_PATHS`, and these paths were missing from that list
/// too, so the omission was invisible from both sides.
#[test]
fn explain_and_context_suggest_their_own_documented_flags() {
    for (command, typo, expected) in [
        ("explain", "--fromm", "--from"),
        ("explain", "--mod", "--mode"),
        ("context", "--fromm", "--from"),
        ("context", "--perl-fact", "--perl-facts"),
    ] {
        assert_eq!(
            unknown_argument(command, typo),
            format!(
                "unknown {command} argument {typo:?}. \
                     Did you mean `{expected}`? Run `ripr {command} --help`."
            ),
        );
    }
}

/// The parity gate counts usage-line flags as documented, so they must be
/// suggestible too. `--base` on `explain` and `--at` on `context` are
/// documented only on the `Usage:` line — the Options list never mentions
/// them — yet both are parsed, so a typo used to fall to the bare
/// no-suggestion branch while the parity gate stayed green.
#[test]
fn usage_documented_flags_become_suggestible() {
    let explain_base = unknown_argument("explain", "--bas");
    assert_eq!(
        explain_base,
        "unknown explain argument \"--bas\". \
             Did you mean `--base`? Run `ripr explain --help`."
    );
    let context_at = unknown_argument("context", "--att");
    assert_eq!(
        context_at,
        "unknown context argument \"--att\". \
             Did you mean `--at`? Run `ripr context --help`."
    );
}

/// Usage candidates inherit the sibling scoping the Options mining
/// already applies: `--previous-readiness` is documented only on the
/// readiness sibling's usage line of the shared policy body, so
/// `policy operations` must never propose it.
#[test]
fn usage_candidates_stay_scoped_to_the_owning_sibling() {
    let readiness = unknown_argument("policy readiness", "--prev");
    assert!(
        readiness.contains("Did you mean `--previous-readiness`?"),
        "{readiness}"
    );
    let operations = unknown_argument("policy operations", "--previous-readines");
    assert!(!operations.contains("Did you mean"), "{operations}");
}

/// `cache status` and `cache clear` already routed unknown flags through
/// `unknown_argument`, but they had no help body in `help_text_for` and
/// were missing from `REGISTERED_COMMAND_PATHS`, so every typo fell to the
/// bare no-suggestion branch. The accepted flags are closed and known.
#[test]
fn cache_status_and_clear_suggest_their_own_documented_flags() {
    for (command, typo, expected) in [
        ("cache status", "--jsonn", "--json"),
        ("cache clear", "--dry-runn", "--dry-run"),
        ("cache clear", "--fors", "--force"),
    ] {
        assert_eq!(
            unknown_argument(command, typo),
            format!(
                "unknown {command} argument {typo:?}. \
                     Did you mean `{expected}`? Run `ripr {command} --help`."
            ),
        );
    }
    let status_force = unknown_argument("cache status", "--force");
    assert!(
        !status_force.contains("Did you mean"),
        "cache status must not suggest a cache-clear flag: {status_force}"
    );
    let clear_json = unknown_argument("cache clear", "--json");
    assert!(
        !clear_json.contains("Did you mean"),
        "cache clear must not suggest a cache-status flag: {clear_json}"
    );
}

/// The six public commands in #3812 already rejected unknown flags, but
/// they used command-local bare error strings and had no `help_text_for`
/// body, so a typo never produced a scoped suggestion.
#[test]
fn remaining_public_flag_errors_suggest_their_own_documented_flags() {
    for (command, typo, expected) in [
        ("first-pr", "--gap-ledgr", "--gap-ledger"),
        ("first-pr", "--out-di", "--output-dir"),
        ("pr-summary", "--baselin", "--baseline"),
        ("annotations", "--commnts", "--comments"),
        ("pr-evidence", "--hea", "--head"),
        ("impacted-evidence", "--pr-evidenc", "--pr-evidence"),
        ("plus", "--gap-ledgr", "--gap-ledger"),
        ("plus", "--repo-exposure-sumary", "--repo-exposure-summary"),
    ] {
        assert_eq!(
            unknown_argument(command, typo),
            format!(
                "unknown {command} argument {typo:?}. \
                     Did you mean `{expected}`? Run `ripr {command} --help`."
            ),
        );
    }
    let first_pr_json = unknown_argument("first-pr", "--json");
    assert!(
        !first_pr_json.contains("Did you mean"),
        "first-pr must not suggest a cache-status flag: {first_pr_json}"
    );
    let summary_comments = unknown_argument("pr-summary", "--comments");
    assert!(
        !summary_comments.contains("Did you mean"),
        "pr-summary must not suggest an annotations flag: {summary_comments}"
    );
    let annotations_baseline = unknown_argument("annotations", "--baseline");
    assert!(
        !annotations_baseline.contains("Did you mean"),
        "annotations must not suggest a pr-summary flag: {annotations_baseline}"
    );
    let evidence_comments = unknown_argument("pr-evidence", "--comments");
    assert!(
        !evidence_comments.contains("Did you mean"),
        "pr-evidence must not suggest an annotations flag: {evidence_comments}"
    );
    let impacted_baseline = unknown_argument("impacted-evidence", "--baseline");
    assert!(
        !impacted_baseline.contains("Did you mean"),
        "impacted-evidence must not suggest a pr-summary flag: {impacted_baseline}"
    );
    let plus_baseline = unknown_argument("plus", "--baseline");
    assert!(
        !plus_baseline.contains("Did you mean"),
        "plus must not suggest a pr-summary flag: {plus_baseline}"
    );
    let status_gap = unknown_argument("cache status", "--gap-ledger");
    assert!(
        !status_gap.contains("Did you mean"),
        "cache status must not inherit first-pr or plus flags: {status_gap}"
    );
}

/// Every command path the CLI reports errors for must resolve to a help
/// body that documents at least one flag, otherwise `unknown_argument`
/// silently degrades to the no-suggestion branch forever.
#[test]
fn every_registered_command_path_resolves_to_documented_flags() {
    for command in help::registered_command_paths() {
        let flags = match help::help_text_for(command) {
            Some(help_text) => known_flags(command, help_text),
            None => Vec::new(),
        };
        assert!(
            !flags.is_empty(),
            "no help text documenting flags is registered for {command:?}"
        );
    }
}

/// #2583 review: `option_section` and `help_text_for` each decide, on
/// their own, which commands share a help body. If a new sibling is added
/// to `help_text_for` but not to `option_section`, that command silently
/// mines the whole shared body again — reintroducing exactly the
/// sibling-flag leak this PR fixes, with no failing test.
///
/// Binding the two by construction is a larger refactor; this pins the
/// invariant instead: every command that shares a help body with another
/// command must have an options section, and every command with an options
/// section must be one that shares a help body.
#[test]
fn every_shared_help_body_command_has_an_options_section() {
    let mut bodies: Vec<(&'static str, &'static str)> = Vec::new();
    for command in help::registered_command_paths() {
        if let Some(help_text) = help::help_text_for(command) {
            bodies.push((command, help_text));
        }
    }
    for (command, help_text) in &bodies {
        let shares_body = bodies
            .iter()
            .any(|(other, other_text)| other != command && other_text == help_text);
        assert_eq!(
            shares_body,
            option_section(command).is_some(),
            "{command:?}: shares a help body with a sibling = {shares_body}, \
                 but option_section is {:?}. These must agree, or scoped \
                 suggestions silently fall back to the whole shared body.",
            option_section(command)
        );
    }
}

/// #2583 review: sweep every registered command against every flag its
/// help body mentions anywhere — including the sibling sections a shared
/// body carries — and assert none of them is ever answered with itself.
/// This covers the whole surface rather than the two reported examples.
#[test]
fn no_registered_command_ever_suggests_the_rejected_flag_itself() {
    for command in help::registered_command_paths() {
        let Some(help_text) = help::help_text_for(command) else {
            continue;
        };
        // Deliberately mine the *whole* body, so sibling-section flags are
        // included as inputs even though scoping should exclude them as
        // candidates.
        for flag in known_flags("", help_text) {
            let message = unknown_argument(command, flag);
            assert!(
                !message.contains(&format!("Did you mean `{flag}`?")),
                "{command:?} answered {flag:?} with itself: {message}"
            );
        }
    }
}

/// Scoping must actively *select* the right sibling's flag, not merely
/// suppress suggestions. The same input resolves differently under two
/// baseline subcommands that share one help body.
#[test]
fn scoping_selects_the_subcommands_own_flag_for_a_near_miss() {
    // `--out` belongs to create; `--out-md` belongs to diff.
    let message = unknown_argument("baseline create", "--out-m");
    assert!(message.contains("Did you mean `--out`?"), "{message}");

    let message = unknown_argument("baseline diff", "--out-m");
    assert!(message.contains("Did you mean `--out-md`?"), "{message}");
}

/// A single-command help body keeps mining its full option list, because
/// its usage line is often just `ripr check [OPTIONS]`.
#[test]
fn single_command_help_still_mines_the_full_option_list() {
    let flags = match help::help_text_for("check") {
        Some(help_text) => known_flags("check", help_text),
        None => Vec::new(),
    };
    assert!(flags.contains(&"--format"), "{flags:?}");
    assert!(flags.contains(&"--worktree"), "{flags:?}");
}

/// #17342: `explain` has no JSON form; the refusal names the JSON route.
#[test]
fn explain_json_refusal_names_the_context_route() {
    assert_eq!(
        unknown_argument("explain", "--json"),
        "unknown explain argument \"--json\". `ripr explain` prints prose; for the same \
         finding as JSON run `ripr context --at <finding-id>` (output is always JSON). \
         Run `ripr explain --help`."
    );
}
