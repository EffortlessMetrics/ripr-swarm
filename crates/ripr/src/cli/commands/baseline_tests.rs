#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::{args, repo_root, unique_command_test_dir};
use super::*;

#[test]
fn baseline_create_overwrite_discloses_windows_shell_routing() {
    for (from, quoted_from) in [
        (r"fixtures\gate$it's.json", r"'fixtures\gate$it'\''s.json'"),
        (r"fixtures\gate`it's.json", r"'fixtures\gate`it'\''s.json'"),
        (r"fixtures\gate%it's.json", r#""fixtures\gate%it's.json""#),
        (r"fixtures\gate.json", r#""fixtures\gate.json""#),
        (
            "fixtures\\gate\u{202e}.json",
            r#"'fixtures\gate'"$(printf '\342\200\256')"'.json'"#,
        ),
    ] {
        assert_eq!(
            baseline_create_overwrite_error(
                Path::new(from),
                false,
                Path::new(r"fixtures\chosen baseline.json"),
                Path::new(r"fixtures\chosen baseline.json"),
                None,
                true,
            ),
            format!(
                "fixtures\\chosen baseline.json already exists; rerun `ripr baseline create --from {quoted_from} --out \"fixtures\\chosen baseline.json\" --force` to overwrite it. On Windows, use Git Bash (not WSL) if a path contains $, backticks or %, or this command uses printf escape fragments. Command Prompt does not support those forms."
            )
        );
    }
}

#[test]
fn baseline_create_overwrite_keeps_posix_retry_without_windows_hint() {
    assert_eq!(
        baseline_create_overwrite_error(
            Path::new("gate $it's.json"),
            false,
            Path::new("chosen baseline.json"),
            Path::new("chosen baseline.json"),
            None,
            false,
        ),
        r"chosen baseline.json already exists; rerun `ripr baseline create --from 'gate $it'\''s.json' --out 'chosen baseline.json' --force` to overwrite it"
    );
}

#[test]
fn baseline_create_missing_source_names_path_and_recovery_route() -> Result<(), String> {
    let err = baseline(&args(&[
        "create",
        "--from",
        "missing-gate-decision.json",
        "--out",
        "unused-baseline.json",
    ]))
    .err()
    .ok_or("missing --from source must fail")?;
    assert!(
        err.starts_with("read baseline create source missing-gate-decision.json failed:"),
        "{err}"
    );
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("ripr gate evaluate --gap-ledger"),
        "error should name the gate-evaluate recovery route, got: {err}"
    );
    assert!(!err.contains("os error"), "{err}");
    Ok(())
}

#[test]
fn baseline_update_missing_current_names_recovery_route() -> Result<(), String> {
    let dir = unique_command_test_dir("baseline-update-missing-current");
    std::fs::create_dir_all(&dir).map_err(|error| format!("create dir: {error}"))?;
    let baseline_path = dir.join("baseline.json");
    std::fs::write(&baseline_path, "{\"entries\":[]}")
        .map_err(|error| format!("write baseline: {error}"))?;
    let err = baseline(&args(&[
        "update",
        "--baseline",
        &baseline_path.to_string_lossy(),
        "--current",
        "missing-gate-decision.json",
        "--remove-resolved",
    ]))
    .err()
    .ok_or("missing --current source must fail")?;
    assert!(
        err.starts_with("read baseline update current gate-decision"),
        "{err}"
    );
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("ripr gate evaluate --gap-ledger"),
        "error should name the gate-evaluate recovery route, got: {err}"
    );
    assert!(!err.contains("os error"), "{err}");
    std::fs::remove_dir_all(&dir).map_err(|error| format!("remove dir: {error}"))?;
    Ok(())
}

#[test]
fn baseline_update_missing_baseline_points_at_baseline_create() -> Result<(), String> {
    // #9851 review follow-up: a missing --baseline ledger must name the
    // command that actually produces the reviewed historical-debt
    // ledger. The gate-evaluate route hands the caller a gate-decision
    // artifact whose kind the update consumer still rejects.
    let dir = unique_command_test_dir("baseline-update-missing-baseline");
    std::fs::create_dir_all(&dir).map_err(|error| format!("create dir: {error}"))?;
    let current_path = dir.join("current.json");
    std::fs::write(&current_path, "{\"entries\":[]}")
        .map_err(|error| format!("write current: {error}"))?;
    let err = baseline(&args(&[
        "update",
        "--baseline",
        "missing-baseline.json",
        "--current",
        &current_path.to_string_lossy(),
        "--remove-resolved",
    ]))
    .err()
    .ok_or("missing --baseline source must fail")?;
    assert!(err.starts_with("read baseline update baseline"), "{err}");
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("ripr baseline create --from"),
        "error should name the baseline-create recovery route, got: {err}"
    );
    assert!(
        !err.contains("ripr gate evaluate"),
        "the missing-baseline route must not point at gate evaluate, got: {err}"
    );
    assert!(!err.contains("os error"), "{err}");
    std::fs::remove_dir_all(&dir).map_err(|error| format!("remove dir: {error}"))?;
    Ok(())
}

#[test]
fn baseline_diff_missing_inputs_write_report_then_refuse() -> Result<(), String> {
    // Two missing inputs write the report with its warnings (#9856) and
    // then refuse with exit 2 (#15254).
    let dir = unique_command_test_dir("baseline-diff-missing-inputs");
    std::fs::create_dir_all(&dir).map_err(|error| format!("create dir: {error}"))?;
    let missing_a = dir.join("missing-a.json");
    let missing_b = dir.join("missing-b.json");
    let out = dir.join("baseline-debt-delta.json");
    let out_md = dir.join("baseline-debt-delta.md");
    let refusal = baseline(&args(&[
        "diff",
        "--baseline",
        &missing_a.display().to_string(),
        "--current",
        &missing_b.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))
    .err()
    .ok_or("missing-input baseline diff must refuse (exit 2)")?;
    assert!(
        refusal.contains("--baseline") && refusal.contains("--current"),
        "{refusal}"
    );
    let json = std::fs::read_to_string(&out)
        .map_err(|error| format!("read baseline delta JSON: {error}"))?;
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|error| format!("baseline delta JSON must parse: {error}"))?;
    let warnings = value
        .get("warnings")
        .and_then(serde_json::Value::as_array)
        .ok_or("baseline delta JSON must carry a warnings array")?;
    assert!(!warnings.is_empty(), "warnings must not be empty: {json}");
    for missing in [&missing_a, &missing_b] {
        let missing_display = output::baseline_delta::display_path(missing);
        assert!(
            warnings.iter().any(|warning| warning
                .as_str()
                .is_some_and(|text| text.contains(&missing_display))),
            "warnings must name the missing input {missing_display}: {json}"
        );
    }
    // The stderr surface renders the same warnings: non-empty and naming
    // the missing inputs.
    let rendered = super::super::render_report_warnings(
        &warnings
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>(),
    );
    assert!(!rendered.is_empty(), "stderr warnings must be non-empty");
    assert!(
        rendered.contains(&output::baseline_delta::display_path(&missing_a)),
        "{rendered}"
    );
    std::fs::remove_dir_all(&dir).map_err(|error| format!("remove dir: {error}"))?;
    Ok(())
}

#[test]
fn baseline_create_parses_option_surface() {
    assert_eq!(
        parse_baseline_create_options(&args(&[
            "--from",
            "target/ripr/reports/gate-decision.json",
            "--out",
            ".ripr/gate-baseline.json",
            "--dry-run",
            "--force",
        ])),
        Ok(BaselineCreateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            from: PathBuf::from("target/ripr/reports/gate-decision.json"),
            from_check: false,
            out: PathBuf::from(".ripr/gate-baseline.json"),
            dry_run: true,
            force: true,
        })
    );
    assert_eq!(
        parse_baseline_create_options(&args(&["--from", "gate.json"])),
        Ok(BaselineCreateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            from: PathBuf::from("gate.json"),
            from_check: false,
            out: PathBuf::from(".ripr/gate-baseline.json"),
            dry_run: false,
            force: false,
        })
    );
}

#[test]
fn baseline_create_from_check_parses_and_names_its_own_flag() {
    assert_eq!(
        parse_baseline_create_options(&args(&["--from-check", "check.json"])),
        Ok(BaselineCreateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            from: PathBuf::from("check.json"),
            from_check: true,
            out: PathBuf::from(".ripr/gate-baseline.json"),
            dry_run: false,
            force: false,
        })
    );
    assert_eq!(
        parse_baseline_create_options(&args(&["--from-check", ""])),
        Err("baseline create --from-check requires a non-empty value".to_string())
    );
    assert_eq!(
        baseline_create_overwrite_error(
            Path::new("check.json"),
            true,
            Path::new("b.json"),
            Path::new("b.json"),
            None,
            false
        ),
        "b.json already exists; rerun `ripr baseline create --from-check check.json --out b.json --force` to overwrite it"
    );
}

#[test]
fn baseline_create_takes_exactly_one_source() {
    for argv in [
        ["--from", "a.json", "--from-check", "b.json"],
        ["--from-check", "b.json", "--from", "a.json"],
        ["--from", "a.json", "--from", "b.json"],
        ["--from-check", "a.json", "--from-check", "b.json"],
    ] {
        let error = parse_baseline_create_options(&args(&argv)).err();
        assert!(
            error
                .as_deref()
                .is_some_and(|text| text.contains("exactly one source")),
            "{argv:?} -> {error:?}"
        );
    }
}

#[test]
fn baseline_create_requires_source_and_rejects_unknown_args() {
    assert_eq!(baseline(&args(&[])), Ok(()));
    assert_eq!(
        baseline(&args(&["unknown"])),
        Err("unknown baseline subcommand \"unknown\". Accepted: create, diff, update.".to_string())
    );
    assert_eq!(
        parse_baseline_create_options(&args(&[])),
        Err(
            "baseline create requires --from <gate-decision.json> or --from-check <check.json>"
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_create_options(&args(&["--from", ""])),
        Err("baseline create --from requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_baseline_create_options(&args(&["--bad"])),
        Err(
            "unknown baseline create argument \"--bad\". Run `ripr baseline create --help`."
                .to_string()
        )
    );
}

#[test]
fn unknown_baseline_subcommand_suggests_create_for_creat() {
    assert_eq!(
        baseline(&args(&["creat"])),
        Err(
            "unknown baseline subcommand \"creat\". Did you mean `create`? Accepted: create, diff, update."
                .to_string()
        )
    );
}

#[test]
fn baseline_diff_parses_option_surface() {
    assert_eq!(
        parse_baseline_diff_options(&args(&[
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            "target/ripr/reports/gate-decision.json",
            "--out",
            "target/ripr/reports/baseline-debt-delta.json",
            "--out-md",
            "target/ripr/reports/baseline-debt-delta.md",
        ])),
        Ok(BaselineDiffOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            baseline: PathBuf::from(".ripr/gate-baseline.json"),
            current: PathBuf::from("target/ripr/reports/gate-decision.json"),
            out: PathBuf::from("target/ripr/reports/baseline-debt-delta.json"),
            out_md: PathBuf::from("target/ripr/reports/baseline-debt-delta.md"),
        })
    );
}

#[test]
fn baseline_diff_requires_inputs_and_rejects_unknown_args() {
    assert_eq!(
        parse_baseline_diff_options(&args(&[])),
        Err(
            "baseline diff requires --baseline <path>; add `--baseline <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_diff_options(&args(&["--baseline", ".ripr/gate-baseline.json"])),
        Err(
            "baseline diff requires --current <path>; add `--current <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_diff_options(&args(&["--baseline", ""])),
        Err("baseline diff --baseline requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_baseline_diff_options(&args(&["--bad"])),
        Err(
            "unknown baseline diff argument \"--bad\". Run `ripr baseline diff --help`."
                .to_string()
        )
    );
}

#[test]
fn baseline_update_parses_option_surface() {
    assert_eq!(
        parse_baseline_update_options(&args(&[
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            "target/ripr/reports/gate-decision.json",
            "--remove-resolved",
            "--out",
            ".ripr/gate-baseline.updated.json",
        ])),
        Ok(BaselineUpdateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            baseline: PathBuf::from(".ripr/gate-baseline.json"),
            current: PathBuf::from("target/ripr/reports/gate-decision.json"),
            out: Some(PathBuf::from(".ripr/gate-baseline.updated.json")),
            remove_resolved: true,
            migrate_legacy_identities: false,
        })
    );
    assert_eq!(
        parse_baseline_update_options(&args(&[
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            "target/ripr/reports/gate-decision.json",
            "--migrate-legacy-identities",
        ])),
        Ok(BaselineUpdateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            baseline: PathBuf::from(".ripr/gate-baseline.json"),
            current: PathBuf::from("target/ripr/reports/gate-decision.json"),
            out: None,
            remove_resolved: false,
            migrate_legacy_identities: true,
        })
    );
    assert_eq!(
        parse_baseline_update_options(&args(&[
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            "target/ripr/reports/gate-decision.json",
        ])),
        Ok(BaselineUpdateOptions {
            root: PathBuf::from("."),
            root_explicit: false,
            baseline: PathBuf::from(".ripr/gate-baseline.json"),
            current: PathBuf::from("target/ripr/reports/gate-decision.json"),
            out: None,
            remove_resolved: false,
            migrate_legacy_identities: false,
        })
    );
}

#[test]
fn baseline_update_requires_inputs_remove_resolved_and_rejects_unknown_args() {
    assert_eq!(
        parse_baseline_update_options(&args(&[])),
        Err(
            "baseline update requires --baseline <path>; add `--baseline <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_update_options(&args(&["--baseline", ".ripr/gate-baseline.json"])),
        Err(
            "baseline update requires --current <path>; add `--current <path>` to the command"
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_update_options(&args(&["--baseline", ""])),
        Err("baseline update --baseline requires a non-empty value".to_string())
    );
    assert_eq!(
        parse_baseline_update_options(&args(&["--bad"])),
        Err(
            "unknown baseline update argument \"--bad\". Run `ripr baseline update --help`."
                .to_string()
        )
    );
    assert_eq!(
        parse_baseline_update_options(&args(&["--adopt-new"])),
        Err(
            "unknown baseline update argument \"--adopt-new\". Run `ripr baseline update --help`."
                .to_string()
        )
    );
    assert_eq!(
        baseline(&args(&[
            "update",
            "--baseline",
            ".ripr/gate-baseline.json",
            "--current",
            "target/ripr/reports/gate-decision.json",
        ])),
        Err(
            "baseline update requires --remove-resolved or --migrate-legacy-identities; adopting new debt is not supported; pass `--remove-resolved` or `--migrate-legacy-identities`"
                .to_string()
        )
    );
}

#[test]
fn baseline_create_writes_baseline_without_overwriting_by_default() -> Result<(), String> {
    let dir = unique_command_test_dir("baseline-create");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create baseline dir: {err}"))?;
    let out = dir.join("gate-baseline.json");
    let from = repo_root().join(
        "fixtures/boundary_gap/expected/calibrated-gate/visible-only-advisory/gate-decision.json",
    );
    baseline(&args(&[
        "create",
        "--from",
        &from.display().to_string(),
        "--out",
        &out.display().to_string(),
    ]))?;

    let json_text =
        std::fs::read_to_string(&out).map_err(|err| format!("read baseline json: {err}"))?;
    assert!(json_text.contains("\"kind\": \"gate_baseline\""));
    assert!(json_text.contains("\"reviewed\": false"));
    assert!(json_text.contains("\"source_report\""));
    assert!(json_text.contains("\"seam_id\": \"8f7fa8644fd12280\""));
    assert!(json_text.contains("\"entries\": 1"));

    let second = baseline(&args(&[
        "create",
        "--from",
        &from.display().to_string(),
        "--out",
        &out.display().to_string(),
    ]));
    assert!(matches!(second, Err(message) if message.contains("--force")));

    baseline(&args(&[
        "create",
        "--from",
        &from.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--force",
    ]))?;

    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove baseline dir: {err}"))?;
    Ok(())
}

#[test]
fn baseline_subcommands_parse_root() {
    assert_eq!(
        parse_baseline_create_options(&args(&["--from", "g.json", "--root", "repo"]))
            .map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("repo"), true))
    );
    assert_eq!(
        parse_baseline_diff_options(&args(&[
            "--baseline",
            "b.json",
            "--current",
            "c.json",
            "--root",
            "repo",
        ]))
        .map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("repo"), true))
    );
    assert_eq!(
        parse_baseline_update_options(&args(&[
            "--baseline",
            "b.json",
            "--current",
            "c.json",
            "--root",
            "repo",
        ]))
        .map(|options| (options.root, options.root_explicit)),
        Ok((PathBuf::from("repo"), true))
    );
    assert_eq!(
        parse_baseline_create_options(&args(&["--from", "g.json", "--root", "a", "--root", "b"]))
            .map(|_| ()),
        Err("baseline create takes --root once (got 'a' and 'b')".to_string())
    );
}

#[test]
fn baseline_create_overwrite_retry_repeats_typed_root_and_typed_paths() {
    // `--root .` from a subdirectory: the retry must repeat the root and the
    // typed `--out`, not the anchored destination, on both hosts.
    for (windows, quote) in [(false, '\''), (true, '"')] {
        let q = |text: &str| format!("{quote}{text}{quote}");
        for (from_check, flag) in [(false, "--from"), (true, "--from-check")] {
            let message = baseline_create_overwrite_error(
                Path::new("in put.json"),
                from_check,
                Path::new("/repo/sub/b.json"),
                Path::new("b.json"),
                Some(Path::new("my root")),
                windows,
            );
            let expected = format!(
                "rerun `ripr baseline create --root {} {flag} {} --out b.json --force`",
                q("my root"),
                q("in put.json")
            );
            assert!(message.contains(&expected), "{message}");
            assert!(message.starts_with("/repo/sub/b.json already exists;"));
        }
    }
    // A discovered root is not repeated: the retry discovers it again.
    let discovered = baseline_create_overwrite_error(
        Path::new("gate.json"),
        false,
        Path::new("/repo/.ripr/gate-baseline.json"),
        Path::new(".ripr/gate-baseline.json"),
        None,
        false,
    );
    assert!(
        discovered.contains(
            "rerun `ripr baseline create --from gate.json --out .ripr/gate-baseline.json --force`"
        ),
        "{discovered}"
    );
}
