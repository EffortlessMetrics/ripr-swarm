#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[cfg(feature = "lang-python")]
const PRICING_GE: &str =
    "def discount(qty, price):\n    if qty >= 10:\n        return price * 0.1\n    return 0\n";
#[cfg(feature = "lang-python")]
const PRICING_GT: &str =
    "def discount(qty, price):\n    if qty > 10:\n        return price * 0.1\n    return 0\n";

#[cfg(feature = "lang-python")]
fn commit_all(root: &std::path::Path, message: &str) -> Result<(), String> {
    let git = |args: &[&str]| {
        crate::git::run_git(root, args).map_err(|err| format!("git {args:?} failed: {err}"))
    };
    git(&["add", "-A"])?;
    git(&[
        "-c",
        "user.email=a@b.c",
        "-c",
        "user.name=t",
        "commit",
        "-q",
        "-m",
        message,
    ])?;
    Ok(())
}

#[cfg(feature = "lang-python")]
/// A Python repo whose `pricing.py` is committed as `>=` with a boundary
/// test that does not observe the exact boundary.
fn python_pilot_fixture(name: &str) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
    let io = |error: std::io::Error| error.to_string();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("tests")).map_err(io)?;
    crate::git::run_git(&root, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
    std::fs::write(root.join("pricing.py"), PRICING_GE).map_err(io)?;
    std::fs::write(
        root.join("tests/test_pricing.py"),
        "from pricing import discount\n\ndef test_discount():\n    assert discount(10, 10) > 0\n",
    )
    .map_err(io)?;
    commit_all(&root, "init")?;
    Ok(root)
}

/// #10681: an uncommitted Python edit must reach pilot's Python preview
/// through the production path (`load_pilot_current_change` selects the
/// diff source, `collect_pilot_python_first_use` analyzes it), matching
/// what `ripr check` reports instead of `findings: 0`.
#[cfg(feature = "lang-python")]
#[test]
fn pilot_python_preview_counts_uncommitted_python_change() -> Result<(), String> {
    let root = python_pilot_fixture("ripr-pilot-py")?;
    std::fs::write(root.join("pricing.py"), PRICING_GT).map_err(|e| e.to_string())?;

    let input = CheckInput {
        root: root.clone(),
        ..CheckInput::default()
    };
    let config = load_for_root(&root)?;
    let (change, _) =
        load_pilot_current_change(&input, &config, Some(std::time::Duration::from_secs(30)));
    assert!(
        change.is_working_tree(),
        "fixture must be read as a working-tree change: {change:?}"
    );
    let first_use = collect_pilot_python_first_use(&input, &config, change.is_working_tree())
        .ok_or_else(|| "python is enabled by default".to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first_use.analysis_error, None);
    assert_eq!(
        first_use.findings_total, 1,
        "pilot must count the same Python finding `ripr check` reports"
    );
    Ok(())
}

/// #10681: committed `>=`->`>` then an unstaged edit restoring `>=`
/// leaves the working-tree diff against the base empty (`NoChange`), but
/// `ripr check` still reads the working tree because tracked files are
/// dirty. The preview must follow that source and find nothing, not
/// recommend a repair for code absent from the working tree.
#[cfg(feature = "lang-python")]
#[test]
fn pilot_python_preview_follows_working_tree_when_edit_restores_base() -> Result<(), String> {
    let root = python_pilot_fixture("ripr-pilot-py-revert")?;
    let io = |error: std::io::Error| error.to_string();
    std::fs::write(root.join("pricing.py"), PRICING_GT).map_err(io)?;
    commit_all(&root, "tighten boundary")?;
    std::fs::write(root.join("pricing.py"), PRICING_GE).map_err(io)?;

    let input = CheckInput {
        root: root.clone(),
        base: Some("HEAD~1".to_string()),
        ..CheckInput::default()
    };
    let config = load_for_root(&root)?;
    let (change, _) =
        load_pilot_current_change(&input, &config, Some(std::time::Duration::from_secs(30)));
    assert!(
        matches!(change, output::pilot::PilotCurrentChange::NoChange { .. }),
        "restoring the base must leave an empty working-tree diff: {change:?}"
    );
    assert!(
        change.is_working_tree(),
        "an empty diff must keep the working-tree source: {change:?}"
    );
    let first_use = collect_pilot_python_first_use(&input, &config, change.is_working_tree())
        .ok_or_else(|| "python is enabled by default".to_string())?;
    // Contrast: the committed-history source would report the stale edit.
    let committed = collect_pilot_python_first_use(&input, &config, false)
        .ok_or_else(|| "python is enabled by default".to_string())?;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first_use.analysis_error, None);
    assert_eq!(first_use.findings_total, 0, "{first_use:?}");
    assert_eq!(committed.findings_total, 1, "{committed:?}");
    Ok(())
}

#[test]
fn pilot_refuses_root_without_workspace_and_accepts_cargo_root() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-pilot-root-{}", std::process::id()));
    let empty = base.join("readme-only");
    let cargo = base.join("cargo");
    let python = base.join("python-only");
    let io = |error: std::io::Error| error.to_string();
    std::fs::create_dir_all(&empty).map_err(io)?;
    std::fs::create_dir_all(&cargo).map_err(io)?;
    std::fs::create_dir_all(&python).map_err(io)?;
    std::fs::write(python.join("app.py"), "def f():\n    return 1\n").map_err(io)?;
    std::fs::write(empty.join("README.md"), "hi\n").map_err(io)?;
    std::fs::write(cargo.join("Cargo.toml"), "[package]\nname = \"x\"\n").map_err(io)?;

    let message = pilot_root_without_workspace(&empty)
        .ok_or_else(|| "README-only root must be refused".to_string())?;
    assert!(
        message.contains("no Cargo.toml and no source files"),
        "{message}"
    );
    assert!(message.contains("nothing was written"), "{message}");
    assert_eq!(pilot_root_without_workspace(&cargo), None);
    assert_eq!(pilot_root_without_workspace(&python), None);

    let result = pilot(&args(&["--root", &empty.to_string_lossy()]));
    assert!(result.is_err());
    assert!(!empty.join("target").exists(), "refusal must write nothing");

    // A dangling link named like a source file is not a source: the root
    // is refused and nothing is written.
    #[cfg(unix)]
    {
        let linked = base.join("dangling-link");
        std::fs::create_dir_all(&linked).map_err(io)?;
        std::os::unix::fs::symlink("missing-target", linked.join("app.py")).map_err(io)?;
        let result = pilot(&args(&["--root", &linked.to_string_lossy()]));
        assert!(result.is_err(), "dangling link root must be refused");
        assert!(
            !linked.join("target").exists(),
            "refusal must write nothing"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

/// #15297: a real bare repository holds no source file, because it has no
/// work tree. Pilot refuses it as bare, with the route to a work tree the
/// way doctor and init do, instead of asking for another `--root`.
#[test]
fn pilot_refuses_a_bare_repository_without_source_as_bare() -> Result<(), String> {
    let bare = crate::cli::commands::tests::unique_command_test_dir("pilot-bare-no-source");
    std::fs::create_dir_all(&bare).map_err(|error| error.to_string())?;
    crate::git::run_git_output_with_deadline(
        &bare,
        &["init", "--bare", "-q", "."],
        Some(std::time::Duration::from_secs(30)),
    )
    .map_err(|error| format!("git init --bare: {error}"))?;
    let message = pilot_root_without_workspace(&bare)
        .ok_or_else(|| "a bare repository must be refused".to_string())?;
    assert!(message.contains("bare Git repository"), "{message}");
    assert!(message.contains("nothing was written"), "{message}");
    // An empty bare repository has nothing to check out: its route is a clone.
    assert!(message.contains("has no commits yet"), "{message}");
    assert!(message.contains("git clone"), "{message}");
    assert!(!message.contains("worktree add"), "{message}");
    assert!(message.contains("ripr pilot --root <path>"), "{message}");
    assert!(!message.contains("pass --root <dir>"), "{message}");

    let refused = pilot(&args(&["--root", &bare.to_string_lossy()]))
        .err()
        .unwrap_or_default();
    assert!(refused.contains("bare Git repository"), "{refused}");
    assert!(!bare.join("target").exists(), "refusal must write nothing");
    Ok(())
}

#[test]
fn artifact_root_ignore_note_fires_only_for_the_first_run_litter_case() -> Result<(), String> {
    let root = crate::cli::commands::tests::unique_command_test_dir("pilot-ignore-note");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let empty_excludes = root.join("empty-excludes");
    std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
    for args in [
        ["init"].as_slice(),
        ["config", "user.email", "ripr@example.invalid"].as_slice(),
        ["config", "user.name", "ripr tests"].as_slice(),
        [
            "config",
            "core.excludesFile",
            empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
        ]
        .as_slice(),
    ] {
        crate::git::run_git(&root, args).map_err(|error| error.to_string())?;
    }
    let out = root.join("target").join("ripr").join("pilot");

    // Non-Cargo project, default packet location (root-prefixed, as
    // `default_pilot_out_dir` produces for any spelled root), no ignore
    // coverage: the note names the root and the exact entry (#9858).
    let note = artifact_root_ignore_note(&root, &out)
        .ok_or("note must fire for an uncovered non-Cargo project")?;
    assert!(note.contains("target/ripr"), "{note}");
    assert!(note.contains("`/target/ripr/`"), "{note}");

    // Covered by ignore rules: silent.
    std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    assert!(artifact_root_ignore_note(&root, &out).is_none());

    // A Cargo project: the `target/` convention applies, silent.
    std::fs::remove_file(root.join(".gitignore")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    assert!(artifact_root_ignore_note(&root, &out).is_none());

    // An explicit packet dir outside `target/ripr`: silent.
    std::fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
    assert!(artifact_root_ignore_note(&root, &root.join("reports/pilot")).is_none());

    // A bare relative out_dir with a non-dot root resolves against the
    // process cwd, not the repository — the note must stay silent
    // rather than probe the root's ignore rules for artifacts the run
    // wrote elsewhere (#9858 review follow-up). The dot-root bare form
    // is exercised by the cli_smoke matrix
    // `pilot_artifact_note_uses_the_selected_root_at_the_cli`.
    let bare_out = Path::new("target").join("ripr").join("pilot");
    assert!(artifact_root_ignore_note(&root, &bare_out).is_none());

    // Parent components resolve before the prefix decision: an out_dir
    // that starts with `target/ripr` component-wise but lands outside
    // it must stay silent (#9858 review follow-up), while a harmless
    // `.` component still resolves into the artifact root.
    let parent_escape = root.join("target").join("ripr").join("..").join("reports");
    assert!(artifact_root_ignore_note(&root, &parent_escape).is_none());
    let dotted = root.join("target").join(".").join("ripr").join("pilot");
    let note = artifact_root_ignore_note(&root, &dotted)
        .ok_or("note must survive a no-op `.` component")?;
    assert!(note.contains("target/ripr"), "{note}");
    // A `..` that climbs above the root cannot be anchored: silent.
    let above_root = root.join("..").join("elsewhere").join("pilot");
    assert!(artifact_root_ignore_note(&root, &above_root).is_none());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn pilot_requires_values_for_value_flags() {
    assert_eq!(
        pilot(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        pilot(&args(&["--out"])),
        Err("missing value for --out; pass a value right after it".to_string())
    );
    assert_eq!(
        pilot(&args(&["--mode"])),
        Err("missing value for --mode; pass a value right after it".to_string())
    );
    assert_eq!(
        pilot(&args(&["--max-seams"])),
        Err("missing value for --max-seams; pass a value right after it".to_string())
    );
    assert_eq!(
        pilot(&args(&["--timeout-ms"])),
        Err("missing value for --timeout-ms; pass a value right after it".to_string())
    );
    assert_eq!(
        pilot(&args(&["--format"])),
        Err("missing value for --format; pass a value right after it".to_string())
    );
}

#[test]
fn pilot_rejects_unknown_arguments() {
    assert_eq!(
        pilot(&args(&["--wat"])),
        Err("unknown pilot argument \"--wat\". Run `ripr pilot --help`.".to_string())
    );
}

#[test]
fn pilot_rejects_non_positive_max_seams() {
    assert_eq!(
        parse_pilot_options(&args(&["--max-seams", "0"])),
        Err(
            "--max-seams requires a positive integer; pass a whole number of 1 or more, got \"0\""
                .to_string()
        )
    );
}

#[test]
fn pilot_rejects_non_positive_timeout() {
    assert_eq!(
        parse_pilot_options(&args(&["--timeout-ms", "0"])),
        Err(
            "--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"0\""
                .to_string()
        )
    );
}

/// #17423: `--base` reaches the options; omitting it keeps default-branch
/// detection.
#[test]
fn pilot_parses_an_explicit_base() {
    let options =
        parse_pilot_options(&args(&["--base", "origin/release-1.2"])).map(|options| options.base);
    assert_eq!(options, Ok(Some("origin/release-1.2".to_string())));
    assert_eq!(
        parse_pilot_options(&args(&[])).map(|options| options.base),
        Ok(None)
    );
    let missing = parse_pilot_options(&args(&["--base"])).err();
    assert!(
        missing
            .as_deref()
            .is_some_and(|error| error.contains("--base")),
        "{missing:?}"
    );
}

#[test]
fn pilot_parses_root_out_mode_max_seams_quiet_and_timeout() {
    let options = parse_pilot_options(&args(&[
        "--root",
        "repo",
        "--out",
        "target/pilot",
        "--mode",
        "ready",
        "--max-seams",
        "3",
        "--timeout-ms",
        "120000",
        "--quiet",
    ]));

    assert_eq!(
        options,
        Ok(PilotOptions {
            root: PathBuf::from("repo"),
            root_explicit: true,
            base: None,
            out_dir: PathBuf::from("target/pilot"),
            out_explicit: true,
            mode: Mode::Ready,
            explicit: CheckInputExplicit {
                mode: true,
                include_unchanged_tests: false,
            },
            max_seams: 3,
            timeout_ms: 120_000,
            timeout_explicit: true,
            quiet: true,
            format: PilotStdoutFormat::Human,
            unbounded_seam_limits: false,
        })
    );
}

#[test]
fn parse_pilot_options_accepts_format_json_and_human() -> Result<(), String> {
    // #7428: `ripr check --format json` is the machine path; pilot must
    // accept the same flag rather than failing closed as unknown.
    let json = parse_pilot_options(&args(&["--format", "json"]))?;
    assert_eq!(json.format, PilotStdoutFormat::Json);
    let human = parse_pilot_options(&args(&["--format", "human"]))?;
    assert_eq!(human.format, PilotStdoutFormat::Human);
    let omitted = parse_pilot_options(&args(&[]))?;
    assert_eq!(omitted.format, PilotStdoutFormat::Human);
    Ok(())
}

#[test]
fn parse_pilot_options_rejects_unknown_format_and_json_alias() {
    assert_eq!(
        parse_pilot_options(&args(&["--format", "yaml"])),
        Err("unknown format \"yaml\". Accepted: human, json.".to_string())
    );
    assert_eq!(
        parse_pilot_options(&args(&["--format", "jsonn"])),
        Err("unknown format \"jsonn\". Did you mean `json`? Accepted: human, json.".to_string())
    );
    // `--json` never existed on this command; do not invent an alias.
    assert_eq!(
        parse_pilot_options(&args(&["--json"])),
        Err("unknown pilot argument \"--json\". Run `ripr pilot --help`.".to_string())
    );
}

#[test]
fn json_stdout_is_the_summary_document_not_the_human_block() {
    let json = "{\n  \"status\": \"complete\"\n}\n";
    let terminal = "Next: add a focused test\n";
    assert_eq!(pilot_stdout(PilotStdoutFormat::Json, json, terminal), json);
    assert_eq!(
        pilot_stdout(PilotStdoutFormat::Human, json, terminal),
        terminal
    );
}

#[test]
fn default_out_dir_sits_under_the_root() -> Result<(), String> {
    // #5324: without --out the packet goes under --root, where the cache
    // and `ripr agent status --root` already look, not under the shell's
    // directory. A `.` root keeps the bare relative path.
    let other = parse_pilot_options(&args(&["--root", "../other"]))?;
    assert_eq!(other.out_dir, Path::new("../other/target/ripr/pilot"));
    let here = parse_pilot_options(&args(&["--root", "."]))?;
    assert_eq!(here.out_dir, Path::new("target/ripr/pilot"));
    let omitted = parse_pilot_options(&args(&[]))?;
    assert_eq!(omitted.out_dir, Path::new("target/ripr/pilot"));
    // An explicit --out stays as typed, before or after --root.
    let out_first = parse_pilot_options(&args(&["--out", "packet", "--root", "../other"]))?;
    assert_eq!(out_first.out_dir, Path::new("packet"));
    Ok(())
}

#[test]
fn explicit_default_timeout_is_a_hard_limit() -> Result<(), String> {
    // Only an omitted --timeout-ms earns the cold-run extension; typing
    // the default value must not turn a 30s limit into 270s.
    let omitted = parse_pilot_options(&args(&["--quiet"]))?;
    assert_eq!(
        pilot_deadline_extension_ms(&omitted),
        Some(PILOT_RETRY_TIMEOUT_MS)
    );
    let explicit = parse_pilot_options(&args(&["--timeout-ms", "30000"]))?;
    assert_eq!(explicit.timeout_ms, DEFAULT_PILOT_TIMEOUT_MS);
    assert_eq!(pilot_deadline_extension_ms(&explicit), None);
    Ok(())
}

#[test]
fn pilot_analysis_timeout_cancels_worker() {
    let (cancelled_tx, cancelled_rx) = mpsc::channel();
    let result = run_pilot_analysis_with_timeout::<(), _>(
        1,
        None,
        || {},
        move || {
            loop {
                if crate::analysis::cancellation::checkpoint().is_err() {
                    let _ignored = cancelled_tx.send(());
                    return Err("analysis cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        },
    );

    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    assert_eq!(cancelled_rx.recv_timeout(Duration::from_secs(1)), Ok(()));
}

#[test]
fn pilot_worker_that_unwinds_reports_the_named_stop_not_a_result() -> Result<(), String> {
    let result = run_pilot_analysis_with_timeout::<(), _>(
        30_000,
        None,
        || {},
        || std::panic::resume_unwind(Box::new("injected pilot worker fault (#11116)")),
    );
    let Err(message) = result else {
        return Err("a dead pilot worker must not yield a result".to_string());
    };
    assert!(message.contains("analysis_worker_stopped"), "{message}");
    assert!(message.contains("--max-seams"), "{message}");
    Ok(())
}

#[test]
fn pilot_deadline_extension_keeps_the_running_analysis() {
    // #2424: when the default deadline passes, the same analysis keeps
    // running under the extension. A restart would invoke the runner a
    // second time and redo the work done before the first deadline.
    let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let worker_runs = std::sync::Arc::clone(&runs);
    let extended = std::cell::Cell::new(0);
    let result = run_pilot_analysis_with_timeout(
        20,
        Some(5_000),
        || extended.set(extended.get() + 1),
        move || {
            worker_runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            crate::analysis::cancellation::checkpoint()?;
            Ok(analysis::ClassifiedSeamsReport {
                classified: Vec::new(),
                corpus_key: None,
                portable_workspace_identity: None,
                analyzed_production_files: Vec::new(),
                diff_bound_corpus: false,
                limit_info: None,
                skipped_generated: Vec::new(),
                naming_only_skips: Vec::new(),
                declined_rust_files: Vec::new(),
                evidence_limitations: Vec::new(),
            })
        },
    );

    assert!(
        matches!(result, Ok(PilotAnalysisResult::Complete(_))),
        "the extended run must complete instead of timing out"
    );
    assert_eq!(extended.get(), 1, "the extension notice prints once");
    assert_eq!(
        runs.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the analysis must run once, not restart"
    );
}

#[test]
fn pilot_complete_summary_timeout_reflects_an_automatic_extension() {
    assert_eq!(
        super::pilot_complete_summary_timeout(30_000, Some(240_000), false),
        (30_000, 0),
        "a run that finishes inside the default budget keeps the base timeout"
    );
    assert_eq!(
        super::pilot_complete_summary_timeout(30_000, Some(240_000), true),
        (270_000, 240_000),
        "an extended-then-completed run must report the spent budget"
    );
    assert_eq!(
        super::pilot_complete_summary_timeout(30_000, None, true),
        (30_000, 0),
        "an explicit hard limit never reports an automatic extension"
    );
}

#[test]
fn pilot_default_extension_wall_clock_stays_within_total_budget() {
    // #5322: the default-plus-extension path must honor the summed budget
    // from the start of the run, not stall for multiples of it after cancel.
    const FIRST_MS: u64 = 40;
    const EXTENSION_MS: u64 = 60;
    let started = Instant::now();
    let (cancelled_tx, cancelled_rx) = mpsc::channel();
    let extension_notice = std::cell::Cell::new(false);
    let result = run_pilot_analysis_with_timeout::<(), _>(
        FIRST_MS,
        Some(EXTENSION_MS),
        || extension_notice.set(true),
        move || {
            loop {
                if crate::analysis::cancellation::checkpoint().is_err() {
                    let _ignored = cancelled_tx.send(());
                    return Err("analysis cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        },
    );
    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    assert!(extension_notice.get());
    assert_eq!(cancelled_rx.recv_timeout(Duration::from_secs(1)), Ok(()));
    let ceiling = Duration::from_millis(FIRST_MS + EXTENSION_MS)
        + PILOT_CANCEL_GRACE
        + Duration::from_millis(750);
    assert!(
        started.elapsed() <= ceiling,
        "pilot exceeded its total budget wall clock: {:?} > {ceiling:?}",
        started.elapsed()
    );
}

#[test]
fn pilot_extension_notice_fires_when_one_wait_crosses_both_boundaries() {
    // A zero-length extension puts both boundaries at the same instant,
    // the shape of a wait that overshoots the whole budget at once
    // (#16104). The notice must still fire before the run times out.
    let extension_notice = std::cell::Cell::new(false);
    let result = run_pilot_analysis_with_timeout::<(), _>(
        20,
        Some(0),
        || extension_notice.set(true),
        || {
            loop {
                if crate::analysis::cancellation::checkpoint().is_err() {
                    return Err("analysis cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        },
    );
    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    assert!(extension_notice.get());
}

#[test]
fn pilot_extension_notice_fires_at_first_phase_boundary() -> Result<(), String> {
    // Negative control for a single long recv through the whole budget:
    // the extension callback must fire at the first-phase boundary, not
    // only after the combined budget elapses (#5322). The extension is
    // long so the two outcomes stay hundreds of milliseconds apart: a
    // loaded runner delayed a correct notice to 81 ms against a 60 ms
    // bound (#16104), while the regression fires only after 640 ms.
    const FIRST_MS: u64 = 40;
    const EXTENSION_MS: u64 = 600;
    let started = Instant::now();
    let notice_at = std::cell::Cell::new(None::<Duration>);
    let result = run_pilot_analysis_with_timeout::<(), _>(
        FIRST_MS,
        Some(EXTENSION_MS),
        || notice_at.set(Some(started.elapsed())),
        || {
            loop {
                if crate::analysis::cancellation::checkpoint().is_err() {
                    return Err("analysis cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        },
    );
    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    let notice = notice_at
        .get()
        .ok_or_else(|| "default-plus-extension run must emit the extension notice".to_string())?;
    assert!(
        notice < Duration::from_millis(FIRST_MS + EXTENSION_MS / 2),
        "extension notice must fire at the first-phase boundary, not after the whole budget; got {notice:?}"
    );
    assert!(
        notice >= Duration::from_millis(FIRST_MS.saturating_sub(20)),
        "extension notice fired too early: {notice:?}"
    );
    Ok(())
}

#[test]
fn pilot_deadline_without_extension_still_cancels() {
    // Negative control for the extension: an explicit --timeout-ms
    // passes no extension, so the first deadline cancels the run and
    // the extension callback never fires.
    let extended = std::cell::Cell::new(false);
    let result = run_pilot_analysis_with_timeout::<(), _>(
        20,
        None,
        || extended.set(true),
        || {
            std::thread::sleep(Duration::from_millis(200));
            crate::analysis::cancellation::checkpoint()?;
            Err("analysis was not cancelled".to_string())
        },
    );

    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    assert!(!extended.get());
}

/// #5444: a worker stuck past the cancel grace (no checkpoint reached)
/// used to leave the run without its `cancelled` line. The controller now
/// closes it, and the worker's later events add nothing.
#[test]
fn a_worker_stuck_past_the_grace_still_ends_with_one_cancelled_line() {
    use crate::app::{
        AnalysisProgressEvent, AnalysisProgressScope, AnalysisProgressSink, AnalysisProgressStage,
    };
    let event = |stage| AnalysisProgressEvent {
        stage,
        scope: AnalysisProgressScope::Repo,
        completed_units: None,
        total_units: None,
        elapsed_ms: 0,
    };
    let buffer = ProgressBuffer::new();
    let sink = std::sync::Arc::new(CliProgressSink::with_writer(
        Box::new(buffer.clone()),
        false,
        ProgressPolicy::STANDARD,
    ));
    sink.hold_success_terminal();
    let worker_sink = std::sync::Arc::clone(&sink);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel();
    let result = run_pilot_inventory_with_deadline::<(), _>(
        Some(&*sink),
        20,
        None,
        || {},
        move || {
            worker_sink.emit(event(AnalysisProgressStage::Analyzing));
            // Never reaches a checkpoint: only the test releases it, after
            // the controller has given up.
            let _ignored = release_rx.recv();
            worker_sink.emit(event(AnalysisProgressStage::Cancelled));
            worker_sink.emit(event(AnalysisProgressStage::Completed));
            let _ignored = done_tx.send(());
            Ok(())
        },
    );
    // The worker is still blocked, so the only possible source of the
    // terminal is the controller path pilot itself runs.
    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    let closed = buffer.text();
    assert_eq!(
        closed.matches("ripr progress: cancelled [repo]").count(),
        1,
        "{closed}"
    );
    let _ignored = release_tx.send(());
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(()));
    assert_eq!(buffer.text(), closed, "a late worker must add nothing");
}

#[derive(Clone)]
struct ProgressBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl ProgressBuffer {
    fn new() -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())))
    }

    fn text(&self) -> String {
        match self.0.lock() {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(poisoned) => String::from_utf8_lossy(&poisoned.into_inner()).into_owned(),
        }
    }
}

impl std::io::Write for ProgressBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.0.lock() {
            Ok(mut bytes) => bytes.extend_from_slice(buf),
            Err(poisoned) => poisoned.into_inner().extend_from_slice(buf),
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn pilot_progress_run_emits_stage_heartbeat_and_cancelled_on_timeout() {
    // #5019: a long-running pilot analysis (a deliberately blocked
    // inventory stands in for a cold-cache multi-minute repo walk) must
    // project the same repo-scope stage lines and throttled heartbeat
    // evidence `ripr check` emits, and the deadline must close the run
    // as `cancelled`, never `completed`.
    let buffer = ProgressBuffer::new();
    let sink = std::sync::Arc::new(CliProgressSink::with_writer(
        Box::new(buffer.clone()),
        false,
        ProgressPolicy {
            // Stage and heartbeat projection only: the #15351 non-TTY
            // quiet window is pinned in `cli::progress` tests.
            non_tty_hold: Duration::ZERO,
            ..ProgressPolicy::STANDARD
        },
    ));
    let (done_tx, done_rx) = mpsc::channel();
    let result = run_pilot_analysis_with_timeout(
        3_000,
        None,
        || {},
        move || {
            let result = app::repo_inventory_with_progress(
                Some(&*sink),
                || -> Result<analysis::ClassifiedSeamsReport, String> {
                    loop {
                        if crate::analysis::cancellation::checkpoint().is_err() {
                            return Err("analysis cancelled".to_string());
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                },
                Ok,
            );
            let _ignored = done_tx.send(());
            result
        },
    );

    assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
    // The bounded handoff joins the cancelled worker before returning,
    // so the run's terminal must already be projected; no waiting on
    // the worker is needed to observe it.
    let text = buffer.text();
    assert!(
        text.contains("ripr progress: cancelled [repo]"),
        "deadline must close the run as cancelled: {text}"
    );
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(()));
    let text = buffer.text();
    assert!(
        text.contains("ripr progress: loading_input [repo]"),
        "missing repo-scope loading_input: {text}"
    );
    assert!(
        text.contains("ripr progress: analyzing [repo]"),
        "missing repo-scope analyzing: {text}"
    );
    assert!(
        text.contains("still active after 2s"),
        "a stage held past first_heartbeat must heartbeat: {text}"
    );
    assert!(
        !text.contains("completed"),
        "a timed-out run must never project completed: {text}"
    );
    assert!(
        !text.contains("[diff]"),
        "pilot must project repo scope, not diff scope: {text}"
    );
}

#[test]
fn pilot_progress_stream_absent_when_quiet_or_sink_removed() {
    // #5019 removal experiment per #2608's closure rule: disabling the
    // producer-side progress stream (--quiet, or no sink at all) removes
    // every stage and heartbeat line while the timeout machinery still
    // behaves identically.
    assert!(
        pilot_progress_sink(true, false).is_none(),
        "--quiet must suppress the pilot progress sink"
    );
    assert!(pilot_progress_sink(false, false).is_some());

    let result = run_pilot_analysis_with_timeout(
        50,
        None,
        || {},
        || {
            app::repo_inventory_with_progress(
                None,
                || -> Result<analysis::ClassifiedSeamsReport, String> {
                    loop {
                        if crate::analysis::cancellation::checkpoint().is_err() {
                            return Err("analysis cancelled".to_string());
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                },
                Ok,
            )
        },
    );
    assert!(
        matches!(result, Ok(PilotAnalysisResult::TimedOut)),
        "removing the sink must not change the timeout behavior"
    );
}

#[cfg(unix)]
#[test]
fn unwritable_out_dir_names_out_not_out_dir() -> Result<(), String> {
    use crate::testing::unwritable_output::OutputDirFixture;

    let env = OutputDirFixture::unwritable("pilot-ro", "pilot")?;
    std::fs::write(env.root.join("Cargo.toml"), "[package]\nname = \"x\"\n")
        .map_err(|error| error.to_string())?;
    if crate::testing::access_denial::skip_unless_denied(
        "unwritable_out_dir_names_out_not_out_dir",
        env.denies_creation()?,
    ) {
        return Ok(());
    }
    let root = OutputDirFixture::path_arg(&env.root)?;
    let out = OutputDirFixture::path_arg(&env.target)?;
    let error = match pilot(&args(&["--root", root, "--out", out])) {
        Err(error) => error,
        Ok(()) => return Err("unwritable --out must fail before analysis".to_string()),
    };
    assert!(error.contains(&format!("create {out} failed:")), "{error}");
    assert!(
        error.contains("write elsewhere with --out PATH"),
        "pilot must name --out PATH, got {error}"
    );
    assert!(
        !error.contains("--out-dir"),
        "pilot must not name first-pr's flag, got {error}"
    );
    Ok(())
}

#[test]
fn remove_unwritten_timeout_packet_siblings_is_a_no_op_when_absent() -> Result<(), String> {
    let dir = TempPacketDir::new("absent")?;
    let artifacts = packet_dir_artifacts(&dir);
    remove_unwritten_timeout_packet_siblings(&artifacts)?;
    for path in artifacts.unwritten_timeout_siblings() {
        assert!(
            !path.exists(),
            "absent sibling must stay absent: {}",
            path.display()
        );
    }
    Ok(())
}

#[test]
fn remove_unwritten_timeout_packet_siblings_deletes_prior_run_files() -> Result<(), String> {
    let dir = TempPacketDir::new("stale")?;
    let artifacts = packet_dir_artifacts(&dir);
    for path in artifacts.unwritten_timeout_siblings() {
        std::fs::write(path, "PREVIOUS_COMPLETE_RUN")
            .map_err(|err| format!("write {}: {err}", path.display()))?;
    }
    std::fs::write(dir.join("unrelated.txt"), "keep-me")
        .map_err(|err| format!("write unrelated: {err}"))?;
    std::fs::write(&artifacts.pilot_summary_json, "PREVIOUS_SUMMARY")
        .map_err(|err| format!("write prior summary: {err}"))?;

    remove_unwritten_timeout_packet_siblings(&artifacts)?;

    for path in artifacts.unwritten_timeout_siblings() {
        assert!(
            !path.exists(),
            "timeout must drop leftover sibling {}",
            path.display()
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("unrelated.txt"))
            .map_err(|err| format!("read unrelated: {err}"))?,
        "keep-me",
        "unrelated files in the packet directory must stay"
    );
    assert_eq!(
        std::fs::read_to_string(&artifacts.pilot_summary_json)
            .map_err(|err| format!("read prior summary: {err}"))?,
        "PREVIOUS_SUMMARY",
        "summaries are rewritten by the timeout path, not this helper"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn remove_unwritten_timeout_packet_siblings_unlinks_a_symlink_and_keeps_its_target()
-> Result<(), String> {
    let dir = TempPacketDir::new("symlink")?;
    let artifacts = packet_dir_artifacts(&dir);
    let target = dir.join("previous-run-repo-exposure.json");
    std::fs::write(&target, "PREVIOUS_COMPLETE_RUN")
        .map_err(|err| format!("write symlink target: {err}"))?;
    std::os::unix::fs::symlink(&target, &artifacts.repo_exposure_json)
        .map_err(|err| format!("symlink: {err}"))?;

    remove_unwritten_timeout_packet_siblings(&artifacts)?;

    assert!(
        artifacts.repo_exposure_json.symlink_metadata().is_err(),
        "the packet-dir name must not still present the prior run"
    );
    assert_eq!(
        std::fs::read_to_string(&target).map_err(|err| format!("read target: {err}"))?,
        "PREVIOUS_COMPLETE_RUN",
        "unlinking the packet-dir name must not delete the symlink target"
    );
    Ok(())
}

#[test]
fn remove_unwritten_timeout_packet_siblings_refuses_a_directory() -> Result<(), String> {
    let dir = TempPacketDir::new("dir-sibling")?;
    let artifacts = packet_dir_artifacts(&dir);
    std::fs::create_dir(&artifacts.repo_exposure_json)
        .map_err(|err| format!("create directory sibling: {err}"))?;
    std::fs::write(artifacts.repo_exposure_json.join("nested.json"), "stale")
        .map_err(|err| format!("write nested: {err}"))?;

    let error = match remove_unwritten_timeout_packet_siblings(&artifacts) {
        Err(error) => error,
        Ok(()) => {
            return Err("a directory sibling must fail closed, not be left or walked".to_string());
        }
    };
    assert!(
        error.contains("is a directory"),
        "directory sibling must name the refusal, got: {error}"
    );
    assert!(
        artifacts.repo_exposure_json.is_dir(),
        "fail-closed must leave the unexpected directory in place"
    );
    Ok(())
}

#[test]
fn timed_out_pilot_removes_prior_run_packet_siblings() -> Result<(), String> {
    // Drive the timeout packet publisher directly. Racing a real 1 ms
    // `--timeout-ms` deadline against cold process startup let a tiny
    // fixture's analysis finish inside the window on a fast host, so
    // `pilot` took the complete branch and rewrote the packet before the
    // timeout assertions could bind (#7937 residual). Which branch a
    // real deadline race takes is host timing, not code behavior; the
    // deadline machinery that selects the timeout branch is covered
    // deterministically by the `run_pilot_analysis_with_timeout` tests
    // above.
    let dir = TempPacketDir::new("timeout-stale")?;
    let artifacts = packet_dir_artifacts(&dir);
    let stale = "PREVIOUS_COMPLETE_RUN";
    for path in [
        &artifacts.repo_exposure_json,
        &artifacts.repo_exposure_md,
        &artifacts.agent_seam_packets_json,
        &artifacts.pilot_summary_json,
        &artifacts.pilot_summary_md,
    ] {
        std::fs::write(path, stale)
            .map_err(|err| format!("write stale {}: {err}", path.display()))?;
    }
    std::fs::write(pilot_timings_path(&artifacts), stale)
        .map_err(|err| format!("write stale timings sidecar: {err}"))?;
    std::fs::write(dir.join("unrelated.txt"), "keep-me")
        .map_err(|err| format!("write unrelated: {err}"))?;
    let root = dir.join("repo");
    std::fs::create_dir(&root).map_err(|err| format!("create fixture root: {err}"))?;

    publish_timeout_packet(
        &artifacts,
        PilotStdoutFormat::Human,
        output::pilot::PilotSummaryContext {
            root: &root,
            config: None,
            mode: &Mode::Draft,
            config_path: None,
            max_seams: 5,
            timeout_ms: 1,
            timeout_extension_ms: 0,
            artifacts: &artifacts,
            python_first_use: None,
            language_routes: None,
            current_change: None,
            seam_limit: None,
            repo_exposure_byte_bound: None,
            inventory_evidence_limitations: &[],
            requested_base: None,
        },
    )?;

    assert!(
        !pilot_timings_path(&artifacts).exists(),
        "a timeout run must not leave the previous run's timings sidecar"
    );
    let summary = std::fs::read_to_string(&artifacts.pilot_summary_json)
        .map_err(|err| format!("read timeout summary: {err}"))?;
    assert!(
        summary.contains(r#""status": "partial""#) && summary.contains(r#""reason": "timeout""#),
        "production timeout path must run; got:\n{summary}"
    );
    assert!(
        !summary.contains(stale),
        "the partial summary must not carry the previous run's bytes:\n{summary}"
    );
    let summary_md = std::fs::read_to_string(&artifacts.pilot_summary_md)
        .map_err(|err| format!("read timeout summary md: {err}"))?;
    assert!(
        summary_md.contains("- Status: `partial`"),
        "the timeout path must rewrite the markdown summary; got:\n{summary_md}"
    );
    assert!(
        !summary_md.contains(stale),
        "the markdown summary must not carry the previous run's bytes:\n{summary_md}"
    );
    for name in [
        "repo-exposure.json",
        "repo-exposure.md",
        "agent-seam-packets.json",
    ] {
        let path = dir.join(name);
        assert!(
            !path.exists(),
            "timed-out pilot must not leave leftover {name} from the previous run"
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("unrelated.txt"))
            .map_err(|err| format!("read unrelated: {err}"))?,
        "keep-me"
    );
    Ok(())
}

fn packet_dir_artifacts(dir: &Path) -> output::pilot::PilotArtifacts {
    output::pilot::PilotArtifacts {
        repo_exposure_json: dir.join("repo-exposure.json"),
        repo_exposure_md: dir.join("repo-exposure.md"),
        agent_seam_packets_json: dir.join("agent-seam-packets.json"),
        pilot_summary_json: dir.join("pilot-summary.json"),
        pilot_summary_md: dir.join("pilot-summary.md"),
    }
}

struct TempPacketDir(PathBuf);

impl TempPacketDir {
    fn new(label: &str) -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| format!("clock: {err}"))?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ripr-pilot-timeout-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl std::ops::Deref for TempPacketDir {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempPacketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn occupying_file_out_dir_does_not_name_the_relocate_flag() -> Result<(), String> {
    use crate::testing::unwritable_output::OutputDirFixture;

    let env = OutputDirFixture::occupying_file("pilot-file", "pilot")?;
    std::fs::write(env.root.join("Cargo.toml"), "[package]\nname = \"x\"\n")
        .map_err(|error| error.to_string())?;
    let root = OutputDirFixture::path_arg(&env.root)?;
    let out = OutputDirFixture::path_arg(&env.target)?;
    let error = match pilot(&args(&["--root", root, "--out", out])) {
        Err(error) => error,
        Ok(()) => return Err("file occupying --out must fail".to_string()),
    };
    // The product renders the path through `human_path` (forward slashes
    // and no verbatim prefix on Windows).
    let shown = crate::output::path::human_path(&env.target);
    assert!(
        error.contains(&format!(
            "--out {shown} is an existing file, but --out names the directory"
        )),
        "a file occupying the output directory names the flag and the fix: {error}"
    );
    assert!(!error.contains("os error"), "{error}");
    assert!(
        !error.contains("write elsewhere"),
        "a file occupying --out is not a not-writable tree: {error}"
    );
    Ok(())
}

#[test]
fn change_classification_past_the_limit_runs_only_when_it_can_matter() {
    let change = output::pilot::PilotCurrentChange::from_diff_text(
        Path::new("."),
        None,
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n",
    );
    let config = RiprConfig::default();
    let root = Path::new("/nonexistent/ripr-pilot-root");
    // No limit fired: the inventory already holds every seam.
    assert!(classify_change_past_seam_limit(root, &config, &change, false, 1_000, false).is_none());
    // No Rust file in the change: nothing to classify.
    let docs = output::pilot::PilotCurrentChange::from_diff_text(
        Path::new("."),
        None,
        "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n",
    );
    assert!(classify_change_past_seam_limit(root, &config, &docs, true, 1_000, false).is_none());
    // The inventory spent the deadline: an error, so the caveat stays.
    assert_eq!(
        classify_change_past_seam_limit(root, &config, &change, true, 0, false)
            .map(|result| result.map(|report| report.classified.len())),
        Some(Err("the inventory used pilot's whole deadline".to_string()))
    );
}

#[test]
fn pilot_cli_gap_normalize_parent_components_resolves_or_refuses() {
    // Accepted: lexical `.`/`..` resolution inside the root.
    assert_eq!(
        normalize_parent_components(Path::new("target/./ripr/pilot")),
        Some(PathBuf::from("target/ripr/pilot"))
    );
    assert_eq!(
        normalize_parent_components(Path::new("target/ripr/../reports")),
        Some(PathBuf::from("target/reports"))
    );
    assert_eq!(
        normalize_parent_components(Path::new("a/..")),
        Some(PathBuf::new())
    );
    // Refused: a `..` that climbs above the root cannot be anchored.
    assert_eq!(normalize_parent_components(Path::new("../outside")), None);
    assert_eq!(normalize_parent_components(Path::new("a/../../b")), None);
}

#[test]
fn pilot_cli_gap_unavailable_reason_maps_typed_causes() {
    let fallback = "fallback reason";
    let missing = CoreError::message(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE);
    assert_eq!(
        current_change_unavailable_reason(&missing, fallback),
        "git is not on PATH"
    );
    let timeout = CoreError::git_invocation_timeout("git diff", 10, true);
    assert_eq!(
        current_change_unavailable_reason(&timeout, fallback),
        "git timed out"
    );
    let not_repo = CoreError::message("/tmp/x is not inside a Git work tree");
    assert_eq!(
        current_change_unavailable_reason(&not_repo, fallback),
        "not a Git work tree"
    );
    // Anything else yields the caller's fixed fallback, never the raw
    // message (paths and git stderr belong to `ripr check`).
    let other = CoreError::message("fatal: bad object /secret/path");
    assert_eq!(
        current_change_unavailable_reason(&other, fallback),
        fallback
    );
}

#[test]
fn pilot_cli_gap_value_flags_reject_non_numeric_and_unknown_mode() {
    assert_eq!(
        parse_pilot_options(&args(&["--max-seams", "many"])),
        Err("--max-seams requires a positive integer; pass a whole number of 1 or more, got \"many\"".to_string())
    );
    assert_eq!(
        parse_pilot_options(&args(&["--max-seams", "-3"])),
        Err(
            "--max-seams requires a positive integer; pass a whole number of 1 or more, got \"-3\""
                .to_string()
        )
    );
    assert_eq!(
        parse_pilot_options(&args(&["--timeout-ms", "soon"])),
        Err("--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"soon\"".to_string())
    );
    let error = match parse_pilot_options(&args(&["--mode", "bogus"])) {
        Ok(_) => String::new(),
        Err(error) => error,
    };
    assert!(
        error.contains("bogus"),
        "unknown --mode must be refused and echo the value: {error:?}"
    );
}

#[test]
fn pilot_cli_gap_repeated_root_conflicts_but_identical_repeat_is_accepted() -> Result<(), String> {
    assert_eq!(
        parse_pilot_options(&args(&["--root", "a", "--root", "b"])),
        Err("pilot takes --root once (got 'a' and 'b')".to_string())
    );
    let same = parse_pilot_options(&args(&["--root", "a", "--root", "a"]))?;
    assert_eq!(same.root, Path::new("a"));
    assert!(same.root_explicit);
    Ok(())
}

#[test]
fn pilot_cli_gap_flag_edges_quiet_mode_and_defaults() -> Result<(), String> {
    // `--quiet` is a bare switch: it must not consume the next token.
    let quiet_then_root = parse_pilot_options(&args(&["--quiet", "--root", "r"]))?;
    assert!(quiet_then_root.quiet);
    assert_eq!(quiet_then_root.root, Path::new("r"));
    // Defaults: nothing typed means nothing explicit.
    let defaults = parse_pilot_options(&args(&[]))?;
    assert!(!defaults.quiet);
    assert!(!defaults.root_explicit);
    assert!(!defaults.out_explicit);
    assert!(!defaults.explicit.mode);
    assert_eq!(defaults.max_seams, 5);
    assert_eq!(defaults.timeout_ms, DEFAULT_PILOT_TIMEOUT_MS);
    assert!(!defaults.timeout_explicit);
    // A typed `--mode` marks the mode explicit so config cannot override it.
    let moded = parse_pilot_options(&args(&["--mode", "ready"]))?;
    assert_eq!(moded.mode, Mode::Ready);
    assert!(moded.explicit.mode);
    // A later occurrence of a value flag wins.
    let last = parse_pilot_options(&args(&["--max-seams", "2", "--max-seams", "9"]))?;
    assert_eq!(last.max_seams, 9);
    // `--out` is explicit even when it names the default location.
    let out = parse_pilot_options(&args(&["--root", "r", "--out", "target/ripr/pilot"]))?;
    assert!(out.out_explicit);
    assert_eq!(out.out_dir, Path::new("target/ripr/pilot"));
    Ok(())
}

#[test]
fn pilot_cli_gap_timings_path_sits_beside_the_summary() {
    let artifacts = packet_dir_artifacts(Path::new("some/packet"));
    assert_eq!(
        pilot_timings_path(&artifacts),
        artifacts
            .pilot_summary_json
            .parent()
            .map(|dir| dir.join("pilot-timings.json"))
            .unwrap_or_default()
    );
    assert!(pilot_timings_path(&artifacts).ends_with("pilot-timings.json"));
}

#[test]
fn write_canonical_snapshot_is_unbounded_under_low_pilot_budget_env() -> Result<(), String> {
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/boundary_gap/input");
    let root = std::env::temp_dir().join(format!(
        "ripr-canonical-snapshot-{}-{}",
        std::process::id(),
        "budget"
    ));
    let io = |err: std::io::Error| err.to_string();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(io)?;
    std::fs::create_dir_all(root.join("tests")).map_err(io)?;
    for relative in ["Cargo.toml", "src/lib.rs", "tests/pricing.rs"] {
        std::fs::copy(fixture.join(relative), root.join(relative)).map_err(io)?;
    }
    // Rust 2024: `set_var` is `unsafe` when other threads may read the environment.
    unsafe {
        std::env::set_var("RIPR_PILOT_SEAM_BUDGET", "1");
        std::env::set_var("RIPR_REPO_EXPOSURE_SEAM_LIMIT", "0");
    }
    let out = root.join("snap-out");
    let snapshot_result = super::write_canonical_snapshot(&root, &out);
    unsafe {
        std::env::remove_var("RIPR_PILOT_SEAM_BUDGET");
        std::env::remove_var("RIPR_REPO_EXPOSURE_SEAM_LIMIT");
    }
    snapshot_result?;
    let text = std::fs::read_to_string(out.join("repo-exposure.json")).map_err(io)?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    let seams = value
        .get("seams")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    if seams <= 1 {
        return Err(format!(
            "canonical snapshot should bypass the pilot seam budget, got {seams} seam(s) in {text}"
        ));
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
