#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// Every `ripr agent` value flag is single-use (#10542): a repeat is a
/// usage error, not a silent last-win. `--root` stays last-win by family
/// contract, and `agent receipt --command` stays a repeatable
/// accumulator.
#[test]
fn agent_value_flags_refuse_repeats() -> Result<(), String> {
    let refused: Vec<(&str, Vec<&str>, &str)> = vec![
        (
            "start",
            vec!["--seam-id", "a", "--seam-id", "b"],
            "agent start takes --seam-id once",
        ),
        (
            "start",
            vec!["--seam-id", "a", "--out", "x", "--out", "y"],
            "agent start takes --out once",
        ),
        (
            "card",
            vec!["--seam-id", "a", "--seam-id", "b"],
            "agent card takes --seam-id once",
        ),
        (
            "packet",
            vec!["--seam-id", "a", "--seam-id", "b", "--gap-id", "g"],
            "agent packet takes --seam-id once",
        ),
        (
            "packet",
            vec!["--seam-id", "a", "--gap-id", "g", "--gap-id", "h"],
            "agent packet takes --gap-id once",
        ),
        (
            "repair",
            vec![
                "--seam-id",
                "a",
                "--gap-id",
                "g",
                "--phase",
                "before",
                "--phase",
                "after",
            ],
            "agent repair takes --phase once",
        ),
        (
            "repair",
            vec![
                "--seam-id",
                "a",
                "--gap-id",
                "g",
                "--phase",
                "before",
                "--base",
                "main",
                "--base",
                "dev",
            ],
            "agent repair takes --base once",
        ),
        (
            "verify",
            vec![
                "--before", "a.json", "--before", "b.json", "--after", "c.json", "--json",
            ],
            "agent verify takes --before once",
        ),
        (
            "verify",
            vec![
                "--before", "a.json", "--after", "b.json", "--after", "c.json", "--json",
            ],
            "agent verify takes --after once",
        ),
        (
            "verify",
            vec![
                "--before", "a.json", "--after", "b.json", "--gap-id", "g", "--gap-id", "h",
                "--json",
            ],
            "agent verify takes --gap-id once",
        ),
        (
            "verify-execute",
            vec![
                "--packet",
                "p.json",
                "--result-json",
                "r.json",
                "--packet",
                "q.json",
                "--json",
            ],
            "agent verify-execute takes --packet once",
        ),
        (
            "receipt",
            vec!["--seam-id", "s", "--attempt", "t1", "--attempt", "t2"],
            "agent receipt takes --attempt once",
        ),
        (
            "receipt",
            vec![
                "--seam-id",
                "s",
                "--attempt",
                "t",
                "--verify-json",
                "v.json",
                "--verify-json",
                "w.json",
                "--json",
            ],
            "agent receipt takes --verify-json once",
        ),
        (
            "status",
            vec!["--attempt", "t", "--attempt", "u"],
            "agent status takes --attempt once",
        ),
        (
            "brief",
            vec!["--seam-id", "s", "--max-seams", "1", "--max-seams", "10"],
            "agent brief takes --max-seams once",
        ),
    ];
    for (subcommand, rest, needle) in refused {
        let mut argv = vec![subcommand];
        argv.extend(rest);
        match parse_agent_args(&args(&argv)) {
            Err(message) => assert!(
                message.contains(needle),
                "{argv:?} must refuse with {needle:?}, got {message:?}"
            ),
            other => return Err(format!("{argv:?} must refuse, got {other:?}")),
        }
    }
    Ok(())
}

/// A repeated `--root` reconciles (#9008, #10542): a conflicting repeat
/// refuses naming both values, while an identical repeat is absorbed so
/// scripted double-root invocations keep working.
#[test]
fn agent_root_reconciles_repeats() -> Result<(), String> {
    match parse_agent_start_options(&args(&[
        "--root",
        "first",
        "--root",
        "second",
        "--seam-id",
        "a",
    ])) {
        Err(message) if message == "agent start takes --root once (got 'first' and 'second')" => {}
        other => {
            return Err(format!(
                "conflicting --root repeat was not refused: {other:?}"
            ));
        }
    }
    let parsed = parse_agent_start_options(&args(&[
        "--root",
        "first",
        "--root",
        "first",
        "--seam-id",
        "a",
    ]))?;
    assert_eq!(parsed.root, PathBuf::from("first"));
    Ok(())
}

/// `agent verify --gap-id` gets the same non-empty validation its
/// siblings have (#10542); an empty id used to flow to the artifact
/// layer and produce a refusal naming `gap `` `.
#[test]
fn agent_verify_rejects_empty_gap_id() -> Result<(), String> {
    let parsed = parse_agent_verify_options(&args(&[
        "--before", "a.json", "--after", "b.json", "--gap-id", "", "--json",
    ]));
    match parsed {
        Err(message) => assert!(
            message.contains(
                "agent verify --gap-id requires a non-empty ID; pass a value right after --gap-id"
            ),
            "unexpected refusal: {message:?}"
        ),
        other => return Err(format!("an empty --gap-id must refuse, got {other:?}")),
    }
    Ok(())
}

/// `agent start --out` keeps defaulting to `target/ripr/workflow` when
/// the flag is absent, now that the parser tracks it as an `Option` to
/// detect repeats.
#[test]
fn agent_start_out_dir_default_unchanged() -> Result<(), String> {
    let parsed = parse_agent_start_options(&args(&["--seam-id", "a"]))?;
    assert_eq!(parsed.out_dir, PathBuf::from("target/ripr/workflow"));
    let explicit = parse_agent_start_options(&args(&["--seam-id", "a", "--out", "elsewhere"]))?;
    assert_eq!(explicit.out_dir, PathBuf::from("elsewhere"));
    Ok(())
}

#[test]
fn agent_verify_execute_parses_bounded_options() -> Result<(), String> {
    let parsed = parse_agent_verify_execute_options(&args(&[
        "--root",
        "repo",
        "--packet",
        "packet.json",
        "--result-json",
        "result.json",
        "--authorize",
        "--cancel-after-ms",
        "250",
        "--json",
    ]))?;
    assert_eq!(parsed.root, PathBuf::from("repo"));
    assert_eq!(parsed.packet, PathBuf::from("packet.json"));
    assert_eq!(parsed.result_json, PathBuf::from("result.json"));
    assert!(parsed.authorize);
    assert_eq!(parsed.cancel_after_ms, Some(250));
    assert!(parsed.json);
    Ok(())
}

/// Authorization is a policy refusal rendered by the app layer, so the
/// parser must accept its absence and record it rather than erroring. Only
/// genuine usage problems fail here.
#[test]
fn agent_verify_execute_defers_authorization_to_the_policy_layer() -> Result<(), String> {
    let parsed = parse_agent_verify_execute_options(&args(&[
        "--packet",
        "packet.json",
        "--result-json",
        "result.json",
        "--json",
    ]))?;
    assert!(!parsed.authorize);

    for (argv, needle) in [
        (
            vec!["--packet", "packet.json", "--result-json", "result.json"],
            "--json",
        ),
        (vec!["--result-json", "result.json", "--json"], "--packet"),
        (vec!["--packet", "packet.json", "--json"], "--result-json"),
        (
            vec![
                "--packet",
                "packet.json",
                "--result-json",
                "result.json",
                "--cancel-after-ms",
                "0",
                "--json",
            ],
            "--cancel-after-ms requires a positive integer; pass a whole number of 1 or more, got \"0\"",
        ),
    ] {
        let error = parse_agent_verify_execute_options(&args(&argv))
            .err()
            .ok_or_else(|| format!("expected {argv:?} to fail"))?;
        assert!(error.contains(needle), "{argv:?} reported {error}");
    }
    Ok(())
}

#[test]
fn agent_args_parse_help_and_brief_help() {
    assert_eq!(parse_agent_args(&args(&[])), Ok(AgentCommand::Help));
    assert_eq!(parse_agent_args(&args(&["--help"])), Ok(AgentCommand::Help));
    assert_eq!(
        parse_agent_args(&args(&["start", "--help"])),
        Ok(AgentCommand::StartHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["brief", "--help"])),
        Ok(AgentCommand::BriefHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["packet", "--help"])),
        Ok(AgentCommand::PacketHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["verify", "--help"])),
        Ok(AgentCommand::VerifyHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["receipt", "--help"])),
        Ok(AgentCommand::ReceiptHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["status", "--help"])),
        Ok(AgentCommand::StatusHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["review-summary", "--help"])),
        Ok(AgentCommand::ReviewSummaryHelp)
    );
}

#[test]
fn agent_args_reject_unknown_subcommand() {
    // #2073: a missing scope is reported before the output-format
    // requirement.
    assert_eq!(
        parse_agent_args(&args(&["packet"])),
        Err(format!(
            "agent packet requires --seam-id or --gap-ledger with --gap-id; pass `--seam-id <id>`, or pass both `--gap-ledger <path>` and `--gap-id <id>`. {SEAM_ID_SOURCE_HINT}"
        ))
    );
    assert_eq!(
        parse_agent_args(&args(&["packet", "--seam-id", "abc"])),
        Err(
            "agent packet requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_args(&args(&["other"])),
        Err(
            "unknown agent subcommand \"other\". Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair."
                .to_string()
        )
    );
}

#[test]
fn agent_args_guide_misplaced_pilot_to_top_level() {
    assert_eq!(
        parse_agent_args(&args(&["pilot", "--root", "."])),
        Err(
            "unknown agent subcommand \"pilot\". Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair. `pilot` is a top-level command. Try `ripr pilot --root <dir>`."
                .to_string()
        )
    );
}

#[test]
fn agent_repair_phase_values_keep_their_exact_meaning() -> Result<(), String> {
    for (value, selector, phase) in [
        ("before", "--seam-id", AgentRepairPhase::Before),
        ("after", "--attempt", AgentRepairPhase::After),
        ("verify", "--attempt", AgentRepairPhase::Verify),
    ] {
        let parsed = parse_agent_args(&args(&["repair", selector, "sample", "--phase", value]))?;
        let AgentCommand::Repair(options) = parsed else {
            return Err(format!("phase {value:?} selected {parsed:?}"));
        };
        assert_eq!(options.phase, phase, "phase {value:?}");
    }
    Ok(())
}

#[test]
fn agent_repair_json_flag_selects_the_stdout_document() {
    let parse = |extra: &[&str]| {
        let mut values = vec!["repair", "--seam-id", "seam:sample", "--phase", "before"];
        values.extend_from_slice(extra);
        match parse_agent_args(&args(&values)) {
            Ok(AgentCommand::Repair(options)) => Some(options.json),
            _ => None,
        }
    };
    assert_eq!(parse(&[]), Some(false));
    assert_eq!(parse(&["--json"]), Some(true));
}

/// `agent repair` takes `--quiet` like `ripr repair`, the flag twin of
/// the `RIPR_QUIET` switch the phase already honors; it leaves `--json`
/// alone.
#[test]
fn agent_repair_quiet_flag_is_the_ripr_quiet_twin() {
    let parse = |extra: &[&str]| {
        let mut values = vec!["repair", "--seam-id", "seam:sample", "--phase", "before"];
        values.extend_from_slice(extra);
        match parse_agent_args(&args(&values)) {
            Ok(AgentCommand::Repair(options)) => Some((options.quiet, options.json)),
            _ => None,
        }
    };
    assert_eq!(parse(&[]), Some((false, false)));
    assert_eq!(parse(&["--quiet"]), Some((true, false)));
    assert_eq!(parse(&["--quiet", "--json"]), Some((true, true)));
}

#[test]
fn agent_repair_parses_before_and_exact_after() {
    assert_eq!(
        parse_agent_args(&args(&[
            "repair",
            "--root",
            "repo",
            "--seam-id",
            "seam:sample",
            "--phase",
            "before",
        ])),
        Ok(AgentCommand::Repair(AgentRepairOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: Some("seam:sample".to_string()),
            gap_id: None,
            base: None,
            attempt_id: None,
            phase: AgentRepairPhase::Before,
            python_repair_trust: None,
            edit_authorization:
                super::super::super::app::python_repair_binding::EditAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_authorization:
                super::super::super::app::python_repair_verification::VerifyAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_rollback: false,
            test_result: None,
            store: None,
            json: false,
            quiet: false,
            facade_start: false,
        }))
    );
    assert_eq!(
        parse_agent_args(&args(&[
            "repair",
            "--root",
            "repo",
            "--attempt",
            "repair-attempt-0123456789abcdef01234567",
            "--phase",
            "after",
        ])),
        Ok(AgentCommand::Repair(AgentRepairOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: None,
            gap_id: None,
            base: None,
            attempt_id: Some("repair-attempt-0123456789abcdef01234567".to_string()),
            phase: AgentRepairPhase::After,
            python_repair_trust: None,
            edit_authorization:
                super::super::super::app::python_repair_binding::EditAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_authorization:
                super::super::super::app::python_repair_verification::VerifyAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_rollback: false,
            test_result: None,
            store: None,
            json: false,
            quiet: false,
            facade_start: false,
        }))
    );
}

#[test]
fn agent_repair_parses_explicit_store_and_rejects_empty() {
    assert_eq!(
        parse_agent_args(&args(&[
            "repair",
            "--root",
            "repo",
            "--store",
            "target/ripr/alt-attempts",
            "--seam-id",
            "seam:sample",
            "--phase",
            "before",
        ])),
        Ok(AgentCommand::Repair(AgentRepairOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: Some("seam:sample".to_string()),
            gap_id: None,
            base: None,
            attempt_id: None,
            phase: AgentRepairPhase::Before,
            python_repair_trust: None,
            edit_authorization:
                super::super::super::app::python_repair_binding::EditAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_authorization:
                super::super::super::app::python_repair_verification::VerifyAuthorization {
                    authorized: false,
                    authority: None,
                },
            verify_rollback: false,
            test_result: None,
            store: Some(PathBuf::from("target/ripr/alt-attempts")),
            json: false,
            quiet: false,
            facade_start: false,
        }))
    );
    assert_eq!(
        parse_agent_args(&args(&[
            "repair",
            "--store",
            "",
            "--seam-id",
            "seam:sample",
            "--phase",
            "before",
        ])),
        Err(
            "agent repair --store requires a non-empty path; pass a value right after --store"
                .to_string()
        )
    );
}

#[test]
fn agent_repair_parses_the_python_repair_trust_binding_flags() -> Result<(), String> {
    let authorized =
        |authority: Option<&str>| crate::app::python_repair_binding::EditAuthorization {
            authorized: true,
            authority: authority.map(str::to_string),
        };
    let parsed = parse_agent_args(&args(&[
        "repair",
        "--root",
        "repo",
        "--seam-id",
        "seam:sample",
        "--phase",
        "before",
        "--python-repair-trust-manifest",
        "target/ripr/manifest.json",
        "--python-repair-trust-attempt",
        "att-trust-1",
        "--edit-authorized",
        "--edit-authority",
        "operator-a",
    ]));
    let Ok(AgentCommand::Repair(options)) = parsed else {
        return Err("trust-flag invocation did not parse".to_string());
    };
    let Some(trust) = &options.python_repair_trust else {
        return Err("trust flags were dropped during parsing".to_string());
    };
    if trust.manifest_path != std::path::Path::new("target/ripr/manifest.json")
        || trust.attempt_id != "att-trust-1"
        || options.edit_authorization != authorized(Some("operator-a"))
    {
        return Err(format!("trust binding options parsed wrong: {options:?}"));
    }

    for (argv, needle) in [
        (
            vec!["--python-repair-trust-manifest", "m.json"],
            "--python-repair-trust-attempt",
        ),
        (
            vec!["--python-repair-trust-attempt", "att"],
            "--python-repair-trust-manifest",
        ),
        (vec!["--edit-authority", "op"], "--edit-authorized"),
        (vec!["--edit-authorized"], "--edit-authority"),
        (
            vec![
                "--python-repair-trust-manifest",
                "m.json",
                "--python-repair-trust-attempt",
                "att",
            ],
            "--edit-authorized",
        ),
        (
            vec![
                "--python-repair-trust-manifest",
                "m.json",
                "--python-repair-trust-attempt",
                "att",
                "--edit-authorized",
                "--edit-authority",
                "op",
                "--phase",
                "after",
                "--attempt",
                "repair-attempt-0123456789abcdef01234567",
            ],
            "only valid with --phase before",
        ),
        (
            vec!["--edit-authorized", "--edit-authority", "op"],
            "--python-repair-trust-manifest",
        ),
    ] {
        let mut full = vec!["repair", "--root", "repo", "--seam-id", "seam:sample"];
        full.extend(argv.iter().copied());
        match parse_agent_args(&args(&full)) {
            Err(error) if error.contains(needle) => {}
            other => {
                return Err(format!(
                    "expected rejection containing `{needle}` for {argv:?}, got {other:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn agent_repair_keeps_unambiguous_seam_after_compatibility() {
    assert_eq!(
        parse_agent_args(&args(&[
            "repair",
            "--seam-id",
            "seam:sample",
            "--phase",
            "after",
        ])),
        Ok(AgentCommand::Repair(AgentRepairOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            seam_id: Some("seam:sample".to_string()),
            gap_id: None,
            base: None,
            attempt_id: None,
            phase: AgentRepairPhase::After,
            python_repair_trust: None,
            edit_authorization: crate::app::python_repair_binding::EditAuthorization {
                authorized: false,
                authority: None,
            },
            verify_authorization: crate::app::python_repair_verification::VerifyAuthorization {
                authorized: false,
                authority: None,
            },
            verify_rollback: false,
            test_result: None,
            store: None,
            json: false,
            quiet: false,
            facade_start: false,
        }))
    );
}

#[test]
fn agent_repair_refuses_verify_rollback_outside_the_verify_phase() -> Result<(), String> {
    // A rollback demand on another phase must be refused at parse time,
    // never silently consumed and dropped.
    for argv in [
        vec![
            "repair",
            "--seam-id",
            "seam:sample",
            "--phase",
            "before",
            "--verify-rollback",
        ],
        vec![
            "repair",
            "--attempt",
            "repair-attempt-0123456789abcdef01234567",
            "--phase",
            "after",
            "--verify-rollback",
        ],
        vec!["repair", "--seam-id", "seam:sample", "--verify-rollback"],
    ] {
        let error = match parse_agent_args(&args(&argv)) {
            Ok(parsed) => return Err(format!("expected {argv:?} to fail, got {parsed:?}")),
            Err(error) => error,
        };
        assert!(
            error.contains("only valid with --phase verify"),
            "{argv:?} reported {error}"
        );
    }
    // On the verify phase itself, a rollback without the authorization
    // pair still refuses with its own named guard.
    let error = match parse_agent_args(&args(&[
        "repair",
        "--attempt",
        "repair-attempt-0123456789abcdef01234567",
        "--phase",
        "verify",
        "--verify-rollback",
    ])) {
        Ok(parsed) => return Err(format!("expected verify rollback to fail, got {parsed:?}")),
        Err(error) => error,
    };
    assert!(
        error.contains("--verify-rollback requires --verify-authorized"),
        "verify-phase rollback reported {error}"
    );
    Ok(())
}

const TS_GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
const PY_GAP: &str =
    "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20";

#[test]
fn agent_repair_gap_id_parses_a_gap_bound_before_start() -> Result<(), String> {
    for gap in [TS_GAP, PY_GAP] {
        let command = parse_agent_args(&args(&[
            "repair", "--gap-id", gap, "--base", "HEAD~1", "--root", "repo", "--phase", "before",
        ]))?;
        let AgentCommand::Repair(options) = command else {
            return Err("expected a repair command".to_string());
        };
        if options.gap_id.as_deref() != Some(gap)
            || options.base.as_deref() != Some("HEAD~1")
            || options.seam_id.is_some()
            || options.phase != AgentRepairPhase::Before
        {
            return Err(format!("gap-bound options not parsed: {options:?}"));
        }
    }
    Ok(())
}

#[test]
fn agent_repair_rust_gap_id_parses_as_the_seam_repair_route() -> Result<(), String> {
    const RUST_GAP: &str = "gap:rust:src/lib.rs:shipping:predicate_boundary:predicate:weight==20";
    for extra in [Vec::new(), vec!["--base", "HEAD~1"]] {
        let mut argv = vec![
            "repair", "--gap-id", RUST_GAP, "--root", "repo", "--phase", "before",
        ];
        argv.extend(extra);
        let command = parse_agent_args(&args(&argv))?;
        let AgentCommand::Repair(options) = command else {
            return Err("expected a repair command".to_string());
        };
        if options.gap_id.is_some()
            || options.seam_id.as_deref() != Some(RUST_GAP)
            || options.phase != AgentRepairPhase::Before
            || options.base.is_some() != argv.contains(&"--base")
        {
            return Err(format!("rust gap options not parsed: {options:?}"));
        }
    }
    let err = parse_agent_args(&args(&[
        "repair",
        "--gap-id",
        RUST_GAP,
        "--python-repair-trust-manifest",
        "m.json",
        "--python-repair-trust-attempt",
        "repair-attempt-0123456789abcdef01234567",
        "--edit-authorized",
        "--edit-authority",
        "agent",
    ]))
    .err()
    .ok_or_else(|| "rust --gap-id with Python trust flags must be refused".to_string())?;
    if !err.contains("does not take the Python repair-trust flags") {
        return Err(format!("rust trust-flag refusal changed: {err}"));
    }
    Ok(())
}

#[test]
fn agent_repair_gap_id_is_exclusive_and_typescript_or_python_only() -> Result<(), String> {
    let cases: [(Vec<&str>, &str); 8] = [
        (
            vec![
                "repair",
                "--seam-id",
                "seam:x",
                "--gap-id",
                TS_GAP,
                "--base",
                "b",
            ],
            "agent repair takes either --seam-id or --gap-id",
        ),
        (
            vec![
                "repair",
                "--gap-id",
                "gap:perl:lib/Pricing.pm:discount:predicate",
                "--base",
                "b",
            ],
            "covers Rust files only",
        ),
        (vec!["repair", "--gap-id", TS_GAP], "requires --base <ref>"),
        (
            vec!["repair", "--gap-id", "gap:python:pricing/core.py:units>=20"],
            "requires --base <ref>",
        ),
        (
            vec!["repair", "--gap-id", "gap:python:", "--base", "b"],
            "accepts a canonical Rust gap",
        ),
        (
            vec!["repair", "--seam-id", "seam:x", "--base", "b"],
            "--base is only valid with --gap-id",
        ),
        (
            vec![
                "repair", "--gap-id", TS_GAP, "--base", "b", "--phase", "after",
            ],
            "only valid with --phase before",
        ),
        (
            vec![
                "repair",
                "--gap-id",
                TS_GAP,
                "--base",
                "b",
                "--python-repair-trust-manifest",
                "m.json",
                "--python-repair-trust-attempt",
                "repair-attempt-0123456789abcdef01234567",
                "--edit-authorized",
                "--edit-authority",
                "agent",
            ],
            "does not take the Python repair-trust flags",
        ),
    ];
    for (argv, needle) in cases {
        let err = parse_agent_args(&args(&argv))
            .err()
            .ok_or_else(|| format!("{argv:?} must be refused"))?;
        if !err.contains(needle) {
            return Err(format!("{argv:?}: expected `{needle}` in `{err}`"));
        }
    }
    Ok(())
}

#[test]
fn agent_repair_missing_seam_id_hint_names_the_selected_root() -> Result<(), String> {
    let err = parse_agent_args(&args(&[
        "repair",
        "--phase",
        "before",
        "--root",
        "other repo",
    ]))
    .err()
    .ok_or_else(|| "a before phase without --seam-id must be refused".to_string())?;
    if !err.contains("ripr pilot --root ")
        || !err.contains("other repo")
        || err.contains("--root .`")
    {
        return Err(format!("hint must carry the typed root: {err}"));
    }
    Ok(())
}

#[test]
fn agent_repair_rejects_ambiguous_or_phase_wrong_identity() -> Result<(), String> {
    for (argv, needle) in [
        (vec!["repair", "--phase", "before"], "requires --seam-id"),
        (
            vec![
                "repair",
                "--attempt",
                "repair-attempt-0123456789abcdef01234567",
            ],
            "only valid with --phase after or --phase verify",
        ),
        (
            vec!["repair", "--phase", "after"],
            "requires --attempt <id> or --seam-id <id>",
        ),
        (
            vec![
                "repair",
                "--seam-id",
                "seam:sample",
                "--attempt",
                "repair-attempt-0123456789abcdef01234567",
                "--phase",
                "after",
            ],
            "either --attempt <id> or --seam-id <id>, not both",
        ),
        (
            vec!["repair", "--seam-id", "", "--phase", "before"],
            "non-empty ID",
        ),
        (
            vec!["repair", "--attempt", "", "--phase", "after"],
            "non-empty ID",
        ),
    ] {
        let error = match parse_agent_args(&args(&argv)) {
            Ok(parsed) => return Err(format!("expected {argv:?} to fail, got {parsed:?}")),
            Err(error) => error,
        };
        assert!(error.contains(needle), "{argv:?} reported {error}");
    }
    Ok(())
}

#[test]
fn agent_args_parse_start_request() {
    assert_eq!(
        parse_agent_args(&args(&[
            "start",
            "--root",
            "repo",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--out",
            "target/ripr/workflow",
        ])),
        Ok(AgentCommand::Start(AgentStartOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            out_dir: PathBuf::from("target/ripr/workflow"),
            json: false,
        }))
    );
}

#[test]
fn agent_start_parses_optional_json_flag() {
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id", "f3c9e4d21a0b7c88"])),
        Ok(AgentStartOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            out_dir: PathBuf::from("target/ripr/workflow"),
            json: false,
        })
    );
    assert_eq!(
        parse_agent_args(&args(&[
            "start",
            "--root",
            "repo",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--json",
        ])),
        Ok(AgentCommand::Start(AgentStartOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            out_dir: PathBuf::from("target/ripr/workflow"),
            json: true,
        }))
    );
}

#[test]
fn agent_start_defaults_out_dir_and_requires_seam_id() {
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id", "f3c9e4d21a0b7c88"])),
        Ok(AgentStartOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            out_dir: PathBuf::from("target/ripr/workflow"),
            json: false,
        })
    );
    assert_eq!(
        parse_agent_start_options(&args(&[])),
        Err(format!(
            "agent start requires --seam-id; add `--seam-id <id>`. {EXACT_SEAM_ID_SOURCE_HINT}"
        ))
    );
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id", ""])),
        Err(
            "agent start --seam-id requires a non-empty ID; pass a value right after --seam-id"
                .to_string()
        )
    );
}

#[test]
fn agent_start_requires_values_and_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_start_options(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id"])),
        Err("missing value for --seam-id; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_start_options(&args(&["--out"])),
        Err("missing value for --out; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id", "abc", "--out", ""])),
        Err(
            "agent start --out requires a non-empty path; pass a value right after --out"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_start_options(&args(&["--seam-id", "abc", "--xml"])),
        Err("unknown agent start argument \"--xml\". Run `ripr agent start --help`.".to_string())
    );
}

#[test]
fn agent_args_parse_brief_request() {
    assert_eq!(
        parse_agent_args(&args(&["brief", "--diff", "change.diff", "--json"])),
        Ok(AgentCommand::Brief(AgentBriefOptions {
            line_ranges: false,
            root: PathBuf::from("."),
            root_explicit: false,
            working_set: AgentBriefWorkingSet::Diff(PathBuf::from("change.diff")),
            json: true,
            max_seams: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
            out: None,
        }))
    );
}

#[test]
fn agent_brief_parses_diff_scope() {
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--root",
            "repo",
            "--diff",
            "change.diff",
            "--json",
            "--max-seams",
            "2",
        ])),
        Ok(AgentBriefOptions {
            line_ranges: false,
            root: PathBuf::from("repo"),
            root_explicit: true,
            working_set: AgentBriefWorkingSet::Diff(PathBuf::from("change.diff")),
            json: true,
            max_seams: 2,
            out: None,
        })
    );
}

#[test]
fn agent_brief_parses_base_scope() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--base", "main", "--json"])),
        Ok(AgentBriefOptions {
            line_ranges: false,
            root: PathBuf::from("."),
            root_explicit: false,
            working_set: AgentBriefWorkingSet::Base("main".to_string()),
            json: true,
            max_seams: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
            out: None,
        })
    );
}

#[test]
fn agent_brief_parses_file_scope() {
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--files",
            "src/pricing.rs, tests/pricing.rs",
            "--json",
        ])),
        Ok(AgentBriefOptions {
            line_ranges: false,
            root: PathBuf::from("."),
            root_explicit: false,
            working_set: AgentBriefWorkingSet::Files(vec![
                PathBuf::from("src/pricing.rs"),
                PathBuf::from("tests/pricing.rs"),
            ]),
            json: true,
            max_seams: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
            out: None,
        })
    );
}

#[test]
fn agent_brief_parses_seam_id_scope() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--seam-id", "f3c9e4d21a0b7c88", "--json",])),
        Ok(AgentBriefOptions {
            line_ranges: false,
            root: PathBuf::from("."),
            root_explicit: false,
            working_set: AgentBriefWorkingSet::SeamId("f3c9e4d21a0b7c88".to_string()),
            json: true,
            max_seams: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
            out: None,
        })
    );
}

#[test]
fn agent_brief_requires_json() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--diff", "change.diff"])),
        Err(
            "agent brief requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        )
    );
}

#[test]
fn agent_brief_requires_exactly_one_working_set() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--json"])),
        Err(format!(
            "agent brief requires exactly one of --diff, --base, --files, or --seam-id; pass `--base <rev> --json` to brief the changes since that revision, or `--seam-id <id> --json` for one seam. {EXACT_SEAM_ID_SOURCE_HINT}"
        ))
    );
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--diff",
            "change.diff",
            "--files",
            "src/lib.rs",
            "--json",
        ])),
        Err(
            "agent brief requires exactly one of --diff, --base, --files, or --seam-id".to_string()
        )
    );
}

#[test]
fn agent_brief_requires_values_for_value_flags() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--diff"])),
        Err("missing value for --diff; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--base"])),
        Err("missing value for --base; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--files"])),
        Err("missing value for --files; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--seam-id"])),
        Err("missing value for --seam-id; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--max-seams"])),
        Err("missing value for --max-seams; pass a value right after it".to_string())
    );
}

#[test]
fn agent_brief_rejects_invalid_limits_and_file_lists() {
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--diff",
            "change.diff",
            "--json",
            "--max-seams",
            "many",
        ])),
        Err("--max-seams requires a positive integer; pass a whole number of 1 or more, got \"many\"".to_string())
    );
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--diff",
            "change.diff",
            "--json",
            "--max-seams",
            "0",
        ])),
        Err(
            "--max-seams requires a positive integer; pass a whole number of 1 or more, got \"0\""
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_brief_options(&args(&[
            "--diff",
            "change.diff",
            "--json",
            "--max-seams",
            "11",
        ])),
        Err(
            "--max-seams takes at most 10; pass a whole number from 1 to 10, got \"11\""
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_brief_options(&args(&["--files", "src/lib.rs,", "--json"])),
        Err("agent brief --files requires non-empty paths; pass comma-separated paths with no empty entries, such as `--files src/a.rs,src/b.rs`".to_string())
    );
}

#[test]
fn agent_brief_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_brief_options(&args(&["--diff", "change.diff", "--xml"])),
        Err("unknown agent brief argument \"--xml\". Run `ripr agent brief --help`.".to_string())
    );
}

#[test]
fn agent_packet_parses_seam_id_request() {
    assert_eq!(
        parse_agent_packet_options(&args(&[
            "--root",
            "repo",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--json",
        ])),
        Ok(AgentPacketOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: Some("f3c9e4d21a0b7c88".to_string()),
            gap_ledger: None,
            gap_id: None,
            json: true,
            out: None,
        })
    );
}

#[test]
fn agent_packet_requires_json_and_seam_id() {
    assert_eq!(
        parse_agent_packet_options(&args(&["--seam-id", "abc"])),
        Err(
            "agent packet requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_packet_options(&args(&["--json"])),
        Err(format!(
            "agent packet requires --seam-id or --gap-ledger with --gap-id; pass `--seam-id <id>`, or pass both `--gap-ledger <path>` and `--gap-id <id>`. {SEAM_ID_SOURCE_HINT}"
        ))
    );
    assert_eq!(
        parse_agent_packet_options(&args(&["--seam-id", "", "--json"])),
        Err(
            "agent packet --seam-id requires a non-empty ID; pass a value right after --seam-id"
                .to_string()
        )
    );
}

#[test]
fn agent_packet_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_packet_options(&args(
            &["--seam-id", "f3c9e4d21a0b7c88", "--json", "--xml",]
        )),
        Err("unknown agent packet argument \"--xml\". Run `ripr agent packet --help`.".to_string())
    );
}

#[test]
fn agent_card_parses_seam_id_request() {
    assert_eq!(
        parse_agent_card_options(&args(&[
            "--root",
            "repo",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--json",
        ])),
        Ok(AgentCardOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            base: None,
            json: true,
        })
    );
    // The compact human summary is the default handoff; --json is opt-in.
    assert_eq!(
        parse_agent_card_options(&args(&["--seam-id", "f3c9e4d21a0b7c88"])),
        Ok(AgentCardOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            base: None,
            json: false,
        })
    );
}

#[test]
fn agent_card_requires_seam_id_and_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_card_options(&args(&["--json"])),
        Err(format!(
            "agent card requires --seam-id; add `--seam-id <id>`. {SEAM_ID_SOURCE_HINT}"
        ))
    );
    assert_eq!(
        parse_agent_card_options(&args(&["--seam-id", ""])),
        Err(
            "agent card --seam-id requires a non-empty ID; pass a value right after --seam-id"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_card_options(&args(&["--seam-id", "abc", "--xml"])),
        Err("unknown agent card argument \"--xml\". Run `ripr agent card --help`.".to_string())
    );
}

#[test]
fn agent_packet_parses_gap_ledger_request() {
    assert_eq!(
        parse_agent_packet_options(&args(&[
            "--root",
            "repo",
            "--gap-ledger",
            "target/ripr/reports/gap-decision-ledger.json",
            "--gap-id",
            "gap:pr:pricing",
            "--json",
        ])),
        Ok(AgentPacketOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            seam_id: None,
            gap_ledger: Some(PathBuf::from(
                "target/ripr/reports/gap-decision-ledger.json"
            )),
            gap_id: Some("gap:pr:pricing".to_string()),
            json: true,
            out: None,
        })
    );
}

#[test]
fn agent_packet_requires_one_identity_source() {
    assert_eq!(
        parse_agent_packet_options(&args(&[
            "--seam-id",
            "abc",
            "--gap-ledger",
            "ledger.json",
            "--gap-id",
            "gap:a",
            "--json",
        ])),
        Err(
            "agent packet accepts either --seam-id or --gap-ledger with --gap-id, not both"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_packet_options(&args(&["--gap-ledger", "ledger.json", "--json"])),
        Err(
            "agent packet --gap-ledger requires --gap-id; add `--gap-id` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_packet_options(&args(&["--gap-id", "gap:a", "--json"])),
        Err(
            "agent packet --gap-id requires --gap-ledger; add `--gap-ledger` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_packet_options(&args(&["--gap-ledger", "", "--gap-id", "gap:a", "--json"])),
        Err("agent packet --gap-ledger requires a non-empty path; pass a value right after --gap-ledger".to_string())
    );
    assert_eq!(
        parse_agent_packet_options(&args(&[
            "--gap-ledger",
            "ledger.json",
            "--gap-id",
            "",
            "--json"
        ])),
        Err(
            "agent packet --gap-id requires a non-empty ID; pass a value right after --gap-id"
                .to_string()
        )
    );
}

#[test]
fn agent_verify_parses_before_after_request() {
    assert_eq!(
        parse_agent_verify_options(&args(&[
            "--root",
            "repo",
            "--before",
            "target/ripr/workflow/before.repo-exposure.json",
            "--after",
            "target/ripr/workflow/after.repo-exposure.json",
            "--json",
        ])),
        Ok(AgentVerifyOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            before: PathBuf::from("target/ripr/workflow/before.repo-exposure.json"),
            after: PathBuf::from("target/ripr/workflow/after.repo-exposure.json"),
            gap_id: None,
            json: true,
            out: None,
        })
    );
}

#[test]
fn agent_verify_parses_a_gap_binding() {
    let parsed = parse_agent_verify_options(&args(&[
        "--before",
        "before.json",
        "--after",
        "after.json",
        "--gap-id",
        "gap:typescript:typescript_preview:1a2b3c4d",
        "--json",
    ]));
    assert_eq!(
        parsed.map(|options| options.gap_id),
        Ok(Some(
            "gap:typescript:typescript_preview:1a2b3c4d".to_string()
        ))
    );
    assert_eq!(
        parse_agent_verify_options(&args(&[
            "--before",
            "before.json",
            "--after",
            "after.json",
            "--gap-id",
        ]))
        .map(|options| options.gap_id),
        Err("missing value for --gap-id; pass a value right after it".to_string())
    );
}

#[test]
fn agent_verify_requires_json_before_and_after() {
    assert_eq!(
        parse_agent_verify_options(&args(&[
            "--before",
            "before.json",
            "--after",
            "after.json",
        ])),
        Err(
            "agent verify requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_verify_options(&args(&["--after", "after.json", "--json"])),
        Err("agent verify requires --before <path>; pass the snapshot saved before the edit (`ripr agent verify --help` shows the loop)".to_string())
    );
    assert_eq!(
        parse_agent_verify_options(&args(&["--before", "before.json", "--json"])),
        Err("agent verify requires --after <path>; pass the snapshot saved after the edit (`ripr agent verify --help` shows the loop)".to_string())
    );
}

/// #20525: `--out` names the file each document is written to; a repeated or
/// empty path is refused instead of picking one or writing to the root.
#[test]
fn agent_documents_accept_one_non_empty_out_path() -> Result<(), String> {
    type ParseOut = fn(&[String]) -> Result<Option<PathBuf>, String>;
    let cases: [(&str, &[&str], ParseOut); 3] = [
        ("agent brief", &["--seam-id", "s1", "--json"], |args| {
            parse_agent_brief_options(args).map(|options| options.out)
        }),
        ("agent packet", &["--seam-id", "s1", "--json"], |args| {
            parse_agent_packet_options(args).map(|options| options.out)
        }),
        (
            "agent verify",
            &["--before", "b.json", "--after", "a.json", "--json"],
            |args| parse_agent_verify_options(args).map(|options| options.out),
        ),
    ];
    for (command, base, parse) in cases {
        let parse_with = |extra: &[&str]| parse(&args(&[base, extra].concat()));
        assert_eq!(parse_with(&[])?, None, "{command}");
        assert_eq!(
            parse_with(&["--out", "target/x.json"])?,
            Some(PathBuf::from("target/x.json")),
            "{command}"
        );
        for refused in [
            &["--out", "a.json", "--out", "b.json"][..],
            &["--out", " "],
            &["--out"],
        ] {
            let error = parse_with(refused)
                .err()
                .ok_or_else(|| format!("{command} accepted {refused:?}"))?;
            assert!(error.contains("--out"), "{command} {refused:?}: {error}");
        }
    }
    Ok(())
}

#[test]
fn agent_verify_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_verify_options(&args(&[
            "--before",
            "before.json",
            "--after",
            "after.json",
            "--json",
            "--format",
            "md",
        ])),
        Err(
            "unknown agent verify argument \"--format\". Run `ripr agent verify --help`."
                .to_string()
        )
    );
}

#[test]
fn agent_receipt_parses_verify_json_request() {
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--root",
            "repo",
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--test",
            "pricing_boundary",
            "--command",
            "cargo test pricing_boundary",
            "--command",
            "cargo run -p ripr -- agent verify --json",
            "--json",
            "--out",
            "target/ripr/reports/agent-receipt.json",
        ])),
        Ok(AgentReceiptOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            verify_json: PathBuf::from("target/ripr/workflow/agent-verify.json"),
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            attempt_id: None,
            test_changed: Some("pricing_boundary".to_string()),
            commands_run: vec![
                "cargo test pricing_boundary".to_string(),
                "cargo run -p ripr -- agent verify --json".to_string(),
            ],
            json: true,
            out: Some(PathBuf::from("target/ripr/reports/agent-receipt.json")),
        })
    );
}

#[test]
fn agent_receipt_parses_attempt_selection() {
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "target/ripr/workflow/agent-verify.json",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--attempt",
            "repair-attempt-f3c9e4d21a0b7c88",
            "--json",
        ])),
        Ok(AgentReceiptOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            verify_json: PathBuf::from("target/ripr/workflow/agent-verify.json"),
            seam_id: "f3c9e4d21a0b7c88".to_string(),
            attempt_id: Some("repair-attempt-f3c9e4d21a0b7c88".to_string()),
            test_changed: None,
            commands_run: Vec::new(),
            json: true,
            out: None,
        })
    );
}

#[test]
fn agent_receipt_rejects_a_blank_attempt_id() {
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "v.json",
            "--seam-id",
            "s",
            "--attempt",
            "  ",
            "--json",
        ])),
        Err(
            "agent receipt --attempt requires a non-empty ID; pass a value right after --attempt"
                .to_string()
        )
    );
}

#[test]
fn agent_receipt_requires_json_verify_json_and_seam_id() {
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "abc",
        ])),
        Err(
            "agent receipt requires --json (the supported output for this subcommand); add --json to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_receipt_options(&args(&["--seam-id", "abc", "--json"])),
        Err("agent receipt requires --verify-json <path>; add `--verify-json <path>` to the command".to_string())
    );
    assert_eq!(
        parse_agent_receipt_options(&args(&["--verify-json", "agent-verify.json", "--json"])),
        Err("agent receipt requires --seam-id; add `--seam-id` to the command".to_string())
    );
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "",
            "--json",
        ])),
        Err(
            "agent receipt --seam-id requires a non-empty ID; pass a value right after --seam-id"
                .to_string()
        )
    );
}

#[test]
fn agent_receipt_rejects_unknown_arguments_and_empty_metadata() {
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "abc",
            "--json",
            "--format",
            "md",
        ])),
        Err(
            "unknown agent receipt argument \"--format\". Run `ripr agent receipt --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "abc",
            "--test",
            "",
            "--json",
        ])),
        Err(
            "agent receipt --test requires a non-empty value; pass a value right after --test"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_receipt_options(&args(&[
            "--verify-json",
            "agent-verify.json",
            "--seam-id",
            "abc",
            "--command",
            "",
            "--json",
        ])),
        Err("agent receipt --command requires a non-empty value; pass a value right after --command".to_string())
    );
}

#[test]
fn agent_status_parses_root_and_json() {
    assert_eq!(
        parse_agent_status_options(&args(&["--root", "repo", "--json"])),
        Ok(AgentStatusOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: true,
            out_dir: None,
            store: None,
            attempt_id: None,
        })
    );
    assert_eq!(
        parse_agent_args(&args(&["status", "--root", "repo", "--json"])),
        Ok(AgentCommand::Status(AgentStatusOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: true,
            out_dir: None,
            store: None,
            attempt_id: None,
        }))
    );
}

#[test]
fn agent_status_parses_explicit_store_and_rejects_empty() {
    assert_eq!(
        parse_agent_status_options(&args(&[
            "--root",
            "repo",
            "--store",
            "target/ripr/alt-attempts",
            "--json",
        ])),
        Ok(AgentStatusOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: true,
            out_dir: None,
            store: Some(PathBuf::from("target/ripr/alt-attempts")),
            attempt_id: None,
        })
    );
    assert_eq!(
        parse_agent_status_options(&args(&["--store", ""])),
        Err(
            "agent status --store requires a non-empty path; pass a value right after --store"
                .to_string()
        )
    );
}

#[test]
fn agent_status_parses_exact_attempt_selection_and_rejects_empty() {
    let attempt = "repair-attempt-0123456789abcdef01234567";
    assert_eq!(
        parse_agent_status_options(&args(&["--root", "repo", "--attempt", attempt])),
        Ok(AgentStatusOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: false,
            out_dir: None,
            store: None,
            attempt_id: Some(attempt.to_string()),
        })
    );
    assert_eq!(
        parse_agent_status_options(&args(&[
            "--attempt",
            attempt,
            "--store",
            "target/ripr/alt-attempts",
            "--json",
        ])),
        Ok(AgentStatusOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            json: true,
            out_dir: None,
            store: Some(PathBuf::from("target/ripr/alt-attempts")),
            attempt_id: Some(attempt.to_string()),
        })
    );
    assert_eq!(
        parse_agent_status_options(&args(&["--attempt", ""])),
        Err("agent status --attempt requires a non-empty repair attempt ID; pass a value right after --attempt".to_string())
    );
}

#[test]
fn agent_status_parses_human_default_and_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_status_options(&args(&[])),
        Ok(AgentStatusOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            json: false,
            out_dir: None,
            store: None,
            attempt_id: None,
        })
    );
    assert_eq!(
        parse_agent_status_options(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_status_options(&args(&["--json", "--xml"])),
        Err("unknown agent status argument \"--xml\". Run `ripr agent status --help`.".to_string())
    );
}

#[test]
fn agent_review_summary_parses_root_json_and_human_default() {
    assert_eq!(
        parse_agent_review_summary_options(&args(&["--root", "repo", "--json"])),
        Ok(AgentReviewSummaryOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: true,
        })
    );
    assert_eq!(
        parse_agent_review_summary_options(&args(&[])),
        Ok(AgentReviewSummaryOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            json: false,
        })
    );
    assert_eq!(
        parse_agent_args(&args(&["review-summary", "--root", "repo"])),
        Ok(AgentCommand::ReviewSummary(AgentReviewSummaryOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            json: false,
        }))
    );
}

#[test]
fn agent_review_summary_requires_values_and_rejects_unknown_arguments() {
    assert_eq!(
        parse_agent_review_summary_options(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_review_summary_options(&args(&["--xml"])),
        Err("unknown agent review-summary argument \"--xml\". Run `ripr agent review-summary --help`.".to_string())
    );
}

fn stub_options(
    selector: crate::app::test_stub::TestStubSelector,
    root: &str,
    root_explicit: bool,
    write: bool,
    json: bool,
) -> AgentStubOptions {
    AgentStubOptions {
        root: PathBuf::from(root),
        root_explicit,
        selector,
        was: None,
        write,
        nearest: false,
        json,
    }
}

#[test]
fn agent_stub_parses_nearest_for_at_and_refuses_it_for_seam_id() {
    let parsed =
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:3", "--nearest"])).map(|o| o.nearest);
    assert_eq!(parsed, Ok(true));
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "abc123def456", "--nearest"])),
        Err("agent stub --nearest applies to --at only".to_string())
    );
}

#[test]
fn agent_stub_parses_seam_id_and_at_selectors_with_flags() {
    use crate::app::test_stub::TestStubSelector;
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "abc123def456"])),
        Ok(stub_options(
            TestStubSelector::SeamId("abc123def456".to_string()),
            ".",
            false,
            false,
            false,
        ))
    );
    assert_eq!(
        parse_agent_args(&args(&[
            "stub",
            "--root",
            "repo",
            "--at",
            "src/lib.rs:42",
            "--write",
            "--json",
        ])),
        Ok(AgentCommand::Stub(stub_options(
            TestStubSelector::At {
                file: "src/lib.rs".to_string(),
                line: 42,
                kind: None,
            },
            "repo",
            true,
            true,
            true,
        )))
    );
}

/// #21814: `--was` takes one Rust condition, for a changed condition only.
#[test]
fn agent_stub_takes_the_old_condition_once_and_only_for_a_predicate() -> Result<(), String> {
    let parse = |extra: &[&str]| {
        let mut all = vec!["--at", "src/lib.rs:9"];
        all.extend(extra);
        parse_agent_stub_options(&args(&all))
    };
    for was in ["value >= 10", "-3 < value", "false", "a && !b"] {
        let options = parse(&["--kind", "predicate", "--was", was])?;
        assert_eq!(options.was.as_deref(), Some(was));
    }
    for (extra, message) in [
        (
            &["--was", "a > 1", "--was", "a > 2"][..],
            "takes --was once",
        ),
        (
            &["--was", "a > 1 {"],
            "--was expects the old Rust condition",
        ),
        (&["--was", "a; b"], "--was expects the old Rust condition"),
        (
            &["--was", "a > 1", "--kind", "return_value"],
            "takes --kind predicate, not return_value",
        ),
    ] {
        let error = parse(extra).err().unwrap_or_default();
        assert!(error.contains(message), "{extra:?}: {error}");
    }
    Ok(())
}

#[test]
fn agent_stub_requires_a_selector_and_exactly_one() {
    assert_eq!(
        parse_agent_stub_options(&args(&["--json"])),
        Err(
            "agent stub requires --seam-id ID or --at FILE:LINE (the location `ripr check` prints)"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "a", "--at", "src/lib.rs:3"])),
        Err("agent stub takes one of --seam-id or --at".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:3", "--at", "src/lib.rs:4"])),
        Err("agent stub takes one of --seam-id or --at".to_string())
    );
}

#[test]
fn agent_stub_rejects_blank_missing_and_malformed_selector_values() {
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "  "])),
        Err(
            "agent stub --seam-id requires a non-empty value; pass a value right after --seam-id"
                .to_string()
        )
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", ""])),
        Err(
            "agent stub --at requires a non-empty value; pass a value right after --at".to_string()
        )
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at"])),
        Err("missing value for --at; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--kind"])),
        Err("missing value for --kind; pass a value right after it".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs"])),
        Err("--at expects FILE:LINE (for example src/lib.rs:12), got \"src/lib.rs\"".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:abc"])),
        Err("--at expects FILE:LINE with a line number, got \"src/lib.rs:abc\"".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:0"])),
        Err("--at expects FILE:LINE, got \"src/lib.rs:0\"".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", " :7"])),
        Err("--at expects FILE:LINE, got \" :7\"".to_string())
    );
}

#[test]
fn agent_stub_kind_applies_to_at_only_and_must_be_a_probe_family() {
    use crate::app::test_stub::TestStubSelector;
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:9", "--kind", "predicate"])),
        Ok(stub_options(
            TestStubSelector::At {
                file: "src/lib.rs".to_string(),
                line: 9,
                kind: Some("predicate".to_string()),
            },
            ".",
            false,
            false,
            false,
        ))
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--kind", "match_arm", "--at", "a.rs:1"])),
        Ok(stub_options(
            TestStubSelector::At {
                file: "a.rs".to_string(),
                line: 1,
                kind: Some("match_arm".to_string()),
            },
            ".",
            false,
            false,
            false,
        ))
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "abc", "--kind", "predicate"])),
        Err("agent stub --kind applies to --at only".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--at", "src/lib.rs:9", "--kind", "bogus"])),
        Err("--kind expects a probe family such as predicate, return_value, error_path, match_arm, call_deletion, field_construction, or side_effect, got \"bogus\"".to_string())
    );
    assert_eq!(
        parse_agent_stub_options(&args(&[
            "--at",
            "src/lib.rs:9",
            "--kind",
            "predicate",
            "--kind",
            "predicate",
        ])),
        Err("agent stub takes --kind once".to_string())
    );
}

#[test]
fn agent_stub_help_and_unknown_arguments() {
    assert_eq!(
        parse_agent_args(&args(&["stub", "--seam-id", "x", "-h"])),
        Ok(AgentCommand::StubHelp)
    );
    assert_eq!(
        parse_agent_args(&args(&["stub", "--help"])),
        Ok(AgentCommand::StubHelp)
    );
    assert_eq!(
        parse_agent_stub_options(&args(&["--seam-id", "x", "--force"])),
        Err("unknown agent stub argument \"--force\". Run `ripr agent stub --help`.".to_string())
    );
}
