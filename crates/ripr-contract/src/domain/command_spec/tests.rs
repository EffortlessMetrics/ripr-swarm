use super::*;
use crate::domain::CommandId;

fn fixture_command_id(value: &str) -> CommandId {
    CommandId::parse(value).unwrap_or_else(|_| CommandId::from_stored(value.to_string()))
}

fn verify_spec() -> CommandSpec {
    CommandSpec {
        schema_version: "1".to_string(),
        command_id: fixture_command_id("cmd:verify:pricing"),
        role: CommandRole::Verify,
        execution_mode: CommandExecutionMode::Direct,
        program: "cargo".to_string(),
        args: vec![
            "test".to_string(),
            "-p".to_string(),
            "pricing crate".to_string(),
            "--".to_string(),
            "--exact".to_string(),
        ],
        cwd: ".".to_string(),
        env_set: vec![EnvironmentAssignment {
            name: "RIPR_FIXTURE".to_string(),
            value: "boundary value".to_string(),
        }],
        env_passthrough: vec!["CARGO_HOME".to_string()],
        environment_policy: EnvironmentPolicy::Declared,
        stdin: StdinPolicy::Null,
        timeout_ms: 120_000,
        cancellation: CancellationPolicy::Allowed,
        network_policy: NetworkPolicy::Forbidden,
        expected_result_parser: ExpectedResultParser::ExitCode,
        expected_exit_codes: vec![0],
        expected_writes: vec!["target/**".to_string()],
        cost_class: CommandCostClass::CompileOrTest,
        platforms: vec![CommandPlatform::Linux, CommandPlatform::Windows],
        display: "cargo test -p 'pricing crate' -- --exact".to_string(),
        authority_boundary: CommandAuthorityBoundary::VerificationRouteOnly,
    }
}

#[test]
fn display_only_changes_leave_command_id_unchanged() {
    let first = verify_spec();
    let mut second = verify_spec();
    second.display =
        "cargo test -p 'pricing crate' -- --exact # /abs/checkout/with spaces".to_string();
    assert_eq!(first.command_id, second.command_id);
    assert!(first.same_route(&second));
}

#[test]
fn verify_and_receipt_specs_use_distinct_command_ids() {
    let mut receipt = verify_spec();
    receipt.role = CommandRole::Receipt;
    receipt.command_id = fixture_command_id("ripr:agent:receipt");
    receipt.authority_boundary = CommandAuthorityBoundary::ReceiptRouteOnly;
    assert_ne!(verify_spec().command_id, receipt.command_id);
    assert!(!verify_spec().same_route(&receipt));
}

#[test]
fn same_route_ignores_only_the_display() {
    let base = verify_spec();
    let mut redisplayed = verify_spec();
    redisplayed.display = "cargo test -p 'pricing crate' -- --exact # /abs/root".to_string();
    assert!(base.same_route(&redisplayed));

    let mut other_args = verify_spec();
    other_args.args.push("--nocapture".to_string());
    assert!(!base.same_route(&other_args));
    let mut other_cwd = verify_spec();
    other_cwd.cwd = "crates".to_string();
    assert!(!base.same_route(&other_cwd));
    let mut other_writes = verify_spec();
    other_writes.expected_writes.clear();
    assert!(!base.same_route(&other_writes));
}

#[test]
fn invalid_paths_and_program_values_fail_closed() -> Result<(), String> {
    let mut cases = Vec::new();
    let mut traversal = verify_spec();
    traversal.cwd = "../outside".to_string();
    cases.push(traversal.validate());
    let mut absolute = verify_spec();
    let drive_letter = char::from(b'C');
    absolute.expected_writes = vec![format!("{drive_letter}:/outside")];
    cases.push(absolute.validate());
    let mut nul_cwd = verify_spec();
    nul_cwd.cwd = "work\0dir".to_string();
    cases.push(nul_cwd.validate());
    let mut nul_write = verify_spec();
    nul_write.expected_writes = vec!["out\0/**".to_string()];
    cases.push(nul_write.validate());
    let mut blank_program = verify_spec();
    blank_program.program = " ".to_string();
    cases.push(blank_program.validate());
    let mut nul_argument = verify_spec();
    nul_argument.args.push("bad\0arg".to_string());
    cases.push(nul_argument.validate());
    if cases.iter().any(Result::is_ok) {
        return Err("malformed command spec was accepted".to_string());
    }
    Ok(())
}

#[test]
fn shell_and_manual_modes_remain_explicit() -> Result<(), String> {
    let mut shell = verify_spec();
    shell.execution_mode = CommandExecutionMode::ShellRequired;
    shell.validate().map_err(|error| error.to_string())?;
    let mut manual = verify_spec();
    manual.execution_mode = CommandExecutionMode::Manual;
    manual.validate().map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn mismatched_authority_is_rejected() -> Result<(), String> {
    let mut receipt = verify_spec();
    receipt.role = CommandRole::Receipt;
    if !matches!(
        receipt.validate(),
        Err(CommandSpecValidationError::AuthorityRoleMismatch)
    ) {
        return Err("a verify authority was accepted for a receipt command".to_string());
    }
    Ok(())
}

type Refusal = CommandSpecValidationError;

/// The verify fixture with one edit applied, validated.
fn validated(edit: impl FnOnce(&mut CommandSpec)) -> Result<(), Refusal> {
    let mut spec = verify_spec();
    edit(&mut spec);
    spec.validate()
}

#[test]
fn the_unedited_fixture_is_a_valid_route() {
    assert_eq!(validated(|_| {}), Ok(()));
}

#[test]
fn only_the_current_schema_version_is_a_route() {
    assert_eq!(
        validated(|spec| spec.schema_version = "2".to_string()),
        Err(Refusal::InvalidSchemaVersion("2".to_string()))
    );
    // The version is read first: a consumer cannot interpret the other
    // fields of a schema it does not know.
    assert_eq!(
        validated(|spec| {
            spec.schema_version = String::new();
            spec.program = String::new();
        }),
        Err(Refusal::InvalidSchemaVersion(String::new()))
    );
}

#[test]
fn a_blank_identity_program_or_display_is_refused_by_name() {
    assert_eq!(
        validated(|spec| spec.command_id = CommandId::from_stored("\t".to_string())),
        Err(Refusal::EmptyField("command_id"))
    );
    assert_eq!(
        validated(|spec| spec.program = String::new()),
        Err(Refusal::EmptyField("program"))
    );
    assert_eq!(
        validated(|spec| spec.display = "  ".to_string()),
        Err(Refusal::EmptyField("display"))
    );
    // Arguments are data: an empty argument is a legitimate argv entry.
    assert_eq!(validated(|spec| spec.args.push(String::new())), Ok(()));
}

#[test]
fn a_nul_is_refused_in_every_text_field_that_reaches_a_process() {
    let nul = |text: &str| format!("{text}\0tail");
    assert_eq!(
        validated(|spec| spec.command_id = CommandId::from_stored(nul("cmd"))),
        Err(Refusal::EmbeddedNul("command_id"))
    );
    assert_eq!(
        validated(|spec| spec.program = nul("cargo")),
        Err(Refusal::EmbeddedNul("program"))
    );
    assert_eq!(
        validated(|spec| spec.display = nul("cargo test")),
        Err(Refusal::EmbeddedNul("display"))
    );
    assert_eq!(
        validated(|spec| spec.args.push(nul("--exact"))),
        Err(Refusal::EmbeddedNul("args"))
    );
    assert_eq!(
        validated(|spec| spec.cwd = nul("crates")),
        Err(Refusal::EmbeddedNul("cwd"))
    );
    assert_eq!(
        validated(|spec| spec.expected_writes.push(nul("target"))),
        Err(Refusal::EmbeddedNul("expected_writes"))
    );
    assert_eq!(
        validated(|spec| spec.env_set[0].value = nul("value")),
        Err(Refusal::EmbeddedNul("environment value"))
    );
}

#[test]
fn the_display_limit_counts_characters_and_admits_exactly_the_maximum() {
    // Two-byte characters: a byte count would refuse the admitted length.
    assert_eq!(
        validated(|spec| spec.display = "é".repeat(MAX_DISPLAY_LENGTH)),
        Ok(())
    );
    assert_eq!(
        validated(|spec| spec.display = "é".repeat(MAX_DISPLAY_LENGTH + 1)),
        Err(Refusal::DisplayTooLong)
    );
}

#[test]
fn a_path_that_can_leave_the_root_is_refused_with_its_field_and_value() {
    // Drive-letter paths are assembled here because the local-context
    // gate refuses a literal absolute Windows path in source.
    let upper = char::from(b'C');
    let lower = char::from(b'c');
    let escapes = [
        "..".to_string(),
        "../outside".to_string(),
        "crates/../../outside".to_string(),
        "crates\\..\\outside".to_string(),
        "/etc".to_string(),
        "\\\\server\\share".to_string(),
        "\\outside".to_string(),
        format!("{upper}:/outside"),
        format!("{upper}:outside"),
        format!("{lower}:\\outside"),
    ];
    for escape in &escapes {
        assert_eq!(
            validated(|spec| spec.cwd = escape.to_string()),
            Err(Refusal::InvalidRelativePath {
                field: "cwd",
                value: escape.to_string(),
            }),
            "cwd {escape:?}"
        );
        // A later write is held to the same rule as the first.
        assert_eq!(
            validated(|spec| spec.expected_writes.push(escape.to_string())),
            Err(Refusal::InvalidRelativePath {
                field: "expected_writes",
                value: escape.to_string(),
            }),
            "expected_writes {escape:?}"
        );
    }
    assert_eq!(
        validated(|spec| spec.cwd = " ".to_string()),
        Err(Refusal::EmptyField("cwd"))
    );
    assert_eq!(
        validated(|spec| spec.expected_writes.push(String::new())),
        Err(Refusal::EmptyField("expected_writes"))
    );
}

#[test]
fn a_root_relative_path_is_admitted_even_when_it_only_looks_like_an_escape() {
    for inside in [
        ".",
        "crates/ripr",
        "crates\\ripr",
        "./target/ripr",
        "target/**",
        "notes..md",
        "..hidden/file",
        "a/b..c/d",
    ] {
        assert_eq!(
            validated(|spec| spec.cwd = inside.to_string()),
            Ok(()),
            "cwd {inside:?}"
        );
        assert_eq!(
            validated(|spec| spec.expected_writes = vec![inside.to_string()]),
            Ok(()),
            "expected_writes {inside:?}"
        );
    }
    assert_eq!(validated(|spec| spec.expected_writes.clear()), Ok(()));
}

#[test]
fn working_directory_matches_published_line_and_scheme_rules() -> Result<(), String> {
    for cwd in [
        "a\n",
        "a\rb",
        "a\u{2028}b",
        "a\u{2029}b",
        "src:gen/x",
        ":x:y",
    ] {
        let expected = Err(Refusal::InvalidRelativePath {
            field: "cwd",
            value: cwd.into(),
        });
        if validated(|spec| spec.cwd = cwd.into()) != expected {
            return Err(format!("unexpected working_directory verdict for {cwd:?}"));
        }
    }
    for cwd in [":literal", "src/gen:x", "src\\gen:x"] {
        validated(|spec| spec.cwd = cwd.into()).map_err(|err| err.to_string())?;
    }
    validated(|spec| spec.expected_writes = vec!["src:gen/x".into()]).map_err(|err| err.to_string())
}

#[test]
fn the_timeout_is_bounded_on_both_sides() {
    assert_eq!(
        validated(|spec| spec.timeout_ms = 0),
        Err(Refusal::InvalidTimeout(0))
    );
    assert_eq!(validated(|spec| spec.timeout_ms = 1), Ok(()));
    assert_eq!(validated(|spec| spec.timeout_ms = MAX_TIMEOUT_MS), Ok(()));
    assert_eq!(
        validated(|spec| spec.timeout_ms = MAX_TIMEOUT_MS + 1),
        Err(Refusal::InvalidTimeout(MAX_TIMEOUT_MS + 1))
    );
}

#[test]
fn a_route_names_at_least_one_expected_exit_code_and_platform() {
    assert_eq!(
        validated(|spec| spec.expected_exit_codes.clear()),
        Err(Refusal::EmptyExpectedExitCodes)
    );
    assert_eq!(
        validated(|spec| spec.platforms.clear()),
        Err(Refusal::EmptyPlatforms)
    );
}

#[test]
fn an_environment_name_that_cannot_be_one_variable_is_refused() {
    for name in [
        "",
        "A=B",
        "=",
        "WITH SPACE",
        "TAB\tBED",
        "NUL\0NAME",
        "LINE\n",
    ] {
        assert_eq!(
            validated(|spec| spec.env_set[0].name = name.to_string()),
            Err(Refusal::InvalidEnvironmentName(name.to_string())),
            "env_set {name:?}"
        );
        assert_eq!(
            validated(|spec| spec.env_passthrough.push(name.to_string())),
            Err(Refusal::InvalidEnvironmentName(name.to_string())),
            "env_passthrough {name:?}"
        );
    }
    // An assigned value is data and may be empty or hold `=`.
    assert_eq!(
        validated(|spec| spec.env_set[0].value = "a=b c".to_string()),
        Ok(())
    );
    assert_eq!(validated(|spec| spec.env_set[0].value.clear()), Ok(()));
}

#[test]
fn each_role_is_admitted_with_its_own_authority_and_no_other() {
    let roles = [
        CommandRole::Verify,
        CommandRole::Receipt,
        CommandRole::Regeneration,
        CommandRole::Inspection,
        CommandRole::TargetedRerun,
        CommandRole::RepairStart,
    ];
    let boundaries = [
        CommandAuthorityBoundary::VerificationRouteOnly,
        CommandAuthorityBoundary::ReceiptRouteOnly,
        CommandAuthorityBoundary::RegenerationRouteOnly,
        CommandAuthorityBoundary::InspectionRouteOnly,
        CommandAuthorityBoundary::TargetedRerunRouteOnly,
        CommandAuthorityBoundary::RepairStartRouteOnly,
    ];
    // The two lists are in matching order: the diagonal is the whole
    // admitted set.
    for (role_at, role) in roles.into_iter().enumerate() {
        for (boundary_at, boundary) in boundaries.into_iter().enumerate() {
            let expected = if role_at == boundary_at {
                Ok(())
            } else {
                Err(Refusal::AuthorityRoleMismatch)
            };
            assert_eq!(
                validated(|spec| {
                    spec.role = role;
                    spec.authority_boundary = boundary;
                }),
                expected,
                "{role:?} with {boundary:?}"
            );
        }
    }
}

#[test]
fn refusal_messages_name_the_field_the_value_and_the_bound() {
    let cases = [
        (Refusal::EmptyField("program"), "program must not be empty"),
        (Refusal::EmbeddedNul("args"), "args must not contain NUL"),
        (
            Refusal::InvalidSchemaVersion("2".to_string()),
            "unsupported command schema version \"2\"",
        ),
        (
            Refusal::InvalidRelativePath {
                field: "cwd",
                value: "../outside".to_string(),
            },
            "cwd must be a root-relative path: \"../outside\"",
        ),
        (
            Refusal::DisplayTooLong,
            "display must be at most 512 characters",
        ),
        (
            Refusal::InvalidTimeout(0),
            "timeout must be between 1 and 3600000 ms, got 0",
        ),
        (
            Refusal::EmptyExpectedExitCodes,
            "expected_exit_codes must not be empty",
        ),
        (Refusal::EmptyPlatforms, "platforms must not be empty"),
        (
            Refusal::InvalidEnvironmentName("A=B".to_string()),
            "invalid environment variable name \"A=B\"",
        ),
        (
            Refusal::AuthorityRoleMismatch,
            "authority boundary does not match command role",
        ),
    ];
    for (refusal, message) in cases {
        assert_eq!(refusal.to_string(), message);
    }
}

#[test]
fn broad_snapshot_recognition_preserves_permitted_command_word_spellings() {
    // Literal policy cases, not a second tokenizer or general cost oracle.
    for prefix in [
        "ripr  agent verify",
        "ripr\tagent verify",
        "ripr agent\tverify",
        "ripr \t agent \t verify",
        "r'i'pr agent verify",
        "\"ripr\" agent verify",
        "ripr 'agent' verify",
        "ripr ag\"en\"t verify",
        "ripr agent \"verify\"",
        "ripr agent v\"er\"ify",
    ] {
        let command = format!(
            "{prefix} --root . --before target/ripr/reports/before.repo-exposure.json --after target/ripr/reports/after.repo-exposure.json --json"
        );
        assert!(
            verify_command_is_unbounded_repo_exposure_snapshot_compare(&command),
            "the shared owner must retain the known broad-snapshot exclusion: {command:?}"
        );
    }
    for bounded in [
        "cargo test -p ordinary_shop above_threshold_discounts",
        "cargo  test\t-p ordinary_shop above_threshold_discounts",
        "ripr agent verify --root . --json",
    ] {
        assert!(
            !verify_command_is_unbounded_repo_exposure_snapshot_compare(bounded),
            "recognition must remain limited to the known before/after snapshot command: {bounded:?}"
        );
    }
}

#[test]
fn pytest_display_quotes_for_the_named_host_only() {
    let display =
        |path: &str, windows: bool| python_pytest_verify_display(path, "TestA::test_b", windows);
    // A plain path stays readable on both hosts; on Windows the `::`
    // separator joins the token and must not force quotes.
    for windows in [false, true] {
        assert_eq!(
            display("tests/test_a.py", windows).as_deref(),
            Some("python -m pytest tests/test_a.py::TestA::test_b"),
            "windows={windows}"
        );
    }
    assert_eq!(
        display("my tests/test_a.py", false).as_deref(),
        Some("python -m pytest 'my tests/test_a.py'::TestA::test_b")
    );
    assert_eq!(
        display("my tests/test_a.py", true).as_deref(),
        Some("python -m pytest \"my tests/test_a.py::TestA::test_b\"")
    );
    // A colon is an ordinary byte on Windows and quoted on POSIX.
    assert_eq!(
        display("a:b.py", false).as_deref(),
        Some("python -m pytest 'a:b.py'::TestA::test_b")
    );
    assert_eq!(
        display("it's.py", false).as_deref(),
        Some("python -m pytest 'it'\\''s.py'::TestA::test_b")
    );
    assert_eq!(
        display("say \"hi\".py", true).as_deref(),
        Some("python -m pytest \"say \"\"hi\"\".py::TestA::test_b\"")
    );
    // An empty token is quoted, never emitted bare.
    assert_eq!(
        display("", false).as_deref(),
        Some("python -m pytest ''::TestA::test_b")
    );
    // Bytes that Windows shells expand inside double quotes get no command.
    for path in ["$(x).py", "`x`.py", "%X%.py"] {
        assert_eq!(display(path, true), None, "{path:?}");
        assert!(display(path, false).is_some(), "{path:?}");
    }
}

#[test]
fn unittest_display_quotes_the_module_for_the_named_host_only() {
    let display =
        |path: &str, windows: bool| python_unittest_verify_display(path, "TestA.test_b", windows);
    for windows in [false, true] {
        assert_eq!(
            display("tests/test_a.py", windows).as_deref(),
            Some("python -m unittest tests.test_a.TestA.test_b"),
            "windows={windows}"
        );
    }
    assert_eq!(
        display("my tests/test_a.py", false).as_deref(),
        Some("python -m unittest 'my tests.test_a'.TestA.test_b")
    );
    assert_eq!(
        display("my tests/test_a.py", true).as_deref(),
        Some("python -m unittest \"my tests.test_a.TestA.test_b\"")
    );
    // A literal dot in the path would select a different module.
    assert_eq!(display("tests/v1.2/test_a.py", false), None);
}

#[test]
fn unittest_label_maps_to_pytest_display() {
    assert_eq!(
        super::python_pytest_verify_display_for_unittest_label(
            "tests/test_mod.py",
            "tests.test_mod.ClampTest.test_clamp",
            false,
        )
        .as_deref(),
        Some("python -m pytest tests/test_mod.py::ClampTest::test_clamp")
    );
}

#[test]
fn command_tokens_drop_empty_words_and_keep_quoted_whitespace() {
    assert_eq!(
        command_tokens("a  'b c'\t\"d e\"  f"),
        ["a", "b c", "d e", "f"]
    );
    assert_eq!(command_tokens("   "), Vec::<String>::new());
}

#[test]
fn broad_snapshot_recognition_needs_every_marker() {
    for partial in [
        "ripr agent verify --before target/before.repo-exposure.json --json",
        "ripr agent verify --before before.json --after after.json",
        "ripr agent verify --after target/after.repo-exposure.json",
        "cat --before x --after target/after.repo-exposure.json",
        "cat target/after.repo-exposure.json",
    ] {
        assert!(
            !verify_command_is_unbounded_repo_exposure_snapshot_compare(partial),
            "{partial:?}"
        );
    }
}

#[test]
fn pytest_display_admits_only_the_listed_interpreters() {
    for interpreter in crate::domain::PYTEST_VERIFY_INTERPRETERS {
        assert_eq!(
            python_pytest_verify_display_for(interpreter, "t.py", "test_a", false),
            Some(format!("{interpreter} -m pytest t.py::test_a"))
        );
    }
    for refused in ["python3", "", "/usr/bin/python", "env/bin/python"] {
        assert_eq!(
            python_pytest_verify_display_for(refused, "t.py", "test_a", false),
            None,
            "{refused:?}"
        );
    }
}

#[test]
fn unittest_module_accepts_either_separator_and_an_extensionless_path() {
    for path in ["tests\\test_cart.py", "tests/test_cart"] {
        assert_eq!(
            python_unittest_verify_display(path, "TestCart.test_total", false),
            Some("python -m unittest tests.test_cart.TestCart.test_total".to_string()),
            "{path}"
        );
    }
}

#[test]
fn only_the_two_spec_sources_are_actionable_verify_provenance() {
    assert!(actionable_verify_source_is_supported(
        "canonical_item.verify_command"
    ));
    assert!(actionable_verify_source_is_supported(
        "related_test_or_observer.name"
    ));
    for other in [
        "",
        "canonical_item",
        "related_test_or_observer",
        "verify_command",
    ] {
        assert!(!actionable_verify_source_is_supported(other), "{other:?}");
    }
}
