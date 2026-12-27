use super::*;
use crate::reports::verdict_corpus::{
    Anchor, Expected, LabelingObservation, Mutant, RetainedFile, Truth, Verdict, load_corpus,
};
use sha2::{Digest, Sha256};
use std::time::Duration;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

fn failing(names: &[&str]) -> RunOutcome {
    RunOutcome::TestsFailed {
        failing_tests: names.iter().map(|name| name.to_string()).collect(),
    }
}

#[test]
fn parse_args_defaults_and_rejects_conflicts() -> Result<(), String> {
    let parsed = parse_args(&[])?;
    assert_eq!(parsed.sample, None);
    assert_eq!(parsed.repeat, DEFAULT_REPEAT);
    assert_eq!(parsed.seed, DEFAULT_SEED);
    let parsed = parse_args(&strings(&[
        "--sample",
        "5",
        "--seed",
        "2026-10-04",
        "--repeat",
        "3",
    ]))?;
    assert_eq!(parsed.sample, Some(5));
    assert_eq!(parsed.seed, "2026-10-04");
    assert_eq!(parsed.repeat, 3);
    for bad in [
        &["--sample", "0"][..],
        &["--repeat", "x"],
        &["--sample", "2", "--case", "a"],
        &["--sample"],
        &["--bogus"],
    ] {
        if parse_args(&strings(bad)).is_ok() {
            return Err(format!("{bad:?} should be refused"));
        }
    }
    Ok(())
}

#[test]
fn sample_order_is_deterministic_per_seed_and_rotates_across_seeds() -> Result<(), String> {
    let corpus = load_corpus(&crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR))?;
    let cases: Vec<&Case> = corpus.cases.iter().collect();
    let ids = |order: Vec<&Case>| -> Vec<String> {
        order
            .into_iter()
            .take(8)
            .map(|c| c.case_id.clone())
            .collect()
    };
    let first = ids(sample_order(&cases, "a"));
    assert_eq!(first, ids(sample_order(&cases, "a")));
    assert_ne!(first, ids(sample_order(&cases, "b")));
    // Input order does not leak into the sample.
    let mut reversed = cases.clone();
    reversed.reverse();
    assert_eq!(first, ids(sample_order(&reversed, "a")));
    Ok(())
}

#[test]
fn test_command_args_accepts_only_plain_cargo_test() -> Result<(), String> {
    let parsed = test_command_args("cargo test -p serde_core --lib")?;
    assert!(parsed.env.is_empty());
    assert_eq!(parsed.args, strings(&["test", "-p", "serde_core", "--lib"]));
    assert_eq!(test_command_args("cargo test")?.args, strings(&["test"]));
    assert!(test_command_args("cargo build").err().is_some());
    assert!(test_command_args("make test").err().is_some());
    assert!(test_command_args("cargo test; rm -rf /").err().is_some());
    assert!(test_command_args("cargo test | tee log").err().is_some());
    // Commands that exit 0 without running a test cannot carry a label.
    assert!(test_command_args("cargo test --no-run").err().is_some());
    assert!(test_command_args("cargo test -- --list").err().is_some());
    assert!(
        test_command_args("cargo test -- --format terse")
            .err()
            .is_some()
    );
    assert!(
        test_command_args("cargo test -- --format=json")
            .err()
            .is_some()
    );
    assert!(test_command_args("cargo test -- -q").err().is_some());
    for escape in [
        "cargo test --manifest-path /elsewhere/Cargo.toml",
        "cargo test --target-dir=/tmp/x",
        "cargo test --config build.rustc-wrapper=w",
        "cargo test -Zunstable-options",
        "cargo test -C /elsewhere",
        "cargo test -vZunstable-options",
    ] {
        assert!(test_command_args(escape).err().is_some(), "{escape}");
    }
    // Arguments after `--` go to the test binary, not cargo.
    assert_eq!(
        test_command_args("cargo test -- --skip a -Z")?.args,
        strings(&["test", "--", "--skip", "a", "-Z"])
    );
    Ok(())
}

#[test]
fn test_command_args_peels_leading_env_assignments() -> Result<(), String> {
    let parsed = test_command_args("CI=true INSTA_UPDATE=no cargo test")?;
    assert_eq!(
        parsed.env,
        vec![
            ("CI".to_string(), "true".to_string()),
            ("INSTA_UPDATE".to_string(), "no".to_string()),
        ]
    );
    assert_eq!(parsed.args, strings(&["test"]));

    let rustflags = test_command_args("RUSTFLAGS=-Dwarnings cargo test")
        .err()
        .ok_or_else(|| "RUSTFLAGS=-Dwarnings cargo test should be refused".to_string())?;
    if !rustflags.contains("RUSTFLAGS") || !rustflags.contains("scrub") {
        return Err(format!("expected scrub-owns-key error, got {rustflags}"));
    }

    let shell = test_command_args("FOO=$(x) cargo test")
        .err()
        .ok_or_else(|| "FOO=$(x) cargo test should be refused".to_string())?;
    if !shell.contains("shell syntax") {
        return Err(format!("expected shell-syntax error, got {shell}"));
    }

    let not_cargo = test_command_args("FOO=bar make test")
        .err()
        .ok_or_else(|| "FOO=bar make test should be refused".to_string())?;
    if !not_cargo.contains("is not a cargo command") {
        return Err(format!(
            "expected not-a-cargo-command error, got {not_cargo}"
        ));
    }

    // A leaked RUSTFLAGS pair is still overwritten by the scrub list.
    let pairs = replay_env_pairs(
        &[
            ("CI".to_string(), "true".to_string()),
            ("RUSTFLAGS".to_string(), "-Dwarnings".to_string()),
        ],
        "/tmp/target",
        "1.95.0",
    );
    if !pairs
        .iter()
        .any(|(key, value)| key == "CI" && value == "true")
    {
        return Err("case env CI=true should appear before the scrub".to_string());
    }
    let last_rustflags = pairs
        .iter()
        .filter(|(key, _)| key == "RUSTFLAGS")
        .map(|(_, value)| value.as_str())
        .next_back();
    if last_rustflags != Some("") {
        return Err(format!(
            "scrub RUSTFLAGS should win, last value was {last_rustflags:?}"
        ));
    }
    Ok(())
}

#[test]
fn classify_run_separates_test_failures_from_build_failures() {
    let failed = "running 2 tests\ntest tests::a ... ok\ntest tests::b ... FAILED\n\ntest result: FAILED. 1 passed; 1 failed\n";
    assert_eq!(
        classify_run(false, false, failed, ""),
        failing(&["tests::b"])
    );
    assert_eq!(
        classify_run(true, false, "test result: ok. 2 passed; 0 failed", ""),
        RunOutcome::TestsPassed
    );
    // A compile error prints no test lines at all.
    assert_eq!(
        classify_run(
            false,
            false,
            "",
            "   Compiling x\nerror[E0425]: cannot find value `y`\n"
        ),
        RunOutcome::BuildFailed {
            error: "error[E0425]: cannot find value `y`".to_string()
        }
    );
    // A doctest or harness failure with a result line but no named test is
    // still a test failure, not a build failure.
    assert_eq!(
        classify_run(false, false, "test result: FAILED. 0 passed; 1 failed", ""),
        failing(&[])
    );
    assert_eq!(classify_run(false, true, failed, ""), RunOutcome::TimedOut);
    // A success that executed nothing (a filter matching no test) is not a pass.
    assert_eq!(
        classify_run(
            true,
            false,
            "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out\n",
            ""
        ),
        RunOutcome::NoTestsRan
    );
    assert_eq!(
        classify_run(
            true,
            false,
            "test result: ok. 0 passed; 0 failed; 0 ignored\ntest result: ok. 3 passed; 0 failed; 1 ignored\n",
            ""
        ),
        RunOutcome::TestsPassed
    );
    let should_panic = "running 1 test\ntest checks::tests::over - should panic ... FAILED\n\ntest result: FAILED.";
    assert_eq!(
        classify_run(false, false, should_panic, ""),
        failing(&["checks::tests::over"])
    );
    // A binary that aborts (stack overflow) started but named no failure.
    let aborted = "running 9 tests\n\nthread 'test_align' has overflowed its stack\n";
    assert_eq!(
        classify_run(false, false, aborted, "error: test failed"),
        failing(&[])
    );
    // Unit tests passed, then rustdoc failed before any doctest ran: the
    // earlier passing result does not make the failure a test failure.
    let passed_then_rustdoc =
        "running 2 tests\ntest a ... ok\ntest b ... ok\n\ntest result: ok. 2 passed; 0 failed\n";
    assert_eq!(
        classify_run(
            false,
            false,
            passed_then_rustdoc,
            "   Doc-tests x\nerror: unresolved import `x::gone`\n"
        ),
        RunOutcome::BuildFailed {
            error: "error: unresolved import `x::gone`".to_string()
        }
    );
    // A binary that exits nonzero after passing results is a test failure,
    // and so is a FAILED result line with no failed count.
    assert_eq!(
        classify_run(
            false,
            false,
            passed_then_rustdoc,
            "error: test failed, to rerun pass `--lib`\n"
        ),
        failing(&[])
    );
    assert_eq!(
        classify_run(
            false,
            false,
            "running 0 tests\ntest result: FAILED. 0 passed; 0 failed\n",
            ""
        ),
        failing(&[])
    );
    // A test's own `running ...` output is not a binary header, so it
    // cannot turn a rustdoc failure into a test failure.
    let printed = "running 1 test\nrunning the migration\ntest a ... ok\n\ntest result: ok. 1 passed; 0 failed\n";
    assert_eq!(
        classify_run(
            false,
            false,
            printed,
            "error: unresolved import `x::gone`\n"
        ),
        RunOutcome::BuildFailed {
            error: "error: unresolved import `x::gone`".to_string()
        }
    );
    // A doctest that fails to compile is a named failing test, as libtest
    // reports it.
    let doctest = "running 1 test\ntest src/lib.rs - f (line 3) ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed\n";
    assert_eq!(
        classify_run(false, false, doctest, ""),
        failing(&["src/lib.rs - f (line 3)"])
    );
}

#[test]
fn names_failing_test_accepts_module_qualified_forms_only() {
    let observed: BTreeSet<String> = ["tests::tiers_change".to_string()].into();
    assert!(names_failing_test("tests::tiers_change", &observed));
    assert!(names_failing_test("tiers_change", &observed));
    assert!(!names_failing_test("change", &observed));
    assert!(!names_failing_test("tests::other", &observed));
    let short: BTreeSet<String> = ["ser::impls::test_format_u8".to_string()].into();
    assert!(names_failing_test(
        "serde_core::ser::impls::test_format_u8",
        &short
    ));
}

#[test]
fn apply_mutated_line_keeps_indent_and_line_numbers() -> Result<(), String> {
    let text = "fn f(n: u32) -> bool {\n    if n > 99 {\n        true\n    } else { false }\n}\n";
    assert_eq!(
        apply_mutated_line(text, 2, "if n > 100 {")?,
        "fn f(n: u32) -> bool {\n    if n > 100 {\n        true\n    } else { false }\n}\n"
    );
    let removed = apply_mutated_line(text, 3, "")?;
    assert_eq!(removed.lines().count(), text.lines().count());
    assert_eq!(removed.lines().nth(2), Some(""));
    let crlf = "a\r\n  b\r\nc";
    assert_eq!(apply_mutated_line(crlf, 2, "d")?, "a\r\n  d\r\nc");
    assert_eq!(apply_mutated_line("a\r\n\r\nc", 2, "x")?, "a\r\nx\r\nc");
    assert!(apply_mutated_line(text, 0, "x").err().is_some());
    assert!(apply_mutated_line(text, 99, "x").err().is_some());
    Ok(())
}

#[test]
fn process_kill_drift_distinguishes_named_and_unnamed_failures() {
    assert!(
        mutant_drift(
            "case",
            "mutant",
            MutantOutcome::TestsFailed,
            None,
            &[failing(&[])]
        )
        .is_empty()
    );
    let drift = mutant_drift(
        "case",
        "mutant",
        MutantOutcome::TestsFailed,
        None,
        &[failing(&["suite::test"])],
    );
    assert!(
        drift
            .iter()
            .any(|line| line.contains("runner named a failing test"))
    );
    // The inverse: a test-kill label whose rerun names no failing test.
    let drift = mutant_drift(
        "case",
        "mutant",
        MutantOutcome::TestsFailed,
        Some("suite::test"),
        &[failing(&[])],
    );
    assert_eq!(drift.len(), 1, "{drift:?}");
    assert!(drift[0].contains("named no failing test"));
}

#[test]
fn mutant_drift_names_each_way_a_label_can_be_wrong() {
    let id = "c";
    // Agreement is silent.
    assert!(
        mutant_drift(
            id,
            "m",
            MutantOutcome::TestsFailed,
            Some("tests::a"),
            &[failing(&["tests::a"]), failing(&["tests::a"])]
        )
        .is_empty()
    );
    assert!(
        mutant_drift(
            id,
            "m",
            MutantOutcome::TestsPassed,
            None,
            &[RunOutcome::TestsPassed]
        )
        .is_empty()
    );
    // A mutant the tests pass, labeled as failing them.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[RunOutcome::TestsPassed],
    );
    assert!(
        drift
            .iter()
            .any(|d| d.contains("labeled tests_failed but the tests pass"))
    );
    // A mutant the tests fail, labeled as passing them.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsPassed,
        None,
        &[failing(&["tests::a"])],
    );
    assert!(
        drift
            .iter()
            .any(|d| d.contains("labeled tests_passed but the tests fail"))
    );
    // Failing, but in a different test than the label names.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[failing(&["tests::b"])],
    );
    assert!(drift.iter().any(|d| d.contains("did not fail")));
    // An aborted binary fails without naming a test, so a named label is stale.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[failing(&[])],
    );
    assert!(drift.iter().any(|d| d.contains("named no failing test")));
    // Does not compile: no runtime outcome.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[RunOutcome::BuildFailed {
            error: "error: x".to_string(),
        }],
    );
    assert!(drift.iter().any(|d| d.contains("does not compile")));
    // Flaky: repeated runs disagree, even when the first agrees.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[failing(&["tests::a"]), RunOutcome::TestsPassed],
    );
    assert!(drift.iter().any(|d| d.contains("repeated runs disagree")));
    // Failing both times, but in different tests, is still a disagreement.
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[failing(&["tests::a"]), failing(&["tests::a", "tests::b"])],
    );
    assert!(drift.iter().any(|d| d.contains("repeated runs disagree")));
    let drift = mutant_drift(
        id,
        "m",
        MutantOutcome::TestsFailed,
        Some("tests::a"),
        &[RunOutcome::TimedOut],
    );
    assert!(drift.iter().any(|d| d.contains("timed out")));
}

#[test]
fn observed_truth_follows_the_corpus_rule() {
    let pass = RunOutcome::TestsPassed;
    let fail = failing(&["t"]);
    assert_eq!(
        observed_truth(&[&fail, &fail]),
        Some(TruthState::Discriminated)
    );
    assert_eq!(
        observed_truth(&[&pass, &pass]),
        Some(TruthState::NotDiscriminated)
    );
    assert_eq!(
        observed_truth(&[&fail, &pass]),
        Some(TruthState::PartiallyDiscriminated)
    );
    assert_eq!(
        observed_truth(&[
            &fail,
            &RunOutcome::BuildFailed {
                error: String::new()
            }
        ]),
        None
    );
}

#[test]
fn toolchain_release_ignores_the_host_triple() {
    assert_eq!(
        toolchain_release("rustc 1.95.0 (59807616e 2026-04-14), x86_64-unknown-linux-gnu"),
        toolchain_release("rustc 1.95.0 (59807616e 2026-04-14)\n")
    );
    assert_ne!(
        toolchain_release("rustc 1.95.0 (59807616e 2026-04-14)"),
        toolchain_release("rustc 1.96.0 (00000000a 2026-06-01)")
    );
}

#[test]
fn declares_workspace_reads_only_a_workspace_table() {
    assert!(declares_workspace(
        "[package]\nname = \"a\"\n\n[workspace]\n"
    ));
    assert!(declares_workspace("[workspace.package]\nversion = \"1\"\n"));
    assert!(!declares_workspace("[package]\nname = \"workspace\"\n"));
    assert!(!declares_workspace("[package]\nworkspace = \"..\"\n"));
}

#[test]
fn labeled_toolchain_names_the_rustup_release() {
    assert_eq!(
        labeled_toolchain("rustc 1.97.0 (2d8144b78 2026-07-07), x86_64-unknown-linux-gnu"),
        Some("1.97.0")
    );
    assert_eq!(
        labeled_toolchain("rustc 1.95.0 (59807616e 2026-04-14)"),
        Some("1.95.0")
    );
    assert_eq!(labeled_toolchain("nightly"), None);
    assert_eq!(labeled_toolchain("rustc nightly-2026 (x)"), None);
}

#[test]
fn link_stays_inside_refuses_links_that_leave_the_copy() {
    assert!(link_stays_inside(
        Path::new("crates/foo"),
        Path::new("../../README.md")
    ));
    assert!(link_stays_inside(Path::new(""), Path::new("./src/lib.rs")));
    assert!(!link_stays_inside(
        Path::new("crates/foo"),
        Path::new("../../../x")
    ));
    assert!(!link_stays_inside(Path::new(""), Path::new("../x")));
    assert!(!link_stays_inside(
        Path::new("src"),
        Path::new("/etc/passwd")
    ));
}

#[cfg(unix)]
#[test]
fn copy_checkout_refuses_a_chain_of_links_that_resolves_outside() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("ripr-relabel-link-test-{}", std::process::id()));
    let checkout = base.join("checkout");
    let io = |err: std::io::Error| err.to_string();
    fs::create_dir_all(checkout.join("sub")).map_err(io)?;
    fs::write(checkout.join("lib.rs"), "").map_err(io)?;
    // Each link looks contained on its own: `sub/up` is the root, and
    // `esc` walks down and back up through it, ending above the root.
    symlink("..", checkout.join("sub/up")).map_err(io)?;
    symlink("sub/up/sub/up/..", checkout.join("esc")).map_err(io)?;
    assert!(link_stays_inside(
        Path::new(""),
        Path::new("sub/up/sub/up/..")
    ));
    let listed = |names: &[&str]| -> Vec<PathBuf> { names.iter().map(PathBuf::from).collect() };
    let escaped = copy_checkout(
        &checkout,
        &base.join("copy"),
        &listed(&["lib.rs", "sub/up", "esc"]),
    );
    fs::remove_file(checkout.join("esc")).map_err(io)?;
    // A dangling link cannot be shown to stay inside.
    symlink("sub/up/sub/up/../missing", checkout.join("dangling")).map_err(io)?;
    let dangling = copy_checkout(
        &checkout,
        &base.join("copy-dangling"),
        &listed(&["lib.rs", "dangling"]),
    );
    fs::remove_file(checkout.join("dangling")).map_err(io)?;
    // Only listed paths are copied; an unlisted file stays behind.
    fs::write(checkout.join("ignored.toml"), "").map_err(io)?;
    let contained = copy_checkout(
        &checkout,
        &base.join("copy-ok"),
        &listed(&["lib.rs", "sub/up"]),
    );
    let ignored_copied = base.join("copy-ok/ignored.toml").exists();
    // A link into an untracked directory would dangle in the copy.
    fs::create_dir_all(checkout.join("untracked")).map_err(io)?;
    symlink("untracked", checkout.join("into-untracked")).map_err(io)?;
    let into_untracked = copy_checkout(
        &checkout,
        &base.join("copy-untracked"),
        &listed(&["lib.rs", "into-untracked"]),
    );
    fs::remove_dir_all(&base).map_err(io)?;
    assert!(
        escaped
            .as_ref()
            .err()
            .is_some_and(|err| err.contains("links outside the checkout")),
        "{escaped:?}"
    );
    assert!(
        dangling
            .as_ref()
            .err()
            .is_some_and(|err| err.contains("does not resolve")),
        "{dangling:?}"
    );
    assert!(!ignored_copied, "an unlisted file reached the copy");
    assert!(
        into_untracked
            .as_ref()
            .err()
            .is_some_and(|err| err.contains("tracked files")),
        "{into_untracked:?}"
    );
    contained
}

/// Registry-pinned authored subjects keep a hash-checked lockfile so relabel
/// copies it into the rebuilt tree.
#[test]
fn copy_tree_of_a_registry_subject_keeps_its_lockfile() -> Result<(), String> {
    let corpus = load_corpus(&crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR))?;
    let mut missing = Vec::new();
    for id in ["authored-spec-confirm", "authored-spec-harness"] {
        let subject = corpus
            .subjects
            .iter()
            .find(|subject| subject.subject_id == id)
            .ok_or_else(|| format!("corpus has no subject `{id}`"))?;
        if !subject
            .retained_files
            .iter()
            .any(|file| file.path == "Cargo.lock")
        {
            missing.push(format!("`{id}` does not list Cargo.lock in retained_files"));
        }
        let from = crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR)
            .join("subjects")
            .join(id);
        let to =
            std::env::temp_dir().join(format!("ripr-lockfile-rebuild-{id}-{}", std::process::id()));
        match fs::remove_dir_all(&to) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.to_string()),
        }
        copy_tree(&from, &to)?;
        let present = to.join("Cargo.lock").is_file();
        fs::remove_dir_all(&to).map_err(|err| err.to_string())?;
        if !present {
            missing.push(format!(
                "rebuilt `{id}` has no Cargo.lock; relabel would float on host transitive versions"
            ));
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing.join("; "))
    }
}

#[test]
fn copy_tree_of_a_path_only_subject_has_no_lockfile() -> Result<(), String> {
    let from = crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR)
        .join("subjects")
        .join("authored-pricing");
    let to = std::env::temp_dir().join(format!("ripr-lockfile-nodep-{}", std::process::id()));
    match fs::remove_dir_all(&to) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.to_string()),
    }
    copy_tree(&from, &to)?;
    let present = to.join("Cargo.lock").is_file();
    fs::remove_dir_all(&to).map_err(|err| err.to_string())?;
    if present {
        return Err(
            "rebuilt authored-pricing unexpectedly has Cargo.lock; path-only subjects stay unlocked"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn locked_test_args_passes_locked_only_when_the_tree_has_a_lockfile() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-locked-args-{}", std::process::id()));
    let with_lock = base.join("with-lock");
    let without_lock = base.join("without-lock");
    fs::create_dir_all(&with_lock).map_err(|err| err.to_string())?;
    fs::create_dir_all(&without_lock).map_err(|err| err.to_string())?;
    fs::write(with_lock.join("Cargo.lock"), "# pin\n").map_err(|err| err.to_string())?;
    let command = strings(&["test", "-p", "harness", "--", "--exact"]);
    let locked = locked_test_args(&with_lock, &command);
    let unlocked = locked_test_args(&without_lock, &command);
    let already = locked_test_args(&with_lock, &strings(&["test", "--locked", "--lib"]));
    fs::remove_dir_all(&base).map_err(|err| err.to_string())?;
    assert_eq!(
        locked,
        strings(&["test", "--locked", "-p", "harness", "--", "--exact"])
    );
    assert_eq!(unlocked, command);
    assert_eq!(already, strings(&["test", "--locked", "--lib"]));
    Ok(())
}

#[test]
fn relabel_receipt_records_git_head_and_corpus_digest() -> Result<(), String> {
    let dir = crate::tests::temp_dir("relabel-identity");
    crate::tests::write(&dir.join("cases/a-case.json"), "{}\n");
    crate::tests::write(&dir.join("subjects/s.json"), "{}\n");
    let identity = corpus_identity(&dir)?;
    assert!(
        identity.corpus_digest.starts_with("sha256:")
            && identity.corpus_digest.len() == "sha256:".len() + 64,
        "{}",
        identity.corpus_digest
    );

    crate::tests::write(&dir.join("cases/a-case.json"), "{\"moved\":true}\n");
    let moved = corpus_identity(&dir)?;
    assert_ne!(identity.corpus_digest, moved.corpus_digest);

    crate::tests::write(&dir.join("corpus.json"), "{\"schema_version\":\"x\"}\n");
    let header_only = corpus_identity(&dir)?;
    assert_eq!(moved.corpus_digest, header_only.corpus_digest);

    crate::tests::write(&dir.join("subjects/nested/src/lib.rs.txt"), "fn f() {}\n");
    let nested = corpus_identity(&dir)?;
    assert_ne!(moved.corpus_digest, nested.corpus_digest);

    assert_eq!(git_head(Path::new("/no/such/ripr-relabel-identity")), None);

    let corpus_dir = crate::dogfood::repo_rooted_fixture_path(CORPUS_DIR);
    let repo = corpus_identity(&corpus_dir)?;
    let head = run_output_owned(
        "git",
        &[
            "-C".to_string(),
            corpus_dir.to_string_lossy().into_owned(),
            "rev-parse".to_string(),
            "HEAD".to_string(),
        ],
    )?;
    assert_eq!(repo.git_head.as_deref(), Some(head.trim()));
    assert_ne!(repo.corpus_digest, nested.corpus_digest);

    let receipt = Receipt {
        schema_version: RELABEL_SCHEMA,
        git_head: repo.git_head.clone(),
        corpus_digest: repo.corpus_digest.clone(),
        seed: "s".to_string(),
        sample: None,
        repeat: 1,
        selected: 0,
        not_replayed: Vec::new(),
        drifted_cases: 0,
        cases: Vec::new(),
    };
    let json = serde_json::to_value(&receipt).map_err(|err| err.to_string())?;
    assert_eq!(json["schema_version"], RELABEL_SCHEMA);
    assert_eq!(RELABEL_SCHEMA, "ripr_verdict_corpus_relabel.v2");
    assert_eq!(json["git_head"], head.trim());
    assert_eq!(json["corpus_digest"], repo.corpus_digest);
    Ok(())
}

#[cfg(unix)]
#[test]
fn corpus_digest_refuses_non_utf8_names_instead_of_colliding_on_replacement() -> Result<(), String>
{
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = crate::tests::temp_dir("relabel-digest-utf8");
    crate::tests::write(&dir.join("cases/a-case.json"), "{}\n");
    crate::tests::write(&dir.join("subjects/\u{FFFD}.json"), "{}\n");
    let ok = corpus_identity(&dir)?;
    assert!(
        ok.corpus_digest.starts_with("sha256:"),
        "{}",
        ok.corpus_digest
    );

    let invalid_a = dir.join("cases").join(OsStr::from_bytes(&[0x80]));
    if !write_non_utf8_name(&invalid_a, b"a\n")? {
        // APFS/HFS+ reject non-UTF-8 names (EILSEQ); the U+FFFD digest
        // already ran. Linux ext4 is the host that can create the files.
        return Ok(());
    }
    let err = corpus_identity(&dir).err().unwrap_or_default();
    assert!(err.contains("utf-8"), "{err}");

    fs::remove_file(&invalid_a).map_err(|err| err.to_string())?;
    let invalid_b = dir.join("cases").join(OsStr::from_bytes(&[0x81]));
    if !write_non_utf8_name(&invalid_b, b"b\n")? {
        return Ok(());
    }
    let err = corpus_identity(&dir).err().unwrap_or_default();
    assert!(err.contains("utf-8"), "{err}");
    Ok(())
}

/// `true` when the filesystem stored the name. `false` when it refuses
/// non-UTF-8 names. Other IO errors stay errors, so a full disk does not
/// skip the refusal check. EILSEQ is 84 on Linux, 86 on *BSD, 92 on macOS.
#[cfg(unix)]
fn write_non_utf8_name(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    match fs::write(path, bytes) {
        Ok(()) => Ok(true),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidFilename
            ) || matches!(err.raw_os_error(), Some(84 | 86 | 92)) =>
        {
            Ok(false)
        }
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(unix)]
#[test]
fn corpus_digest_keeps_backslash_names_distinct_from_nested_paths() -> Result<(), String> {
    let dir = crate::tests::temp_dir("relabel-digest-slash");
    crate::tests::write(&dir.join("cases/a\\b.json"), "slash\n");
    crate::tests::write(&dir.join("cases/a/b.json"), "nested\n");
    crate::tests::write(&dir.join("subjects/s.json"), "{}\n");
    let both = corpus_identity(&dir)?;
    crate::tests::write(&dir.join("cases/a/b.json"), "nested-changed\n");
    let nested_changed = corpus_identity(&dir)?;
    assert_ne!(both.corpus_digest, nested_changed.corpus_digest);
    crate::tests::write(&dir.join("cases/a\\b.json"), "slash-changed\n");
    let slash_changed = corpus_identity(&dir)?;
    assert_ne!(nested_changed.corpus_digest, slash_changed.corpus_digest);
    Ok(())
}

const TOY_SUBJECT_ID: &str = "authored-relabel-toy";
const TOY_LABELLED_ID: &str = "relabel-toy-labelled";
const TOY_MISLABELLED_ID: &str = "relabel-toy-mislabelled";
const TOY_LIB: &str = "\
pub fn is_positive(n: i32) -> bool {
    n > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_is_positive() {
        assert!(is_positive(1));
    }
}
";
const TOY_MANIFEST: &str = "\
[package]
name = \"relabel-toy\"
version = \"0.1.0\"
edition = \"2021\"
publish = false

[workspace]
";
const TOY_DIFF: &str = "\
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,5 +1,5 @@
 pub fn is_positive(n: i32) -> bool {
-    n > 0
+    n > 1
 }

 #[cfg(test)]
";

/// Opt-in end-to-end proof of `relabel_case`'s drift decision (#6706).
///
/// Default `cargo test` does not run this: it needs the labeled toolchain
/// installed and drives `cargo test` on a throwaway crate. It does not call
/// `relabel()` itself, because that loads `CORPUS_DIR` through
/// `validated_corpus` (the real corpus plus spec ledger). The helper below
/// is the production loop from `relabel_case` through `relabel.json` and the
/// nonzero-on-drift exit. The mislabelled case is wrong only in `truth.state`,
/// so a revert of the observed-vs-labeled truth comparison is the only way
/// this test can stay green.
#[test]
#[ignore = "needs pinned toolchain, runs cargo test"]
fn relabel_reports_drift_for_exactly_the_mislabelled_toy_case() -> Result<(), String> {
    let toolchain = host_rustc_label()?;
    let dir = crate::tests::temp_dir("relabel-e2e-toy");
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = RemoveOnDrop(dir.clone());
    crate::tests::write(
        &dir.join("subjects").join(TOY_SUBJECT_ID).join("Cargo.toml"),
        TOY_MANIFEST,
    );
    crate::tests::write(
        &dir.join("subjects")
            .join(TOY_SUBJECT_ID)
            .join("src/lib.rs.txt"),
        TOY_LIB,
    );
    crate::tests::write(&dir.join("cases/threshold.diff"), TOY_DIFF);

    let subject = toy_subject();
    let labelled = toy_case(TOY_LABELLED_ID, TruthState::Discriminated, &toolchain);
    let mislabelled = toy_case(TOY_MISLABELLED_ID, TruthState::NotDiscriminated, &toolchain);
    let out = dir.join("out");
    let work = dir.join("work");
    let args = RelabelArgs {
        sample: None,
        seed: DEFAULT_SEED.to_string(),
        cases: vec![TOY_LABELLED_ID.to_string(), TOY_MISLABELLED_ID.to_string()],
        checkouts: None,
        repeat: 1,
        timeout: Duration::from_mins(2),
        out: out.clone(),
        work_dir: work,
    };

    let replayed = relabel_selected_cases(
        &dir,
        &[(&labelled, &subject), (&mislabelled, &subject)],
        &args,
    );
    let receipt_path = out.join("relabel.json");
    let text = fs::read_to_string(&receipt_path).map_err(|err| {
        format!("relabel.json missing after replay ({err}); relabel_case error: {replayed:?}")
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("parse relabel.json: {err}"))?;
    let drifted = drifted_case_ids(&json)?;

    match replayed {
        Err(err) if err.contains("1 case(s) drifted from their labels") => {}
        other => {
            return Err(format!(
                "expected nonzero exit naming one drifted case, got {other:?}"
            ));
        }
    }
    if drifted != [TOY_MISLABELLED_ID] {
        return Err(format!(
            "relabel.json drifted cases were {drifted:?}, expected [{TOY_MISLABELLED_ID}]"
        ));
    }
    let mislabelled_drift = case_drift(&json, TOY_MISLABELLED_ID)?;
    if !mislabelled_drift.iter().any(|line| {
        line.contains("labeled not_discriminated but the replayed mutants give discriminated")
    }) {
        return Err(format!(
            "mislabelled case drift did not name the truth comparison: {mislabelled_drift:?}"
        ));
    }
    Ok(())
}

fn host_rustc_label() -> Result<String, String> {
    let stdout = run_output_owned("rustc", &["--version".to_string()])?;
    let label = toolchain_release(stdout.trim());
    if labeled_toolchain(label).is_none() {
        return Err(format!(
            "rustc --version `{label}` names no rustc release; install the pinned toolchain"
        ));
    }
    Ok(label.to_string())
}

fn toy_subject() -> Subject {
    Subject {
        subject_id: TOY_SUBJECT_ID.to_string(),
        origin: SubjectOrigin::Authored,
        upstream: None,
        commit: None,
        version_label: "authored relabel e2e toy".to_string(),
        license: "MIT OR Apache-2.0".to_string(),
        shared_corpus: None,
        retained_files: vec![
            RetainedFile {
                path: "Cargo.toml".to_string(),
                sha256: format!("{:x}", Sha256::digest(TOY_MANIFEST.as_bytes())),
            },
            RetainedFile {
                path: "src/lib.rs".to_string(),
                sha256: format!("{:x}", Sha256::digest(TOY_LIB.as_bytes())),
            },
        ],
    }
}

fn toy_case(case_id: &str, state: TruthState, toolchain: &str) -> Case {
    let (ideal, acceptable) = match state {
        TruthState::Discriminated => (
            Verdict::Credited,
            vec![Verdict::Credited, Verdict::Limited, Verdict::Silent],
        ),
        TruthState::PartiallyDiscriminated | TruthState::NotDiscriminated => {
            (Verdict::Gap, vec![Verdict::Gap, Verdict::Limited])
        }
    };
    Case {
        case_id: case_id.to_string(),
        subject_id: TOY_SUBJECT_ID.to_string(),
        diff: "cases/threshold.diff".to_string(),
        anchor: Anchor {
            file: "src/lib.rs".to_string(),
            line: 2,
        },
        edit_kind: EditKind::BehaviorChange,
        behavior_family: "predicate_boundary".to_string(),
        test_shape: "unit_assert_on_edited_predicate".to_string(),
        hard_case: None,
        truth: Truth {
            state,
            method: "runtime_mutant_kill".to_string(),
            test_command: "cargo test".to_string(),
            toolchain: toolchain.to_string(),
            mutants: vec![Mutant {
                replacement: "n > 1".to_string(),
                mutated_line: None,
                outcome: MutantOutcome::TestsFailed,
                kill_kind: None,
                failing_test: Some("tests::one_is_positive".to_string()),
                equivalence_review: "not equivalent: is_positive(1) changes".to_string(),
            }],
        },
        expected: Expected {
            ideal_verdict: ideal,
            acceptable_verdicts: acceptable,
        },
        reasoning: "toy crate for relabel_case drift wiring".to_string(),
        labeling_observation: LabelingObservation {
            ripr_commit: "uncommitted-test".to_string(),
            full_checkout_verdict: Verdict::Gap,
            full_checkout_classifications: vec!["no_static_path".to_string()],
            excerpt_parity: "matched".to_string(),
        },
        spec_examples: Vec::new(),
        axes: Vec::new(),
        perl_facts: None,
        expected_oracle: None,
        record_evidence: false,
        record_reach: false,
    }
}

/// Production `relabel` loop from `relabel_case` through receipt write and
/// nonzero-on-drift, pointed at an in-memory selection instead of `CORPUS_DIR`.
fn relabel_selected_cases(
    dir: &Path,
    selected: &[(&Case, &Subject)],
    args: &RelabelArgs,
) -> Result<PathBuf, String> {
    let runner = Runner {
        args,
        work_root: args.work_dir.clone(),
        trees_root: args
            .work_dir
            .join("trees")
            .join(std::process::id().to_string()),
    };
    let mut results = Vec::new();
    let replayed = (|| {
        for (case, owner) in selected {
            eprintln!("verdict-corpus relabel: {}", case.case_id);
            let result = relabel_case(&runner, dir, case, owner)?;
            for line in &result.drift {
                eprintln!("  drift: {line}");
            }
            results.push(result);
        }
        Ok::<(), String>(())
    })();
    if let Err(err) = fs::remove_dir_all(&runner.trees_root) {
        eprintln!(
            "verdict-corpus relabel: could not remove {}: {err}",
            normalize_path(&runner.trees_root)
        );
    }
    replayed?;

    let drifted_cases = results
        .iter()
        .filter(|result| !result.drift.is_empty())
        .count();
    let identity = corpus_identity(dir)?;
    let receipt = Receipt {
        schema_version: RELABEL_SCHEMA,
        git_head: identity.git_head,
        corpus_digest: identity.corpus_digest,
        seed: args.seed.clone(),
        sample: args.sample,
        repeat: args.repeat,
        selected: results.len(),
        not_replayed: Vec::new(),
        drifted_cases,
        cases: results,
    };
    fs::create_dir_all(&args.out)
        .map_err(|err| format!("create {}: {err}", normalize_path(&args.out)))?;
    let path = args.out.join("relabel.json");
    let json = serde_json::to_string_pretty(&receipt).map_err(|err| err.to_string())?;
    fs::write(&path, format!("{json}\n"))
        .map_err(|err| format!("write {}: {err}", normalize_path(&path)))?;
    if drifted_cases > 0 {
        return Err(format!(
            "verdict-corpus relabel: {drifted_cases} case(s) drifted from their labels; see {}",
            normalize_path(&path)
        ));
    }
    Ok(path)
}

fn drifted_case_ids(json: &serde_json::Value) -> Result<Vec<String>, String> {
    let cases = json
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "relabel.json has no cases array".to_string())?;
    let mut drifted = Vec::new();
    for case in cases {
        let id = case
            .get("case_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "relabel.json case has no case_id".to_string())?;
        let drift = case
            .get("drift")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("relabel.json case `{id}` has no drift array"))?;
        if !drift.is_empty() {
            drifted.push(id.to_string());
        }
    }
    Ok(drifted)
}

fn case_drift(json: &serde_json::Value, case_id: &str) -> Result<Vec<String>, String> {
    let cases = json
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "relabel.json has no cases array".to_string())?;
    for case in cases {
        if case.get("case_id").and_then(serde_json::Value::as_str) != Some(case_id) {
            continue;
        }
        let drift = case
            .get("drift")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("relabel.json case `{case_id}` has no drift array"))?;
        return drift
            .iter()
            .map(|line| {
                line.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("relabel.json case `{case_id}` drift is not a string"))
            })
            .collect();
    }
    Err(format!("relabel.json has no case `{case_id}`"))
}
