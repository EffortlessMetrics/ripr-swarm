#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn pytest_probe_command_imports_pytest_with_safe_path_in_private_dir() -> std::io::Result<()> {
    let dir = create_private_probe_dir()?;
    let other = create_private_probe_dir()?;
    assert_ne!(dir, other, "probe dirs must be unpredictable and distinct");
    let command = doctor_pytest_probe_command(&dir);
    let args: Vec<_> = command.get_args().collect();
    // Import-only: never `-m pytest`, which would read ancestor ini files
    // and conftest.py from the temp directory tree.
    assert_eq!(args.first().copied(), Some(OsStr::new("-c")));
    assert!(!args.iter().any(|arg| *arg == OsStr::new("-m")), "{args:?}");
    assert!(
        args.get(1)
            .and_then(|script| script.to_str())
            .is_some_and(|script| script.contains("import sys, pytest")),
        "{args:?}"
    );
    assert!(
        command
            .get_envs()
            .any(|(k, v)| k == "PYTHONSAFEPATH" && v == Some(OsStr::new("1")))
    );
    assert!(
        command
            .get_envs()
            .any(|(k, v)| k == "PYTHONPATH" && v.is_none()),
        "PYTHONPATH is removed so a checkout on it cannot supply pytest.py"
    );
    assert_eq!(command.get_current_dir(), Some(dir.as_path()));
    assert!(
        std::fs::read_dir(&dir)?.next().is_none(),
        "probe dir is empty"
    );
    // Exclusive create: an existing directory is refused, not reused.
    assert!(std::fs::DirBuilder::new().create(&dir).is_err());
    std::fs::remove_dir(&dir)?;
    std::fs::remove_dir(&other)?;
    Ok(())
}

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

fn below_minimum_rustc_output() -> Result<String, String> {
    let minimum =
        minimum_rustc_version().ok_or_else(|| "minimum rustc version should parse".to_string())?;
    let below = if minimum.patch > 0 {
        format!("{}.{}.{}", minimum.major, minimum.minor, minimum.patch - 1)
    } else if minimum.minor > 0 {
        format!("{}.{}.0", minimum.major, minimum.minor - 1)
    } else if minimum.major > 0 {
        format!("{}.99.0", minimum.major - 1)
    } else {
        return Err("cannot construct a version below 0.0.0".to_string());
    };
    Ok(format!("rustc {below} (abc 2024-01-01)"))
}

fn unique_test_dir(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-output-doctor-{label}-{}-{stamp}-{}",
        std::process::id(),
        TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Run `git` in `dir` and return its trimmed stdout.
fn git_in(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let output = crate::git::run_git_output_with_deadline(dir, args, Some(DOCTOR_TOOL_TIMEOUT))
        .map_err(|error| format!("git {args:?} in {}: {error}", dir.display()))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[test]
fn a_root_outside_a_git_work_tree_is_named_as_such() -> Result<(), String> {
    // A bare repository is not a work tree wherever the fixture lands.
    // `std::env::temp_dir()` resolves inside this checkout in some
    // environments, so a plain empty directory would be a work tree and
    // this test would prove nothing. The construction check below is what
    // catches that, and it is the reason the fixture is a bare repository.
    let mut failures = Vec::new();

    // Two fixtures, because git answers this question two different ways
    // and the reported case is the second. A bare repository prints
    // `false` and exits 0; a directory git cannot read as a repository
    // exits nonzero, which is the arm a plain directory outside any
    // checkout takes. A plain directory is not usable as a fixture here:
    // the temp root resolves inside this checkout in some environments,
    // where it would be a work tree.
    let bare = unique_test_dir("outside-work-tree-bare");
    std::fs::create_dir_all(&bare).map_err(|error| format!("create fixture: {error}"))?;
    git_in(&bare, &["init", "--bare", "."])?;

    let gitfile = unique_test_dir("outside-work-tree-gitfile");
    std::fs::create_dir_all(&gitfile).map_err(|error| format!("create fixture: {error}"))?;
    std::fs::write(gitfile.join(".git"), "not a gitfile\n")
        .map_err(|error| format!("write fixture gitfile: {error}"))?;

    // A spaced root pins the paste-safety of the pilot command in the
    // evidence: it must be shell-quoted, not a bare `root.display()`.
    // An unreadable gitfile, not a bare repository: since #15297 a bare
    // repository is named as bare, with its own work-tree repair.
    let spaced = unique_test_dir("outside work tree spaced");
    std::fs::create_dir_all(&spaced).map_err(|error| format!("create fixture: {error}"))?;
    std::fs::write(spaced.join(".git"), "not a gitfile\n")
        .map_err(|error| format!("write fixture gitfile: {error}"))?;

    // #15297: the bare repository is not a work tree either, but it is
    // a repository with no checked-out source, so its evidence names a
    // work tree and no whole-repository pilot (there is no source).
    let bare_report = evaluate_doctor_core_with_config(&bare, &[]).report;
    match bare_report
        .checks
        .iter()
        .find(|check| check.name == "git_repository")
    {
        Some(check) if check.status == DoctorStatus::Fail.into() => {
            let evidence = check.evidence.as_deref().unwrap_or_default();
            // #15297 review: an empty bare repository has nothing to check
            // out, so its route is a clone and a first commit.
            for expected in ["bare Git repository", "has no commits yet", "git clone"] {
                if !evidence.contains(expected) {
                    failures.push(format!("`{evidence}` does not say `{expected}`"));
                }
            }
            if evidence.contains("worktree add") {
                failures.push(format!(
                    "`{evidence}` offers a work tree from a repository with no commit"
                ));
            }
            if evidence.contains("ripr pilot") {
                failures.push(format!("`{evidence}` names pilot for a bare repository"));
            }
        }
        other => failures.push(format!(
            "{}: a bare repository reported {other:?}",
            bare.display()
        )),
    }
    if DoctorFirstCommand::resolve_for_report(&bare_report, || false)
        != DoctorFirstCommand::BareRepository
    {
        failures.push(format!(
            "{}: a bare repository does not resolve to the work-tree recovery",
            bare.display()
        ));
    }

    for fixture in [&gitfile, &spaced] {
        let inside = git_in(fixture, &["rev-parse", "--is-inside-work-tree"]).unwrap_or_default();
        if inside == "true" {
            failures.push(format!(
                "fixture {} is inside a work tree, so it proves nothing",
                fixture.display()
            ));
            continue;
        }
        let report = evaluate_doctor_core_with_config(fixture, &[]).report;
        match report
            .checks
            .iter()
            .find(|check| check.name == "git_repository")
        {
            None => failures.push(format!(
                "{}: no git_repository check was reported",
                fixture.display()
            )),
            Some(check) => {
                if check.status != DoctorStatus::Fail.into() {
                    failures.push(format!(
                        "{}: a root outside a work tree reported {:?}",
                        fixture.display(),
                        check.status
                    ));
                }
                let evidence = check.evidence.as_deref().unwrap_or_default();
                // The line has to carry the state, the consequence, and a
                // command that works where the user is standing. Advice
                // that cannot run there is what this check replaces.
                for expected in [
                    "not inside a Git work tree",
                    "cannot run here",
                    // Canonical whole-repo route (domain::next_action):
                    // pilot, not the repo-exposure check format.
                    "ripr pilot --root",
                ] {
                    if !evidence.contains(expected) {
                        failures.push(format!("`{evidence}` does not say `{expected}`"));
                    }
                }
                // The pilot root is shell-quoted so a spaced root
                // survives a paste into a shell.
                let quoted = format!(
                    "ripr pilot --root {}",
                    crate::agent::loop_commands::shell_arg(&human_path(fixture))
                );
                if !evidence.contains(&quoted) {
                    failures.push(format!("`{evidence}` does not say `{quoted}`"));
                }
            }
        }
    }

    // Positive control: this checkout is a work tree, so the same check
    // must pass here. Without it the test would also pass against a check
    // that always fails.
    let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    match evaluate_doctor_core_with_config(checkout, &[])
        .report
        .checks
        .iter()
        .find(|check| check.name == "git_repository")
    {
        Some(check) if check.status == DoctorStatus::Pass.into() => {}
        other => failures.push(format!(
            "this checkout should report a work tree, reported {other:?}"
        )),
    }

    let _ = std::fs::remove_dir_all(&bare);
    let _ = std::fs::remove_dir_all(&gitfile);
    let _ = std::fs::remove_dir_all(&spaced);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn shim_dirs() -> Vec<std::path::PathBuf> {
    vec![
        std::path::PathBuf::from("first-bin"),
        std::path::PathBuf::from("npm-global"),
    ]
}

#[test]
fn windows_shim_resolves_cmd_when_no_exe_exists() {
    let dirs = shim_dirs();
    let shim = dirs[1].join("pnpm.cmd");
    let resolved = resolve_windows_batch_shim("pnpm", &dirs, Some(".COM;.EXE;.BAT;.CMD"), &|p| {
        p == shim.as_path()
    });
    assert_eq!(resolved, Some(shim.clone()));
    // PATHEXT absent falls back to the Windows default list.
    assert_eq!(
        resolve_windows_batch_shim("pnpm", &dirs, None, &|p| p == shim.as_path()),
        Some(shim)
    );
}

#[test]
fn windows_shim_defers_to_exe_anywhere_on_path() {
    let dirs = shim_dirs();
    let cmd = dirs[0].join("yarn.cmd");
    let exe = dirs[1].join("yarn.exe");
    let resolved = resolve_windows_batch_shim("yarn", &dirs, Some(".EXE;.CMD"), &|p| {
        p == cmd.as_path() || p == exe.as_path()
    });
    assert_eq!(resolved, None);
}

#[test]
fn windows_shim_absent_stays_unresolved() {
    let dirs = shim_dirs();
    assert_eq!(
        resolve_windows_batch_shim("pnpm", &dirs, Some(".EXE;.CMD"), &|_| false),
        None
    );
    // A non-batch PATHEXT match is not run as a shim.
    let js = dirs[0].join("pnpm.js");
    assert_eq!(
        resolve_windows_batch_shim("pnpm", &dirs, Some(".JS;.EXE"), &|p| p == js.as_path()),
        None
    );
    // Names that already carry a path or extension use native lookup.
    assert_eq!(
        resolve_windows_batch_shim(r"npm-global\pnpm", &dirs, None, &|_| true),
        None
    );
}

#[test]
fn windows_shim_honours_pathext_order_within_a_directory() {
    let dirs = shim_dirs();
    let bat = dirs[0].join("yarn.bat");
    let cmd = dirs[0].join("yarn.cmd");
    let exists = |p: &Path| p == bat.as_path() || p == cmd.as_path();
    assert_eq!(
        resolve_windows_batch_shim("yarn", &dirs, Some(".EXE;.CMD;.BAT"), &exists),
        Some(cmd.clone())
    );
    assert_eq!(
        resolve_windows_batch_shim("yarn", &dirs, Some(".EXE;.BAT;.CMD"), &exists),
        Some(bat)
    );
}

#[test]
fn empty_report_is_pass() {
    let report = DoctorReport::new("/workspace");
    assert_eq!(report.status, DoctorStatus::Pass);
    assert!(report.checks.is_empty());
}

#[test]
fn elapsed_times_are_additive_and_slowest_spans_checks_and_probes() -> Result<(), String> {
    // #8540: un-timed values serialize as absent, never as zero.
    let mut report = DoctorReport::new("/workspace");
    report.add_check(
        "tool_cargo",
        DoctorStatus::Pass,
        Some("cargo 1.0".to_string()),
    );
    let json = report.render_json()?;
    assert!(!json.contains("elapsed_ms"), "{json}");
    assert_eq!(report.slowest_measured(), None);

    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(300));
    report.add_runtime_probe("rust", "cargo", DoctorStatus::Pass, "ok", true, "hint");
    report.elapsed_ms = Some(900);
    let json = report.render_json()?;
    assert!(json.contains("\"elapsed_ms\": 900"), "{json}");
    assert!(json.contains("\"elapsed_ms\": 300"), "{json}");
    assert_eq!(
        report.slowest_measured(),
        Some(("tool_cargo".to_string(), 300))
    );
    report
        .runtime_probes
        .last_mut()
        .ok_or("probe must exist")?
        .elapsed_ms = Some(450);
    assert_eq!(
        report.slowest_measured(),
        Some(("cargo".to_string(), 450)),
        "probes compete with checks for slowest"
    );
    // A skipped check keeps no measurement even when marked.
    report.add_skipped_check("tool_rustc", "not in scope".to_string());
    report.mark_check_elapsed("tool_rustc", std::time::Duration::from_millis(50));
    let skipped = report
        .checks
        .iter()
        .find(|check| check.name == "tool_rustc")
        .ok_or("skipped check must exist")?;
    assert_eq!(skipped.elapsed_ms, None);
    Ok(())
}

#[test]
fn segments_serialize_when_present_and_are_absent_when_empty() -> Result<(), String> {
    // #8540 follow-up: injected durations only. An empty segment list
    // serializes as absent, never as an empty array.
    let mut report = DoctorReport::new("/workspace");
    let json = report.render_json()?;
    assert!(!json.contains("\"segments\""), "{json}");

    report.apply_environment(DoctorEnvironmentFacts {
        detected_languages: Vec::new(),
        unanalyzed_source_languages: Vec::new(),
        preview_language_gaps: Vec::new(),
        config_defaults: None,
        cache: DoctorCacheStatus {
            cache_dir: "target/ripr/cache".to_string(),
            relocated_by_env: false,
            size_bytes: 0,
            size_partial: false,
            size_display: "0 B".to_string(),
            artifact_ignore: DoctorArtifactIgnore::NoArtifacts,
            artifact_tracking: DoctorArtifactTracking::Untracked,
        },
        test_surfaces: Vec::new(),
        perl_preview: None,
        segments: vec![
            DoctorSegmentTiming {
                name: "language_detection".to_string(),
                elapsed_ms: 120,
            },
            DoctorSegmentTiming {
                name: "unanalyzed_source_scan".to_string(),
                elapsed_ms: 2_500,
            },
        ],
    });
    let json = report.render_json()?;
    assert!(json.contains("\"segments\""), "{json}");
    assert!(json.contains("\"name\": \"language_detection\""), "{json}");
    assert!(json.contains("\"elapsed_ms\": 120"), "{json}");
    assert!(
        json.contains("\"name\": \"unanalyzed_source_scan\""),
        "{json}"
    );
    assert!(json.contains("\"elapsed_ms\": 2500"), "{json}");
    // Segments compete for slowest alongside checks and probes.
    report.add_check(
        "tool_cargo",
        DoctorStatus::Pass,
        Some("cargo 1.0".to_string()),
    );
    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(300));
    assert_eq!(
        report.slowest_measured(),
        Some(("unanalyzed_source_scan".to_string(), 2_500))
    );
    Ok(())
}

#[test]
fn stable_json_omits_volatile_timings_at_every_level() -> Result<(), String> {
    // #9807: the default `ripr doctor --json` document must not carry a
    // field whose value changes on every run, or diff/snapshot consumers
    // see a full-field diff from a run that changed nothing.
    let mut report = DoctorReport::new("/workspace");
    report.add_check(
        "tool_cargo",
        DoctorStatus::Pass,
        Some("cargo 1.0".to_string()),
    );
    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(300));
    report.add_runtime_probe("rust", "cargo", DoctorStatus::Pass, "ok", true, "hint");
    report
        .runtime_probes
        .last_mut()
        .ok_or("probe must exist")?
        .elapsed_ms = Some(450);
    report.elapsed_ms = Some(900);
    report.segments = vec![DoctorSegmentTiming {
        name: "language_detection".to_string(),
        elapsed_ms: 120,
    }];

    let full = report.render_json()?;
    assert!(full.contains("\"elapsed_ms\": 900"), "{full}");
    assert!(full.contains("\"elapsed_ms\": 300"), "{full}");
    assert!(full.contains("\"elapsed_ms\": 450"), "{full}");
    assert!(full.contains("\"segments\""), "{full}");

    let stable = report.render_json_stable()?;
    assert!(!stable.contains("elapsed_ms"), "{stable}");
    assert!(!stable.contains("\"segments\""), "{stable}");
    // The volatile strip must not touch the semantic fields.
    assert!(stable.contains("\"status\": \"pass\""), "{stable}");
    assert!(stable.contains("tool_cargo"), "{stable}");
    // And it must be a projection, not a mutation: the human screen still
    // reads the measured timings from the original report.
    assert_eq!(report.elapsed_ms, Some(900));
    assert_eq!(report.slowest_measured(), Some(("cargo".to_string(), 450)));

    // An already un-timed report renders byte-identically through both
    // projections, so the stable path adds no shape of its own.
    let mut bare = DoctorReport::new("/workspace");
    bare.add_check("root_directory", DoctorStatus::Pass, None);
    assert_eq!(bare.render_json()?, bare.render_json_stable()?);
    Ok(())
}

#[test]
fn failed_check_flips_overall_status() {
    let mut report = DoctorReport::new("/workspace");
    report.add_check(
        "root_directory",
        DoctorStatus::Pass,
        Some("root exists".to_string()),
    );
    assert_eq!(report.status, DoctorStatus::Pass);
    report.add_check(
        "cargo_toml",
        DoctorStatus::Fail,
        Some("no Cargo.toml".to_string()),
    );
    assert_eq!(report.status, DoctorStatus::Fail);
}

/// A toolchain below ripr's own `rust-version` is disclosed as advisory
/// by the analysis profile, but fails the source-build capability:
/// that minimum is what building or installing ripr from source takes,
/// while the already-running binary's built-in static analysis does not
/// directly run `rustc`. The malformed-output and parser controls below
/// ensure that this advisory cannot hide an unknown version.
#[test]
fn rustc_below_build_minimum_is_disclosed_and_supported_versions_pass() -> Result<(), String> {
    let minimum = minimum_rustc_version()
        .ok_or_else(|| "minimum rustc version should parse for the disclosure test".to_string())?
        .to_string();
    let below = below_minimum_rustc_output()?;
    let cases = [
        (
            below.clone(),
            DoctorStatus::Fail,
            "below ripr's build minimum",
        ),
        (
            format!("rustc {minimum} (abc 2026-04-14)"),
            DoctorStatus::Pass,
            "",
        ),
        (
            format!("rustc {minimum}-nightly (abc 2026-05-01)"),
            DoctorStatus::Pass,
            "",
        ),
        (
            format!("rustc {minimum}+build.1 (abc 2026-05-01)"),
            DoctorStatus::Pass,
            "",
        ),
    ];
    for (evidence, expected_status, expected_fragment) in cases {
        let result = doctor_tool_check_success("rustc", evidence.as_bytes());
        if result.status != expected_status {
            return Err(format!(
                "unexpected status for {evidence:?}: {:?}",
                result.status
            ));
        }
        if !result.evidence.contains(expected_fragment) {
            return Err(format!(
                "missing expected evidence for {evidence:?}: {:?}",
                result.evidence
            ));
        }
    }

    // Discriminator 1: the below-minimum case must keep the actual and
    // minimum versions, the build/install and built-in-analysis scopes,
    // external-producer limitation, and an action, or the note is not
    // usable.
    let old_toolchain = doctor_tool_check_success("rustc", below.as_bytes());
    for expected in [
        "below ripr's build minimum",
        &minimum,
        "building or installing ripr from source",
        "built-in static analysis does not directly run rustc",
        "configured external producers have their own prerequisites",
        "rustup update stable",
    ] {
        if !old_toolchain.evidence.contains(expected) {
            return Err(format!(
                "the disclosure must contain {expected:?}: {:?}",
                old_toolchain.evidence
            ));
        }
    }
    if !old_toolchain.evidence.contains("rustc ") {
        return Err(format!(
            "the disclosure must name the actual rustc version: {:?}",
            old_toolchain.evidence
        ));
    }

    // Discriminator 2: a current toolchain must not carry the note, so
    // the disclosure cannot be unconditional text.
    let current = format!("rustc {minimum} (abc 2026-04-14)");
    let current = doctor_tool_check_success("rustc", current.as_bytes());
    if current.evidence.contains("below ripr's build minimum") {
        return Err(format!(
            "a supported toolchain must not be disclosed as below the minimum: {:?}",
            current.evidence
        ));
    }
    Ok(())
}

#[test]
fn rustc_version_check_fails_closed_for_malformed_output() -> Result<(), String> {
    for output in [
        "rustc unavailable",
        "rustc 1.80.0-",
        "rustc 1.80.0+",
        "rustc 1.80.0-+",
        "rustc 1.80.0-+build",
        "rustc 1.80.0--",
        "rustc 1.80.0+build+extra",
        "rustc 1.80.0-nightly..1",
        "rustc 1.80.0+build..1",
        "rustc 1.80.0-nightly+build.",
    ] {
        let result = doctor_tool_check_success("rustc", output.as_bytes());
        if result.status != DoctorStatus::Fail {
            return Err(format!(
                "malformed rustc output unexpectedly passed for {output:?}: {result:?}"
            ));
        }
        if !result.evidence.contains("could not be parsed") {
            return Err(format!(
                "unexpected malformed-output evidence for {output:?}: {:?}",
                result.evidence
            ));
        }
    }
    Ok(())
}

#[test]
fn analysis_advisory_states_the_rustc_analysis_scope_once() -> Result<(), String> {
    let below = below_minimum_rustc_output()?;
    let rustc = doctor_tool_check_success("rustc", below.as_bytes());
    let advisory = analysis_advisory_toolchain_evidence("rustc", &rustc.evidence);
    if advisory.matches("run rustc").count() != 1 {
        return Err(format!(
            "the rustc analysis scope must appear once: {advisory:?}"
        ));
    }
    let missing = analysis_advisory_toolchain_evidence("rustc", "rustc not found on PATH");
    if !missing.contains("the installed binary's static analysis does not run rustc") {
        return Err(format!(
            "a missing rustc still needs the analysis scope: {missing:?}"
        ));
    }
    let spawn_missing = doctor_spawn_failure("rustc", std::io::ErrorKind::NotFound);
    let from_spawn = analysis_advisory_toolchain_evidence("rustc", &spawn_missing.evidence);
    let expected_missing = analysis_advisory_toolchain_evidence("rustc", "rustc not available");
    if from_spawn != expected_missing {
        return Err(format!(
            "analysis wrapping of spawn-missing rustc must keep the analysis advisory, not the source-build install route: {from_spawn:?}"
        ));
    }
    if from_spawn.contains("https://rustup.rs") {
        return Err(format!(
            "analysis advisory must not carry the source-build install URL: {from_spawn:?}"
        ));
    }
    Ok(())
}

#[test]
fn below_minimum_rustc_advises_through_public_doctor_projection() -> Result<(), String> {
    let below = below_minimum_rustc_output()?;
    let rustc = doctor_tool_check_success("rustc", below.as_bytes());
    let mut report = DoctorReport::new("/workspace");
    report.add_advisory_check("tool_rustc", rustc.evidence.clone());

    if report.status != DoctorStatus::Pass {
        return Err(format!("below-minimum advisory must pass: {report:?}"));
    }
    if let Err(error) = doctor_report_result(&report) {
        return Err(format!("doctor result must pass: {error}"));
    }
    let text = report.render_text();
    for expected in [
        "doctor checks passed",
        &below,
        "below ripr's build minimum",
        "building or installing ripr from source",
        "built-in static analysis does not directly run rustc",
        "configured external producers have their own prerequisites",
        "rustup update stable",
    ] {
        if !text.contains(expected) {
            return Err(format!("rendered text is missing {expected:?}: {text}"));
        }
    }
    let json = report.render_json()?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("invalid JSON: {error}"))?;
    if parsed["status"] != "pass" || parsed["checks"][0]["name"] != "tool_rustc" {
        return Err(format!(
            "unexpected doctor JSON status projection: {parsed}"
        ));
    }
    if parsed["checks"][0]["status"] != "advisory" {
        return Err(format!("rustc check must render as advisory: {parsed}"));
    }
    let evidence = parsed["checks"][0]["evidence"]
        .as_str()
        .ok_or_else(|| format!("rustc evidence must be rendered: {parsed}"))?;
    for expected in [
        &below,
        "building or installing ripr from source",
        "built-in static analysis does not directly run rustc",
        "configured external producers have their own prerequisites",
        "rustup update stable",
    ] {
        if !evidence.contains(expected) {
            return Err(format!(
                "rendered JSON evidence is missing {expected:?}: {parsed}"
            ));
        }
    }
    Ok(())
}

#[test]
fn rustc_version_parser_covers_invalid_prefix_and_components() {
    for output in [
        "",
        "cargo 1.95.0",
        "rustc",
        "rustc ",
        "rustc x.95.0",
        "rustc 1.x.0",
        "rustc 1.95",
        "rustc 1.95.x",
        "rustc 1.95.-nightly",
        "rustc 1.95.0-",
        "rustc 1.95.0+",
        "rustc 1.95.0-+",
        "rustc 1.95.0-+build",
        "rustc 1.95.0--",
        "rustc 1.95.0+build+extra",
        "rustc 1.95.0-nightly..1",
        "rustc 1.95.0+build..1",
        "rustc 1.95.0-nightly+build.",
    ] {
        assert!(
            parse_rustc_version(output).is_none(),
            "malformed rustc output unexpectedly parsed: {output:?}"
        );
    }
    for output in [
        "rustc 1.95.0-nightly",
        "rustc 1.95.0-beta.1",
        "rustc 1.95.0+build.1",
        "rustc 1.95.0-nightly+build.01",
    ] {
        assert!(
            parse_rustc_version(output).is_some(),
            "valid rustc suffix unexpectedly rejected: {output:?}"
        );
    }
    assert_eq!(
        doctor_tool_check_success("cargo", b"cargo 1.95.0").status,
        DoctorStatus::Pass
    );
}

#[test]
fn rustc_doctor_probes_apply_the_version_gate() {
    let (status, evidence) = doctor_tool_check("rustc");
    assert_eq!(status, DoctorStatus::Pass, "{evidence}");
    assert!(evidence.starts_with("rustc "), "{evidence}");

    let (isolated_status, isolated_evidence) = doctor_tool_check_isolated("rustc");
    assert_eq!(isolated_status, DoctorStatus::Pass, "{isolated_evidence}");
    assert!(
        isolated_evidence.starts_with("rustc "),
        "{isolated_evidence}"
    );
}

#[test]
fn rustc_doctor_probe_from_selected_root_applies_the_version_gate() {
    let (status, evidence) =
        doctor_tool_check_for_root("rustc", &std::env::temp_dir(), DoctorProfile::Analysis);
    assert_eq!(status, DoctorStatus::Pass, "{evidence}");
    assert!(evidence.starts_with("rustc "), "{evidence}");
}

#[cfg(unix)]
fn probe_source_build_compiler(
    root: &Path,
    path: &Path,
    rustc: Option<&OsStr>,
    cargo_build_rustc: Option<&OsStr>,
) -> Result<DoctorToolCheckResult, String> {
    let (command, _) = source_build_rustc_command(root, rustc, cargo_build_rustc)?;
    assert!(command.get_args().next().is_none());
    let program = command.get_program().to_os_string();
    Ok(probe_published_tool_with_command(
        "rustc",
        || {
            let mut command = doctor_tool_command(&program);
            command.env("PATH", path).env("RUSTUP_AUTO_INSTALL", "1");
            command
        },
        SHIM_PROBE_TEST_CEILING,
        Some(root),
    ))
}

#[cfg(unix)]
#[test]
fn source_build_compiler_overrides_precede_path_without_shell_splitting() -> Result<(), String> {
    let dir = unique_test_dir("compiler-selection");
    let root = dir.join("selected root");
    let path = dir.join("path tools");
    let sdk = root.join("sdk");
    std::fs::create_dir_all(&sdk).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let script = |identity: &str| {
        format!(
            "#!/bin/sh\n[ \"$#\" -eq 1 ] && [ \"$1\" = --version ] && [ \"$RUSTUP_AUTO_INSTALL\" = 0 ] || exit 17\nprintf 'rustc 1.95.0 ({identity}; %s)\\n' \"${{PWD##*/}}\"\n"
        )
    };
    publish_doctor_test_tool(&path, "rustc", &script("PATH"))?;
    publish_doctor_test_tool(&path, "custom-rustc", &script("bare-name"))?;
    publish_doctor_test_tool(&sdk, "rustc", &script("relative-path"))?;
    let explicit = publish_doctor_test_tool(&dir, "explicit compiler", &script("RUSTC"))?;
    let cargo = publish_doctor_test_tool(&dir, "cargo compiler", &script("CARGO_BUILD_RUSTC"))?;
    let bare = OsStr::new("custom-rustc");
    let relative = OsStr::new("./sdk/rustc");
    let cases = [
        (None, None, "PATH"),
        (Some(bare), None, "bare-name"),
        (Some(relative), None, "relative-path"),
        (Some(explicit.as_os_str()), None, "RUSTC"),
        (None, Some(cargo.as_os_str()), "CARGO_BUILD_RUSTC"),
        (Some(explicit.as_os_str()), Some(cargo.as_os_str()), "RUSTC"),
        (None, Some(bare), "bare-name"),
        (None, Some(relative), "relative-path"),
    ];
    let results: Result<Vec<_>, _> = cases
        .iter()
        .map(|(rustc, cargo, identity)| {
            probe_source_build_compiler(&root, &path, *rustc, *cargo)
                .map(|result| (*identity, result))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    for (identity, result) in results? {
        assert_eq!(result.status, DoctorStatus::Pass, "{}", result.evidence);
        let expected = format!("rustc 1.95.0 ({identity}; selected root)");
        assert_eq!(result.evidence, expected);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn source_build_compiler_failure_never_borrows_a_healthy_fallback() -> Result<(), String> {
    let dir = unique_test_dir("compiler-failure");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let healthy = publish_doctor_test_tool(
        &dir,
        "rustc",
        "#!/bin/sh\nprintf 'rustc 1.95.0 (healthy)\\n'\n",
    )?;
    let old = publish_doctor_test_tool(
        &dir,
        "old-compiler",
        &format!("#!/bin/sh\nprintf '{}\\n'\n", below_minimum_rustc_output()?),
    )?;
    let malformed = publish_doctor_test_tool(
        &dir,
        "malformed-compiler",
        "#!/bin/sh\nprintf 'not a Rust compiler\\n'\n",
    )?;
    let failing = publish_doctor_test_tool(
        &dir,
        "failing-compiler",
        "#!/bin/sh\nprintf 'error: selected compiler failed\\n' >&2\nexit 7\n",
    )?;
    let missing = dir.join("missing-compiler");
    let healthy_result = probe_source_build_compiler(&dir, &dir, None, None)?;
    let cases = [
        (&missing, "not available"),
        (&old, "below ripr's build minimum"),
        (&malformed, "not a Rust compiler"),
        (&failing, "selected compiler failed"),
    ];
    let results: Result<Vec<_>, _> = cases
        .iter()
        .map(|(compiler, evidence)| {
            probe_source_build_compiler(
                &dir,
                &dir,
                Some(compiler.as_os_str()),
                Some(healthy.as_os_str()),
            )
            .map(|result| (*evidence, result))
        })
        .collect();
    let cargo_missing = probe_source_build_compiler(&dir, &dir, None, Some(missing.as_os_str()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(healthy_result.status, DoctorStatus::Pass);
    for (evidence, result) in results? {
        assert_eq!(result.status, DoctorStatus::Fail, "{}", result.evidence);
        assert!(result.evidence.contains(evidence), "{}", result.evidence);
        assert!(!result.evidence.contains("healthy"), "{}", result.evidence);
    }
    assert_eq!(cargo_missing?.status, DoctorStatus::Fail);
    Ok(())
}

#[test]
fn source_build_compiler_empty_override_is_an_error_before_fallback() {
    for (rustc, cargo, selector) in [
        (Some(OsStr::new("")), Some(OsStr::new("rustc")), "RUSTC"),
        (None, Some(OsStr::new("")), "CARGO_BUILD_RUSTC"),
    ] {
        let result = source_build_rustc_command(Path::new("."), rustc, cargo);
        assert!(
            matches!(
                result,
                Err(ref error) if error.contains(selector) && error.contains("nonempty")
            ),
            "{result:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn source_build_compiler_non_unicode_override_is_disclosed() {
    use std::os::unix::ffi::OsStrExt;

    let invalid = OsStr::from_bytes(b"rustc-\xff");
    for (rustc, cargo, selector) in [
        (Some(invalid), Some(OsStr::new("rustc")), "RUSTC"),
        (None, Some(invalid), "CARGO_BUILD_RUSTC"),
    ] {
        let result = source_build_rustc_command(Path::new("."), rustc, cargo);
        assert!(
            matches!(
                result,
                Err(ref error) if error.contains(selector) && error.contains("Unicode")
            ),
            "{result:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn doctor_rustc_probe_uses_selected_root() -> Result<(), String> {
    let dir = unique_test_dir("selected-root-rustc");
    let selected_root = dir.join("selected-root");
    std::fs::create_dir_all(&selected_root).map_err(|err| format!("create root: {err}"))?;
    let shim = publish_doctor_test_tool(
        &dir,
        "rustc-root-probe",
        "#!/bin/sh\ncase \"$PWD\" in\n  *selected-root) printf 'rustc 1.94.0 (target-root)\\n' ;;\n  *) printf 'rustc 1.96.0 (caller-root)\\n' ;;\nesac\n",
    )?;
    let shim_str: &str = shim
        .to_str()
        .ok_or_else(|| "shim path is not UTF-8".to_string())?;

    // #3073: publishing a shim and immediately execing it is exposed to
    // the #2242/#2378 exec-contention family under full-suite parallelism
    // (a retryable launch failure flips the verdict without proving
    // anything about root selection), and the 5s production timeout can
    // elapse on a loaded host before /bin/sh even starts. Both produce
    // the same observable — evidence without the selected root's marker —
    // so the oracle is made load-independent: the spawn goes through the
    // shared bounded retry (only a retryable launch failure is retried,
    // never a real verdict) under a generous test ceiling instead of the
    // production constant.
    let result = probe_published_tool_with_command(
        "rustc",
        || doctor_tool_command(shim_str),
        SHIM_PROBE_TEST_CEILING,
        Some(&selected_root),
    );
    let _ = std::fs::remove_dir_all(&dir);

    // The subject here is which directory the probe ran in, so the oracle
    // is the shim's own per-directory marker rather than the verdict: the
    // selected root prints `target-root`, the caller root `caller-root`.
    // The probe reports the source-build prerequisite as failed; the
    // analysis profile projects that observation as advisory. The root
    // discriminator remains the shim's own per-directory marker.
    assert!(
        result.evidence.contains("target-root"),
        "probe must run in the selected root; evidence: {}",
        result.evidence
    );
    assert!(
        !result.evidence.contains("caller-root"),
        "probe must not run in the caller root; evidence: {}",
        result.evidence
    );
    assert_eq!(
        result.status,
        DoctorStatus::Fail,
        "evidence: {}",
        result.evidence
    );
    assert!(
        result.evidence.contains("below ripr's build minimum"),
        "the selected root's 1.94.0 must still be disclosed; evidence: {}",
        result.evidence
    );
    Ok(())
}

#[test]
fn render_text_shows_pass_and_fail_checks() {
    let mut report = DoctorReport::new("/workspace");
    report.add_check(
        "root_directory",
        DoctorStatus::Pass,
        Some("root exists".to_string()),
    );
    report.add_check(
        "cargo_toml",
        DoctorStatus::Fail,
        Some("no Cargo.toml".to_string()),
    );
    let text = report.render_text();
    assert!(text.contains("✓ root exists"));
    assert!(text.contains("! no Cargo.toml"));
    assert!(text.contains("! doctor checks failed"));
    // The remedy is on the failing check's own line, so the closing line
    // must not send the reader to help text instead.
    assert!(
        !text.contains("for usage"),
        "the closing line must not point at help text: {text}"
    );
}

#[test]
fn required_runtime_probe_failure_fails_report_but_optional_does_not() -> Result<(), String> {
    let mut report = DoctorReport::new("/workspace");
    report.add_runtime_probe(
        "python",
        "python3",
        DoctorStatus::Fail,
        "python3 not available",
        false,
        "install python3",
    );
    assert_eq!(report.status, DoctorStatus::Pass);
    report.add_runtime_probe(
        "python",
        "python3",
        DoctorStatus::Fail,
        "python3 not available",
        true,
        "install python3",
    );
    assert_eq!(report.status, DoctorStatus::Fail);
    let parsed: serde_json::Value = serde_json::from_str(&report.render_json()?)
        .map_err(|error| format!("invalid JSON: {error}"))?;
    assert_eq!(parsed["runtime_probes"][0]["required"], false);
    assert_eq!(parsed["runtime_probes"][1]["required"], true);
    assert_eq!(parsed["runtime_probes"][1]["status"], "fail");
    Ok(())
}

/// Build a doctor root holding `files` (relative path, contents).
fn doctor_scope_root(label: &str, files: &[(&str, &str)]) -> Result<std::path::PathBuf, String> {
    let root = unique_test_dir(label);
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
        }
        std::fs::write(&path, contents).map_err(|err| format!("write {relative}: {err}"))?;
    }
    Ok(root)
}

/// Establish this fixture's real Git work tree and bound ancestor manifest
/// discovery independently of whether its temporary parent is a checkout.
fn isolate_as_git_root(root: &Path) -> Result<(), String> {
    crate::testing::fixture_git::fixture_git_ok(root, &["init", "--quiet"])?;
    let inside = crate::testing::fixture_git::fixture_git_stdout(
        root,
        &["rev-parse", "--is-inside-work-tree"],
    )?;
    if inside.trim() != "true" {
        return Err(format!("doctor fixture is not a Git work tree: {inside}"));
    }
    Ok(())
}

/// Evaluate a root with a probe where every tool except `git` is
/// missing, recording which tools doctor actually probed.
fn evaluate_without_rust_toolchain(
    root: &Path,
    detected: &[LanguageId],
) -> (DoctorReport, Vec<String>) {
    let mut probed = Vec::new();
    let report = evaluate_doctor_core_with_probe(root, detected, |tool, _root| {
        probed.push(tool.to_string());
        if tool == "git" {
            (DoctorStatus::Pass, "git version 2.43.0".to_string())
        } else {
            (DoctorStatus::Fail, format!("{tool} not available"))
        }
    })
    .report;
    (report, probed)
}

#[test]
fn a_missing_root_skips_root_bound_probes_instead_of_blaming_the_tools() -> Result<(), String> {
    // #4531: cargo and rustc are probed with the root as their working
    // directory, so a missing root failed the spawn and read as a
    // missing tool; the Git work tree probe failed the same way.
    let root = std::env::temp_dir().join(format!(
        "ripr-doctor-missing-root-{}-does-not-exist",
        std::process::id()
    ));
    if root.exists() {
        return Err(format!(
            "missing-root fixture must not exist: {}",
            root.display()
        ));
    }
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::Rust]);
    assert_unusable_root_skips_root_bound_probes(
        &report,
        &probed,
        "does not exist",
        "is not a directory",
        "the root directory does not exist",
    )?;
    json_root_directory_evidence_distinguishes(&report, "does not exist", "is not a directory")
}

#[test]
fn a_file_root_is_not_reported_as_missing() -> Result<(), String> {
    // #5101: Path::is_dir() is false for both a missing path and an
    // existing file, so doctor claimed Cargo.toml passed as --root did
    // not exist. The missing-root control above must keep "does not
    // exist"; this case must not.
    let dir = unique_test_dir("file-root");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create fixture dir: {err}"))?;
    let file = dir.join("Cargo.toml");
    std::fs::write(
        &file,
        "[package]\nname = \"not-a-dir\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write fixture file: {err}"))?;
    if !file.is_file() || file.is_dir() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "file-root fixture must be a regular file: {}",
            file.display()
        ));
    }
    let (report, probed) = evaluate_without_rust_toolchain(&file, &[LanguageId::Rust]);
    let result = assert_unusable_root_skips_root_bound_probes(
        &report,
        &probed,
        "is not a directory",
        "does not exist",
        "the root is not a directory",
    );
    let json_result = match result {
        Ok(()) => json_root_directory_evidence_distinguishes(
            &report,
            "is not a directory",
            "does not exist",
        ),
        Err(error) => Err(error),
    };
    let _ = std::fs::remove_dir_all(&dir);
    json_result
}

#[test]
fn a_directory_named_like_a_file_still_passes_root_directory() -> Result<(), String> {
    // Negative of #5101: a directory whose last component looks like a
    // file must not take the not-a-directory arm.
    let dir = unique_test_dir("dir-named-Cargo.toml");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create fixture dir: {err}"))?;
    if !dir.is_dir() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "directory fixture must be a directory: {}",
            dir.display()
        ));
    }
    let (report, _probed) = evaluate_without_rust_toolchain(&dir, &[LanguageId::Rust]);
    let found = check(&report, "root_directory")?;
    let evidence = found.evidence.as_deref().unwrap_or_default();
    let result = if found.status != DoctorCheckStatus::Pass
        || !evidence.contains("root directory exists")
        || evidence.contains("does not exist")
        || evidence.contains("is not a directory")
    {
        Err(format!(
            "a directory named like a file must pass root_directory: {found:?}"
        ))
    } else {
        Ok(())
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn doctor_root_path_classify_follows_symlinks_and_splits_file_from_missing() -> Result<(), String> {
    let missing = unique_test_dir("classify-missing");
    if missing.exists() {
        return Err(format!(
            "missing classify fixture must not exist: {}",
            missing.display()
        ));
    }
    if DoctorRootPath::classify(&missing) != DoctorRootPath::Missing {
        return Err(format!(
            "missing path classified as {:?}",
            DoctorRootPath::classify(&missing)
        ));
    }

    let dir = unique_test_dir("classify-dir");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let file = dir.join("afile.txt");
    std::fs::write(&file, "not a workspace\n").map_err(|err| format!("write file: {err}"))?;
    let mut failures = Vec::new();
    if DoctorRootPath::classify(&dir) != DoctorRootPath::Directory {
        failures.push(format!(
            "directory classified as {:?}",
            DoctorRootPath::classify(&dir)
        ));
    }
    if DoctorRootPath::classify(&file) != DoctorRootPath::NotADirectory {
        failures.push(format!(
            "file classified as {:?}",
            DoctorRootPath::classify(&file)
        ));
    }

    #[cfg(unix)]
    {
        let link_to_dir = dir.join("link-to-dir");
        std::os::unix::fs::symlink(&dir, &link_to_dir)
            .map_err(|err| format!("symlink to dir: {err}"))?;
        if DoctorRootPath::classify(&link_to_dir) != DoctorRootPath::Directory {
            failures.push(format!(
                "symlink-to-dir classified as {:?}",
                DoctorRootPath::classify(&link_to_dir)
            ));
        }
        let link_to_file = dir.join("link-to-file");
        std::os::unix::fs::symlink(&file, &link_to_file)
            .map_err(|err| format!("symlink to file: {err}"))?;
        if DoctorRootPath::classify(&link_to_file) != DoctorRootPath::NotADirectory {
            failures.push(format!(
                "symlink-to-file classified as {:?}",
                DoctorRootPath::classify(&link_to_file)
            ));
        }
        let dangling = dir.join("dangling");
        std::os::unix::fs::symlink(dir.join("no-such-target"), &dangling)
            .map_err(|err| format!("dangling symlink: {err}"))?;
        if DoctorRootPath::classify(&dangling) != DoctorRootPath::NotADirectory {
            failures.push(format!(
                "dangling symlink classified as {:?}",
                DoctorRootPath::classify(&dangling)
            ));
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

#[test]
fn cache_skip_reason_follows_the_typed_root_classification() -> Result<(), String> {
    let dir = unique_test_dir("skip-reason");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    let file = dir.join("a-file");
    std::fs::write(&file, "x").map_err(|err| format!("write file: {err}"))?;
    let mut cases = vec![
        ("directory", dir.clone(), None),
        (
            "missing",
            dir.join("no-such-root"),
            Some("the root directory does not exist"),
        ),
        ("file", file, Some("the root is not a directory")),
    ];
    push_symlink_root_cases(&dir, &mut cases)?;
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(name, root, expected)| {
            let actual = root_unusable_skip_reason(root);
            (actual != *expected).then(|| format!("{name}: {actual:?}, expected {expected:?}"))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Symlinked roots are unix-only. The unconditional call plus the
/// `not(unix)` stub keep `cases` mutably borrowed on every platform, so
/// the shared vec needs no lint suppression to stay clippy-clean on
/// Windows (`unused_mut` fired when the pushes were an inline
/// `#[cfg(unix)]` block, #9926 follow-up).
#[cfg(unix)]
fn push_symlink_root_cases(
    dir: &Path,
    cases: &mut Vec<(&'static str, PathBuf, Option<&'static str>)>,
) -> Result<(), String> {
    let dangling = dir.join("dangling");
    std::os::unix::fs::symlink(dir.join("no-such-target"), &dangling)
        .map_err(|err| format!("dangling symlink: {err}"))?;
    cases.push((
        "dangling symlink",
        dangling,
        Some("the root is not a directory"),
    ));
    let looped = dir.join("looped");
    std::os::unix::fs::symlink(&looped, &looped).map_err(|err| format!("self symlink: {err}"))?;
    cases.push((
        "self-referencing symlink",
        looped,
        Some("the root directory cannot be read"),
    ));
    Ok(())
}

#[cfg(not(unix))]
fn push_symlink_root_cases(
    _dir: &Path,
    _cases: &mut Vec<(&'static str, PathBuf, Option<&'static str>)>,
) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unreadable_root_is_not_reported_as_missing() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let parent = unique_test_dir("unreadable-parent");
    std::fs::create_dir_all(parent.join("blocked"))
        .map_err(|err| format!("create unreadable fixture: {err}"))?;
    let child = parent.join("blocked");
    let restore = |mode: u32| -> Result<(), String> {
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(mode))
            .map_err(|err| format!("restore parent mode {mode:#o}: {err}"))
    };
    restore(0o000)?;
    let denied =
        match crate::testing::access_denial::denied_by_permission(std::fs::metadata(&child)) {
            Ok(denied) => denied,
            Err(error) => {
                restore(0o755)?;
                let _ = std::fs::remove_dir_all(&parent);
                return Err(error);
            }
        };
    if crate::testing::access_denial::skip_unless_denied(
        "an_unreadable_root_is_not_reported_as_missing",
        denied,
    ) {
        restore(0o755)?;
        let _ = std::fs::remove_dir_all(&parent);
        return Ok(());
    }
    let classified = DoctorRootPath::classify(&child);
    let (report, probed) = evaluate_without_rust_toolchain(&child, &[LanguageId::Rust]);
    restore(0o755)?;
    let _ = std::fs::remove_dir_all(&parent);
    if classified != DoctorRootPath::Unreadable {
        return Err(format!("unreadable child classified as {classified:?}"));
    }
    assert_unusable_root_skips_root_bound_probes(
        &report,
        &probed,
        "cannot determine",
        "does not exist",
        "the root directory cannot be read",
    )?;
    json_root_directory_evidence_distinguishes(&report, "cannot determine", "does not exist")
}

/// `metadata` follows the link; `symlink_metadata` sees the live name.
/// A follow `PermissionDenied` must not inherit the dangling-link
/// `NotADirectory` arm (#5101).
#[cfg(unix)]
#[test]
fn a_symlink_into_an_unreadable_directory_is_not_reported_as_a_file() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let parent = unique_test_dir("unreadable-symlink-follow");
    let jail = parent.join("jail");
    let target = jail.join("actual_dir");
    std::fs::create_dir_all(&target)
        .map_err(|err| format!("create unreadable follow target: {err}"))?;
    let link = parent.join("link-to-jailed-dir");
    std::os::unix::fs::symlink(&target, &link)
        .map_err(|err| format!("symlink into jail: {err}"))?;
    let restore = |mode: u32| -> Result<(), String> {
        std::fs::set_permissions(&jail, std::fs::Permissions::from_mode(mode))
            .map_err(|err| format!("restore jail mode {mode:#o}: {err}"))
    };
    restore(0o000)?;
    let denied = match crate::testing::access_denial::denied_by_permission(std::fs::metadata(&link))
    {
        Ok(denied) => denied,
        Err(error) => {
            restore(0o755)?;
            let _ = std::fs::remove_dir_all(&parent);
            return Err(error);
        }
    };
    if crate::testing::access_denial::skip_unless_denied(
        "a_symlink_into_an_unreadable_directory_is_not_reported_as_a_file",
        denied,
    ) {
        restore(0o755)?;
        let _ = std::fs::remove_dir_all(&parent);
        return Ok(());
    }
    let classified = DoctorRootPath::classify(&link);
    let (report, probed) = evaluate_without_rust_toolchain(&link, &[LanguageId::Rust]);
    restore(0o755)?;
    let _ = std::fs::remove_dir_all(&parent);
    if classified != DoctorRootPath::Unreadable {
        return Err(format!(
            "symlink into an unreadable directory classified as {classified:?}"
        ));
    }
    assert_unusable_root_skips_root_bound_probes(
        &report,
        &probed,
        "cannot determine",
        "is not a directory",
        "the root directory cannot be read",
    )?;
    json_root_directory_evidence_distinguishes(&report, "cannot determine", "is not a directory")
}

#[test]
fn doctor_root_path_recovery_guidance_does_not_borrow_sibling_wording() {
    let missing = DoctorRootPath::Missing.recovery_guidance();
    let file = DoctorRootPath::NotADirectory.recovery_guidance();
    let unreadable = DoctorRootPath::Unreadable.recovery_guidance();
    let directory = DoctorRootPath::Directory.recovery_guidance();
    assert!(
        missing.contains("does not exist") && !missing.contains("is not a directory"),
        "missing guidance: {missing}"
    );
    assert!(
        file.contains("exists but is not a directory") && !file.contains("does not exist"),
        "file guidance: {file}"
    );
    assert!(
        unreadable.contains("could not be read") && !unreadable.contains("does not exist"),
        "unreadable guidance: {unreadable}"
    );
    assert!(
        !directory.contains("does not exist") && !directory.contains("is not a directory"),
        "directory re-classify guidance must not claim absence or a file: {directory}"
    );
}

/// Shared #4531/#5101 oracle: an unusable root still fails
/// `root_directory`, skips root-bound probes, and must not borrow the
/// sibling state's wording.
fn assert_unusable_root_skips_root_bound_probes(
    report: &DoctorReport,
    probed: &[String],
    root_evidence_fragment: &str,
    absent_evidence_fragment: &str,
    skip_reason: &str,
) -> Result<(), String> {
    if probed != ["git"] {
        return Err(format!(
            "only git may be probed for an unusable root: {probed:?}"
        ));
    }
    let root_check = check(report, "root_directory")?;
    if root_check.status != DoctorCheckStatus::Fail {
        return Err(format!(
            "an unusable root itself must still fail doctor: {root_check:?}"
        ));
    }
    let evidence = root_check.evidence.as_deref().unwrap_or_default();
    if !evidence.contains(root_evidence_fragment) {
        return Err(format!(
            "root_directory evidence missing {root_evidence_fragment:?}: {evidence:?}"
        ));
    }
    if evidence.contains(absent_evidence_fragment) {
        return Err(format!(
            "root_directory evidence must not claim {absent_evidence_fragment:?}: {evidence:?}"
        ));
    }
    for name in ["tool_cargo", "tool_rustc", "git_repository"] {
        let found = check(report, name)?;
        let skip_evidence = found.evidence.as_deref().unwrap_or_default();
        if found.status != DoctorCheckStatus::Skipped || !skip_evidence.ends_with(skip_reason) {
            return Err(format!(
                "{name} must be skipped with {skip_reason:?}: {found:?}"
            ));
        }
        if skip_evidence.contains(absent_evidence_fragment) {
            return Err(format!(
                "{name} skip reason must not claim {absent_evidence_fragment:?}: {found:?}"
            ));
        }
    }
    Ok(())
}

fn json_root_directory_evidence_distinguishes(
    report: &DoctorReport,
    present: &str,
    absent: &str,
) -> Result<(), String> {
    let parsed: serde_json::Value = serde_json::from_str(&report.render_json()?)
        .map_err(|error| format!("parse doctor JSON: {error}"))?;
    let evidence = parsed["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|check| check["name"] == "root_directory")
        .and_then(|check| check["evidence"].as_str())
        .ok_or_else(|| format!("JSON omitted root_directory evidence: {parsed}"))?;
    if !evidence.contains(present) || evidence.contains(absent) {
        return Err(format!(
            "JSON root_directory evidence must contain {present:?} and not {absent:?}: {evidence:?}"
        ));
    }
    Ok(())
}

fn check<'a>(report: &'a DoctorReport, name: &str) -> Result<&'a DoctorCheck, String> {
    report
        .checks
        .iter()
        .find(|check| check.name == name)
        .ok_or_else(|| format!("missing {name} check: {:?}", report.checks))
}

/// The three Rust toolchain checks are skipped (with a reason naming
/// `reason_fragment`), never probed, and the report passes although
/// neither cargo nor rustc is available.
fn assert_rust_toolchain_skipped(
    report: &DoctorReport,
    probed: &[String],
    reason_fragment: &str,
) -> Result<(), String> {
    for name in ["cargo_toml", "tool_cargo", "tool_rustc"] {
        let skipped = check(report, name)?;
        if skipped.status != DoctorCheckStatus::Skipped {
            return Err(format!("{name} was not skipped: {skipped:?}"));
        }
        let evidence = skipped.evidence.as_deref().unwrap_or_default();
        if !evidence.contains("skipped: ") || !evidence.contains(reason_fragment) {
            return Err(format!("{name} evidence does not say why: {evidence:?}"));
        }
    }
    if probed != ["git"] {
        return Err(format!("only git may be probed, probed {probed:?}"));
    }
    if report.status != DoctorStatus::Pass {
        return Err(format!("report must pass: {:?}", report.checks));
    }
    let json: serde_json::Value = serde_json::from_str(&report.render_json()?)
        .map_err(|err| format!("invalid JSON: {err}"))?;
    if json["status"] != "pass" || json["checks"][1]["status"] != "skipped" {
        return Err(format!("unexpected JSON projection: {json}"));
    }
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn python_root_skips_rust_toolchain_checks_without_cargo_or_rustc() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-python",
        &[
            ("pyproject.toml", "[project]\nname = \"textfmt\"\n"),
            ("src/textfmt/__init__.py", "def f():\n    return 1\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::Python]);
    let _ = std::fs::remove_dir_all(&root);
    // Python auto-enablement keeps the default `rust` entry, so the skip
    // must come from the absent Rust markers, not a missing `rust` entry.
    if report.languages != ["rust", "python"] {
        return Err(format!("unexpected enabled set: {:?}", report.languages));
    }
    assert_rust_toolchain_skipped(&report, &probed, "in scope: python")
}

#[test]
#[cfg(feature = "lang-typescript")]
fn typescript_enabled_root_skips_rust_toolchain_checks() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-typescript",
        &[
            (
                CONFIG_FILE_NAME,
                "[languages]\nenabled = [\"typescript\"]\n",
            ),
            ("package.json", "{}\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::TypeScript]);
    let _ = std::fs::remove_dir_all(&root);
    assert_rust_toolchain_skipped(&report, &probed, "Rust is not enabled in [languages]")
}

/// #7506: disabling Rust still skips even when the locator would name a
/// nested workspace. The enabled-set veto is not overridden.
#[test]
#[cfg(feature = "lang-typescript")]
fn nested_workspace_does_not_override_rust_disabled_in_languages() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-typescript-nested-rust-disabled",
        &[
            (
                CONFIG_FILE_NAME,
                "[languages]\nenabled = [\"typescript\"]\n",
            ),
            ("package.json", "{}\n"),
            ("rust/Cargo.toml", "[workspace]\nmembers = []\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::TypeScript]);
    let _ = std::fs::remove_dir_all(&root);
    assert_rust_toolchain_skipped(&report, &probed, "Rust is not enabled in [languages]")
}

/// `enabled = ["rust", "typescript"]` is the list doctor's own tip tells
/// a TypeScript user to write; with no Rust markers the root is still a
/// TypeScript project.
#[test]
#[cfg(feature = "lang-typescript")]
fn rust_listed_beside_typescript_without_rust_markers_skips_rust_toolchain() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-rust-and-typescript",
        &[
            (
                CONFIG_FILE_NAME,
                "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
            ),
            ("package.json", "{}\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::TypeScript]);
    let _ = std::fs::remove_dir_all(&root);
    assert_rust_toolchain_skipped(&report, &probed, "in scope: typescript")
}

#[test]
fn rust_sources_without_cargo_toml_still_fail_the_cargo_toml_check() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-rust-no-manifest",
        &[("src/lib.rs", "pub fn f() {}\n")],
    )?;
    isolate_as_git_root(&root)?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::Rust]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "Rust root must fail the Cargo.toml check: {cargo_toml:?}"
        ));
    }
    if probed != ["git", "cargo", "rustc"] || report.status != DoctorStatus::Fail {
        return Err(format!(
            "Rust root must probe and fail: {probed:?} {:?}",
            report.checks
        ));
    }
    Ok(())
}

#[test]
fn rust_root_with_missing_cargo_discloses_verification_limitation() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-rust-no-cargo",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::Rust]);
    let _ = std::fs::remove_dir_all(&root);
    if check(&report, "cargo_toml")?.status != DoctorCheckStatus::Pass {
        return Err(format!("Cargo.toml must pass: {:?}", report.checks));
    }
    for tool in ["tool_cargo", "tool_rustc"] {
        let advisory = check(&report, tool)?;
        if advisory.status != DoctorCheckStatus::Advisory {
            return Err(format!(
                "{tool} must be advisory for installed analysis: {advisory:?}"
            ));
        }
    }
    if report.status != DoctorStatus::Pass {
        return Err("missing cargo must not fail installed analysis".to_string());
    }
    // PR #4196 review: the analyzer reads `cargo metadata` for the custom
    // harness inventory, so a missing cargo is a disclosed analysis
    // degradation, while a missing rustc is not claimed as one.
    let cargo = check(&report, "tool_cargo")?
        .evidence
        .clone()
        .unwrap_or_default();
    let rustc = check(&report, "tool_rustc")?
        .evidence
        .clone()
        .unwrap_or_default();
    if cargo
        != "cargo not available; static analysis continues, but evidence that reads `cargo metadata` in the selected root (custom test-harness target inventory) is withheld; project verification and source builds require their own toolchain"
        || rustc
            != "rustc not available; the installed binary's static analysis does not run rustc; project verification and source builds require their own toolchain"
        || cargo.contains("https://rustup.rs")
        || rustc.contains("https://rustup.rs")
    {
        return Err(format!(
            "cargo advisory must disclose the cargo-metadata limitation without a source-build install walk: {cargo:?} / {rustc:?}"
        ));
    }
    Ok(())
}

/// #7435: source-build missing cargo/rustc names an install route; other
/// failure evidence (below-minimum rustc, timeout, permission denied) keeps
/// its own fix, including `rustup update stable`.
#[test]
fn source_build_missing_toolchain_names_install_fix_and_keeps_other_failures() -> Result<(), String>
{
    let root = doctor_scope_root(
        "scope-source-build-missing",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    let missing_probe = |tool: &str, _root: &Path| {
        if tool == "git" {
            (DoctorStatus::Pass, "git version 2.43.0".to_string())
        } else {
            (DoctorStatus::Fail, format!("{tool} not available"))
        }
    };
    let missing = evaluate_doctor_core_with_probe_for_profile(
        &root,
        &[LanguageId::Rust],
        DoctorProfile::SourceBuild,
        &missing_probe,
    )
    .report;
    let cargo = check(&missing, "tool_cargo")?
        .evidence
        .clone()
        .unwrap_or_default();
    let rustc = check(&missing, "tool_rustc")?
        .evidence
        .clone()
        .unwrap_or_default();
    if cargo != rust_toolchain_missing_with_install_fix("cargo")
        || rustc != rust_toolchain_missing_with_install_fix("rustc")
        || cargo.contains("rustup update stable")
        || rustc.contains("rustup update stable")
        || missing.status != DoctorStatus::Fail
    {
        let _ = std::fs::remove_dir_all(&root);
        return Err(format!(
            "source-build missing cargo/rustc must name the install route: {cargo:?} / {rustc:?} {:?}",
            missing.status
        ));
    }

    let below = below_minimum_rustc_output()?;
    let mixed_probe = |tool: &str, _root: &Path| match tool {
        "git" => (DoctorStatus::Pass, "git version 2.43.0".to_string()),
        "cargo" => (DoctorStatus::Fail, "cargo timed out after 5s".to_string()),
        "rustc" => doctor_tool_check_success(tool, below.as_bytes()).into_public(),
        other => (DoctorStatus::Fail, format!("{other} not available")),
    };
    let mixed = evaluate_doctor_core_with_probe_for_profile(
        &root,
        &[LanguageId::Rust],
        DoctorProfile::SourceBuild,
        &mixed_probe,
    )
    .report;
    let _ = std::fs::remove_dir_all(&root);
    let cargo_timeout = check(&mixed, "tool_cargo")?
        .evidence
        .clone()
        .unwrap_or_default();
    let rustc_below = check(&mixed, "tool_rustc")?
        .evidence
        .clone()
        .unwrap_or_default();
    if cargo_timeout != "cargo timed out after 5s"
        || cargo_timeout.contains("https://rustup.rs")
        || !rustc_below.contains("rustup update stable")
        || rustc_below.contains("https://rustup.rs")
    {
        return Err(format!(
            "timeout and below-minimum evidence must keep their own fix: {cargo_timeout:?} / {rustc_below:?}"
        ));
    }
    Ok(())
}

#[test]
fn doctor_wait_failure_stays_off_the_source_build_install_route() -> Result<(), String> {
    let cargo_wait =
        doctor_tool_run_result("cargo", DOCTOR_TOOL_TIMEOUT, Err(DoctorToolRunError::Wait));
    if cargo_wait.evidence != doctor_wait_failure_evidence("cargo")
        || cargo_wait.evidence == rust_toolchain_missing_state("cargo")
        || cargo_wait.evidence.contains("https://rustup.rs")
    {
        return Err(format!(
            "cargo wait must be distinct from missing-tool evidence: {:?}",
            cargo_wait.evidence
        ));
    }
    let projected = source_build_toolchain_failure_evidence("cargo", &cargo_wait.evidence);
    if projected != cargo_wait.evidence || projected.contains("https://rustup.rs") {
        return Err(format!(
            "source-build projection must not add an install route to wait evidence: {projected:?}"
        ));
    }
    let analysis = analysis_advisory_toolchain_evidence("cargo", &cargo_wait.evidence);
    let analysis_missing =
        analysis_advisory_toolchain_evidence("cargo", &rust_toolchain_missing_state("cargo"));
    if analysis != analysis_missing || analysis.contains("https://rustup.rs") {
        return Err(format!(
            "analysis wrapping of cargo wait must keep the missing-tool advisory: {analysis:?}"
        ));
    }
    let git_wait =
        doctor_tool_run_result("git", DOCTOR_TOOL_TIMEOUT, Err(DoctorToolRunError::Wait));
    if git_wait.evidence != "git not available" || git_wait.evidence.contains("https://rustup.rs") {
        return Err(format!(
            "git wait must keep the pre-existing message: {:?}",
            git_wait.evidence
        ));
    }

    let root = doctor_scope_root(
        "scope-source-build-wait",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    let wait_probe = |tool: &str, _root: &Path| {
        if tool == "git" {
            (DoctorStatus::Pass, "git version 2.43.0".to_string())
        } else {
            (DoctorStatus::Fail, doctor_wait_failure_evidence(tool))
        }
    };
    let waited = evaluate_doctor_core_with_probe_for_profile(
        &root,
        &[LanguageId::Rust],
        DoctorProfile::SourceBuild,
        &wait_probe,
    )
    .report;
    let _ = std::fs::remove_dir_all(&root);
    let cargo = check(&waited, "tool_cargo")?
        .evidence
        .clone()
        .unwrap_or_default();
    let rustc = check(&waited, "tool_rustc")?
        .evidence
        .clone()
        .unwrap_or_default();
    if cargo != doctor_wait_failure_evidence("cargo")
        || rustc != doctor_wait_failure_evidence("rustc")
        || cargo.contains("https://rustup.rs")
        || rustc.contains("https://rustup.rs")
    {
        return Err(format!(
            "source-build projected wait checks must not name the install route: {cargo:?} / {rustc:?}"
        ));
    }
    Ok(())
}

/// PR #4196 review: `cargo` resolves through rustup's per-directory
/// toolchain just like `rustc`, so the source-build profile must probe it
/// in the selected root, not the caller's directory.
#[cfg(unix)]
#[test]
fn doctor_cargo_probe_uses_selected_root() -> Result<(), String> {
    let dir = unique_test_dir("selected-root-cargo");
    let selected_root = dir.join("selected-root");
    std::fs::create_dir_all(&selected_root).map_err(|err| format!("create root: {err}"))?;
    let shim = publish_doctor_test_tool(
        &dir,
        "cargo-root-probe",
        "#!/bin/sh\ncase \"$PWD\" in\n  *selected-root) printf 'cargo 1.95.0 (target-root)\\n' ;;\n  *) exit 1 ;;\nesac\n",
    )?;
    let shim_str: &str = shim
        .to_str()
        .ok_or_else(|| "shim path is not UTF-8".to_string())?;
    let result = probe_published_tool_with_command(
        "cargo",
        || doctor_tool_command(shim_str),
        SHIM_PROBE_TEST_CEILING,
        doctor_tool_probe_dir("cargo", &selected_root),
    );
    let git_dir = doctor_tool_probe_dir("git", &selected_root);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (result.status, result.evidence.as_str()),
        (DoctorStatus::Pass, "cargo 1.95.0 (target-root)"),
    );
    assert_eq!(git_dir, None, "git keeps the caller directory");
    Ok(())
}

#[test]
fn old_workspace_compiler_is_advisory_for_analysis_and_fails_source_build() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-old-compiler",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    git_in(&root, &["init", "."])?;
    let old = below_minimum_rustc_output()?;
    let probe = |tool: &str, _root: &Path| {
        if tool == "rustc" {
            doctor_tool_check_success(tool, old.as_bytes()).into_public()
        } else {
            (DoctorStatus::Pass, format!("{tool} available"))
        }
    };
    let analysis = evaluate_doctor_core_with_probe_for_profile(
        &root,
        &[LanguageId::Rust],
        DoctorProfile::Analysis,
        &probe,
    )
    .report;
    let build = evaluate_doctor_core_with_probe_for_profile(
        &root,
        &[LanguageId::Rust],
        DoctorProfile::SourceBuild,
        &probe,
    )
    .report;
    let _ = std::fs::remove_dir_all(&root);
    if check(&analysis, "tool_rustc")?.status != DoctorCheckStatus::Advisory
        || check(&build, "tool_rustc")?.status != DoctorCheckStatus::Fail
        || analysis.profile != DoctorProfile::Analysis
        || build.profile != DoctorProfile::SourceBuild
    {
        return Err(format!(
            "wrong capability projection: {analysis:?} {build:?}"
        ));
    }
    let analysis_json = analysis.render_json()?;
    let build_json = build.render_json()?;
    if !analysis_json.contains("\"advisory\"")
        || !build_json.contains("\"source-build\"")
        || doctor_report_result(&analysis).is_err()
        || doctor_report_result(&build).is_ok()
    {
        return Err(format!(
            "wrong rendered/exit projection: {analysis_json} {build_json}"
        ));
    }
    Ok(())
}

/// A mixed root still reports unavailable Rust verification tools.
#[test]
#[cfg(feature = "lang-python")]
fn mixed_rust_and_python_root_reports_rust_toolchain_advisory() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-mixed",
        &[
            ("Cargo.toml", "[package]\nname = \"probe\"\n"),
            ("pyproject.toml", "[project]\nname = \"probe\"\n"),
        ],
    )?;
    isolate_as_git_root(&root)?;
    let (report, _probed) =
        evaluate_without_rust_toolchain(&root, &[LanguageId::Rust, LanguageId::Python]);
    let _ = std::fs::remove_dir_all(&root);
    if check(&report, "tool_cargo")?.status != DoctorCheckStatus::Advisory
        || report.status != DoctorStatus::Pass
    {
        return Err(format!(
            "mixed root must disclose missing cargo as advisory: {:?}",
            report.checks
        ));
    }
    Ok(())
}

/// An empty (likely wrong) root under the Rust-only default keeps the
/// missing-Cargo.toml failure instead of silently passing.
#[test]
fn empty_root_with_default_config_keeps_the_cargo_toml_failure() -> Result<(), String> {
    let root = doctor_scope_root("scope-empty", &[])?;
    isolate_as_git_root(&root)?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    if check(&report, "cargo_toml")?.status != DoctorCheckStatus::Fail
        || report.status != DoctorStatus::Fail
    {
        return Err(format!(
            "empty root must fail Cargo.toml: {:?}",
            report.checks
        ));
    }
    Ok(())
}

fn assert_cargo_toml_pass(report: &DoctorReport, needle: &str) -> Result<(), String> {
    let cargo_toml = check(report, "cargo_toml")?;
    let evidence = cargo_toml.evidence.as_deref().unwrap_or_default();
    if cargo_toml.status != DoctorCheckStatus::Pass || !evidence.contains(needle) {
        return Err(format!(
            "cargo_toml must pass naming {needle:?}: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// #7466: git root with the Cargo workspace in `rust/` must not fail
/// `cargo_toml`. `ripr check` from the same cwd analyzes that nested tree.
#[test]
fn nested_workspace_under_git_root_passes_cargo_toml() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-nested-workspace",
        &[
            ("README.md", "docs\n"),
            ("website/index.md", "# site\n"),
            ("rust/Cargo.toml", "[workspace]\nmembers = [\"crates/x\"]\n"),
            (
                "rust/crates/x/Cargo.toml",
                "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
            ),
            ("rust/crates/x/src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    assert_cargo_toml_pass(
        &report,
        &format!(
            "Cargo.toml found at {} via workspace root {}",
            human_path(Path::new("rust/Cargo.toml")),
            human_path(Path::new("rust"))
        ),
    )
}

/// #7506: a TypeScript marker at the git root must not skip `cargo_toml`
/// when the cargo-only locator can name `rust/Cargo.toml`. `detected`
/// is the shallow scan (`package.json` only); the locator, not
/// `detect_languages`, keeps the check required.
#[test]
fn polyglot_git_root_with_typescript_and_nested_workspace_keeps_cargo_toml_required()
-> Result<(), String> {
    let root = doctor_scope_root(
        "scope-polyglot-ts-nested-workspace",
        &[
            ("package.json", "{\"name\": \"site\"}\n"),
            ("README.md", "docs\n"),
            ("rust/Cargo.toml", "[workspace]\nmembers = [\"crates/x\"]\n"),
            (
                "rust/crates/x/Cargo.toml",
                "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
            ),
            ("rust/crates/x/src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::TypeScript]);
    let _ = std::fs::remove_dir_all(&root);
    assert_cargo_toml_pass(
        &report,
        &format!(
            "Cargo.toml found at {} via workspace root {}",
            human_path(Path::new("rust/Cargo.toml")),
            human_path(Path::new("rust"))
        ),
    )?;
    if probed != ["git", "cargo", "rustc"] {
        return Err(format!(
            "nested Cargo.toml must keep cargo/rustc in scope, probed {probed:?}"
        ));
    }
    Ok(())
}

/// A nested package-only crate (no `[workspace]`) is still a Cargo
/// project `check` would analyze from the git root.
#[test]
fn nested_package_under_git_root_passes_cargo_toml() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-nested-package",
        &[
            ("README.md", "docs\n"),
            (
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
            ),
            ("app/src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    assert_cargo_toml_pass(
        &report,
        &format!(
            "Cargo.toml found at {} via package root {}",
            human_path(Path::new("app/Cargo.toml")),
            human_path(Path::new("app"))
        ),
    )
}

/// `target/` is cargo scratch, not a project root. A manifest there must
/// not satisfy `cargo_toml`.
#[test]
fn cargo_toml_inside_target_does_not_pass() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-target-manifest",
        &[(
            "target/Cargo.toml",
            "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\n",
        )],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "a target/ manifest must not pass cargo_toml: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// `.venv/` is an interpreter tree, not a project root. Same skip as
/// `target/`.
#[test]
fn cargo_toml_inside_venv_does_not_pass() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-venv-manifest",
        &[(
            ".venv/Cargo.toml",
            "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\n",
        )],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "a .venv/ manifest must not pass cargo_toml: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// `fixtures/` is analysis evidence, not a project root. Same skip as
/// `target/` (`analysis/workspace/discover.rs`).
#[test]
fn cargo_toml_inside_fixtures_does_not_pass() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-fixtures-manifest",
        &[
            ("src/lib.rs", "pub fn f() {}\n"),
            (
                "fixtures/example/Cargo.toml",
                "[package]\nname = \"example\"\nversion = \"0.1.0\"\n",
            ),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "a fixtures/ manifest must not pass cargo_toml: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// `.ripr/` is generated/receipt storage, not a project root.
#[test]
fn cargo_toml_inside_ripr_dir_does_not_pass() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-ripr-dir-manifest",
        &[(
            ".ripr/Cargo.toml",
            "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\n",
        )],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "a .ripr/ manifest must not pass cargo_toml: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// Two sibling nested workspaces still pass: "no Cargo.toml found" is
/// false. The check names the shallowest path-stable workspace.
#[test]
fn sibling_nested_workspaces_pass_naming_one() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-sibling-workspaces",
        &[
            ("backend/Cargo.toml", "[workspace]\nmembers = []\n"),
            ("rust/Cargo.toml", "[workspace]\nmembers = []\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    let evidence = cargo_toml.evidence.as_deref().unwrap_or_default();
    if cargo_toml.status != DoctorCheckStatus::Pass
        || !evidence.contains("via workspace root")
        || !evidence.contains(&human_path(Path::new("backend/Cargo.toml")))
    {
        return Err(format!(
            "sibling workspaces must pass naming the path-stable workspace: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// `cd rust/crates/x/src && ripr doctor` matches check's upward walk to
/// the `[workspace]` manifest, bounded by the git top level.
#[test]
fn ancestor_workspace_from_member_src_passes_cargo_toml() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-ancestor-workspace",
        &[
            ("rust/Cargo.toml", "[workspace]\nmembers = [\"crates/x\"]\n"),
            (
                "rust/crates/x/Cargo.toml",
                "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
            ),
            ("rust/crates/x/src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let start = root.join("rust/crates/x/src");
    let (report, _probed) = evaluate_without_rust_toolchain(&start, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    let evidence = cargo_toml.evidence.as_deref().unwrap_or_default();
    if cargo_toml.status != DoctorCheckStatus::Pass
        || !evidence.contains("via workspace root")
        || !evidence.contains("Cargo.toml")
    {
        return Err(format!(
            "member src must credit the ancestor workspace: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// An ancestor package-only crate (no `[workspace]`) from `src/` is the
/// same implicit package root `resolve_project_root` would choose.
#[test]
fn ancestor_package_from_src_passes_cargo_toml() -> Result<(), String> {
    let root = doctor_scope_root(
        "scope-ancestor-package",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let start = root.join("src");
    let (report, _probed) = evaluate_without_rust_toolchain(&start, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let cargo_toml = check(&report, "cargo_toml")?;
    let evidence = cargo_toml.evidence.as_deref().unwrap_or_default();
    if cargo_toml.status != DoctorCheckStatus::Pass
        || !evidence.contains("via package root")
        || !evidence.contains("Cargo.toml")
    {
        return Err(format!(
            "src/ must credit the ancestor package: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// A `[workspace]` above the git top level must not be adopted. The
/// nested in-repo workspace still wins via the downward walk.
#[test]
fn cargo_toml_walk_does_not_cross_the_git_top_level() -> Result<(), String> {
    let outer = doctor_scope_root(
        "scope-outer-workspace",
        &[
            ("Cargo.toml", "[workspace]\nmembers = []\n"),
            ("repo/README.md", "docs\n"),
            ("repo/rust/Cargo.toml", "[workspace]\nmembers = []\n"),
        ],
    )?;
    std::fs::create_dir(outer.join("repo/.git"))
        .map_err(|err| format!("mkdir repo/.git: {err}"))?;
    let repo = outer.join("repo");
    let (report, _probed) = evaluate_without_rust_toolchain(&repo, &[]);
    let _ = std::fs::remove_dir_all(&outer);
    assert_cargo_toml_pass(
        &report,
        &format!(
            "Cargo.toml found at {} via workspace root {}",
            human_path(Path::new("rust/Cargo.toml")),
            human_path(Path::new("rust"))
        ),
    )
}

/// Directory symlinks are not a nested workspace. Following them can
/// hang (Perl doctor #4457) or credit a tree outside the selected root.
#[cfg(unix)]
#[test]
fn nested_cargo_toml_walk_does_not_follow_directory_symlinks() -> Result<(), String> {
    let root = doctor_scope_root("scope-symlink-nested", &[("README.md", "docs\n")])?;
    let outside = doctor_scope_root(
        "scope-symlink-outside",
        &[("Cargo.toml", "[workspace]\nmembers = []\n")],
    )?;
    std::os::unix::fs::symlink(&outside, root.join("rust"))
        .map_err(|err| format!("symlink rust -> outside: {err}"))?;
    std::fs::create_dir(root.join(".git")).map_err(|err| format!("mkdir .git: {err}"))?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[]);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    let cargo_toml = check(&report, "cargo_toml")?;
    if cargo_toml.status != DoctorCheckStatus::Fail
        || !cargo_toml
            .evidence
            .as_deref()
            .unwrap_or_default()
            .starts_with("no Cargo.toml found")
    {
        return Err(format!(
            "a directory symlink must not satisfy cargo_toml: {cargo_toml:?}"
        ));
    }
    Ok(())
}

/// Over the directory cap, which manifests the nested walk sees must
/// depend on names, not on `read_dir` order (#14230). The tree has more
/// sibling directories than the cap and is written in reverse name
/// order, so a walk in listing order would reach `d599` before `d000`
/// on a creation-ordered filesystem.
#[test]
fn nested_cargo_toml_walk_under_the_cap_is_name_ordered() -> Result<(), String> {
    let root = doctor_scope_root("scope-nested-cap-order", &[])?;
    let siblings = NESTED_CARGO_TOML_MAX_DIRS + 88;
    let built = (0..siblings).rev().try_for_each(|index| {
        let dir = root.join(format!("d{index:03}"));
        std::fs::create_dir(&dir).map_err(|err| format!("mkdir {}: {err}", dir.display()))?;
        if index == 0 || index == siblings - 1 {
            std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"p\"\n")
                .map_err(|err| format!("write manifest: {err}"))?;
        }
        Ok::<(), String>(())
    });
    let mut workspaces = Vec::new();
    let mut packages = Vec::new();
    if built.is_ok() {
        collect_nested_cargo_tomls(&root, &mut workspaces, &mut packages, &mut Vec::new());
    }
    let _ = std::fs::remove_dir_all(&root);
    built?;
    let seen: Vec<String> = packages
        .iter()
        .filter_map(|path| path.strip_prefix(&root).ok())
        .map(|path| path.display().to_string().replace('\\', "/"))
        .collect();
    if !workspaces.is_empty() || seen != ["d000/Cargo.toml"] {
        return Err(format!(
            "the capped walk must visit the first {} directories by name; saw packages {seen:?}, workspaces {workspaces:?}",
            NESTED_CARGO_TOML_MAX_DIRS - 1
        ));
    }
    Ok(())
}

#[test]
fn unloadable_config_keeps_rust_toolchain_required() {
    let config: Result<RiprConfig, String> = Err("invalid ripr.toml".to_string());
    // Nothing detected, Rust detected, or a manifest found: stay required.
    for (detected, manifest) in [
        (vec![], false),
        (vec![LanguageId::Rust], false),
        (vec![LanguageId::TypeScript, LanguageId::Rust], false),
        (vec![LanguageId::TypeScript], true),
    ] {
        assert_eq!(
            rust_toolchain_scope(&config, &detected, manifest),
            RustToolchainScope::Required
        );
    }
}

#[test]
fn partial_detection_without_rust_evidence_does_not_require_cargo() {
    // #17168 review: a marker scan that stopped at its entry budget proves no
    // language absent, so an empty or Rust-free detection must not turn into
    // "run `cargo init`". Positive Rust evidence keeps the requirement, and a
    // complete scan keeps the existing verdict.
    let required = || RustToolchainScope::Required;
    for detected in [vec![], vec![LanguageId::Perl]] {
        assert!(matches!(
            rust_scope_after_partial_detection(required(), true, &detected, false),
            RustToolchainScope::NotInScope(reason) if reason.contains("entry budget")
        ));
        assert_eq!(
            rust_scope_after_partial_detection(required(), false, &detected, false),
            RustToolchainScope::Required
        );
    }
    assert_eq!(
        rust_scope_after_partial_detection(required(), true, &[LanguageId::Rust], false),
        RustToolchainScope::Required
    );
    assert_eq!(
        rust_scope_after_partial_detection(required(), true, &[], true),
        RustToolchainScope::Required
    );
    let skipped = RustToolchainScope::NotInScope("Rust is not enabled".to_string());
    assert_eq!(
        rust_scope_after_partial_detection(skipped.clone(), true, &[], false),
        skipped
    );
}

#[test]
fn unloadable_config_falls_back_to_detected_non_rust_languages() {
    // #16957: a TypeScript- or Python-only root must not demand `cargo init`
    // just because ripr.toml could not be read.
    let config: Result<RiprConfig, String> = Err("invalid ripr.toml".to_string());
    for language in [LanguageId::TypeScript, LanguageId::Python] {
        assert!(matches!(
            rust_toolchain_scope(&config, &[language], false),
            RustToolchainScope::NotInScope(_)
        ));
    }
}

#[test]
fn render_text_names_checks_without_evidence_and_passes() {
    let mut report = DoctorReport::new("/workspace");
    report.add_check("config", DoctorStatus::Pass, None);
    let text = report.render_text();
    assert!(text.contains("✓ config"));
    assert!(text.contains("✓ doctor checks passed"));
}

#[test]
fn doctor_timeout_evidence_preserves_fractional_durations() {
    assert_eq!(
        doctor_timeout_evidence("probe", std::time::Duration::from_millis(250)),
        "probe timed out after 250ms"
    );
    assert_eq!(
        doctor_timeout_evidence("probe", std::time::Duration::from_millis(1_500)),
        "probe timed out after 1500ms"
    );
    assert_eq!(
        doctor_timeout_evidence("probe", std::time::Duration::from_secs(5)),
        "probe timed out after 5s"
    );
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_json_carries_enabled_languages() -> Result<(), String> {
    // #2072: generated CI consumes the typed languages surface.
    // Hermetic: a temp root with a configured enabled list, so the
    // test proves config propagation, not just built-in defaults
    // (#2182 review).
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root =
        std::env::temp_dir().join(format!("ripr-doctor-lang-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"probe\"\n")
        .map_err(|err| format!("write Cargo.toml: {err}"))?;
    std::fs::write(
        root.join(crate::config::CONFIG_FILE_NAME),
        "[languages]\nenabled = [\"rust\", \"python\"]\n",
    )
    .map_err(|err| format!("write config: {err}"))?;

    let report = evaluate_doctor_core(&root, &[LanguageId::Rust]);
    let json = report.render_json()?;
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("invalid JSON: {e}"))?;
    let languages = parsed["languages"]
        .as_array()
        .ok_or_else(|| "languages must be an array".to_string())?;
    assert!(
        languages.iter().any(|language| language == "rust"),
        "configured set must include rust: {languages:?}"
    );
    assert!(
        languages.iter().any(|language| language == "python"),
        "configured set must include python: {languages:?}"
    );
    Ok(())
}

#[test]
fn render_json_produces_valid_json() -> Result<(), String> {
    let mut report = DoctorReport::new("/workspace");
    report.add_check(
        "root_directory",
        DoctorStatus::Pass,
        Some("root exists".to_string()),
    );
    let json = report.render_json()?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("invalid JSON: {e}"))?;
    assert_eq!(parsed["schema_version"], "0.4");
    assert_eq!(parsed["tool"], "ripr");
    assert_eq!(parsed["status"], "pass");
    assert_eq!(parsed["checks"][0]["name"], "root_directory");
    assert_eq!(parsed["checks"][0]["status"], "pass");
    Ok(())
}

#[test]
fn an_unfilled_report_omits_the_cache_rather_than_emitting_a_null() -> Result<(), String> {
    // Core evaluation alone produces a report with no cache measurement. The
    // published schema forbids `cache: null`, so the unfilled state must
    // serialize as an absent key: a consumer cannot read "not measured" as a
    // measurement, and that absence is what the `required` list then catches
    // (#5214 review).
    let report = DoctorReport::new("/workspace");
    let parsed: serde_json::Value =
        serde_json::from_str(&report.render_json()?).map_err(|e| format!("invalid JSON: {e}"))?;
    assert!(
        parsed.get("cache").is_none(),
        "an unfilled report must omit the cache key, not null it: {parsed}"
    );
    Ok(())
}

/// #5214: schema `0.3` published a `sections` array whose only mutator and
/// only reader were `#[cfg(test)]`, so every released document carried
/// `"sections": []`. The field is gone in `0.4` rather than populated: its
/// content is carried by typed fields now, and a text array with no
/// production producer would be a field claiming more than it enforces.
#[test]
fn the_dead_sections_array_is_gone_from_the_serialized_report() -> Result<(), String> {
    let mut report = DoctorReport::new("/workspace");
    report.apply_environment(DoctorEnvironmentFacts {
        detected_languages: Vec::new(),
        unanalyzed_source_languages: Vec::new(),
        preview_language_gaps: Vec::new(),
        config_defaults: None,
        cache: DoctorCacheStatus {
            cache_dir: "target/ripr/cache".to_string(),
            relocated_by_env: false,
            size_bytes: 0,
            size_partial: false,
            size_display: "0 B".to_string(),
            artifact_ignore: DoctorArtifactIgnore::NoArtifacts,
            artifact_tracking: DoctorArtifactTracking::Untracked,
        },
        test_surfaces: Vec::new(),
        perl_preview: None,
        segments: Vec::new(),
    });
    let json = report.render_json()?;
    let parsed: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("invalid JSON: {e}"))?;
    assert!(
        parsed.get("sections").is_none(),
        "a permanently-empty array must not stay in the released document: {parsed}"
    );
    assert_eq!(parsed["cache"]["cache_dir"], "target/ripr/cache");
    assert_eq!(parsed["cache"]["size_display"], "0 B");
    assert!(parsed["cache"]["size_bytes"].is_number());
    assert!(parsed.get("perl_preview").is_some());
    assert!(parsed["perl_preview"].is_null());
    assert!(parsed.get("config_defaults").is_some());
    assert!(parsed["config_defaults"].is_null());
    // No language was detected here, so the detected set is omitted rather
    // than published as an empty array that reads as a verified answer.
    assert!(parsed.get("detected_languages").is_none());
    Ok(())
}

/// The typed environment fields are serialized with the values the human
/// screen prints, so a consumer reads the same words (#5214).
#[test]
fn typed_environment_fields_serialize_the_human_values() -> Result<(), String> {
    let mut report = DoctorReport::new("/workspace");
    report.apply_environment(DoctorEnvironmentFacts {
        detected_languages: vec![DoctorDetectedLanguage {
            language: "python".to_string(),
            status: LanguageStatus::Preview,
            adapter_available: true,
            enabled: Some(false),
            availability_state: Some("detected_compiled_disabled"),
            remediation: vec!["enable `python` under `[languages]`".to_string()],
        }],
        unanalyzed_source_languages: vec![DoctorUnanalyzedLanguage {
            language: "Go".to_string(),
            file_count: 2,
        }],
        preview_language_gaps: vec![DoctorPreviewLanguageGap {
            config_entry: "python".to_string(),
            detected_language: "python".to_string(),
        }],
        config_defaults: Some(DoctorConfigDefaults {
            source_path: None,
            analysis_mode: "draft".to_string(),
            lsp_seam_diagnostics: true,
            suppressions_path: ".ripr/suppressions.toml".to_string(),
            bun_ub_profile_configured: false,
            bun_ub_test_roots: Vec::new(),
            bun_ub_bridge_hints: None,
        }),
        cache: DoctorCacheStatus {
            cache_dir: "target/ripr/cache".to_string(),
            relocated_by_env: true,
            size_bytes: 1024,
            size_partial: false,
            size_display: "1.00 KB".to_string(),
            artifact_ignore: DoctorArtifactIgnore::Ignored,
            artifact_tracking: DoctorArtifactTracking::Tracked {
                warning: "~ tracked".to_string(),
            },
        },
        test_surfaces: vec![DoctorTestSurface {
            language: "python".to_string(),
            framework: Some("pytest".to_string()),
            evidence: "python: pytest".to_string(),
        }],
        perl_preview: None,
        segments: Vec::new(),
    });
    let parsed: serde_json::Value =
        serde_json::from_str(&report.render_json()?).map_err(|e| format!("invalid JSON: {e}"))?;
    assert_eq!(parsed["detected_languages"][0]["language"], "python");
    assert_eq!(parsed["detected_languages"][0]["status"], "preview");
    assert_eq!(parsed["detected_languages"][0]["enabled"], false);
    assert_eq!(parsed["detected_languages"][0]["adapter_available"], true);
    assert_eq!(parsed["unanalyzed_source_languages"][0]["language"], "Go");
    assert_eq!(parsed["unanalyzed_source_languages"][0]["file_count"], 2);
    assert_eq!(parsed["preview_language_gaps"][0]["config_entry"], "python");
    assert_eq!(
        parsed["preview_language_gaps"][0]["detected_language"],
        "python"
    );
    assert_eq!(parsed["config_defaults"]["analysis_mode"], "draft");
    assert_eq!(parsed["config_defaults"]["lsp_seam_diagnostics"], true);
    assert_eq!(
        parsed["config_defaults"]["suppressions_path"],
        ".ripr/suppressions.toml"
    );
    assert_eq!(
        parsed["config_defaults"]["source_path"],
        serde_json::Value::Null
    );
    assert_eq!(parsed["cache"]["relocated_by_env"], true);
    assert_eq!(parsed["cache"]["artifact_ignore"], "ignored");
    assert_eq!(
        parsed["cache"]["artifact_tracking"]["tracked"]["warning"],
        "~ tracked"
    );
    assert_eq!(parsed["test_surfaces"][0]["framework"], "pytest");
    assert_eq!(parsed["test_surfaces"][0]["evidence"], "python: pytest");
    Ok(())
}

/// RIPR-SPEC-0007 (P2): a malformed `ripr.toml` must never echo its
/// source excerpt into the doctor report's evidence. The evidence should
/// still be actionable (it must name the parse failure and its
/// location), just not reproduce the offending source line.
#[test]
fn config_check_redacts_source_excerpt_from_malformed_toml() -> Result<(), String> {
    let dir = unique_test_dir("redact-config");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    std::fs::write(dir.join(CONFIG_FILE_NAME), "[invalid\n")
        .map_err(|err| format!("write invalid config: {err}"))?;

    let report = evaluate_doctor_core(&dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);

    let config_check = report
        .checks
        .iter()
        .find(|check| check.name == "config")
        .ok_or_else(|| "missing config check".to_string())?;
    assert_eq!(config_check.status, DoctorCheckStatus::Fail);
    let evidence = config_check
        .evidence
        .as_deref()
        .ok_or_else(|| "expected evidence for invalid config".to_string())?;

    assert!(
        !evidence.contains("[invalid"),
        "evidence must not echo the config source line: {evidence:?}"
    );
    assert!(
        !evidence.contains('\n'),
        "evidence must be a single line (no source excerpt/caret): {evidence:?}"
    );
    assert!(
        evidence.contains("invalid ripr.toml"),
        "evidence must still name the failure: {evidence:?}"
    );
    assert!(
        evidence.to_lowercase().contains("line"),
        "evidence must still point at a parse location: {evidence:?}"
    );
    assert!(
        config_check.validation.is_none(),
        "structural parse failures must not emit typed validation: {:?}",
        config_check.validation
    );
    Ok(())
}

#[test]
fn config_check_json_carries_semantic_validation_coordinates() -> Result<(), String> {
    let dir = unique_test_dir("semantic-validation");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    std::fs::write(
        dir.join(CONFIG_FILE_NAME),
        "[analysis]\nmode = \"bad-mode\"\n",
    )
    .map_err(|err| format!("write invalid config: {err}"))?;

    let report = evaluate_doctor_core(&dir, &[]);
    let json = serde_json::to_string(&report).map_err(|err| format!("serialize: {err}"))?;
    let _ = std::fs::remove_dir_all(&dir);

    let document: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("parse JSON: {err}"))?;
    let config_check = document["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == "config"))
        .ok_or_else(|| format!("missing config check in JSON: {document}"))?;
    let validation = config_check
        .get("validation")
        .ok_or_else(|| format!("missing validation in JSON: {document}"))?;
    assert_eq!(validation["config_path"], "analysis.mode");
    assert_eq!(validation["location_status"], "exact");
    assert_eq!(validation["start_line"], 2);
    assert_eq!(validation["start_column"], 8);
    assert_eq!(validation["invalid_value"], "\"bad-mode\"");
    Ok(())
}

/// Publish a test executable only after its writable file descriptor is
/// closed, so the pathname handed to `exec` can never be concurrently open
/// for writing by this fixture.
#[cfg(unix)]
fn publish_doctor_test_tool(
    directory: &Path,
    name: &str,
    script: &str,
) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let published = directory.join(name);
    let staged = directory.join(format!(".{name}.staged"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .map_err(|err| format!("create staged tool: {err}"))?;
    file.write_all(script.as_bytes())
        .map_err(|err| format!("write staged tool: {err}"))?;
    file.set_permissions(std::fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("chmod staged tool: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("sync staged tool: {err}"))?;
    drop(file);
    std::fs::rename(&staged, &published).map_err(|err| format!("publish staged tool: {err}"))?;
    Ok(published)
}

/// Probe a just-published shim, retrying only a retryable launch failure.
///
/// Atomic publication (#2242/#2378) removes the writer this process holds,
/// but it cannot remove host-level exec contention. `ETXTBSY`
/// (`ExecutableFileBusy`) is raised when *any* process holds the file open
/// for writing: under full-suite parallelism another thread can `fork`
/// while some writable descriptor is open, and that descriptor keeps the
/// file un-executable until the child reaches its own `exec`. `FD_CLOEXEC`
/// closes the descriptor *at* exec — it does not close the fork/exec
/// window.
///
/// Every test that publishes a tool and immediately executes it is exposed
/// to this, so the retry lives here rather than at one call site. The
/// bound is deliberate: only `retryable_launch_failure` is retried, so a
/// real verdict — a timeout, a non-zero exit, a tool that genuinely did not
/// execute — is never retried into a pass.
#[cfg(unix)]
fn probe_published_tool(tool: &str, timeout: Duration) -> (DoctorStatus, String) {
    probe_published_tool_with_command(tool, || doctor_tool_command(tool), timeout, None)
        .into_public()
}

/// #3073: test-only ceiling for shim probes. The production 5s constant
/// (`DOCTOR_TOOL_TIMEOUT`) is what `ripr doctor` uses; a loaded host
/// running the full suite in parallel can exceed it before a shim even
/// prints, and that harness condition must not flip a test verdict. The
/// oracle under test (which shim branch ran) stays deterministic.
#[cfg(unix)]
const SHIM_PROBE_TEST_CEILING: Duration = Duration::from_mins(1);

/// `probe_published_tool` for a caller-supplied command shape and probe
/// root: `doctor_rustc_probe_uses_selected_root` (#3073) publishes a shim
/// and immediately execs it through `doctor_tool_check_with_command`, so
/// it is exposed to the same exec-contention family and must share the
/// same bounded launch retry rather than forking a parallel loop.
///
/// #1743: ceiling for the shared launch retry. The old 3 x 25ms bound
/// was exhausted once under full-suite parallelism (three consecutive
/// `ExecutableFileBusy` inside ~50ms on an atomically published, unique
/// shim); ambient measurement shows zero ETXTBSY in 23k lone execs, so
/// the event is rare and bursty. Eight attempts (~175ms worst case)
/// cover a burst three times the observed one while staying far below
/// every elapsed assertion. Only launch failures retry; a real verdict
/// still breaks on the first attempt.
#[cfg(unix)]
const SHIM_PROBE_MAX_LAUNCH_ATTEMPTS: usize = 8;
#[cfg(unix)]
fn probe_published_tool_with_command(
    tool: &str,
    build_command: impl Fn() -> std::process::Command,
    timeout: Duration,
    root: Option<&Path>,
) -> DoctorToolCheckResult {
    let mut launch_attempt = 0usize;
    loop {
        launch_attempt += 1;
        let outcome = doctor_tool_check_with_command(tool, build_command(), timeout, root);
        if launch_attempt >= SHIM_PROBE_MAX_LAUNCH_ATTEMPTS || !outcome.retryable_launch_failure {
            break outcome;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(unix)]
#[test]
fn doctor_test_tool_is_closed_before_its_executable_path_is_published() -> Result<(), String> {
    let dir = unique_test_dir("atomic-publish");
    std::fs::create_dir(&dir).map_err(|err| format!("create dir: {err}"))?;
    let shim = publish_doctor_test_tool(&dir, "ripr-atomic-probe-tool", "#!/bin/sh\nexit 0\n")?;
    let staged = dir.join(".ripr-atomic-probe-tool.staged");
    if staged.exists() {
        return Err("staged tool remained after atomic publication".to_string());
    }
    let shim_text = shim.to_str().ok_or("shim path is not utf-8")?;
    // #2441: this test publishes and immediately execs, so it needs the
    // bounded launch retry. Without it the test failed intermittently on
    // CI with `ExecutableFileBusy` while
    // proving nothing about the publication contract it exists to check.
    let (status, evidence) = probe_published_tool(shim_text, Duration::from_secs(1));
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove dir: {err}"))?;
    if status != DoctorStatus::Pass {
        return Err(format!(
            "atomically published tool did not execute: {evidence}"
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn doctor_tool_check_times_out_a_hanging_tool_100_times() -> Result<(), String> {
    // #2183 review: a hanging tool must not hang doctor;
    // the probe terminates it at the deadline and names the timeout. Run
    // the probe repeatedly to catch deadline and cleanup races under
    // full-suite parallelism.
    // Ten threads of ten attempts: the same 100 probes, but each waits out
    // its 250ms deadline concurrently, so the race window is wider and the
    // test takes about a tenth of the wall time.
    let attempts: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..10)
            .map(|worker| {
                scope.spawn(move || {
                    for step in 0..10 {
                        hanging_tool_attempt(worker * 10 + step)?;
                    }
                    Ok(())
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err("probe worker panicked".to_string()))
            })
            .collect()
    });
    attempts.into_iter().collect()
}

#[cfg(unix)]
fn hanging_tool_attempt(attempt: usize) -> Result<(), String> {
    let sleep = ["/usr/bin/sleep", "/bin/sleep"]
        .into_iter()
        .find(|candidate| std::path::Path::new(candidate).is_file())
        .ok_or("no portable Unix sleep utility found")?;
    let shell = "/bin/sh";
    let mut command = doctor_tool_command(shell);
    command.args(["-c", &format!("exec {sleep} 60")]);

    let start = std::time::Instant::now();
    // #13305: execute a stable interpreter instead of a newly written
    // tool. The fixed script replaces the shell with sleep, so doctor
    // still owns the hanging process. Its appended --version is shell
    // argument zero, not an option passed to sleep.
    let (status, evidence) =
        doctor_tool_check_with_command(shell, command, Duration::from_millis(250), None)
            .into_public();
    let elapsed = start.elapsed();

    if status != DoctorStatus::Fail {
        return Err(format!(
            "attempt {attempt}: hanging tool unexpectedly passed"
        ));
    }
    if evidence != format!("{shell} timed out after 250ms") {
        return Err(format!(
            "attempt {attempt}: expected a 250ms timeout, got: {evidence}"
        ));
    }
    if elapsed >= std::time::Duration::from_secs(30) {
        return Err(format!(
            "attempt {attempt}: hanging tool was not terminated: {elapsed:?}"
        ));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn doctor_tool_check_names_non_missing_launch_failure() -> Result<(), String> {
    let dir = unique_test_dir("launch-failure");
    std::fs::create_dir(&dir).map_err(|err| format!("create directory tool: {err}"))?;
    let tool = dir.to_str().ok_or("directory path is not utf-8")?;
    let (status, evidence) = doctor_tool_check(tool);
    std::fs::remove_dir_all(&dir).map_err(|err| format!("remove directory tool: {err}"))?;
    if status != DoctorStatus::Fail {
        return Err("directory tool unexpectedly passed".to_string());
    }
    if !evidence.contains("could not be launched") {
        return Err(format!("launch failure was misclassified: {evidence}"));
    }
    Ok(())
}

#[test]
fn doctor_spawn_failure_retry_policy_covers_transient_kinds() -> Result<(), String> {
    for (kind, expected) in [
        (std::io::ErrorKind::WouldBlock, true),
        (std::io::ErrorKind::ExecutableFileBusy, true),
        (std::io::ErrorKind::OutOfMemory, true),
        (std::io::ErrorKind::PermissionDenied, false),
        (std::io::ErrorKind::NotFound, false),
    ] {
        if doctor_spawn_failure_is_retryable(kind) != expected {
            return Err(format!("unexpected retry policy for {kind:?}"));
        }
    }
    Ok(())
}

#[test]
fn doctor_spawn_failure_names_the_shared_git_path_fix() {
    let git_missing = doctor_spawn_failure("git", std::io::ErrorKind::NotFound);
    assert_eq!(git_missing.status, DoctorStatus::Fail);
    assert_eq!(
        git_missing.evidence,
        crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE
    );
    assert!(git_missing.evidence.contains("`--diff PATH` / `--diff -`"));
    assert!(
        !git_missing.evidence.contains('['),
        "git argv must not appear on the doctor ! line: {}",
        git_missing.evidence
    );

    let cargo_missing = doctor_spawn_failure("cargo", std::io::ErrorKind::NotFound);
    assert_eq!(
        cargo_missing.evidence,
        rust_toolchain_missing_with_install_fix("cargo")
    );
    assert!(
        cargo_missing.evidence.contains("https://rustup.rs"),
        "missing cargo must name an install route: {}",
        cargo_missing.evidence
    );
    assert!(
        !cargo_missing.evidence.contains("rustup update stable"),
        "missing cargo must not reuse the below-minimum rustup update path: {}",
        cargo_missing.evidence
    );
    assert!(
        !cargo_missing.evidence.contains("--diff"),
        "cargo must not inherit git's saved-diff repair"
    );

    let rustc_missing = doctor_spawn_failure("rustc", std::io::ErrorKind::NotFound);
    assert_eq!(
        rustc_missing.evidence,
        rust_toolchain_missing_with_install_fix("rustc")
    );
    assert!(
        rustc_missing.evidence.contains("https://rustup.rs"),
        "missing rustc must name an install route: {}",
        rustc_missing.evidence
    );
    assert!(
        !rustc_missing.evidence.contains("rustup update stable"),
        "missing rustc must not reuse the below-minimum rustup update path: {}",
        rustc_missing.evidence
    );

    let denied = doctor_spawn_failure("git", std::io::ErrorKind::PermissionDenied);
    assert!(
        denied.evidence.contains("could not be launched"),
        "permission denied is not a missing-PATH diagnosis: {}",
        denied.evidence
    );
    assert!(!denied.evidence.contains("--diff"));

    let cargo_denied = doctor_spawn_failure("cargo", std::io::ErrorKind::PermissionDenied);
    assert!(
        cargo_denied.evidence.contains("could not be launched"),
        "permission denied is not a missing-tool diagnosis: {}",
        cargo_denied.evidence
    );
    assert!(
        !cargo_denied.evidence.contains("https://rustup.rs"),
        "a launch failure must not name the missing-tool install route: {}",
        cargo_denied.evidence
    );
}

/// #5252 item 3: a root that is not there cannot have a manifest, so
/// the manifest check skips like the tool checks instead of failing
/// beside the `root_directory` failure it only restates.
#[test]
fn doctor_cargo_toml_check_skips_for_an_unusable_root() -> Result<(), String> {
    let missing = unique_test_dir("doctor-cargo-toml-skip").join("absent");
    assert!(!missing.exists(), "fixture root must stay missing");
    let report = evaluate_doctor_core(&missing, &[]);
    let manifest = report
        .checks
        .iter()
        .find(|check| check.name == "cargo_toml")
        .ok_or_else(|| "missing cargo_toml check".to_string())?;
    assert_eq!(
        manifest.status,
        DoctorCheckStatus::Skipped,
        "a missing root must skip the manifest check, not fail it: {report:?}"
    );
    let root = report
        .checks
        .iter()
        .find(|check| check.name == "root_directory")
        .ok_or_else(|| "missing root_directory check".to_string())?;
    assert_eq!(
        root.status,
        DoctorCheckStatus::Fail,
        "the root failure stays the one real signal: {report:?}"
    );
    Ok(())
}

/// `DOCTOR_FAILED_LINE` claims every problem is on a `!` line with its
/// fix (#5104). State-only evidence used to falsify that sentence.
fn fail_evidence_names_its_fix(evidence: &str) -> bool {
    const ACTIONABLE: &[&str] = &[
        "--root",
        "install",
        "create",
        "run `",
        "cargo init",
        "check permissions",
    ];
    // Only the repair clause after `;` counts. A path such as `/tmp/create`
    // must not satisfy the helper by itself.
    let repair = evidence.rsplit_once("; ").map_or("", |(_, rest)| rest);
    !repair.is_empty() && ACTIONABLE.iter().any(|marker| repair.contains(marker))
}

fn assert_fail_checks_name_their_fix(report: &DoctorReport) -> Result<(), String> {
    let fails: Vec<&DoctorCheck> = report
        .checks
        .iter()
        .filter(|check| check.status == DoctorCheckStatus::Fail)
        .collect();
    if fails.is_empty() {
        return Err(format!("expected at least one Fail check: {report:?}"));
    }
    for check in fails {
        let evidence = check.evidence.as_deref().unwrap_or_default();
        if !fail_evidence_names_its_fix(evidence) {
            return Err(format!(
                "{} fail evidence must name a fix so DOCTOR_FAILED_LINE stays true: {evidence:?}",
                check.name
            ));
        }
    }
    Ok(())
}

#[test]
fn fail_evidence_helper_rejects_the_old_state_only_lines() {
    assert!(
        !fail_evidence_names_its_fix("no Cargo.toml found at ."),
        "the pre-#5104 cargo_toml line named only state"
    );
    assert!(
        !fail_evidence_names_its_fix("root directory does not exist at /tmp/absent"),
        "the pre-#5104 missing-root line named only state"
    );
    assert!(
        !fail_evidence_names_its_fix("no Cargo.toml found at /tmp/create"),
        "a path that happens to contain an actionable verb is still state-only"
    );
    assert!(fail_evidence_names_its_fix(
        "no Cargo.toml found at .; pass `--root <dir>` to target a crate or run `cargo init` in the selected root to create a package"
    ));
    assert!(fail_evidence_names_its_fix(
        "root directory does not exist at /tmp/absent; create the directory or pass an existing path with `--root`"
    ));
}

/// #5104: a missing root's `!` line must name the repair, not only the
/// state, so the closing sentence is true when the reader looks up.
#[test]
fn missing_root_fail_line_names_the_fix() -> Result<(), String> {
    let missing = unique_test_dir("doctor-5104-missing-root").join("absent");
    assert!(!missing.exists(), "fixture root must stay missing");
    let report = evaluate_doctor_core(&missing, &[]);
    let root = check(&report, "root_directory")?;
    if root.name != "root_directory" || root.status != DoctorCheckStatus::Fail {
        return Err(format!(
            "JSON check id and fail status must stay unchanged: {root:?}"
        ));
    }
    let evidence = root.evidence.as_deref().unwrap_or_default();
    if !evidence.starts_with("root directory does not exist at")
        || !evidence.contains("create the directory")
        || !evidence.contains("`--root`")
    {
        return Err(format!(
            "missing-root fail evidence must keep the state and name the fix: {evidence:?}"
        ));
    }
    assert_fail_checks_name_their_fix(&report)?;
    let rendered = report.render_text();
    if !rendered.contains(&format!("! {evidence}")) || !rendered.contains(DOCTOR_FAILED_LINE) {
        return Err(format!(
            "human render must keep the ! line and closing claim: {rendered}"
        ));
    }
    Ok(())
}

/// #5104: `cargo_toml` fail used to name only the missing manifest.
/// The common confused-user shape is a multi-crate repo whose selected
/// root has no Cargo.toml; the line must say `--root` or `cargo init`.
#[test]
fn cargo_toml_fail_line_names_the_fix() -> Result<(), String> {
    let root = doctor_scope_root(
        "doctor-5104-no-manifest",
        &[("src/lib.rs", "pub fn f() {}\n")],
    )?;
    isolate_as_git_root(&root)?;
    let (report, _probed) = evaluate_without_rust_toolchain(&root, &[LanguageId::Rust]);
    let cargo_toml = check(&report, "cargo_toml")?;
    let result = (|| {
        if cargo_toml.name != "cargo_toml" || cargo_toml.status != DoctorCheckStatus::Fail {
            return Err(format!(
                "JSON check id and fail status must stay unchanged: {cargo_toml:?}"
            ));
        }
        let evidence = cargo_toml.evidence.as_deref().unwrap_or_default();
        if !evidence.starts_with("no Cargo.toml found at")
            || !evidence.contains("`--root <dir>`")
            || !evidence.contains("cargo init")
            || !evidence.contains("in the selected root")
        {
            return Err(format!(
                "cargo_toml fail evidence must keep the state and name the fix: {evidence:?}"
            ));
        }
        assert_fail_checks_name_their_fix(&report)?;
        let rendered = report.render_text();
        if !rendered.contains(&format!("! {evidence}")) || !rendered.contains(DOCTOR_FAILED_LINE) {
            return Err(format!(
                "human render must keep the ! line and closing claim: {rendered}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn doctor_first_command_prefers_saved_diff_when_git_cannot_run() -> Result<(), String> {
    let mut probed = false;
    assert_eq!(
        DoctorFirstCommand::resolve(false, || {
            probed = true;
            false
        }),
        DoctorFirstCommand::SavedDiff
    );
    assert!(!probed, "a gitless doctor must not probe the worktree");
    assert_eq!(
        DoctorFirstCommand::resolve(true, || true),
        DoctorFirstCommand::Worktree
    );
    assert_eq!(
        DoctorFirstCommand::resolve(true, || false),
        DoctorFirstCommand::DefaultCheck
    );
    assert_eq!(
        DoctorFirstCommand::SavedDiff.command_line(),
        Some(DoctorFirstCommand::SAVED_DIFF_LINE)
    );
    assert_eq!(
        DoctorFirstCommand::OutsideGit.command_line(),
        None,
        "a refused repository recommends no git-backed command"
    );
    assert_eq!(
        DoctorFirstCommand::DefaultCheck.command_line_for_root(Path::new("."))?,
        "ripr check"
    );
    // `/work/...` is absolute only on Unix; Windows needs a drive.
    #[cfg(unix)]
    {
        assert_eq!(
            DoctorFirstCommand::SavedDiff.command_line_for_root(Path::new("/work/app"))?,
            "ripr check --root /work/app --diff PATH"
        );
        assert_eq!(
            DoctorFirstCommand::Worktree.command_line_for_root(Path::new("/work/my app"))?,
            "ripr check --root '/work/my app'"
        );
        assert_eq!(
            DoctorFirstCommand::recommendation_lines(
                DoctorFirstCommand::DefaultCheck.command_line_for_root(Path::new("/work/my app"))
            ),
            ["- Recommended first command: ripr check --root '/work/my app'"],
            "a form PowerShell reads unchanged prints once"
        );
        assert_eq!(
            DoctorFirstCommand::recommendation_lines(
                DoctorFirstCommand::SavedDiff.command_line_for_root(Path::new("/work/it's app"))
            ),
            [
                r"- Recommended first command: ripr check --root '/work/it'\''s app' --diff PATH",
                "- Recommended first command (PowerShell): ripr check --root '/work/it''s app' --diff PATH",
            ],
            "an apostrophe escapes differently in PowerShell"
        );
        assert_eq!(
            DoctorFirstCommand::OutsideGit.recommendation_lines_for(Path::new("/work/it's app")),
            [
                r"- Recommended first command: fix the Git check above, or explore the repository without Git history: `ripr pilot --root '/work/it'\''s app'`",
                "- Recommended first command (PowerShell): fix the Git check above, or explore the repository without Git history: `ripr pilot --root '/work/it''s app'`",
            ],
            "the whole-repository pilot route quotes and translates like the runnable ones"
        );
        // #5252 item 3: no check command can run against a root that is
        // not there, so the recovery action is the recommendation. The old
        // pin named `ripr check --root <missing>`, which fails the same
        // way doctor just did; the guidance line below it was the only
        // actionable half.
        assert_eq!(
            DoctorFirstCommand::MissingRoot.recommendation_lines_for(Path::new("/work/missing")),
            [
                "- Recommended first command: The selected root does not exist; rerun with \
                     `--root <path>` naming an existing repository directory",
            ],
            "a missing root recommends its recovery action, not a failing check"
        );
    }
    // Host-independent twin of the Unix pin above: a missing root
    // recommends its recovery action on every platform (#5252 item 3).
    let missing = unique_test_dir("missing-root-guidance").join("absent");
    assert!(!missing.exists(), "fixture root must stay missing");
    let lines = DoctorFirstCommand::MissingRoot.recommendation_lines_for(&missing);
    assert_eq!(
        lines.len(),
        1,
        "a missing root recommends one recovery line, not a command plus guidance: {lines:?}"
    );
    assert!(
        lines[0].starts_with("- Recommended first command: "),
        "unexpected recommendation shape: {lines:?}"
    );
    assert!(
        lines[0].contains("does not exist") && lines[0].contains("rerun with `--root <path>`"),
        "the recovery line must name the state and the fix: {lines:?}"
    );
    assert!(
        !lines[0].contains("ripr check"),
        "no check command can run against a missing root: {lines:?}"
    );
    let file_root_dir = unique_test_dir("missing-root-guidance-file");
    std::fs::create_dir_all(&file_root_dir)
        .map_err(|error| format!("create file-root fixture: {error}"))?;
    let file_root = file_root_dir.join("Cargo.toml");
    std::fs::write(&file_root, "[package]\nname = \"file-root\"\n")
        .map_err(|error| format!("write file-root fixture: {error}"))?;
    let file_guidance = DoctorFirstCommand::MissingRoot.recommendation_lines_for(&file_root);
    let _ = std::fs::remove_dir_all(&file_root_dir);
    if file_guidance
        .iter()
        .all(|line| !line.contains("exists but is not a directory"))
        || file_guidance
            .iter()
            .any(|line| line.contains("does not exist"))
    {
        return Err(format!(
            "a file root must get not-a-directory guidance, not missing-path guidance: {file_guidance:?}"
        ));
    }
    let existing_dir = unique_test_dir("missing-root-guidance-dir");
    std::fs::create_dir_all(&existing_dir)
        .map_err(|error| format!("create directory-root fixture: {error}"))?;
    let directory_guidance =
        DoctorFirstCommand::MissingRoot.recommendation_lines_for(&existing_dir);
    let _ = std::fs::remove_dir_all(&existing_dir);
    if directory_guidance
        .iter()
        .any(|line| line.contains("does not exist") || line.contains("is not a directory"))
    {
        return Err(format!(
            "MissingRoot re-classifying an existing directory must not claim it is absent or a file: {directory_guidance:?}"
        ));
    }
    // An unavailable relative root is bound to the producing directory,
    // but `..` must retain filesystem traversal rather than lexical cleanup.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let relative_root = Path::new("..").join(format!(
        "ripr-doctor-missing-{}-{nonce}",
        std::process::id()
    ));
    let bound = std::env::current_dir()
        .map_err(|error| error.to_string())?
        .join(&relative_root);
    assert!(!bound.exists(), "fixture root must remain unavailable");
    let relative = DoctorFirstCommand::DefaultCheck.command_line_for_root(&relative_root)?;
    assert_eq!(
        relative,
        format!(
            "ripr check --root {}",
            crate::agent::loop_commands::shell_arg(&human_path(&bound))
        )
    );

    let mut missing_git = DoctorReport::new(".");
    missing_git.add_check(
        "tool_git",
        DoctorStatus::Fail,
        Some(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE.to_string()),
    );
    assert!(!git_tool_can_run(&missing_git));
    assert_eq!(
        DoctorFirstCommand::resolve(git_tool_can_run(&missing_git), || true),
        DoctorFirstCommand::SavedDiff,
        "a dirty tree cannot win over a missing git binary"
    );

    let mut git_ok = DoctorReport::new(".");
    git_ok.add_check(
        "tool_git",
        DoctorStatus::Pass,
        Some("git version 2.43.0".to_string()),
    );
    assert!(git_tool_can_run(&git_ok));
    assert!(!git_tool_can_run(&DoctorReport::new(".")));
    Ok(())
}

/// The report states decide before any probe runs, and a missing git
/// binary still outranks the repository state (#4735).
#[test]
fn doctor_first_command_report_states_decide_before_probes() {
    // A missing root keeps a runnable recovery route (#5010) but is never
    // probed for work-tree changes (#4531): the raw probe failure would
    // only restate what the failing root_directory check already names.
    let mut probed = false;
    let mut missing_root_gitless = DoctorReport::new(".");
    missing_root_gitless.add_check(
        "root_directory",
        DoctorStatus::Fail,
        Some("root directory does not exist".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&missing_root_gitless, || {
            probed = true;
            true
        }),
        DoctorFirstCommand::MissingRoot,
        "a missing root recommends recovery even when git cannot run: the --diff route renders with the same explicit --root, which ensure_command_root rejects before the diff is read"
    );
    let mut file_root_gitless = DoctorReport::new(".");
    file_root_gitless.add_check(
        "root_directory",
        DoctorStatus::Fail,
        Some("root is not a directory".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&file_root_gitless, || {
            probed = true;
            true
        }),
        DoctorFirstCommand::MissingRoot,
        "a file root recommends recovery even when git cannot run"
    );
    let mut missing_root_git = DoctorReport::new(".");
    missing_root_git.add_check(
        "root_directory",
        DoctorStatus::Fail,
        Some("root directory does not exist".to_string()),
    );
    missing_root_git.add_check(
        "tool_git",
        DoctorStatus::Pass,
        Some("git version 2.43.0".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&missing_root_git, || {
            probed = true;
            true
        }),
        DoctorFirstCommand::MissingRoot,
        "a missing root renders its lossless spelling plus --root guidance, without probing"
    );
    assert!(!probed, "a missing root must not probe the work tree");

    let pass = |report: &mut DoctorReport, name: &str| {
        report.add_check(name, DoctorStatus::Pass, Some("ok".to_string()));
    };
    let mut refused = DoctorReport::new(".");
    pass(&mut refused, "root_directory");
    pass(&mut refused, "tool_git");
    refused.add_check(
        "git_repository",
        DoctorStatus::Fail,
        Some("refused".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&refused, || false),
        DoctorFirstCommand::OutsideGit,
        "a non-repository root gets pilot exploration, not a check that cannot run"
    );

    // A git binary that cannot run outranks the repository state (#4735):
    // `--diff PATH` does not need git.
    let mut gitless = DoctorReport::new(".");
    pass(&mut gitless, "root_directory");
    gitless.add_check(
        "tool_git",
        DoctorStatus::Fail,
        Some("not found".to_string()),
    );
    gitless.add_check(
        "git_repository",
        DoctorStatus::Fail,
        Some("refused".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&gitless, || true),
        DoctorFirstCommand::SavedDiff
    );

    let mut healthy = DoctorReport::new(".");
    pass(&mut healthy, "root_directory");
    pass(&mut healthy, "tool_git");
    pass(&mut healthy, "git_repository");
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&healthy, || true),
        DoctorFirstCommand::Worktree
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&healthy, || false),
        DoctorFirstCommand::DefaultCheck
    );

    let mut invalid = DoctorReport::new(".");
    pass(&mut invalid, "root_directory");
    pass(&mut invalid, "tool_git");
    pass(&mut invalid, "git_repository");
    invalid.add_check(
        "config",
        DoctorStatus::Fail,
        Some("invalid ripr.toml".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&invalid, || false),
        DoctorFirstCommand::InvalidConfig,
        "a failing config check must not recommend ripr check"
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&invalid, || true),
        DoctorFirstCommand::InvalidConfig,
        "invalid config outranks a dirty worktree first command"
    );
    assert!(DoctorFirstCommand::InvalidConfig.command_line().is_none());

    let mut missing_manifest = DoctorReport::new(".");
    pass(&mut missing_manifest, "root_directory");
    pass(&mut missing_manifest, "tool_git");
    pass(&mut missing_manifest, "git_repository");
    missing_manifest.add_check(
        "cargo_toml",
        DoctorStatus::Fail,
        Some("no Cargo.toml found".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&missing_manifest, || false),
        DoctorFirstCommand::FailedPrerequisites,
        "a cargo_toml failure must not recommend ripr check"
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&missing_manifest, || true),
        DoctorFirstCommand::FailedPrerequisites,
        "a cargo_toml failure outranks a dirty worktree first command"
    );
    assert!(
        DoctorFirstCommand::FailedPrerequisites
            .command_line()
            .is_none()
    );

    let mut runtime_fail = DoctorReport::new(".");
    pass(&mut runtime_fail, "root_directory");
    pass(&mut runtime_fail, "tool_git");
    pass(&mut runtime_fail, "git_repository");
    pass(&mut runtime_fail, "cargo_toml");
    runtime_fail.add_runtime_probe(
        "python",
        "python3",
        DoctorStatus::Fail,
        "python3 not available",
        true,
        "install python3",
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&runtime_fail, || false),
        DoctorFirstCommand::FailedPrerequisites,
        "a required runtime failure must not recommend ripr check"
    );

    let mut gitless_missing_manifest = DoctorReport::new(".");
    pass(&mut gitless_missing_manifest, "root_directory");
    gitless_missing_manifest.add_check(
        "tool_git",
        DoctorStatus::Fail,
        Some("not found".to_string()),
    );
    gitless_missing_manifest.add_check(
        "cargo_toml",
        DoctorStatus::Fail,
        Some("no Cargo.toml found".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&gitless_missing_manifest, || true),
        DoctorFirstCommand::FailedPrerequisites,
        "a cargo_toml failure outranks SavedDiff: check --diff still needs the crate"
    );
    let mut non_git_missing_manifest = DoctorReport::new(".");
    pass(&mut non_git_missing_manifest, "root_directory");
    pass(&mut non_git_missing_manifest, "tool_git");
    non_git_missing_manifest.add_check(
        "git_repository",
        DoctorStatus::Fail,
        Some("refused".to_string()),
    );
    non_git_missing_manifest.add_check(
        "cargo_toml",
        DoctorStatus::Fail,
        Some("no Cargo.toml found".to_string()),
    );
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&non_git_missing_manifest, || false),
        DoctorFirstCommand::OutsideGit,
        "empty/non-git roots keep pilot exploration even when cargo_toml failed"
    );
}

/// #5259: a repository with no commits passes `git_repository` (it is a
/// real work tree) but cannot resolve a diff base, so the evaluation
/// records the advisory `git_head` check and the first command names the
/// commit-first repair with pilot exploration, never a
/// diff-scoped `ripr check` that would exit 2 there.
#[test]
fn unborn_head_repository_is_advised_and_not_sent_to_ripr_check() -> Result<(), String> {
    let root = doctor_scope_root(
        "unborn-head",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    git_in(&root, &["init", "."])?;
    // Fixture check: HEAD really is unborn (no commits yet). Status, not
    // spawn success — `git rev-parse --verify` exits nonzero there.
    let head_resolves = crate::git::run_git_output_with_deadline(
        &root,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        Some(DOCTOR_TOOL_TIMEOUT),
    )
    .is_ok_and(|output| output.status.success());
    if head_resolves {
        let _ = std::fs::remove_dir_all(&root);
        return Err("fixture: expected an unborn HEAD".to_string());
    }
    let report = evaluate_doctor_core_with_config(&root, &[LanguageId::Rust]).report;
    let git_repository = check(&report, "git_repository")?;
    let head = check(&report, "git_head")?;
    let passed = git_repository.status == DoctorCheckStatus::Pass;
    let _ = std::fs::remove_dir_all(&root);
    if !passed {
        return Err(format!(
            "fixture work-tree check failed: {git_repository:?}"
        ));
    }
    if head.status != DoctorCheckStatus::Advisory {
        return Err(format!(
            "an unborn HEAD must be the advisory git_head check: {head:?}"
        ));
    }
    if !head
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.contains("no commits yet"))
    {
        return Err(format!(
            "git_head evidence must name the commit-first path: {head:?}"
        ));
    }
    // Advisory never fails the run...
    if doctor_report_result(&report).is_err() {
        return Err("an advisory git_head check must not fail the doctor run".to_string());
    }
    // ...but it reroutes the first command away from the failing check.
    let first = DoctorFirstCommand::resolve_for_report(&report, || false);
    if first != DoctorFirstCommand::UnbornHead {
        return Err(format!("expected UnbornHead, got {first:?}"));
    }
    Ok(())
}

/// Fixture construction is not the behavior under test, so it gets a
/// deadline a loaded host can meet; doctor's own probes keep theirs.
const FIXTURE_GIT_DEADLINE: Duration = Duration::from_mins(2);

/// A committed fixture for the default-base tests: one commit on
/// `branch`, no remote. Asserts each Git step, since `git_in` reports
/// only spawn failures.
fn committed_fixture(label: &str, branch: &str) -> Result<std::path::PathBuf, String> {
    let root = doctor_scope_root(
        label,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub fn f() {}\n"),
        ],
    )?;
    let head = format!("refs/heads/{branch}");
    for args in [
        &["init", "."][..],
        &["symbolic-ref", "HEAD", head.as_str()],
        &["add", "-A"],
        &[
            "-c",
            "user.name=ripr",
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "init",
        ],
    ] {
        let output =
            crate::git::run_git_output_with_deadline(&root, args, Some(FIXTURE_GIT_DEADLINE))
                .map_err(|error| format!("fixture git {args:?}: {error}"))?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "fixture git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    Ok(root)
}

/// The first command doctor selects for `root`, with the
/// `git_default_base` check when one was recorded.
fn default_base_verdict(
    root: &std::path::Path,
) -> Result<(DoctorFirstCommand, Option<DoctorCheck>), String> {
    let report = evaluate_doctor_core_with_config(root, &[LanguageId::Rust]).report;
    if check(&report, "git_repository")?.status != DoctorCheckStatus::Pass {
        return Err("fixture: expected a Git work tree".to_string());
    }
    if doctor_report_result(&report).is_err() {
        return Err("an advisory base check must not fail the doctor run".to_string());
    }
    let base = report
        .checks
        .iter()
        .find(|check| check.name == "git_default_base")
        .cloned();
    Ok((
        DoctorFirstCommand::resolve_for_report(&report, || false),
        base,
    ))
}

/// `HEAD` resolves but no default base does (the branch is `trunk` and
/// there is no remote): a bare `ripr check` stops there, so doctor must
/// record the loader's own reason and not recommend that command. The
/// same repository on `main` is the control: it resolves a default base,
/// records no advisory and keeps `ripr check`.
#[test]
fn unresolvable_default_base_is_advised_and_not_sent_to_bare_ripr_check() -> Result<(), String> {
    let trunk = committed_fixture("no-default-base", "trunk")?;
    let expected = crate::analysis::resolve_effective_base(&trunk, None, None).err();
    let verdict = default_base_verdict(&trunk);
    let _ = std::fs::remove_dir_all(&trunk);
    let expected = expected.ok_or("fixture: `ripr check` must have no default base on `trunk`")?;
    let (first, base) = verdict?;
    let base = base.ok_or("a repository with no default base must record git_default_base")?;
    if base.status != DoctorCheckStatus::Advisory {
        return Err(format!("git_default_base must be advisory: {base:?}"));
    }
    // The evidence is the message `ripr check` itself prints there.
    if !base
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.ends_with(expected.as_str()))
    {
        return Err(format!(
            "git_default_base must carry the loader's message {expected:?}: {base:?}"
        ));
    }
    if first != DoctorFirstCommand::NoDefaultBase {
        return Err(format!("expected NoDefaultBase, got {first:?}"));
    }

    let main = committed_fixture("default-base-main", "main")?;
    let verdict = default_base_verdict(&main);
    let _ = std::fs::remove_dir_all(&main);
    let (first, base) = verdict?;
    if base.is_some() || first != DoctorFirstCommand::DefaultCheck {
        return Err(format!(
            "a repository on `main` resolves its default base: {first:?} {base:?}"
        ));
    }
    Ok(())
}

/// The CI default: a depth-1 detached checkout of one commit, with no
/// base branch fetched. Doctor names the shallow clone and its fetch
/// repair instead of recommending a `ripr check` that exits 2.
#[test]
fn shallow_checkout_without_a_base_branch_is_advised() -> Result<(), String> {
    let source = committed_fixture("shallow-source", "main")?;
    // A second commit, so depth 1 really truncates history.
    std::fs::write(source.join("src/lib.rs"), "pub fn g() {}\n")
        .map_err(|err| format!("fixture write: {err}"))?;
    let shallow = doctor_scope_root("shallow-checkout", &[])?;
    let source_arg = source.to_string_lossy().into_owned();
    let steps: [(&std::path::Path, &[&str]); 4] = [
        (
            &source,
            &[
                "-c",
                "user.name=ripr",
                "-c",
                "user.email=ripr@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-am",
                "second",
            ],
        ),
        (&shallow, &["init", "."]),
        (
            &shallow,
            &["fetch", "--depth=1", source_arg.as_str(), "main"],
        ),
        (&shallow, &["checkout", "--detach", "FETCH_HEAD"]),
    ];
    let mut failure = None;
    for (dir, args) in steps {
        // The local `fetch` goes through the trusted fixture runner, which
        // allows the `file` transport ripr's own git calls refuse (#17489).
        let ran = if args.first() == Some(&"fetch") {
            crate::testing::fixture_git::fixture_git_ok(dir, args).is_ok()
        } else {
            crate::git::run_git_output_with_deadline(dir, args, Some(FIXTURE_GIT_DEADLINE))
                .is_ok_and(|output| output.status.success())
        };
        if !ran {
            failure = Some(format!("fixture git {args:?} failed"));
            break;
        }
    }
    let is_shallow = git_in(&shallow, &["rev-parse", "--is-shallow-repository"]);
    let verdict = default_base_verdict(&shallow);
    let _ = std::fs::remove_dir_all(&source);
    let _ = std::fs::remove_dir_all(&shallow);
    if let Some(failure) = failure {
        return Err(failure);
    }
    if is_shallow?.as_str() != "true" {
        return Err("fixture: expected a shallow repository".to_string());
    }
    let (first, base) = verdict?;
    let evidence = base
        .and_then(|check| check.evidence)
        .ok_or("a shallow checkout with no base must record git_default_base")?;
    for needle in ["shallow clone", "git fetch --unshallow", "fetch-depth: 0"] {
        if !evidence.contains(needle) {
            return Err(format!("evidence {evidence:?} misses {needle:?}"));
        }
    }
    if first != DoctorFirstCommand::NoDefaultBase {
        return Err(format!("expected NoDefaultBase, got {first:?}"));
    }
    Ok(())
}

/// The NoDefaultBase recommendation names a base that resolves here, bound
/// to the diagnosed root exactly as the default check is; it never prints a
/// placeholder or the bare `ripr check` that stops there (#17363 item 10).
#[test]
fn no_default_base_recommendation_names_explicit_base_bound_to_root() -> Result<(), String> {
    let root = committed_fixture("no-default-base-rec", "trunk")?;
    let mut report = DoctorReport::new(&root.display().to_string());
    report.no_default_base = Some(crate::analysis::no_default_base_step(
        &root,
        Some(FIXTURE_GIT_DEADLINE),
    ));
    let first_commit = DoctorFirstCommand::NoDefaultBase.command_line_for_report(&report, &root);
    let first_commit_lines =
        DoctorFirstCommand::NoDefaultBase.recommendation_lines_for_report(&report, &root);
    let default = DoctorFirstCommand::DefaultCheck.command_line_for_root(&root);
    let _ = std::fs::remove_dir_all(&root);
    let (first_commit, default) = (first_commit?, default?);
    if !default.starts_with("ripr check --root ") {
        return Err(format!(
            "fixture: a non-`.` root must be bound: {default:?}"
        ));
    }
    if first_commit != format!("{default} --base HEAD --worktree") {
        return Err(format!(
            "the explicit-base check must bind the same root: {first_commit:?}"
        ));
    }
    if first_commit_lines.first() != Some(&format!("- Recommended first command: {first_commit}"))
        || !first_commit_lines.iter().any(|line| {
            line.contains("this branch has one commit")
                && line.contains(&format!("run `{default} --base HEAD~1`"))
        })
    {
        return Err(format!("unexpected recommendation: {first_commit_lines:?}"));
    }
    Ok(())
}

/// The stored step never reaches the JSON document.
#[test]
fn no_default_base_step_is_not_serialized() -> Result<(), String> {
    let mut report = DoctorReport::new(".");
    let without = report.render_json()?;
    report.no_default_base = Some(crate::analysis::NoDefaultBaseStep::LastCommit);
    let with = report.render_json()?;
    if with != without {
        return Err(format!("JSON changed: {with}"));
    }
    Ok(())
}

/// With nothing to name (Git does not answer for the root), no command is
/// printed and the line points at the check above.
#[test]
fn no_default_base_without_an_established_base_names_no_command() -> Result<(), String> {
    let fixture = doctor_scope_root("no-default-base-unknown", &[])?;
    let root = fixture.join("absent");
    let mut report = DoctorReport::new(&root.display().to_string());
    report.no_default_base = Some(crate::analysis::no_default_base_step(
        &root,
        Some(FIXTURE_GIT_DEADLINE),
    ));
    let command = DoctorFirstCommand::NoDefaultBase.command_line_for_report(&report, &root);
    let lines = DoctorFirstCommand::NoDefaultBase.recommendation_lines_for_report(&report, &root);
    let _ = std::fs::remove_dir_all(&fixture);
    let command = command?;
    if !command.is_empty() {
        return Err(format!("no base is established: {command:?}"));
    }
    if lines
        != [
            "- Recommended first command: follow the Git check above, then rerun `ripr doctor`"
                .to_string(),
        ]
    {
        return Err(format!("unexpected recommendation: {lines:?}"));
    }
    Ok(())
}

/// An unanswered probe must not add a false unborn advisory.
#[test]
fn unborn_head_verdict_claims_nothing_when_the_probe_never_answered() -> Result<(), String> {
    let root = doctor_scope_root("unanswered-head", &[])?;
    git_in(&root, &["init", "."])?;
    let state = crate::analysis::probe_head_ref_state(&root, Some(Duration::ZERO));
    let _ = std::fs::remove_dir_all(&root);
    if !matches!(state, crate::analysis::HeadRefState::Unknown) {
        return Err("an unanswered probe must not claim an unborn HEAD".to_string());
    }
    Ok(())
}

/// #5259: the UnbornHead recommendation names the commit-first repair
/// and keeps whole-repository pilot exploration runnable now, with the
/// root bound exactly as the other recommendations bind it.
#[test]
fn unborn_head_recommendation_names_commit_first_and_pilot() -> Result<(), String> {
    let root = doctor_scope_root("unborn-head-rec", &[])?;
    let lines = DoctorFirstCommand::UnbornHead.recommendation_lines_for(&root);
    let _ = std::fs::remove_dir_all(&root);
    let first = lines
        .first()
        .ok_or("the unborn-head recommendation must render")?;
    for needle in [
        "no commits yet",
        "has no base to diff",
        "commit once first",
        // #16959: the one route doctor, check and pilot all print.
        "analyze the files you have `git add`-ed, as they are now in the working tree, with `ripr check --root",
        "--base HEAD --worktree`, or commit once first",
        // Canonical whole-repo route (domain::next_action): pilot.
        "ripr pilot --root",
    ] {
        if !first.contains(needle) {
            return Err(format!("recommendation {first:?} misses {needle:?}"));
        }
    }
    if !first.contains(&format!("--root {}", human_path(&root))) {
        return Err(format!(
            "recommendation must bind the diagnosed root: {first:?}"
        ));
    }
    Ok(())
}
/// absolute path must fail closed with actionable evidence, independent
/// of what happens to be (or not be) on the host's PATH.
#[test]
fn doctor_tool_check_fails_closed_for_guaranteed_missing_tool() {
    let missing = std::env::temp_dir().join(format!(
        "ripr-doctor-missing-tool-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let missing_str = missing.to_string_lossy().into_owned();
    let (status, evidence) = doctor_tool_check(&missing_str);
    assert_eq!(status, DoctorStatus::Fail);
    assert!(
        evidence.ends_with("not available"),
        "unexpected evidence for missing tool: {evidence:?}"
    );
}

/// A doctor probe runs with rustup auto-install off (#4734), even when
/// the caller's environment turned it on: `cargo --version` in a
/// checkout pinning a missing toolchain must not download it.
#[cfg(unix)]
#[test]
fn doctor_tool_probe_forbids_rustup_auto_install() {
    let mut command = doctor_tool_command("sh");
    command
        .args(["-c", "echo \"auto=${RUSTUP_AUTO_INSTALL-unset}\""])
        .env("RUSTUP_AUTO_INSTALL", "1");
    let result = doctor_tool_check_with_command("cargo", command, DOCTOR_TOOL_TIMEOUT, None);
    assert_eq!(result.status, DoctorStatus::Pass);
    assert_eq!(result.evidence, "auto=0");
}

/// A tool that runs and exits non-zero is present, so doctor names the
/// exit and the tool's own `error:` line, skipping a leading `warn:`,
/// instead of "not available" (#4734).
#[cfg(unix)]
#[test]
fn doctor_tool_nonzero_exit_names_the_tool_error() {
    let mut command = doctor_tool_command("sh");
    command.args([
        "-c",
        "printf '\\nwarn: both rust-toolchain and rust-toolchain.toml exist\\nerror: toolchain 1.81.0 is not installed\\nhelp: run rustup\\n' >&2; exit 1",
    ]);
    let result = doctor_tool_check_with_command("rustc", command, DOCTOR_TOOL_TIMEOUT, None);
    assert_eq!(result.status, DoctorStatus::Fail);
    assert_eq!(
        result.evidence,
        "rustc --version failed (exit status: 1): error: toolchain 1.81.0 is not installed"
    );
}

/// A Python probe that dies with a traceback is named by the traceback's
/// last line (the exception), not its uninformative first line.
#[cfg(unix)]
#[test]
fn doctor_tool_traceback_names_the_exception_line() {
    let mut command = doctor_tool_command("sh");
    command.args([
        "-c",
        "printf 'Traceback (most recent call last):\\n  File \"<string>\", line 1, in <module>\\nModuleNotFoundError: No module named %spytest%s\\n' \"'\" \"'\" >&2; exit 1",
    ]);
    let result =
        doctor_tool_check_with_command("python -m pytest", command, DOCTOR_TOOL_TIMEOUT, None);
    assert_eq!(result.status, DoctorStatus::Fail);
    assert_eq!(
        result.evidence,
        "python -m pytest --version failed (exit status: 1): ModuleNotFoundError: No module named 'pytest'"
    );
}

/// A missing pytest module reads as "not installed" with the command it
/// blocks; any other failure keeps the producer evidence.
#[test]
fn pytest_probe_failure_names_a_missing_module_plainly() {
    for evidence in [
        "python -m pytest --version failed (exit status: 1): ModuleNotFoundError: No module named 'pytest'",
        "python -m pytest --version failed (exit status: 1): /usr/bin/python3: No module named pytest",
    ] {
        let plain = pytest_probe_failure_evidence(evidence.to_string());
        assert!(
            plain.starts_with("pytest is not installed for PATH `python`"),
            "{plain}"
        );
        assert!(plain.contains("python -m pytest"), "{plain}");
        assert!(!plain.contains("--version failed"), "{plain}");
    }
    let other = "python -m pytest timed out after 5s".to_string();
    assert_eq!(pytest_probe_failure_evidence(other.clone()), other);
}

#[test]
fn doctor_tool_runner_times_out_and_reaps_child() -> Result<(), String> {
    let mut command = doctor_tool_command(if cfg!(windows) { "powershell" } else { "sh" });
    #[cfg(windows)]
    command.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 5"]);
    #[cfg(not(windows))]
    command.args(["-c", "sleep 5"]);

    match run_doctor_tool(command, Duration::from_millis(20)) {
        Err(DoctorToolRunError::TimedOut) => Ok(()),
        Err(error) => Err(format!("expected timeout, got {error:?}")),
        Ok(_) => Err("timed-out tool unexpectedly completed".into()),
    }
}

#[test]
fn doctor_pipe_drain_keeps_a_bounded_prefix_and_reads_to_eof() -> Result<(), String> {
    let flood = vec![b'x'; 300_000];
    let mut reader = std::io::Cursor::new(flood);
    let kept = drain_doctor_pipe(&mut reader, 1_000).map_err(|err| err.to_string())?;
    if kept.len() != 1_000 {
        return Err(format!(
            "kept {} bytes, expected the 1000-byte cap",
            kept.len()
        ));
    }
    if reader.position() != 300_000 {
        return Err(format!("pipe not drained to EOF: at {}", reader.position()));
    }
    let short = drain_doctor_pipe(std::io::Cursor::new(b"pnpm 9.1.0\n".to_vec()), 1_000)
        .map_err(|err| err.to_string())?;
    if short != b"pnpm 9.1.0\n" {
        return Err("a short version line must be kept whole".to_string());
    }
    Ok(())
}

#[test]
fn doctor_timeout_with_incomplete_cleanup_names_the_leftover_processes() {
    let result = doctor_tool_run_result(
        "pnpm",
        Duration::from_secs(5),
        Err(DoctorToolRunError::CleanupFailed(
            DoctorProbeEnd::TimedOut,
            "job termination failed".to_string(),
        )),
    );
    assert_eq!(result.status, DoctorStatus::Fail);
    assert_eq!(
        result.evidence,
        "pnpm timed out after 5s; ripr could not confirm the probe's processes stopped and some may still be running: job termination failed"
    );
    let plain = doctor_tool_run_result(
        "pnpm",
        Duration::from_secs(5),
        Err(DoctorToolRunError::TimedOut),
    );
    assert_eq!(plain.evidence, "pnpm timed out after 5s");
    // A probe that exited or could not be waited on must not read as a
    // timeout when its cleanup fails.
    let exited = doctor_tool_run_result(
        "pnpm",
        Duration::from_secs(5),
        Err(DoctorToolRunError::CleanupFailed(
            DoctorProbeEnd::Exited,
            "job termination failed".to_string(),
        )),
    );
    assert_eq!(exited.status, DoctorStatus::Fail);
    assert_eq!(
        exited.evidence,
        "pnpm exited; ripr could not confirm the probe's processes stopped and some may still be running: job termination failed"
    );
    let wait_failed = doctor_tool_run_result(
        "pnpm",
        Duration::from_secs(5),
        Err(DoctorToolRunError::CleanupFailed(
            DoctorProbeEnd::WaitFailed,
            "job termination failed".to_string(),
        )),
    );
    assert_eq!(
        wait_failed.evidence,
        "pnpm could not be waited on; ripr could not confirm the probe's processes stopped and some may still be running: job termination failed"
    );
}

/// A doctor probe that times out takes its descendants with it. A
/// Windows `.cmd` shim runs as `cmd.exe /c node ...`; the probe used to
/// kill only the direct child and left the grandchild running. The
/// descendant here holds the inherited pipes the way a shim's node does.
#[cfg(windows)]
#[test]
fn doctor_tool_timeout_terminates_pipe_inheriting_descendants() -> Result<(), String> {
    let marker =
        std::env::temp_dir().join(format!("ripr-doctor-descendant-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let marker_text = marker.display().to_string().replace('\'', "''");
    let mut command = doctor_tool_command("powershell");
    command.args([
        "-NoProfile",
        "-Command",
        &format!(
            "$p = Start-Process -FilePath powershell -ArgumentList @('-NoProfile','-Command','Start-Sleep -Seconds 120') -NoNewWindow -PassThru; Set-Content -LiteralPath '{marker_text}' -Value $p.Id; Wait-Process -Id $p.Id"
        ),
    ]);
    // Same setup budget as the process-owner descendant test.
    let outcome = run_doctor_tool(command, Duration::from_secs(30));
    let written = std::fs::read_to_string(&marker);
    let _ = std::fs::remove_file(&marker);
    if !matches!(outcome, Err(DoctorToolRunError::TimedOut)) {
        return Err(format!("expected a timeout, got {outcome:?}"));
    }
    // A missing marker is a setup failure, not proof of containment.
    let pid: u32 = written
        .map_err(|err| format!("descendant marker was not written: {err}"))?
        .trim()
        .parse()
        .map_err(|err| format!("descendant marker is not a PID: {err}"))?;
    let mut probe = doctor_tool_command("powershell");
    probe.args([
        "-NoProfile",
        "-Command",
        &format!("if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}"),
    ]);
    let alive = run_doctor_tool(probe, Duration::from_secs(30))
        .map_err(|err| format!("liveness probe failed: {err:?}"))?
        .status
        .success();
    if alive {
        return Err(format!(
            "descendant {pid} outlived the doctor probe timeout"
        ));
    }
    Ok(())
}

/// Control 9 (human/JSON agreement from one DTO, #6986): for each recovery
/// state the human `- Safe next action:` line and the JSON document's
/// `canonical_next_action.stop.check_name` come from the same decision,
/// and a runnable first command omits the JSON member and the line alike.
#[test]
fn doctor_json_action_and_human_line_agree_for_each_recovery_state() -> Result<(), String> {
    let root = Path::new(".");
    let base = |failing: &'static str| {
        let mut report = DoctorReport::new(".");
        for name in ["root_directory", "tool_git", "git_repository"] {
            if name != failing {
                report.add_check(name, DoctorStatus::Pass, None);
            }
        }
        if failing != "root_directory" {
            if failing != "cargo_toml" {
                report.add_check("cargo_toml", DoctorStatus::Pass, None);
            }
            if failing != "config" {
                report.add_check("config", DoctorStatus::Pass, None);
            }
        }
        report.add_check(failing, DoctorStatus::Fail, Some("bad".to_string()));
        report
    };
    let cases = [
        (
            "root_directory",
            "- Safe next action: fix the selected root first (see below); no check command can run until it exists",
        ),
        (
            "config",
            "- Safe next action: correct `ripr.toml` so it loads; no check command can run until it does",
        ),
        (
            "cargo_toml",
            "- Safe next action: fix the `!` checks above; no check command can run until they pass",
        ),
    ];
    for (failing, expected_line) in cases {
        let mut report = base(failing);
        report.attach_canonical_next_action(root);
        let first = DoctorFirstCommand::resolve_for_report(&report, || false);
        let line = safe_next_action_recovery_line(&report, first, root)
            .ok_or_else(|| format!("{failing}: recovery state must render a line"))?;
        assert_eq!(line, expected_line, "{failing}");
        let parsed: serde_json::Value = serde_json::from_str(&report.render_json()?)
            .map_err(|e| format!("invalid JSON: {e}"))?;
        let action = &parsed["canonical_next_action"];
        assert_eq!(action["schema_version"], "canonical_next_action.v1");
        assert_eq!(action["stop"]["kind"], "doctor_recovery", "{failing}");
        assert_eq!(action["stop"]["check_name"], failing, "{failing}");
        assert!(
            action["command"].is_null(),
            "{failing}: no runnable command"
        );
        // The JSON member is the exact DTO the line family was chosen from.
        let from_report = report
            .canonical_next_action
            .clone()
            .ok_or_else(|| format!("{failing}: attached action"))?;
        let recomputed = canonical_next_action_for_doctor(&report, first, root)?
            .ok_or_else(|| format!("{failing}: recomputed action"))?;
        assert_eq!(from_report, recomputed, "{failing}");
    }

    // Negative control: a runnable state omits the member and the line.
    let mut healthy = DoctorReport::new(".");
    for name in ["root_directory", "tool_git", "git_repository"] {
        healthy.add_check(name, DoctorStatus::Pass, None);
    }
    healthy.attach_canonical_next_action(root);
    let first = DoctorFirstCommand::resolve_for_report(&healthy, || false);
    assert_eq!(safe_next_action_recovery_line(&healthy, first, root), None);
    let parsed: serde_json::Value =
        serde_json::from_str(&healthy.render_json()?).map_err(|e| format!("invalid JSON: {e}"))?;
    assert!(
        parsed.get("canonical_next_action").is_none(),
        "a runnable first command must not name a recovery action: {parsed}"
    );

    // A non-analysis profile never claims the analysis recovery.
    let mut source_build = base("config");
    source_build.profile = DoctorProfile::SourceBuild;
    source_build.attach_canonical_next_action(root);
    assert!(source_build.canonical_next_action.is_none());
    Ok(())
}

#[test]
fn safe_next_action_line_follows_the_canonical_doctor_decision() -> Result<(), String> {
    let root = Path::new(".");
    let pass = |report: &mut DoctorReport, name: &'static str| {
        report.add_check(name, DoctorStatus::Pass, None);
    };

    let mut config_fail = DoctorReport::new(".");
    pass(&mut config_fail, "root_directory");
    pass(&mut config_fail, "tool_git");
    pass(&mut config_fail, "git_repository");
    config_fail.add_check("config", DoctorStatus::Fail, Some("bad".to_string()));
    let first = DoctorFirstCommand::resolve_for_report(&config_fail, || false);
    let action = canonical_next_action_for_doctor(&config_fail, first, root)?
        .ok_or_else(|| "config failure binds a precise recovery".to_string())?;
    assert_eq!(action.producer(), NextActionProducer::Doctor);
    assert!(matches!(
        action.stop(),
        Some(NextActionStop::DoctorRecovery { check_name, .. }) if check_name == "config"
    ));
    assert_eq!(
        safe_next_action_recovery_line(&config_fail, first, root),
        Some(
            "- Safe next action: correct `ripr.toml` so it loads; no check command can run until it does"
        )
    );

    let mut manifest_fail = DoctorReport::new(".");
    pass(&mut manifest_fail, "root_directory");
    pass(&mut manifest_fail, "tool_git");
    pass(&mut manifest_fail, "git_repository");
    manifest_fail.add_check("cargo_toml", DoctorStatus::Fail, Some("none".to_string()));
    let first = DoctorFirstCommand::resolve_for_report(&manifest_fail, || false);
    let line = safe_next_action_recovery_line(&manifest_fail, first, root);
    assert_eq!(
        line,
        Some(
            "- Safe next action: fix the `!` checks above; no check command can run until they pass"
        )
    );

    let mut missing_root = DoctorReport::new(".");
    missing_root.add_check("root_directory", DoctorStatus::Fail, Some("x".to_string()));
    let first = DoctorFirstCommand::resolve_for_report(&missing_root, || false);
    assert_eq!(first, DoctorFirstCommand::MissingRoot);
    assert_eq!(
        safe_next_action_recovery_line(&missing_root, first, root),
        Some(
            "- Safe next action: fix the selected root first (see below); no check command can run until it exists"
        )
    );

    // Negative control: a runnable first command binds no recovery, so
    // no recovery line is selected and the shared fallback maps the
    // same states to the same family.
    let mut healthy = DoctorReport::new(".");
    pass(&mut healthy, "root_directory");
    pass(&mut healthy, "tool_git");
    pass(&mut healthy, "git_repository");
    for runnable in [
        DoctorFirstCommand::DefaultCheck,
        DoctorFirstCommand::Worktree,
        DoctorFirstCommand::SavedDiff,
        DoctorFirstCommand::OutsideGit,
        DoctorFirstCommand::UnbornHead,
        DoctorFirstCommand::NoDefaultBase,
    ] {
        assert!(canonical_next_action_for_doctor(&healthy, runnable, root)?.is_none());
        assert!(doctor_recovery_for_first_command(runnable, &healthy, root).is_none());
        assert_eq!(
            safe_next_action_recovery_line(&healthy, runnable, root),
            None
        );
    }
    Ok(())
}

fn output_location_base_report() -> DoctorReport {
    let mut report = DoctorReport::new(".");
    for name in ["root_directory", "cargo_toml", "git_repository", "tool_git"] {
        report.add_check(name, DoctorStatus::Pass, None);
    }
    report
}

fn output_location_check(report: &DoctorReport) -> Option<&DoctorCheck> {
    report
        .checks
        .iter()
        .find(|check| check.name == OUTPUT_LOCATION_CHECK)
}

/// #14114: a usable default output tree adds no check, so a healthy
/// report is unchanged: `target` missing, and `target` a real directory.
#[test]
fn output_location_check_is_absent_for_a_usable_output_tree() -> Result<(), String> {
    let root = unique_test_dir("output-location-usable");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let mut report = output_location_base_report();
    add_output_location_check(&mut report, &root, None);
    let missing_target = output_location_check(&report).cloned();
    std::fs::create_dir_all(root.join("target/ripr/cache")).map_err(|error| error.to_string())?;
    add_output_location_check(&mut report, &root, None);
    let real_target = output_location_check(&report).cloned();
    let status = report.status;
    assert_eq!(missing_target, None);
    assert_eq!(real_target, None);
    assert_eq!(status, DoctorStatus::Pass);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #14114: `ripr check` refuses a root whose `target` dangles, so doctor
/// must fail, name the recovery, and withhold the `ripr check` first
/// command. `RIPR_CACHE_DIR` waives the guard for `ripr check`, so it
/// waives the doctor check too.
#[cfg(unix)]
#[test]
fn output_location_check_fails_for_a_dangling_target_link() -> Result<(), String> {
    let root = unique_test_dir("output-location-dangling");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(root.join("no-such-directory"), root.join("target"))
        .map_err(|error| error.to_string())?;
    let guard = crate::atomic_file::ensure_default_output_contained_with(&root, None);

    let mut refused = output_location_base_report();
    add_output_location_check(&mut refused, &root, None);
    let mut waived = output_location_base_report();
    add_output_location_check(&mut waived, &root, Some("/var/cache/ripr"));

    // Fixture premise: this is the state `ripr check` refuses.
    assert!(guard.is_err(), "{guard:?}");
    let check = output_location_check(&refused)
        .ok_or_else(|| format!("no output_location check: {refused:?}"))?;
    assert_eq!(check.status, DoctorCheckStatus::Fail);
    let evidence = check.evidence.as_deref().unwrap_or_default();
    assert!(
        evidence.starts_with("`ripr check` and `ripr pilot` refuse to run here: ")
            && evidence.contains("cannot be resolved")
            && evidence.contains("; replace it with a real directory")
            && evidence.contains("RIPR_CACHE_DIR"),
        "{evidence}"
    );
    assert_eq!(refused.status, DoctorStatus::Fail);
    let first = DoctorFirstCommand::resolve_for_report(&refused, || false);
    assert_eq!(first, DoctorFirstCommand::FailedPrerequisites);
    assert_eq!(first.command_line(), None);
    assert_eq!(
        doctor_recovery_for_first_command(first, &refused, Path::new("."))
            .map(|recovery| recovery.check_name),
        Some(OUTPUT_LOCATION_CHECK.to_string())
    );

    assert_eq!(output_location_check(&waived), None);
    assert_eq!(waived.status, DoctorStatus::Pass);
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&waived, || false),
        DoctorFirstCommand::DefaultCheck
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #14114: pilot refuses the same output location, so a root outside
/// Git or with an unborn `HEAD` must not be sent to pilot exploration.
#[test]
fn output_location_failure_outranks_the_pilot_routes() {
    for name in ["git_repository", "git_head"] {
        let mut report = DoctorReport::new(".");
        for passing in ["root_directory", "cargo_toml", "tool_git"] {
            report.add_check(passing, DoctorStatus::Pass, None);
        }
        if name == "git_head" {
            report.add_check("git_repository", DoctorStatus::Pass, None);
            report.add_advisory_check("git_head", "unborn HEAD".to_string());
        } else {
            report.add_check("git_repository", DoctorStatus::Fail, None);
        }
        let without = DoctorFirstCommand::resolve_for_report(&report, || false);
        assert!(
            matches!(
                without,
                DoctorFirstCommand::OutsideGit | DoctorFirstCommand::UnbornHead
            ),
            "{name}: {without:?}"
        );
        report.add_check(
            OUTPUT_LOCATION_CHECK,
            DoctorStatus::Fail,
            Some("refused".to_string()),
        );
        let first = DoctorFirstCommand::resolve_for_report(&report, || false);
        assert_eq!(first, DoctorFirstCommand::FailedPrerequisites, "{name}");
        assert_eq!(
            doctor_recovery_for_first_command(first, &report, Path::new("."))
                .map(|recovery| recovery.check_name),
            Some(OUTPUT_LOCATION_CHECK.to_string()),
            "{name}"
        );
    }
}

/// #14114: outside a Git work tree, the `git_repository` evidence names
/// `ripr pilot` only while pilot can run. The usable case keeps the
/// shell-quoted pilot command as the control.
#[test]
fn outside_work_tree_evidence_withholds_pilot_when_output_is_refused() {
    let root = Path::new("/work/my app");
    let usable = outside_work_tree_evidence(root, false, false);
    let refused = outside_work_tree_evidence(root, true, false);
    assert!(usable.contains("not inside a Git work tree"), "{usable}");
    let quoted_root = crate::agent::loop_commands::shell_arg(&human_path(root));
    assert!(
        usable.contains(&format!("ripr pilot --root {quoted_root}")),
        "{usable}"
    );
    assert!(refused.contains("not inside a Git work tree"), "{refused}");
    assert!(refused.contains("cannot run here"), "{refused}");
    assert!(!refused.contains("ripr pilot --root"), "{refused}");
    assert!(refused.contains("output location below"), "{refused}");
}

/// #14114: a regular file named `target` is refused on Unix because
/// `target/ripr` cannot be enumerated.
#[cfg(unix)]
#[test]
fn output_location_check_fails_when_target_is_a_regular_file() -> Result<(), String> {
    let root = unique_test_dir("output-location-file");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    std::fs::write(root.join("target"), "x").map_err(|error| error.to_string())?;
    let mut report = output_location_base_report();
    add_output_location_check(&mut report, &root, None);
    let check = output_location_check(&report)
        .ok_or_else(|| format!("no output_location check: {report:?}"))?;
    let evidence = check.evidence.as_deref().unwrap_or_default();
    assert_eq!(check.status, DoctorCheckStatus::Fail);
    assert!(
        evidence.contains("cannot enumerate") && evidence.contains("; "),
        "{evidence}"
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #17269: a root that holds only source ripr does not analyze gets no
/// command, ahead of the Git-state routes that would each recommend one
/// (`--diff PATH` without git, pilot outside a work tree). The Git checks
/// keep their own lines; root and output-location failures still outrank it.
#[test]
fn doctor_no_analyzable_source_outranks_git_state_routes() {
    let skip = || {
        format!(
            "Rust not detected at this root (no Cargo.toml or .rs files); {ONLY_UNANALYZED_SOURCE_MARK}: Go (1 file(s))"
        )
    };
    let mut gitless = DoctorReport::new(".");
    gitless.add_check("root_directory", DoctorStatus::Pass, Some("ok".to_string()));
    gitless.add_skipped_check("cargo_toml", skip());
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&gitless, || false),
        DoctorFirstCommand::NoAnalyzableSource,
        "no git binary must not turn a Go-only root into a `--diff PATH` recommendation"
    );

    let mut outside = DoctorReport::new(".");
    outside.add_check("root_directory", DoctorStatus::Pass, Some("ok".to_string()));
    outside.add_check(
        "tool_git",
        DoctorStatus::Pass,
        Some("git version 2.43.0".to_string()),
    );
    outside.add_check(
        "git_repository",
        DoctorStatus::Fail,
        Some("refused".to_string()),
    );
    outside.add_skipped_check("cargo_toml", skip());
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&outside, || false),
        DoctorFirstCommand::NoAnalyzableSource,
        "outside Git, a Go-only root has nothing for pilot to analyze either"
    );

    let mut missing = DoctorReport::new(".");
    missing.add_check(
        "root_directory",
        DoctorStatus::Fail,
        Some("root directory does not exist".to_string()),
    );
    missing.add_skipped_check("cargo_toml", skip());
    assert_eq!(
        DoctorFirstCommand::resolve_for_report(&missing, || false),
        DoctorFirstCommand::MissingRoot,
        "a root failure still outranks the no-source verdict"
    );
}

/// #17269 follow-up: outside Git, a root that holds only source ripr does
/// not analyze must not be sent to `ripr pilot`, which reads the same source
/// and has nothing to analyze there. A Rust root keeps the pilot route.
#[test]
fn outside_work_tree_evidence_withholds_pilot_for_only_unanalyzed_source() {
    let root = Path::new("/work/go-app");
    let go_only = outside_work_tree_evidence(root, false, true);
    assert!(go_only.contains("not inside a Git work tree"), "{go_only}");
    assert!(!go_only.contains("ripr pilot --root"), "{go_only}");
    assert!(
        go_only.contains("holds only source ripr does not analyze"),
        "{go_only}"
    );
    let rust = outside_work_tree_evidence(root, false, false);
    assert!(rust.contains("ripr pilot --root"), "{rust}");
}

#[test]
fn failed_line_constant_is_the_untimed_failed_line() {
    assert_eq!(
        format!("{}\n", super::doctor_failed_line("")),
        DOCTOR_FAILED_LINE
    );
}
