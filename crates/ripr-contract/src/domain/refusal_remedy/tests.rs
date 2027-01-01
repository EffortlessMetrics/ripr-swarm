use super::*;

#[test]
fn backticked_ripr_command_is_copied_verbatim() {
    let remedy = RefusalRemedy::from_prose(
        "no scope; run `ripr check --base BASE` or `ripr pilot --root .` to continue",
    );
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert_eq!(remedy.command.as_deref(), Some("ripr check --base BASE"));
    assert_eq!(remedy.alternatives, vec!["ripr pilot --root .".to_string()]);
    assert_eq!(remedy.fill_in, vec!["BASE".to_string()]);
}

#[test]
fn placeholder_arguments_are_reported_not_filled() {
    let remedy = RefusalRemedy::from_prose(
        "seam gone; run `ripr agent repair --phase before --seam-id <id>`",
    );
    assert_eq!(remedy.fill_in, vec!["<id>".to_string()]);
}

#[test]
fn quoted_and_unquoted_flags_after_an_instruction_verb_are_flags() {
    let quoted = RefusalRemedy::from_prose("needs a root; pass `--root <dir>`");
    assert_eq!(quoted.kind, RemedyKind::Flags);
    assert_eq!(quoted.flags, vec!["--root".to_string()]);
    let list = RefusalRemedy::from_prose("requires both; pass --before and --after");
    assert_eq!(
        list.flags,
        vec!["--before".to_string(), "--after".to_string()]
    );
}

/// Every listed joiner chains, `&` included (#15184).
#[test]
fn each_listed_flag_joiner_chains_the_next_flag() {
    for joiner in FLAG_JOINERS {
        let gap = if *joiner == "," {
            ", ".to_string()
        } else {
            format!(" {joiner} ")
        };
        let prose = format!("requires both; pass --before{gap}--after");
        let remedy = RefusalRemedy::from_prose(&prose);
        assert_eq!(
            remedy.flags,
            vec!["--before".to_string(), "--after".to_string()],
            "{prose}"
        );
    }
    let quoted = RefusalRemedy::from_prose("requires both; pass `--before` & `--after`");
    assert_eq!(
        quoted.flags,
        vec!["--before".to_string(), "--after".to_string()]
    );
}

/// A gated flag after a word that is not a joiner still does not count.
#[test]
fn a_non_joiner_between_gated_flags_does_not_chain() {
    let remedy = RefusalRemedy::from_prose("requires both; pass --before then --after");
    assert_eq!(remedy.flags, vec!["--before".to_string()]);
}

#[test]
fn flags_inside_the_command_span_belong_to_the_command() {
    let remedy = RefusalRemedy::from_prose("start over with `ripr agent repair --phase before`");
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert!(remedy.flags.is_empty(), "{:?}", remedy.flags);
    assert!(!remedy.prose_has_more);
}

/// The real trust-bound message (python_repair_binding.rs): the restart
/// command is not self-sufficient without the repeated flags.
#[test]
fn trust_bound_restart_reports_the_flags_it_requires() {
    let remedy = RefusalRemedy::from_prose(
        "the pinned state is stale; start a new attempt with `ripr agent repair --seam-id <id> --phase before`, repeating the original `--root`, `--python-repair-trust-manifest`, `--python-repair-trust-attempt`, `--edit-authorized` and `--edit-authority <identity>` flags",
    );
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert_eq!(
        remedy.command.as_deref(),
        Some("ripr agent repair --seam-id <id> --phase before")
    );
    for flag in [
        "--root",
        "--python-repair-trust-manifest",
        "--python-repair-trust-attempt",
        "--edit-authorized",
        "--edit-authority",
    ] {
        assert!(remedy.flags.iter().any(|f| f == flag), "{flag}: {remedy:?}");
    }
    assert!(remedy.prose_has_more, "command must not look complete");
}

#[test]
fn env_prerequisite_outside_the_span_is_captured_and_flagged() {
    let remedy = RefusalRemedy::from_prose(
        "the repo-exposure artifact is over budget; rerun `ripr pilot` with RIPR_PILOT_REPO_EXPOSURE_BYTES=0",
    );
    assert_eq!(remedy.command.as_deref(), Some("ripr pilot"));
    assert_eq!(
        remedy.env,
        vec!["RIPR_PILOT_REPO_EXPOSURE_BYTES=0".to_string()]
    );
    assert!(remedy.prose_has_more);
    // The retry is stated by the prose, but an unchanged retry is not
    // claimed to succeed: `retry_stated` is only what the message says.
    assert_eq!(remedy.retry_stated, Some(true));
}

#[test]
fn mcp_tool_name_is_a_remedy_when_no_cli_command_is_stated() {
    let remedy = RefusalRemedy::from_prose("list the current ids with ripr_list_gaps, then retry");
    assert_eq!(remedy.kind, RemedyKind::McpTool);
    assert_eq!(remedy.tool.as_deref(), Some("ripr_list_gaps"));
    assert_eq!(remedy.retry_stated, Some(true));
}

#[test]
fn message_without_a_stated_remedy_is_an_explicit_none() {
    for prose in [
        "the base does not resolve",
        "check the path exists and you can read it",
        "see ripr.toml and RIPR_MAX_REPO_INDEX_FILES",
        "mentions `Cargo.toml` and `ripr` alone and `ripr.toml`",
        "a flag --json appears in a sentence that is not an instruction",
        "",
    ] {
        let remedy = RefusalRemedy::from_prose(prose);
        assert_eq!(remedy, RefusalRemedy::none(), "{prose}");
    }
}

#[test]
fn retry_stated_follows_only_what_the_message_states() {
    let again = RefusalRemedy::from_prose("fix the path, then rerun");
    assert_eq!(again.retry_stated, Some(true));
    let pointless = RefusalRemedy::from_prose(
        "calling it again changes nothing; read next.static_limit instead of retrying",
    );
    assert_eq!(pointless.retry_stated, Some(false));
    let silent = RefusalRemedy::from_prose("pass `--json`");
    assert_eq!(silent.retry_stated, None);
    let lookalike = RefusalRemedy::from_prose("the field is retryable");
    assert_eq!(lookalike.retry_stated, None);
}

#[test]
fn conditional_fallback_never_outranks_the_instructed_tool() {
    // mcp/workspace.rs check_retry_recovery
    let remedy = RefusalRemedy::from_prose(
        "retry ripr_refresh with {\"base\":\"main\"}; if the failure persists, run `ripr check --root .` outside MCP for the full diagnostic",
    );
    assert_eq!(remedy.kind, RemedyKind::McpTool, "{remedy:?}");
    assert_eq!(remedy.tool.as_deref(), Some("ripr_refresh"));
    assert_eq!(remedy.command, None);
    assert_eq!(remedy.alternatives, vec!["ripr check --root .".to_string()]);
}

#[test]
fn explanatory_mention_is_not_the_primary_command() {
    // cli agent.rs unknown_seam_id_hint for a gap-shaped id
    let remedy = RefusalRemedy::from_prose(
        "`gap:...` is a `ripr check` canonical gap ID, not a seam ID; `ripr repair <gap-id> --root .` resolves it to its repair seam, or run `ripr pilot --root .` to list current seam IDs",
    );
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert_eq!(
        remedy.command.as_deref(),
        Some("ripr repair <gap-id> --root .")
    );
    assert_eq!(remedy.alternatives, vec!["ripr pilot --root .".to_string()]);
    assert_eq!(remedy.fill_in, vec!["<gap-id>".to_string()]);
    // Only an explanatory mention: explicit none, never a guess.
    let only = RefusalRemedy::from_prose("`probe:x` is a `ripr check` finding ID");
    assert_eq!(only, RefusalRemedy::none());
}

#[test]
fn conditional_tool_clause_does_not_lead_the_steps() {
    // mcp/repair.rs unknown_attempt
    let remedy = RefusalRemedy::from_prose(
        "if the id came from ripr_prepare_repair, call ripr_refresh and ripr_prepare_repair again to create a current transaction; durable attempts are listed by ripr_list_repair_attempts",
    );
    assert_eq!(remedy.tool.as_deref(), Some("ripr_refresh"), "{remedy:?}");
}

#[test]
fn a_lone_conditional_step_is_reported_as_conditional() {
    let remedy = RefusalRemedy::from_prose("if it persists, run `ripr doctor`");
    assert_eq!(remedy.command.as_deref(), Some("ripr doctor"));
    assert!(remedy.conditional, "{remedy:?}");
    // An unconditional step is not marked conditional.
    let plain = RefusalRemedy::from_prose("run `ripr doctor`");
    assert!(!plain.conditional);
    // A conditional fallback behind an instructed step is not the primary.
    let behind = RefusalRemedy::from_prose("run `ripr pilot`; if it persists, run `ripr doctor`");
    assert_eq!(behind.command.as_deref(), Some("ripr pilot"));
    assert!(!behind.conditional);
}

#[test]
fn underscore_is_a_word_character_for_retry_words() {
    assert_eq!(
        RefusalRemedy::from_prose("see the ripr_retry_budget field").retry_stated,
        None
    );
}

#[test]
fn overlong_command_spans_are_not_offered() {
    let long = format!("`ripr check {}`", "x".repeat(MAX_COMMAND_LEN));
    assert_eq!(RefusalRemedy::from_prose(&long).kind, RemedyKind::None);
}

#[test]
fn original_before_a_flag_is_not_a_verb_in_a_description() {
    let remedy = RefusalRemedy::from_prose("the base differs from the original `--base`");
    assert_eq!(remedy.kind, RemedyKind::None);
    assert!(remedy.flags.is_empty());
}

#[test]
fn keep_the_original_before_a_flag_is_still_an_instruction() {
    let remedy =
        RefusalRemedy::from_prose("keep the original `--base` and rerun with the same scope");
    assert_eq!(remedy.kind, RemedyKind::Flags);
    assert_eq!(remedy.flags, vec!["--base".to_string()]);
    assert_eq!(remedy.retry_stated, Some(true));
}

#[test]
fn repeat_the_original_before_a_flag_is_still_an_instruction() {
    let remedy = RefusalRemedy::from_prose("repeat the original `--base` and retry");
    assert_eq!(remedy.kind, RemedyKind::Flags);
    assert_eq!(remedy.flags, vec!["--base".to_string()]);
    assert_eq!(remedy.retry_stated, Some(true));
}

#[test]
fn flag_list_is_capped_at_max_listed_preserving_order() {
    let flags: Vec<String> = (1..=17).map(|n| format!("--cap-{n:02}")).collect();
    let prose = format!(
        "run `ripr doctor`; {}",
        flags
            .iter()
            .map(|f| f.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let remedy = RefusalRemedy::from_prose(&prose);
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert_eq!(remedy.flags.len(), MAX_LISTED);
    assert_eq!(
        remedy.flags,
        flags[..MAX_LISTED].to_vec(),
        "order must be preserved"
    );
    assert!(remedy.prose_has_more, "stated step with extra prose flags");
}

#[test]
fn flags_only_remedy_signals_only_distinct_overflow() {
    let flags: Vec<String> = (1..=17).map(|n| format!("--only-{n:02}")).collect();
    for (count, kind, prose_has_more) in [
        (0, RemedyKind::None, false),
        (16, RemedyKind::Flags, false),
        (17, RemedyKind::Flags, true),
    ] {
        let mut listed = flags[..count].to_vec();
        if count == 16 {
            listed.push(flags[0].clone());
        }
        let remedy = RefusalRemedy::from_prose(&format!(
            "pass {}. The message mentions --ignored",
            listed.join(" and ")
        ));
        assert_eq!(remedy.kind, kind, "{count} distinct flags");
        assert_eq!(
            remedy.flags,
            flags[..count.min(16)],
            "{count} distinct flags"
        );
        assert_eq!(
            remedy.prose_has_more, prose_has_more,
            "{count} distinct flags"
        );
    }
}

#[test]
fn exactly_max_listed_flags_are_all_reported() {
    let flags: Vec<String> = (1..=MAX_LISTED).map(|n| format!("--full-{n:02}")).collect();
    let prose = format!("run `ripr doctor`; {}", flags.join(" "));
    let remedy = RefusalRemedy::from_prose(&prose);
    assert_eq!(remedy.flags.len(), MAX_LISTED);
    assert_eq!(remedy.flags, flags);
    assert!(remedy.prose_has_more);
}

#[test]
fn duplicate_flags_do_not_consume_the_list_cap() {
    let unique: Vec<String> = (1..=MAX_LISTED).map(|n| format!("--dup-{n:02}")).collect();
    let mut prose = String::from("run `ripr doctor`; ");
    for flag in &unique {
        prose.push_str(flag);
        prose.push(' ');
        prose.push_str(flag);
        prose.push(' ');
    }
    prose.push_str("--extra-slot");
    let remedy = RefusalRemedy::from_prose(&prose);
    assert_eq!(remedy.flags.len(), MAX_LISTED);
    assert_eq!(remedy.flags, unique);
    assert!(
        !remedy.flags.iter().any(|f| f == "--extra-slot"),
        "17th distinct flag must not appear when cap is full"
    );
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn tick(span: &str) -> String {
    format!("`{span}`")
}

fn flags(prose: &str) -> Vec<String> {
    RefusalRemedy::from_prose(prose).flags
}

#[test]
fn remedy_kinds_use_their_wire_tokens() {
    assert_eq!(
        [
            RemedyKind::Command,
            RemedyKind::McpTool,
            RemedyKind::Flags,
            RemedyKind::None
        ]
        .map(RemedyKind::as_str),
        ["command", "mcp_tool", "flags", "none"]
    );
}

#[test]
fn a_command_span_needs_a_subcommand_shaped_first_word() {
    let command = |prose: &str| RefusalRemedy::from_prose(prose).command;
    assert_eq!(
        command("run `ripr --help` first").as_deref(),
        Some("ripr --help")
    );
    assert_eq!(
        command("run `ripr check2_x now`").as_deref(),
        Some("ripr check2_x now")
    );
    // Built at runtime so the source-literal corpus does not read these
    // non-commands as stated commands.
    for span in ["ripr c.toml", "ripr Check", "ripr 2fast", "ripr.toml"] {
        let prose = format!("run {} first", tick(span));
        assert_eq!(command(&prose), None, "{prose}");
    }
}

#[test]
fn a_period_inside_a_command_span_does_not_end_the_conditional_clause() {
    let remedy = RefusalRemedy::from_prose(
        "If the id is stale, run `ripr fix --note a. b` then `ripr doctor`",
    );
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert!(remedy.conditional);
    assert_eq!(remedy.command.as_deref(), Some("ripr fix --note a. b"));
    assert_eq!(remedy.alternatives, strings(&["ripr doctor"]));
}

#[test]
fn a_sentence_end_or_semicolon_closes_an_earlier_condition() {
    for prose in [
        "If it persists, see the log. Run `ripr doctor`.",
        "If it persists, see the log; run `ripr doctor`.",
    ] {
        let remedy = RefusalRemedy::from_prose(prose);
        assert_eq!(remedy.command.as_deref(), Some("ripr doctor"), "{prose}");
        assert!(!remedy.conditional, "{prose}");
    }
    // A period that does not end a sentence keeps the condition open.
    let remedy = RefusalRemedy::from_prose("If ripr.toml is stale, run `ripr doctor`");
    assert!(remedy.conditional);
}

#[test]
fn a_semicolon_inside_an_earlier_backtick_span_keeps_the_condition_open() {
    // The `;` sits inside a quoted shell line before the command, so it is
    // not a clause end and the `If ...,` condition still governs the step.
    let remedy = RefusalRemedy::from_prose("If `cargo build; cargo test` fails, run `ripr doctor`");
    assert_eq!(remedy.kind, RemedyKind::Command);
    assert_eq!(remedy.command.as_deref(), Some("ripr doctor"));
    assert!(remedy.conditional);
    // Control: the same `;` outside backticks ends the condition.
    let remedy = RefusalRemedy::from_prose("If cargo build fails; run `ripr doctor`");
    assert_eq!(remedy.command.as_deref(), Some("ripr doctor"));
    assert!(!remedy.conditional);
}

#[test]
fn a_mention_after_a_copula_is_an_instruction_only_with_an_imperative_word() {
    let explanatory = RefusalRemedy::from_prose(&format!(
        "{} is a {} finding ID",
        tick("gap:1"),
        tick("ripr check")
    ));
    assert_eq!(explanatory.kind, RemedyKind::None);
    let instructed = RefusalRemedy::from_prose("The fix is a rerun: run `ripr check` again");
    assert_eq!(instructed.kind, RemedyKind::Command);
    assert_eq!(instructed.command.as_deref(), Some("ripr check"));
}

#[test]
fn a_tool_name_needs_identifier_boundaries_and_a_name_after_the_prefix() {
    let tool = |prose: &str| RefusalRemedy::from_prose(prose).tool;
    assert_eq!(
        tool("ripr_check the workspace").as_deref(),
        Some("ripr_check")
    );
    assert_eq!(tool("call ripr_gaps_v2.").as_deref(), Some("ripr_gaps_v2"));
    assert_eq!(
        tool("call ripr_status_ now").as_deref(),
        Some("ripr_status")
    );
    for prose in [
        "call xripr_check now",
        "call ripr_ now",
        "call ripr_Check now",
        "call ripr_check9X now",
    ] {
        assert_eq!(tool(prose), None, "{prose}");
    }
}

#[test]
fn a_flag_must_start_at_a_word_boundary_with_a_lowercase_letter() {
    assert_eq!(flags("pass --json"), strings(&["--json"]));
    assert_eq!(
        flags("--json is required; pass --json"),
        strings(&["--json"])
    );
    for prose in [
        "pass a--flag",
        "pass _--flag",
        "pass .--flag",
        "pass --9x",
        "pass --Json",
        "pass ---",
    ] {
        assert_eq!(flags(prose), Vec::<String>::new(), "{prose}");
    }
}

#[test]
fn flags_inside_a_command_span_belong_to_the_command() {
    let remedy = RefusalRemedy::from_prose("Run `ripr check --base main` and pass --json.");
    assert_eq!(remedy.flags, strings(&["--json"]));
    assert!(remedy.prose_has_more);
    // Right after the closing tick is outside the span.
    let adjacent = RefusalRemedy::from_prose("Run `ripr check`--json");
    assert_eq!(adjacent.flags, strings(&["--json"]));
    let bare = RefusalRemedy::from_prose("Run `ripr check --base main`.");
    assert_eq!(bare.flags, Vec::<String>::new());
    assert!(!bare.prose_has_more);
}

#[test]
fn a_command_span_after_earlier_backtick_spans_still_owns_its_trailing_flag() {
    // Two quoted values before the command move its byte range; the range
    // must still cover the flag at the end of the span.
    let remedy = RefusalRemedy::from_prose("Neither `a` nor `b` helped; run `ripr check --all`.");
    assert_eq!(remedy.command.as_deref(), Some("ripr check --all"));
    assert_eq!(remedy.flags, Vec::<String>::new());
    assert!(!remedy.prose_has_more);
}

#[test]
fn without_a_step_only_instructed_or_listed_flags_count() {
    assert_eq!(
        flags("pass --before, --after"),
        strings(&["--before", "--after"])
    );
    assert_eq!(
        flags("pass `--before` and `--after`"),
        strings(&["--before", "--after"])
    );
    assert_eq!(
        flags("pass --before, and --after"),
        strings(&["--before", "--after"])
    );
    // A joiner far from the last counted flag does not continue the list.
    assert_eq!(
        flags("pass --before then x y z and --after"),
        strings(&["--before"])
    );
    assert_eq!(
        flags("pass --before; 3 and --after"),
        strings(&["--before"])
    );
    // A flag that is only described is not a remedy.
    assert_eq!(flags("the --before value is stale"), Vec::<String>::new());
    assert_eq!(flags("and --after"), Vec::<String>::new());
}

#[test]
fn an_open_paren_semicolon_or_colon_glued_to_the_verb_still_separates_it() {
    for prose in [
        "missing root (pass --root)",
        "missing root;pass --root",
        "missing root:pass --root",
    ] {
        assert_eq!(flags(prose), strings(&["--root"]), "{prose}");
    }
    // Control: a glued word that is not a separator hides the verb.
    assert_eq!(flags("missing root/pass --root"), Vec::<String>::new());
}

#[test]
fn a_flag_after_the_original_counts_only_when_told_to_keep_or_repeat_it() {
    for prose in [
        "repeat the original --base",
        "repeated the original --base",
        "repeating the original --base",
        "keep the original --base",
        "keeping the original --base",
    ] {
        assert_eq!(flags(prose), strings(&["--base"]), "{prose}");
    }
    assert_eq!(
        flags("this differs from the original --base"),
        Vec::<String>::new()
    );
}

#[test]
fn environment_prerequisites_are_upper_snake_assignments_outside_the_command() {
    let remedy = RefusalRemedy::from_prose(
        "set RIPR_CACHE=off (and ABC=1, again RIPR_CACHE=off.) then run `ripr check RIPR_IN_SPAN=1`",
    );
    assert_eq!(remedy.env, strings(&["RIPR_CACHE=off", "ABC=1"]));
    assert!(remedy.prose_has_more);
    for prose in [
        "set AB=1 then run `ripr check`",
        "set aBC=1 then run `ripr check`",
        "set A-B=1 then run `ripr check`",
        "set ABC= then run `ripr check`",
        "set 1BC=1 then run `ripr check`",
    ] {
        assert_eq!(
            RefusalRemedy::from_prose(prose).env,
            Vec::<String>::new(),
            "{prose}"
        );
    }
}

#[test]
fn placeholders_are_angled_braced_or_upper_case_tokens() {
    let remedy =
        RefusalRemedy::from_prose("run `ripr check <ref> {root} BASE V2 A 123 <open main BASE`");
    assert_eq!(remedy.fill_in, strings(&["<ref>", "{root}", "BASE", "V2"]));
}

#[test]
fn placeholders_need_both_delimiters_and_no_lowercase() {
    let span = tick("ripr check {base x} Base <ref BASE_2");
    let remedy = RefusalRemedy::from_prose(&format!("run {span}"));
    assert_eq!(remedy.fill_in, strings(&["BASE_2"]));
}

#[test]
fn listed_placeholders_and_env_stop_at_the_cap() {
    let names: Vec<String> = (0..MAX_LISTED + 1).map(|n| format!("NAME_{n}")).collect();
    let span = tick(&format!("ripr check {}", names.join(" ")));
    let remedy = RefusalRemedy::from_prose(&format!("run {span}"));
    assert_eq!(remedy.fill_in, names[..MAX_LISTED].to_vec());

    let pairs: Vec<String> = names.iter().map(|name| format!("{name}=1")).collect();
    let remedy = RefusalRemedy::from_prose(&format!("set {} first", pairs.join(" ")));
    assert_eq!(remedy.env, pairs[..MAX_LISTED].to_vec());
}

#[test]
fn a_dash_pair_inside_a_word_is_not_a_flag() {
    let span = tick("ripr check");
    for joined in ["x--json", "a_--json", "9--json", "v.--json"] {
        assert_eq!(
            flags(&format!("Run {span} with {joined}")),
            Vec::<String>::new(),
            "{joined}"
        );
    }
    assert_eq!(
        flags(&format!("Run {span} with --json")),
        strings(&["--json"]),
        "harness sanity: an ungated flag after a step counts"
    );
}

/// #21903: the tool a message forbids was offered as its remedy.
#[test]
fn a_forbidden_step_is_never_the_remedy() {
    for (prose, tool) in [
        (
            "do not re-send ripr_refresh while it runs: poll ripr_workspace_status until attempt_state leaves in_flight",
            Some("ripr_workspace_status"),
        ),
        (
            "do not retry ripr_prepare_repair for this item: it creates nothing. Continue with ripr_get_repair_attempt",
            Some("ripr_get_repair_attempt"),
        ),
        (
            "do not retry the same call and read ripr_workspace_status",
            Some("ripr_workspace_status"),
        ),
        ("never call ripr_refresh here", None),
        (
            "do not edit the base, call ripr_refresh",
            Some("ripr_refresh"),
        ),
    ] {
        let remedy = RefusalRemedy::from_prose(prose);
        assert_eq!(remedy.tool.as_deref(), tool, "{prose}: {remedy:?}");
    }
    let command = RefusalRemedy::from_prose("do not run `ripr init`; run `ripr check`");
    assert_eq!(command.command.as_deref(), Some("ripr check"));
    assert!(command.alternatives.is_empty(), "{command:?}");
}
