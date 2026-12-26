#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

/// `check-local-context` forbids drive-letter path literals in source; build
/// Windows-shaped paths from parts like the product does on that host.
fn windows_path(drive_letter: char, segments: &[&str]) -> String {
    let bs = '\\';
    let mut path = format!("{drive_letter}:");
    for segment in segments {
        path.push(bs);
        path.push_str(segment);
    }
    path
}

#[test]
fn split_chain_splits_windows_double_quoted_paths_at_unquoted_and() -> Result<(), String> {
    let root = windows_path('C', &["tmp", "a && b"]);
    let out = windows_path('C', &["out", "x y.json"]);
    let compound = format!(
        r#"ripr check --root "{root}" --json > "{out}" && ripr reports gap-ledger --out o.json"#
    );
    let parts = split_chain(&compound)?;
    assert_eq!(
        parts,
        vec![
            format!(r#"ripr check --root "{root}" --json > "{out}""#),
            "ripr reports gap-ledger --out o.json".to_string(),
        ]
    );
    Ok(())
}

#[test]
fn step_from_display_reads_windows_console_double_quoted_paths() -> Result<(), String> {
    let root = windows_path('C', &["tmp", "probe win space"]);
    let out = windows_path('C', &["out", "a b.json"]);
    let display = format!(r#"ripr check --root "{root}" --json > "{out}""#);
    let step = step_from_display("repo exposure report", &display)?;
    assert_eq!(step.args, vec!["check", "--root", root.as_str(), "--json",]);
    assert_eq!(step.stdout_to, Some(PathBuf::from(out.clone())));
    assert_eq!(step.expected, PathBuf::from(out));
    Ok(())
}

#[test]
fn step_from_display_doubles_a_trailing_backslash_before_the_closing_quote() -> Result<(), String> {
    let root = windows_path('C', &["repo", ""]);
    let out = windows_path('D', &["out", "file.json"]);
    let quoted_root = format!("\"{root}\\\"");
    let display = format!(r#"ripr check --root {quoted_root} --mode instant > "{out}""#);
    let step = step_from_display("repo exposure report", &display)?;
    assert_eq!(
        step.args,
        vec!["check", "--root", root.as_str(), "--mode", "instant",]
    );
    assert_eq!(step.stdout_to, Some(PathBuf::from(out)));
    Ok(())
}

#[test]
fn split_chain_splits_only_at_unquoted_operators() -> Result<(), String> {
    let parts = split_chain(
        "ripr check --root 'a && b' --json > 'x y.json' && ripr reports gap-ledger --out o.json",
    )?;
    assert_eq!(
        parts,
        vec![
            "ripr check --root 'a && b' --json > 'x y.json'".to_string(),
            "ripr reports gap-ledger --out o.json".to_string(),
        ]
    );
    Ok(())
}

#[test]
fn step_from_display_takes_the_redirect_as_the_stdout_target() -> Result<(), String> {
    let step = step_from_display(
        "repo exposure report",
        "ripr check --root '/tmp/a b' --mode instant > /tmp/a\\ b/out.json",
    )?;
    assert_eq!(
        step.args,
        vec!["check", "--root", "/tmp/a b", "--mode", "instant"]
    );
    assert_eq!(step.stdout_to, Some(PathBuf::from("/tmp/a b/out.json")));
    assert_eq!(step.expected, PathBuf::from("/tmp/a b/out.json"));
    Ok(())
}

#[test]
fn step_from_display_uses_out_as_the_expected_artifact() -> Result<(), String> {
    let step = step_from_display(
        "review cards",
        "ripr review-comments --root . --base main --head HEAD --out c.json",
    )?;
    assert_eq!(step.stdout_to, None);
    assert_eq!(step.expected, PathBuf::from("c.json"));
    Ok(())
}

#[test]
fn step_from_display_refuses_what_it_cannot_execute_literally() {
    let refusal = |display: &str| step_from_display("x", display).err().unwrap_or_default();
    assert!(refusal("other check > f").contains("does not start with `ripr`"));
    assert!(refusal("ripr check | tee f --out f").contains("shell operator `|`"));
    assert!(
        refusal("ripr check --root 'a'\"$(printf '\\033')\"'b' --out f")
            .contains("control characters")
    );
    assert!(refusal("ripr check").contains("names no output file"));
}

fn step_expecting(path: &Path, companions: Vec<PathBuf>) -> ChainStep {
    ChainStep {
        label: "gap ledger",
        display: String::new(),
        args: Vec::new(),
        stdout_to: None,
        expected: path.to_path_buf(),
        companions,
        only_when_cards_needed: false,
    }
}

#[test]
fn output_problem_fails_closed_on_an_exit_zero_that_left_nothing_usable() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-11720-output-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let json = dir.join("a.json");
    let md = dir.join("a.md");
    let problem = |step: &ChainStep| output_problem(step).unwrap_or_default();

    assert!(problem(&step_expecting(&json, Vec::new())).contains("did not produce"));
    std::fs::write(&json, "  \n").map_err(|err| err.to_string())?;
    assert!(problem(&step_expecting(&json, Vec::new())).contains("empty"));
    std::fs::write(&json, "{\"a\":").map_err(|err| err.to_string())?;
    assert!(problem(&step_expecting(&json, Vec::new())).contains("not valid JSON"));
    std::fs::write(&json, "{}").map_err(|err| err.to_string())?;
    assert_eq!(output_problem(&step_expecting(&json, Vec::new())), None);
    assert!(problem(&step_expecting(&json, vec![md.clone()])).contains("a.md"));
    std::fs::write(&md, "x").map_err(|err| err.to_string())?;
    assert_eq!(output_problem(&step_expecting(&json, vec![md])), None);
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}

/// A FIFO at an expected chain artifact must be refused without blocking.
#[cfg(unix)]
#[test]
fn output_problem_refuses_fifo_expected_artifact_without_blocking() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-run-chain-fifo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let json = dir.join("a.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&json)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let step = step_expecting(&json, Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(output_problem(&step));
    });
    let problem = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|err| format!("output_problem blocked on fifo: {err}"))?;
    assert!(
        problem
            .as_ref()
            .is_some_and(|text| text.contains("did not produce")),
        "{problem:?}"
    );
    std::fs::remove_file(&json).map_err(|err| err.to_string())?;
    std::fs::write(&json, "{}").map_err(|err| err.to_string())?;
    assert_eq!(output_problem(&step_expecting(&json, Vec::new())), None);
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}

#[cfg(unix)]
fn sh_step(script: &str, stdout_to: Option<&Path>, expected: &Path) -> ChainStep {
    ChainStep {
        label: "gap ledger",
        display: format!("sh -c {script}"),
        args: vec![
            "-c".to_string(),
            script.to_string(),
            expected.to_string_lossy().to_string(),
        ],
        stdout_to: stdout_to.map(Path::to_path_buf),
        expected: expected.to_path_buf(),
        companions: Vec::new(),
        only_when_cards_needed: false,
    }
}

#[cfg(unix)]
fn run_sh(step: ChainStep) -> Result<(), String> {
    let options = FirstPrOptions::default();
    run_steps_with(
        Path::new("/bin/sh"),
        Path::new("."),
        &options,
        &[step],
        None,
    )
}

#[cfg(unix)]
fn run_sh_with_timeout(step: ChainStep, step_timeout: Duration) -> Result<(), String> {
    let options = FirstPrOptions::default();
    run_steps_with(
        Path::new("/bin/sh"),
        Path::new("."),
        &options,
        &[step],
        Some(step_timeout),
    )
}

#[cfg(unix)]
#[test]
fn a_step_that_exceeds_the_timeout_fails_closed_and_names_the_step() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-11720-timeout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let fifo = dir.join("block.fifo");
    let script = format!(
        "rm -f '{}' && mkfifo '{}' && read -r _ < '{}'",
        fifo.display(),
        fifo.display(),
        fifo.display()
    );
    let target = dir.join("unused.json");
    let error = run_sh_with_timeout(sh_step(&script, None, &target), Duration::from_millis(200))
        .err()
        .unwrap_or_default();
    assert!(error.contains("timed out"), "{error}");
    assert!(error.contains("(gap ledger)"), "{error}");
    assert!(
        error.contains("no start-here packet was written"),
        "{error}"
    );
    assert!(!target.exists());
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}

#[cfg(unix)]
#[test]
fn invalid_stdout_never_reaches_the_final_path_and_a_rerun_retries() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-11720-stdout-{}", std::process::id()));
    let target = dir.join("out.json");
    for bad in ["printf ''", "printf '{\"a\":'"] {
        let error = run_sh(sh_step(bad, Some(&target), &target))
            .err()
            .unwrap_or_default();
        assert!(error.contains("exited 0 but"), "{error}");
        assert!(!target.exists(), "a bad stdout was published");
    }
    // The path is still free, so a rerun plans and runs the step again.
    run_sh(sh_step("printf '{}'", Some(&target), &target))?;
    assert_eq!(
        std::fs::read_to_string(&target).map_err(|e| e.to_string())?,
        "{}"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}

#[cfg(unix)]
#[test]
fn a_bad_file_the_step_just_created_is_taken_back_but_an_older_one_is_kept() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-11720-created-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let target = dir.join("own.json");
    let writes_empty = "printf '' > \"$0\"";
    let error = run_sh(sh_step(writes_empty, None, &target))
        .err()
        .unwrap_or_default();
    assert!(error.contains("empty"), "{error}");
    assert!(!target.exists(), "the step's own bad file was left behind");
    // A file that existed before the step is not this chain's to remove.
    std::fs::write(&target, "").map_err(|err| err.to_string())?;
    assert!(run_sh(sh_step(writes_empty, None, &target)).is_err());
    assert!(target.exists());
    // A failing exit takes back what it created and names its last stderr line.
    let other = dir.join("fail.json");
    let error = run_sh(sh_step(
        "echo first >&2; echo boom >&2; printf x > \"$0\"; exit 3",
        None,
        &other,
    ))
    .err()
    .unwrap_or_default();
    assert!(error.contains("failed (exit 3); boom"), "{error}");
    assert!(!other.exists());
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}

#[test]
fn the_step_timeout_env_defaults_disables_and_refuses_typos() {
    assert_eq!(
        step_timeout_from(Err(std::env::VarError::NotPresent)),
        Ok(Some(DEFAULT_STEP_TIMEOUT))
    );
    assert_eq!(step_timeout_from(Ok(" 0 ".to_string())), Ok(None));
    assert_eq!(
        step_timeout_from(Ok("45".to_string())),
        Ok(Some(Duration::from_secs(45)))
    );
    for bad in ["soon", "-1", "1.5", ""] {
        let error = step_timeout_from(Ok(bad.to_string()))
            .err()
            .unwrap_or_default();
        assert!(
            error.contains(STEP_TIMEOUT_ENV) && error.contains("set it"),
            "{error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_grandchild_holding_stdout_cannot_extend_the_bound() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-11720-grand-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let target = dir.join("unused.json");
    let started = Instant::now();
    // `sleep` inherits the piped stdout and outlives the terminated shell.
    let error = run_sh_with_timeout(
        sh_step("sleep 30 & wait", None, &target),
        Duration::from_millis(300),
    )
    .err()
    .unwrap_or_default();
    assert!(error.contains("timed out"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the chain waited for the grandchild"
    );
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())
}
