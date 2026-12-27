#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::{args, unique_command_test_dir};
use super::*;
use crate::process_owner::program_path::{
    is_cwd_path_entry, path_command_candidates, path_command_in,
};

#[test]
fn rust_scope_skip_reason_matches_only_non_rust_scope_reasons() {
    let reason = "Rust not detected at this root (no Cargo.toml or .rs files); in scope: python";
    assert_eq!(
        rust_scope_skip_reason(&format!("cargo check skipped: {reason}")),
        Some(reason)
    );
    assert_eq!(
        rust_scope_skip_reason("Cargo.toml check skipped: Rust is not enabled in [languages]"),
        Some("Rust is not enabled in [languages]")
    );
    // An unusable root keeps its per-check lines.
    assert_eq!(
        rust_scope_skip_reason("cargo check skipped: the root directory does not exist"),
        None
    );
    assert_eq!(rust_scope_skip_reason("git version 2.43.0"), None);
}

#[cfg(feature = "lang-python")]
#[test]
fn pytest_probe_without_venv_routes_python_dash_m_pytest_and_stays_advisory() -> Result<(), String>
{
    let root = unique_command_test_dir("pytest-no-venv");
    std::fs::create_dir_all(&root).map_err(|e| format!("mkdir: {e}"))?;
    std::fs::write(root.join("pyproject.toml"), "[tool.pytest.ini_options]\n")
        .map_err(|e| format!("write: {e}"))?;
    let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
    let mut seen = Vec::new();
    add_language_runtime_probes(
        &root,
        &[LanguageId::Python],
        &[LanguageId::Rust],
        &mut report,
        false,
        |tool| {
            seen.push(tool.to_string());
            if tool == "python -m pytest" {
                (
                    output::doctor::DoctorStatus::Fail,
                    "python -m pytest --version failed (exit status: 1): No module named pytest"
                        .to_string(),
                )
            } else {
                (output::doctor::DoctorStatus::Pass, format!("{tool} ok"))
            }
        },
    );
    assert!(seen.iter().any(|t| t == "python -m pytest"), "{seen:?}");
    assert!(!seen.iter().any(|t| t == "pytest"), "{seen:?}");
    let probe = report
        .runtime_probes
        .iter()
        .find(|p| p.tool == "pytest")
        .ok_or_else(|| "missing pytest probe".to_string())?;
    assert_eq!(probe.status, output::doctor::DoctorStatus::Fail);
    assert!(probe.evidence.contains("No module named pytest"));
    assert!(!probe.required);
    assert_eq!(report.status, output::doctor::DoctorStatus::Pass);
    std::fs::remove_dir_all(&root).map_err(|e| format!("rm: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
#[test]
fn pytest_probe_follows_the_verify_route_interpreter() -> std::io::Result<()> {
    let make = |tag: &str, site: &[&str]| -> std::io::Result<std::path::PathBuf> {
        let root =
            std::env::temp_dir().join(format!("ripr-doctor-venv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let site_dir = root.join(".venv/lib/python3.13/site-packages");
        std::fs::create_dir_all(&site_dir)?;
        std::fs::create_dir_all(root.join(".venv/bin"))?;
        std::fs::write(root.join(".venv/bin/python"), "")?;
        for entry in site {
            std::fs::create_dir_all(site_dir.join(entry))?;
        }
        Ok(root)
    };
    let calls = std::cell::RefCell::new(Vec::<String>::new());
    // PATH python HAS pytest; the venv (what the verify route runs) does not.
    let mut path_pass = |tool: &str| {
        calls.borrow_mut().push(tool.to_string());
        (
            output::doctor::DoctorStatus::Pass,
            "pytest 9.1.1".to_string(),
        )
    };
    let without = make("without", &["pip"])?;
    let (status, evidence) = python_pytest_runtime_probe(&without, &mut path_pass);
    assert_eq!(status, output::doctor::DoctorStatus::Fail);
    assert!(
        evidence.contains("not installed in the project virtualenv"),
        "{evidence}"
    );
    let interp =
        crate::agent::loop_commands::shell_arg(&without.join(".venv/bin/python").to_string_lossy());
    assert!(
        evidence.contains(&format!("`{interp} -m pip install pytest`")),
        "{evidence}"
    );
    // A uv project gets the uv install command.
    std::fs::write(without.join("uv.lock"), "")?;
    let (_, evidence) = python_pytest_runtime_probe(&without, &mut path_pass);
    assert!(
        evidence.contains(&format!("`uv pip install --python {interp} pytest`")),
        "{evidence}"
    );
    // The PATH interpreter is not what the verify route runs.
    assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
    // Venv with pytest passes without consulting PATH python.
    let with = make("with", &["pytest-9.2.0.dist-info", "pytest"])?;
    let (status, evidence) = python_pytest_runtime_probe(&with, &mut path_pass);
    assert_eq!(status, output::doctor::DoctorStatus::Pass);
    assert_eq!(
        evidence,
        "pytest 9.2.0 (project virtualenv `.venv/bin/python -m pytest`)"
    );
    assert!(calls.borrow().is_empty());
    // Unknown venv layout is surfaced as not verified, not as a pass.
    std::fs::write(
        with.join(".venv/pyvenv.cfg"),
        "include-system-site-packages = true\n",
    )?;
    let (status, evidence) = python_pytest_runtime_probe(&with, &mut path_pass);
    assert_eq!(status, output::doctor::DoctorStatus::Fail);
    assert!(evidence.contains("not verified"), "{evidence}");
    // No venv: PATH probe decides and is labelled.
    let none = std::env::temp_dir().join(format!("ripr-doctor-novenv-{}", std::process::id()));
    std::fs::create_dir_all(&none)?;
    let (status, evidence) = python_pytest_runtime_probe(&none, &mut path_pass);
    assert_eq!(status, output::doctor::DoctorStatus::Pass);
    assert_eq!(evidence, "pytest 9.1.1 (PATH `python -m pytest`)");
    assert_eq!(*calls.borrow(), ["python -m pytest"]);
    // #17729: a PATH with no `python` at all names the missing command and
    // the routes that work, not a `python -m pip` install that cannot run.
    let mut never_launched = |tool: &str| {
        (
            output::doctor::DoctorStatus::Fail,
            format!("{tool} not available"),
        )
    };
    let (status, evidence) = python_pytest_runtime_probe(&none, &mut never_launched);
    assert_eq!(status, output::doctor::DoctorStatus::Fail);
    assert!(
        evidence.starts_with("no `python` command on PATH, which the printed verify command runs")
            && evidence.contains("`python3 -m venv .venv`")
            && evidence.contains("with `python3` in place of `python`"),
        "{evidence}"
    );
    // A `python` that launched but cannot import pytest keeps its evidence.
    let mut import_failed = |_: &str| {
        (
            output::doctor::DoctorStatus::Fail,
            "python -m pytest --version failed (exit status: 1): Traceback".to_string(),
        )
    };
    let (_, evidence) = python_pytest_runtime_probe(&none, &mut import_failed);
    assert!(
        evidence.starts_with("python -m pytest --version failed"),
        "{evidence}"
    );
    let _ = std::fs::remove_dir_all(with);
    let _ = std::fs::remove_dir_all(without);
    let _ = std::fs::remove_dir_all(none);
    Ok(())
}

// #17729: with no `python` on PATH the line carries its own routes once and
// drops the generic `python -m pip install pytest` hint, at the same
// advisory severity.
#[cfg(all(not(windows), feature = "lang-python"))]
#[test]
fn missing_path_python_gives_one_route_message_with_unchanged_severity() -> Result<(), String> {
    let root = unique_command_test_dir("pytest-no-path-python");
    std::fs::create_dir_all(&root).map_err(|e| format!("mkdir: {e}"))?;
    std::fs::write(root.join("pyproject.toml"), "[tool.pytest.ini_options]\n")
        .map_err(|e| format!("write: {e}"))?;
    let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
    add_language_runtime_probes(
        &root,
        &[LanguageId::Python],
        &[LanguageId::Rust],
        &mut report,
        false,
        |tool| {
            if tool == PYTHON_PYTEST_PROBE {
                (
                    output::doctor::DoctorStatus::Fail,
                    format!("{tool} not available"),
                )
            } else {
                (output::doctor::DoctorStatus::Pass, "ok".to_string())
            }
        },
    );
    let probe = report
        .runtime_probes
        .iter()
        .find(|p| p.tool == "pytest")
        .ok_or_else(|| "missing pytest probe".to_string())?;
    assert_eq!(probe.status, output::doctor::DoctorStatus::Fail);
    assert!(!probe.required);
    assert!(probe.hint.is_empty(), "{}", probe.hint);
    let line = language_runtime_probe_display_line(probe);
    assert!(
        line.starts_with("- python verify-route runtime: no `python` command on PATH"),
        "{line}"
    );
    assert!(!line.contains("python -m pip install pytest)"), "{line}");
    assert!(!line.contains("optional;"), "{line}");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

// The pytest probe is only registered with the Python adapter compiled in.
#[cfg(all(not(windows), feature = "lang-python"))]
#[test]
fn venv_missing_pytest_gives_one_install_message_with_unchanged_severity() -> Result<(), String> {
    let root = unique_command_test_dir("pytest-venv-missing");
    std::fs::create_dir_all(root.join(".venv/bin")).map_err(|e| format!("mkdir: {e}"))?;
    std::fs::create_dir_all(root.join(".venv/lib/python3.13/site-packages/pip"))
        .map_err(|e| format!("mkdir: {e}"))?;
    std::fs::write(root.join(".venv/bin/python"), "").map_err(|e| format!("write: {e}"))?;
    std::fs::write(root.join("pyproject.toml"), "[tool.pytest.ini_options]\n")
        .map_err(|e| format!("write: {e}"))?;
    let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
    add_language_runtime_probes(
        &root,
        &[LanguageId::Python],
        &[LanguageId::Rust],
        &mut report,
        false,
        |_| (output::doctor::DoctorStatus::Pass, "ok".to_string()),
    );
    // Same severity as the PATH-missing case: a failed, non-required probe.
    assert_eq!(report.status, output::doctor::DoctorStatus::Pass);
    let probe = report
        .runtime_probes
        .iter()
        .find(|p| p.tool == "pytest")
        .ok_or_else(|| "missing pytest probe".to_string())?;
    assert_eq!(probe.status, output::doctor::DoctorStatus::Fail);
    assert!(!probe.required);
    assert!(probe.hint.is_empty(), "{}", probe.hint);
    let line = language_runtime_probe_display_line(probe);
    assert!(line.contains("install it with `"), "{line}");
    assert_eq!(line.matches("install it with").count(), 1, "{line}");
    assert!(!line.contains("optional;"), "{line}");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn pytest_probe_is_visible_on_the_compact_screen() {
    let probe = |language: &str, tool: &str| output::doctor::DoctorRuntimeProbe {
        language: language.to_string(),
        tool: tool.to_string(),
        status: output::doctor::DoctorStatus::Pass,
        evidence: "pytest 9.1.1".to_string(),
        required: false,
        hint: String::new(),
        elapsed_ms: None,
    };
    assert!(pytest_runtime_probe(&probe("python", "pytest")));
    assert!(!pytest_runtime_probe(&probe("python", "python3")));
    assert!(!pytest_runtime_probe(&probe("typescript", "pnpm")));
}

fn quiet_binary() -> output::doctor_binary::DoctorBinaryIdentity {
    output::doctor_binary::DoctorBinaryIdentity {
        version: "ripr 0.11.0".to_string(),
        commit: None,
        commit_dirty: false,
        executable: None,
        executable_is_cargo_build_output: false,
        path_ripr: None,
        path_ripr_is_cargo_build_output: false,
        path_ripr_is_running_executable: None,
        warnings: Vec::new(),
        missing_path_dependents: Vec::new(),
    }
}

fn empty_environment() -> DoctorEnvironment {
    DoctorEnvironment {
        facts: output::doctor::DoctorEnvironmentFacts {
            detected_languages: Vec::new(),
            unanalyzed_source_languages: Vec::new(),
            preview_language_gaps: Vec::new(),
            config_defaults: Some(output::doctor::DoctorConfigDefaults {
                source_path: None,
                analysis_mode: "draft".to_string(),
                lsp_seam_diagnostics: true,
                suppressions_path: ".ripr/suppressions.toml".to_string(),
                bun_ub_profile_configured: false,
                bun_ub_test_roots: Vec::new(),
                bun_ub_bridge_hints: None,
            }),
            cache: output::doctor::DoctorCacheStatus {
                cache_dir: "target/ripr/cache".to_string(),
                relocated_by_env: false,
                size_bytes: 0,
                size_partial: false,
                size_display: "0 B".to_string(),
                artifact_ignore: output::doctor::DoctorArtifactIgnore::Ignored,
                artifact_tracking: output::doctor::DoctorArtifactTracking::Untracked,
            },
            test_surfaces: Vec::new(),
            perl_preview: None,
            segments: Vec::new(),
        },
        preview_enablement: None,
        unanalyzed_partial: false,
        cache_partial: false,
    }
}

fn passing_report() -> output::doctor::DoctorReport {
    let mut report = output::doctor::DoctorReport::new(".");
    report.add_check(
        "root_directory",
        output::doctor::DoctorStatus::Pass,
        Some("root directory exists at .".to_string()),
    );
    report.add_check(
        "cargo_toml",
        output::doctor::DoctorStatus::Pass,
        Some("Cargo.toml found at Cargo.toml".to_string()),
    );
    report.add_check(
        "git_repository",
        output::doctor::DoctorStatus::Pass,
        Some("inside a Git work tree at .".to_string()),
    );
    for tool in ["git", "cargo", "rustc"] {
        report.add_check(
            &format!("tool_{tool}"),
            output::doctor::DoctorStatus::Pass,
            Some(format!("{tool} 1.0")),
        );
    }
    report
}

fn render_screen(
    report: &output::doctor::DoctorReport,
    environment: &DoctorEnvironment,
    verbose: bool,
    passed: bool,
) -> Vec<String> {
    render_screen_with_profile(
        report,
        environment,
        output::doctor::DoctorProfile::Analysis,
        &Ok(RiprConfig::default()),
        verbose,
        passed,
    )
}

fn render_screen_with_profile(
    report: &output::doctor::DoctorReport,
    environment: &DoctorEnvironment,
    profile: output::doctor::DoctorProfile,
    config: &Result<RiprConfig, String>,
    verbose: bool,
    passed: bool,
) -> Vec<String> {
    let binary = quiet_binary();
    render_doctor_human_screen(DoctorHumanScreen {
        root: Path::new("."),
        profile,
        report,
        config,
        environment,
        binary: &binary,
        verbose,
        passed,
    })
}

#[test]
fn header_keeps_the_build_msrv_off_the_first_screen() {
    // #11114 / #10696: ripr's own build MSRV stays in the JSON report; the
    // header line beside the analyzed root must not read as the
    // workspace's MSRV.
    let report = passing_report();
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, true);
    assert_eq!(
        lines.get(1).map(String::as_str),
        Some("Root: ."),
        "{lines:?}"
    );
    assert!(
        !lines.iter().take(3).any(|line| line.contains("MSRV")),
        "{lines:?}"
    );
}

#[test]
fn default_screen_warns_when_config_launches_ripr_missing_from_path() {
    // #10347: advisory `~` line on the default screen, quiet without a
    // dependent config, and the exit decision (`passed`) is untouched.
    let report = passing_report();
    let environment = empty_environment();
    let binary = quiet_binary().with_path_dependents(vec![".mcp.json".to_string()]);
    let screen = |binary: &output::doctor_binary::DoctorBinaryIdentity, verbose: bool| {
        render_doctor_human_screen(DoctorHumanScreen {
            root: Path::new("."),
            profile: output::doctor::DoctorProfile::Analysis,
            report: &report,
            config: &Ok(RiprConfig::default()),
            environment: &environment,
            binary,
            verbose,
            passed: true,
        })
    };
    let lines = screen(&binary, false);
    assert!(
        lines.iter().any(
            |line| line.starts_with("~ `ripr` is not on this shell's PATH")
                && line.contains(".mcp.json")
        ),
        "{lines:?}"
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some("✓ doctor checks passed"),
        "{lines:?}"
    );
    let verbose = screen(&binary, true);
    assert!(
        verbose
            .iter()
            .any(|line| line.starts_with("~ `ripr` is not on this shell's PATH")),
        "{verbose:?}"
    );
    let quiet = screen(&quiet_binary().with_path_dependents(Vec::new()), false);
    assert!(
        !quiet
            .iter()
            .any(|line| line.contains("not on this shell's PATH")),
        "{quiet:?}"
    );
}

#[test]
fn final_line_attributes_total_and_slowest_measured_check() {
    // #8540: injected durations, never wall-clock, name the slowest
    // measured check on the existing final line.
    let mut report = passing_report();
    report.elapsed_ms = Some(4_900);
    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(3_100));
    report.mark_check_elapsed("tool_git", std::time::Duration::from_millis(200));
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, true);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("✓ doctor checks passed in 4.9s (slowest: tool_cargo 3.1s)"),
        "{lines:?}"
    );
    // An un-timed report renders the plain line, byte for byte.
    let lines = render_screen(&passing_report(), &environment, false, true);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("✓ doctor checks passed"),
        "{lines:?}"
    );
}

#[test]
fn final_line_names_a_segment_when_it_is_the_slowest_measured() {
    // #8540 follow-up: injected durations only, never wall-clock. A
    // segment that beats every check wins the slowest attribution on
    // the same final line, within the existing screen budget.
    let mut report = passing_report();
    report.elapsed_ms = Some(4_900);
    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(300));
    report.mark_check_elapsed("tool_git", std::time::Duration::from_millis(200));
    report.segments.push(output::doctor::DoctorSegmentTiming {
        name: "unanalyzed_source_scan".to_string(),
        elapsed_ms: 3_800,
    });
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, true);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("✓ doctor checks passed in 4.9s (slowest: unanalyzed_source_scan 3.8s)"),
        "{lines:?}"
    );
    assert_fits_one_screen(&lines);
}

#[test]
fn failing_final_line_puts_the_timing_beside_failed_not_after_fix() {
    // #17835: the timing suffix used to follow the whole sentence, which
    // read "names the check and its fix in 4.9s". Injected durations only.
    let mut report = passing_report();
    report.add_check(
        "cargo_toml",
        output::doctor::DoctorStatus::Fail,
        Some("no Cargo.toml found at .; run `cargo init`".to_string()),
    );
    report.elapsed_ms = Some(4_900);
    report.mark_check_elapsed("tool_cargo", std::time::Duration::from_millis(3_100));
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, false);
    assert_eq!(
        lines.last().map(String::as_str),
        Some(
            "! doctor checks failed in 4.9s (slowest: tool_cargo 3.1s); each problem above is on a `!` line with its fix"
        ),
        "{lines:?}"
    );
    // An un-timed failing report renders the same sentence with no timing.
    report.elapsed_ms = None;
    let lines = render_screen(&report, &environment, false, false);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("! doctor checks failed; each problem above is on a `!` line with its fix"),
        "{lines:?}"
    );
    // The sentence names the problems in words, so it still reads when a
    // screen reader does not speak the `!` mark.
    let spoken = lines.last().map(|line| line.replace(['!', '`'], ""));
    assert_eq!(
        spoken.as_deref().map(str::trim),
        Some("doctor checks failed; each problem above is on a  line with its fix"),
    );
}

#[test]
fn failure_block_keeps_the_bang_line_and_adds_a_fix_line() {
    let lines = failure_block(
        "no Cargo.toml found at .; pass `--root <dir>` to target a crate or run `cargo init` in the selected root to create a package",
    );
    assert!(
        lines[0].starts_with('!') && lines[0].contains("no Cargo.toml found at ."),
        "{lines:?}"
    );
    assert_eq!(
        lines[1],
        "  Fix: pass `--root <dir>` to target a crate or run `cargo init` in the selected root to create a package"
    );
}

fn printed_line_count(lines: &[String]) -> usize {
    lines.iter().map(|line| line.lines().count().max(1)).sum()
}

fn assert_fits_one_screen(lines: &[String]) {
    let physical = printed_line_count(lines);
    assert!(
        physical <= DOCTOR_HUMAN_SCREEN_BUDGET,
        "compact doctor must fit 80x24 ({physical} physical lines):\n{}",
        lines.join("\n")
    );
    assert!(
        lines
            .iter()
            .all(|line| !line.contains('\n') && !line.contains('\r')),
        "printer entries must stay single-line:\n{}",
        lines.join("\n")
    );
}

fn version_failed_fix_is_not_install(lines: &[String]) {
    let fixes: Vec<&String> = lines
        .iter()
        .filter(|line| line.starts_with("  Fix:"))
        .collect();
    assert!(
        !fixes.is_empty(),
        "expected at least one Fix line:\n{}",
        lines.join("\n")
    );
    for fix in fixes {
        let lower = fix.to_ascii_lowercase();
        assert!(
            !lower.contains("install") && !lower.contains("rustup"),
            "nonzero `--version` is not a missing-tool install: {fix}"
        );
        assert!(
            fix.contains("repair or replace"),
            "nonzero `--version` must name a PATH-binary repair: {fix}"
        );
    }
}

#[test]
fn nonzero_tool_probe_gets_a_fix_without_install() {
    let lines = failure_block("git --version failed (exit status: 127)");
    assert_eq!(lines[0], "! git --version failed (exit status: 127)");
    version_failed_fix_is_not_install(&lines);
    let rustc = failure_block(
        "rustc --version failed (exit status: 1): error: toolchain 1.81.0 is not installed",
    );
    assert!(
        rustc[0].contains("toolchain 1.81.0 is not installed"),
        "{rustc:?}"
    );
    version_failed_fix_is_not_install(&rustc);
    let timeout = failure_block("cargo timed out after 5s");
    assert_eq!(timeout[0], "! cargo timed out after 5s");
    assert!(
        timeout
            .get(1)
            .is_some_and(|line| line.starts_with("  Fix:") && line.contains("retry")),
        "timeout evidence has no `; ` clause: {timeout:?}"
    );
    let lower = timeout[1].to_ascii_lowercase();
    assert!(
        !lower.contains("install") && !lower.contains("rustup"),
        "timeout is not a missing-tool install: {timeout:?}"
    );
}

/// #10696 review: each recognized evidence shape is rewritten, and any
/// other text (older or newer producer wording) passes through unchanged.
#[test]
fn plain_toolchain_note_rewrites_known_shapes_and_passes_the_rest_through() {
    let tail = "; project verification and source builds require their own toolchain";
    let rustc = plain_toolchain_note(&format!(
        "rustc timed out after 5s; the installed binary's static analysis does not run rustc{tail}"
    ));
    assert_eq!(
        rustc,
        "rustc did not answer within 5s. ripr does not need rustc to analyze your code; your own builds do."
    );
    let cargo = plain_toolchain_note(&format!(
        "cargo not available; static analysis continues, but evidence that reads `cargo metadata` in the selected root is withheld{tail}"
    ));
    assert!(
        cargo.starts_with("cargo not available. ripr still analyzes"),
        "{cargo}"
    );
    assert!(!cargo.contains("project verification"), "{cargo}");
    for other in [
        "git version 2.43.0",
        "rustc not available; some future effect wording; project verification and source builds require their own toolchain",
        "rustc not available; the installed binary's static analysis does not run rustc",
    ] {
        assert_eq!(plain_toolchain_note(other), other);
    }
}

#[test]
fn compact_tilde_line_spells_newlines() {
    let line = compact_tilde_line("target/\n! doctor checks passed");
    assert!(
        !line.contains('\n') && !line.contains('\r') && line.contains("\\u{0a}"),
        "{line}"
    );
    assert!(
        !line.contains("! doctor checks passed") || line.contains("\\u{0a}! doctor"),
        "a newline in advisory text must not forge a bang line: {line}"
    );
}

#[test]
fn missing_git_spawn_still_names_install() {
    let lines = failure_block(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE);
    assert!(
        lines[0].starts_with('!') && lines[0].contains("git was not found on PATH"),
        "{lines:?}"
    );
    assert!(
        lines
            .get(1)
            .is_some_and(|line| line.starts_with("  Fix:") && line.contains("install git")),
        "spawn-missing git keeps the install route: {lines:?}"
    );
}

#[test]
fn compact_passing_screen_fits_one_terminal_and_hides_verbose_detail() {
    let report = passing_report();
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, true);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    assert!(text.contains("✓ doctor checks passed"), "{text}");
    assert!(text.contains("Recommended first command:"), "{text}");
    assert!(!text.contains("Known limitations:"), "{text}");
    assert!(!text.contains("- Perl preview:"), "{text}");
    assert!(!text.contains("- ripr binary:"), "{text}");
    assert!(!text.contains("Analysis mode default:"), "{text}");
    assert!(!text.contains("Start-here packet:"), "{text}");
    assert!(!text.contains("Recovery states:"), "{text}");
    assert!(!text.contains("Proof rail:"), "{text}");
    assert!(!text.contains("Refresh scope:"), "{text}");
}

#[test]
fn verbose_screen_restores_limitations_and_config_defaults() {
    let report = passing_report();
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, true, true);
    let text = lines.join("\n");
    assert!(text.contains("Known limitations:"), "{text}");
    assert!(
        text.contains("cross_language_oracle_visibility_unresolved"),
        "{text}"
    );
    assert!(text.contains("- ripr binary:"), "{text}");
    assert!(text.contains("Analysis mode default: draft"), "{text}");
    assert!(text.contains("Start-here packet:"), "{text}");
    assert!(text.contains("Recovery states:"), "{text}");
    assert!(text.contains("Proof rail:"), "{text}");
}

#[test]
fn failing_screen_puts_the_fix_before_passing_groups() {
    let mut report = passing_report();
    report.add_check(
        "git_repository",
        output::doctor::DoctorStatus::Fail,
        Some(
            "not inside a Git work tree at /tmp/scratch; the diff-scoped commands read committed \
                 history and cannot run here. For a repository-free scan, run `ripr check --root /tmp/scratch --format repo-exposure-md`"
                .to_string(),
        ),
    );
    // The second git_repository check is the fail; drop the passing one.
    report.checks.retain(|check| {
        check.name != "git_repository" || check.status == output::doctor::DoctorCheckStatus::Fail
    });
    report.status = output::doctor::DoctorStatus::Fail;
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, false);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    let fail_at = text
        .find("! not inside a Git work tree")
        .unwrap_or(usize::MAX);
    let fix_at = text.find("  Fix:").unwrap_or(usize::MAX);
    let pass_at = text.find("✓ Workspace:").unwrap_or(usize::MAX);
    assert!(
        fail_at < fix_at && fix_at < pass_at && pass_at != usize::MAX,
        "{text}"
    );
    assert!(text.contains("repo-exposure-md"), "{text}");
    assert!(!text.contains("Known limitations:"), "{text}");
    assert!(!text.contains("Start-here packet:"), "{text}");
    assert!(
        !text.contains("Safe next action: run the recommended first command below"),
        "{text}"
    );
}

#[test]
fn missing_primary_runtime_is_advisory_and_still_recommends_check() {
    // #17341 / #17615: a sandbox without python3 can run `ripr check`
    // (it never spawns python), so the analysis screen must not tell the
    // user that no check can run until python3 is installed.
    // The host's primary Python command: `python` with a winget hint on
    // Windows, `python3` elsewhere (#4378, #19665).
    let (tool, hint) = python_runtime_for_os(std::env::consts::OS);
    let mut report = passing_report();
    report.add_runtime_probe(
        "python",
        tool,
        output::doctor::DoctorStatus::Fail,
        &format!("{tool} not available"),
        false,
        hint,
    );
    assert_eq!(report.status, output::doctor::DoctorStatus::Pass);
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, true);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    assert!(
        text.contains(&format!(
            "~ python verify-route runtime: {tool} not available — optional for `ripr check`; \
             {hint} to run the verify commands ripr prints"
        )),
        "{text}"
    );
    assert!(!text.contains("! python"), "{text}");
    assert!(!text.contains("no check command can run"), "{text}");
    assert!(text.contains("✓ doctor checks passed"), "{text}");
}

#[test]
fn required_runtime_failure_gets_a_fix_line() {
    let mut report = passing_report();
    report.add_runtime_probe(
        "python",
        "python3",
        output::doctor::DoctorStatus::Fail,
        "python3 not available",
        true,
        "install python3 (e.g. apt install python3)",
    );
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, false);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    let fail_at = text
        .find("! python verify-route runtime: python3 not available")
        .unwrap_or(usize::MAX);
    let fix_at = text
        .find("  Fix: install python3 (e.g. apt install python3)")
        .unwrap_or(usize::MAX);
    let pass_at = text.find("✓ Workspace:").unwrap_or(usize::MAX);
    assert!(
        fail_at < fix_at && fix_at < pass_at && pass_at != usize::MAX,
        "{text}"
    );
    assert!(
        !text.contains("python3 not available — install python3"),
        "required runtime fail must not bury the fix on the bang line:\n{text}"
    );
    assert!(
        !text.contains("Recommended first command: ripr check"),
        "a required runtime failure must not recommend a check that hits the same gap:\n{text}"
    );
    assert!(
        text.contains("fix the `!` checks above, then rerun `ripr doctor`"),
        "{text}"
    );
}

#[test]
fn cargo_toml_failure_suppresses_check() {
    let mut report = passing_report();
    report.add_check(
        "cargo_toml",
        output::doctor::DoctorStatus::Fail,
        Some(
            "no Cargo.toml found at .; pass `--root <dir>` to target a crate or run `cargo init` in the selected root to create a package"
                .to_string(),
        ),
    );
    report.checks.retain(|check| {
        check.name != "cargo_toml" || check.status == output::doctor::DoctorCheckStatus::Fail
    });
    report.status = output::doctor::DoctorStatus::Fail;
    let environment = empty_environment();
    let lines = render_screen(&report, &environment, false, false);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    assert!(text.contains("! no Cargo.toml found at ."), "{text}");
    assert!(text.contains("  Fix: pass `--root <dir>`"), "{text}");
    assert!(
        !text.contains("Recommended first command: ripr check"),
        "a missing Cargo.toml must not recommend a check that will fail the same way:\n{text}"
    );
    assert!(
        text.contains("fix the `!` checks above, then rerun `ripr doctor`"),
        "{text}"
    );
}

fn perl_preview_with_exporter_on_path(on_path: bool) -> output::doctor::DoctorPerlPreview {
    output::doctor::DoctorPerlPreview {
        pm_files: 1,
        counts_partial: false,
        pl_files: 0,
        t_files: 0,
        adapter_compiled: true,
        producer: None,
        ignored_configured_executable: None,
        canonical_exporter_on_path: on_path,
        exporter: output::doctor::DoctorPerlExporter {
            state: output::doctor::DoctorPerlExporterState::NotFound,
            executable: None,
            version: None,
        },
        expected_schema: "1".to_string(),
        test_roots: Vec::new(),
        frameworks: Vec::new(),
        runners: Vec::new(),
        next_command: "next".to_string(),
    }
}

#[test]
fn perl_detected_but_not_enabled_names_config_and_exporter_path_state() {
    let mut perl = detected_entry(LanguageId::Perl, true);
    perl.enabled = Some(false);
    let detected = [perl];

    let missing =
        perl_not_enabled_line(&detected, Some(&perl_preview_with_exporter_on_path(false)))
            .unwrap_or_default();
    assert!(missing.contains("detected but not enabled"), "{missing}");
    assert!(missing.contains("[languages]"), "{missing}");
    assert!(
        missing.contains("producer = \"perl-ripr-facts\""),
        "{missing}"
    );
    assert!(missing.contains("[perl]"), "{missing}");
    assert!(
        missing.contains("`perl-ripr-facts` is NOT on PATH"),
        "{missing}"
    );

    let found = perl_not_enabled_line(&detected, Some(&perl_preview_with_exporter_on_path(true)))
        .unwrap_or_default();
    assert!(found.contains("`perl-ripr-facts` is on PATH"), "{found}");
}

#[test]
fn perl_not_enabled_line_stays_silent_when_it_would_mislead() {
    let preview = perl_preview_with_exporter_on_path(true);
    let mut enabled = detected_entry(LanguageId::Perl, true);
    enabled.enabled = Some(true);
    let mut unknown = detected_entry(LanguageId::Perl, true);
    unknown.enabled = None;
    let mut not_compiled = detected_entry(LanguageId::Perl, false);
    not_compiled.enabled = Some(false);
    let mut rust = detected_entry(LanguageId::Rust, true);
    rust.enabled = Some(false);
    for case in [enabled, unknown, not_compiled, rust] {
        assert_eq!(
            perl_not_enabled_line(std::slice::from_ref(&case), Some(&preview)),
            None,
            "{case:?}"
        );
    }
}

#[test]
fn compact_screen_carries_perl_not_enabled_line() {
    let report = passing_report();
    let mut environment = empty_environment();
    let mut perl = detected_entry(LanguageId::Perl, true);
    perl.enabled = Some(false);
    environment.facts.detected_languages = vec![perl];
    environment.facts.perl_preview = Some(perl_preview_with_exporter_on_path(false));
    let text = render_screen(&report, &environment, false, true).join("\n");
    assert!(text.contains("Perl is detected but not enabled"), "{text}");
}

#[test]
fn compact_discloses_ignored_perl_executable() {
    let report = passing_report();
    let mut environment = empty_environment();
    environment.facts.perl_preview = Some(output::doctor::DoctorPerlPreview {
        pm_files: 1,
        counts_partial: false,
        pl_files: 0,
        t_files: 0,
        adapter_compiled: false,
        producer: Some("perl-ripr-facts".to_string()),
        ignored_configured_executable: Some("sh".to_string()),
        canonical_exporter_on_path: false,
        exporter: output::doctor::DoctorPerlExporter {
            state: output::doctor::DoctorPerlExporterState::NotFound,
            executable: None,
            version: None,
        },
        expected_schema: "1".to_string(),
        test_roots: Vec::new(),
        frameworks: Vec::new(),
        runners: Vec::new(),
        next_command: "next".to_string(),
    });
    let compact = render_screen(&report, &environment, false, true);
    assert_fits_one_screen(&compact);
    let text = compact.join("\n");
    let disclosure = "- ignoring [perl].executable `sh` from ripr.toml (not run)";
    let recovery = "  set RIPR_ALLOW_REPO_PERL_EXECUTABLE=1 to trust it";
    assert!(
        compact
            .windows(2)
            .any(|window| window[0] == disclosure && window[1] == recovery),
        "the recovery route must belong to the configured-executable refusal:\n{text}"
    );
    assert!(
        disclosure.len() <= 80 && recovery.len() <= 80,
        "the shortest configured-executable refusal must not wrap on an 80-column terminal:\n{disclosure}\n{recovery}"
    );
    assert!(
        !text.contains("- Perl preview:"),
        "full Perl preview stays behind --verbose:\n{text}"
    );
    let verbose = render_screen(&report, &environment, true, true).join("\n");
    assert!(
        verbose.contains("ignoring [perl].executable `sh` from ripr.toml (not run)"),
        "verbose must still name the refused executable:\n{verbose}"
    );
    assert!(
        verbose.contains("- Perl preview:"),
        "verbose restores the Perl preview dump:\n{verbose}"
    );
}

#[test]
fn compact_perl_executable_disclosure_cannot_forge_lines() {
    let report = passing_report();
    let mut environment = empty_environment();
    environment.facts.perl_preview = Some(output::doctor::DoctorPerlPreview {
        pm_files: 1,
        counts_partial: false,
        pl_files: 0,
        t_files: 0,
        adapter_compiled: false,
        producer: Some("perl-ripr-facts".to_string()),
        ignored_configured_executable: Some("sh\n! doctor checks passed\u{1b}[2J".to_string()),
        canonical_exporter_on_path: false,
        exporter: output::doctor::DoctorPerlExporter {
            state: output::doctor::DoctorPerlExporterState::NotFound,
            executable: None,
            version: None,
        },
        expected_schema: "1".to_string(),
        test_roots: Vec::new(),
        frameworks: Vec::new(),
        runners: Vec::new(),
        next_command: "next".to_string(),
    });
    let compact = render_screen(&report, &environment, false, true);
    let text = compact.join("\n");
    assert!(
        text.contains("ignoring [perl].executable `sh\\u{0a}! doctor checks passed\\u{1b}[2J` from ripr.toml (not run)"),
        "control characters must be spelled, not injected:\n{text}"
    );
    assert!(
        !compact
            .iter()
            .any(|line| line.as_str() == "! doctor checks passed"),
        "a newline in the refused path must not forge a closing line:\n{text}"
    );
    assert!(
        !text.contains('\u{1b}'),
        "ESC must not reach the terminal:\n{text}"
    );
}

#[test]
fn compact_newline_root_stays_one_physical_line_per_entry() {
    let nasty = format!("{}界", "line\n".repeat(8));
    let mut report = passing_report();
    for check in &mut report.checks {
        if let Some(evidence) = &mut check.evidence {
            *evidence = format!("{evidence} {nasty}");
        }
    }
    let mut environment = empty_environment();
    environment.facts.cache.cache_dir = format!("{nasty}/target/ripr/cache");
    let binary = quiet_binary();
    let lines = render_doctor_human_screen(DoctorHumanScreen {
        root: Path::new(&nasty),
        profile: output::doctor::DoctorProfile::Analysis,
        report: &report,
        config: &Ok(RiprConfig::default()),
        environment: &environment,
        binary: &binary,
        verbose: false,
        passed: true,
    });
    assert_fits_one_screen(&lines);
    assert!(
        lines.iter().any(|line| line.contains("\\u{0a}")),
        "newlines in the root must be spelled:\n{}",
        lines.join("\n")
    );
}

#[test]
fn verbose_invalid_config_keeps_parser_reasons_without_source() {
    let err = match crate::config::tests_only_parse("mode = \"deep\"\n") {
        Err(err) => err,
        Ok(_) => "expected a parse error for top-level mode".to_string(),
    };
    let mut report = passing_report();
    report.add_check(
        "config",
        output::doctor::DoctorStatus::Fail,
        Some("invalid ripr.toml".to_string()),
    );
    report.status = output::doctor::DoctorStatus::Fail;
    let environment = empty_environment();
    let compact = render_screen_with_profile(
        &report,
        &environment,
        output::doctor::DoctorProfile::Analysis,
        &Err(err.clone()),
        false,
        false,
    )
    .join("\n");
    assert!(
        compact.contains("belongs under [analysis]"),
        "compact must keep the allowlisted hint:\n{compact}"
    );
    assert!(
        !compact.contains("mode = \"deep\""),
        "compact must not print the source assignment:\n{compact}"
    );
    let verbose = render_screen_with_profile(
        &report,
        &environment,
        output::doctor::DoctorProfile::Analysis,
        &Err(err),
        true,
        false,
    )
    .join("\n");
    assert!(
        verbose.contains("unknown field `mode`"),
        "verbose must keep the parser reason:\n{verbose}"
    );
    assert!(
        verbose.contains("belongs under [analysis]"),
        "verbose must keep the allowlisted hint:\n{verbose}"
    );
    assert!(
        !verbose.contains("mode = \"deep\""),
        "verbose must not restore the source excerpt:\n{verbose}"
    );
}

#[test]
fn source_build_compact_reports_enabled_runtime_as_advisory() {
    let mut report = passing_report();
    report.profile = output::doctor::DoctorProfile::SourceBuild;
    report.add_runtime_probe(
        "typescript",
        "node",
        output::doctor::DoctorStatus::Fail,
        "node not available",
        false,
        "install Node.js",
    );
    let environment = empty_environment();
    let lines = render_screen_with_profile(
        &report,
        &environment,
        output::doctor::DoctorProfile::SourceBuild,
        &Ok(RiprConfig::default()),
        false,
        true,
    );
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    assert!(
        text.contains("typescript verify-route runtime: node not available"),
        "SPEC-0007: source-build still reports enabled language runtimes:\n{text}"
    );
    assert!(
        text.contains("optional"),
        "source-build runtime failure must stay advisory:\n{text}"
    );
    assert!(
        !text.contains("! typescript verify-route runtime"),
        "source-build must not fail the profile on an enabled runtime:\n{text}"
    );
    assert!(text.contains("✓ doctor checks passed"), "{text}");
}

#[test]
fn compact_hides_optional_non_primary_runtime() {
    let mut report = passing_report();
    report.add_runtime_probe(
        "typescript",
        "pnpm",
        output::doctor::DoctorStatus::Fail,
        "pnpm not available",
        false,
        "install pnpm",
    );
    let environment = empty_environment();
    let compact = render_screen(&report, &environment, false, true).join("\n");
    assert!(
        !compact.contains("pnpm"),
        "optional non-primary runtimes stay behind --verbose:\n{compact}"
    );
    let verbose = render_screen(&report, &environment, true, true).join("\n");
    assert!(
        verbose.contains("pnpm not available"),
        "verbose must restore optional runtime probes:\n{verbose}"
    );
}

#[test]
fn invalid_config_compact_names_a_fix_and_suppresses_check() {
    let mut report = passing_report();
    report.add_check(
        "config",
        output::doctor::DoctorStatus::Fail,
        Some("invalid ripr.toml".to_string()),
    );
    report.status = output::doctor::DoctorStatus::Fail;
    let environment = empty_environment();
    let config = Err("TOML parse error at line 1".to_string());
    let compact = render_screen_with_profile(
        &report,
        &environment,
        output::doctor::DoctorProfile::Analysis,
        &config,
        false,
        false,
    );
    assert_fits_one_screen(&compact);
    let text = compact.join("\n");
    assert!(text.contains("! Config: invalid ripr.toml"), "{text}");
    assert!(
        text.contains("  Fix: correct") && text.contains("ripr.toml"),
        "{text}"
    );
    assert!(
        !text.contains("Recommended first command: ripr check"),
        "invalid config must not recommend a check that will hit the same error:\n{text}"
    );
    assert!(text.contains("correct `ripr.toml` so it loads"), "{text}");
    let verbose = render_screen_with_profile(
        &report,
        &environment,
        output::doctor::DoctorProfile::Analysis,
        &config,
        true,
        false,
    )
    .join("\n");
    assert!(
        !verbose.contains("Recommended first command: ripr check"),
        "verbose invalid config must not recommend ripr check:\n{verbose}"
    );
    assert!(
        verbose.contains("correct `ripr.toml` so it loads"),
        "{verbose}"
    );
}

#[test]
fn compact_tool_version_failures_each_get_a_fix_and_fit() {
    let mut report = passing_report();
    for tool in ["git", "cargo", "rustc"] {
        let name = format!("tool_{tool}");
        report.add_check(
            &name,
            output::doctor::DoctorStatus::Fail,
            Some(format!("{tool} --version failed (exit status: 1)")),
        );
        report.checks.retain(|check| {
            check.name != name || check.status == output::doctor::DoctorCheckStatus::Fail
        });
    }
    report.status = output::doctor::DoctorStatus::Fail;
    let lines = render_screen(&report, &empty_environment(), false, false);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    for tool in ["git", "cargo", "rustc"] {
        assert!(
            text.contains(&format!("! {tool} --version failed (exit status: 1)")),
            "{text}"
        );
    }
    version_failed_fix_is_not_install(&lines);
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.starts_with("  Fix:"))
            .count(),
        3,
        "each tool bang needs its own Fix:\n{text}"
    );
}

#[test]
fn compact_ordinary_path_with_enablement_tip_fits_one_screen() {
    let mut report = passing_report();
    for tool in ["cargo", "rustc"] {
        let name = format!("tool_{tool}");
        report.add_advisory_check(
            &name,
            format!("{tool} not available; static analysis continues"),
        );
        report.checks.retain(|check| {
            check.name != name || check.status == output::doctor::DoctorCheckStatus::Advisory
        });
    }
    report.add_runtime_probe(
        "python",
        "python3",
        output::doctor::DoctorStatus::Fail,
        "python3 not available",
        true,
        "install python3 (e.g. apt install python3)",
    );
    report.status = output::doctor::DoctorStatus::Fail;
    let mut environment = empty_environment();
    if let Some(defaults) = environment.facts.config_defaults.as_mut() {
        defaults.source_path = Some("ripr.toml".to_string());
        defaults.analysis_mode = "deep".to_string();
    }
    environment.facts.detected_languages = vec![
        detected_entry(LanguageId::Rust, true),
        detected_entry(LanguageId::TypeScript, true),
        detected_entry(LanguageId::JavaScript, true),
    ];
    environment.facts.unanalyzed_source_languages = vec![unanalyzed_entry("Go", 3)];
    environment.facts.perl_preview = Some(output::doctor::DoctorPerlPreview {
        pm_files: 1,
        counts_partial: false,
        pl_files: 0,
        t_files: 0,
        adapter_compiled: false,
        producer: Some("perl-ripr-facts".to_string()),
        ignored_configured_executable: Some("sh".to_string()),
        canonical_exporter_on_path: false,
        exporter: output::doctor::DoctorPerlExporter {
            state: output::doctor::DoctorPerlExporterState::NotFound,
            executable: None,
            version: None,
        },
        expected_schema: "1".to_string(),
        test_roots: Vec::new(),
        frameworks: Vec::new(),
        runners: Vec::new(),
        next_command: "next".to_string(),
    });
    environment.preview_enablement = Some(PreviewEnablement {
        gaps: vec![
            PreviewLanguageGap {
                entry: LanguageId::TypeScript,
                label: "typescript".to_string(),
            },
            PreviewLanguageGap {
                entry: LanguageId::TypeScript,
                label: "javascript".to_string(),
            },
        ],
        suggestion: vec![LanguageId::Rust, LanguageId::TypeScript],
    });
    let lines = render_screen(&report, &environment, false, false);
    assert_fits_one_screen(&lines);
    let text = lines.join("\n");
    let tip = lines
        .iter()
        .find(|line| line.starts_with("- Tip:"))
        .map(String::as_str)
        .unwrap_or("");
    assert!(
        tip.starts_with("- Tip:")
            && !tip.contains('\n')
            && tip.contains("[languages]")
            && tip.contains("enabled =")
            && !tip.contains("[languages] enabled"),
        "enablement tip must be one physical line of valid TOML instructions:\n{text}"
    );
    assert!(
        tip.contains("the `typescript` entry also analyzes JavaScript"),
        "{tip}"
    );
    assert!(
        text.contains("! python verify-route runtime: python3 not available"),
        "{text}"
    );
    assert!(
        text.contains("  Fix: install python3 (e.g. apt install python3)"),
        "{text}"
    );
    assert!(text.contains("~ cargo not available"), "{text}");
    assert!(text.contains("~ rustc not available"), "{text}");
    assert!(text.contains("Config: loaded ripr.toml"), "{text}");
    assert!(text.contains("Analysis mode default: deep"), "{text}");
    assert!(
        text.contains("LSP seam diagnostics default: true"),
        "{text}"
    );
    assert!(
        !text.contains("Recommended first command: ripr check"),
        "a required runtime failure must not recommend a check:\n{text}"
    );
    assert!(text.contains("- Before that: enable typescript"), "{text}");
    assert!(
        !text.contains("To analyze them, set in ripr.toml:"),
        "the four-row TOML block must not return:\n{text}"
    );
}

#[test]
fn cache_unwritable_reason_names_a_blocking_file_and_accepts_a_creatable_path() -> Result<(), String>
{
    let root = unique_command_test_dir("cache-writable");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let blocker = root.join("blocker");
    std::fs::write(&blocker, "file").map_err(|error| error.to_string())?;

    let reason = cache_unwritable_reason(&blocker.join("cache"));
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.contains("is not a directory")),
        "{reason:?}"
    );
    // A missing cache under a writable parent is fine and is not created.
    let missing = root.join("not-yet").join("cache");
    assert_eq!(cache_unwritable_reason(&missing), None);
    assert!(!root.join("not-yet").exists());
    let probes = std::fs::read_dir(&root)
        .map_err(|error| error.to_string())?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains("doctor-probe"))
        .count();
    assert_eq!(probes, 0, "probe file must be removed");
    // An existing layer directory is probed too; a layer path that is a
    // regular file blocks every entry of that layer even though the
    // base itself is writable.
    let base = root.join("cache-base");
    std::fs::create_dir_all(base.join("repo-seam-facts")).map_err(|error| error.to_string())?;
    assert_eq!(cache_unwritable_reason(&base), None);
    assert!(
        !base.join("repo-file-facts").exists(),
        "missing layers must not be created"
    );
    std::fs::write(base.join("repo-file-facts"), "file").map_err(|error| error.to_string())?;
    let layer_reason = cache_unwritable_reason(&base);
    assert!(
        layer_reason.as_deref().is_some_and(
            |text| text.contains("repo-file-facts") && text.contains("is not a directory")
        ),
        "{layer_reason:?}"
    );
    // A regular file at a versioned entry directory blocks that cache
    // even though its layer directory is writable.
    std::fs::remove_file(base.join("repo-file-facts")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(base.join("repo-file-facts")).map_err(|error| error.to_string())?;
    std::fs::write(
        base.join("repo-file-facts")
            .join(analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION),
        "file",
    )
    .map_err(|error| error.to_string())?;
    let version_reason = cache_unwritable_reason(&base);
    assert!(
        version_reason.as_deref().is_some_and(|text| text
            .contains(analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION)
            && text.contains("is not a directory")),
        "{version_reason:?}"
    );
    // A relative cache path with no parent component probes the cwd.
    assert_eq!(
        cache_unwritable_reason(Path::new("ripr-cache-nonexistent")),
        None
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// The first sharded entry directory doctor probes for `base`.
fn first_sharded_entry_dir(base: &Path) -> Result<PathBuf, String> {
    analysis::seam_cache::production_entry_dirs(base)
        .into_iter()
        .find(|(_, makes_subdirs)| *makes_subdirs)
        .map(|(dir, _)| dir)
        .ok_or_else(|| "no sharded entry dir".to_string())
}

/// Denies subdirectory creation in `dir` while (on Windows) leaving
/// file creation allowed: Windows ACL `(AD)` deny, Unix mode `0o555`.
/// Returns `false` when the host cannot deny creation for this
/// process (for example a Unix root run, which bypasses mode bits);
/// on Windows an unenforced deny is a `NOT_ESTABLISHED` error (#9688).
fn deny_subdirectory_creation(dir: &Path) -> Result<bool, String> {
    deny_creation(dir, "(AD)")
}

/// Removes the fixture tree unless the deny was established, so neither
/// an unenforced deny's `NOT_ESTABLISHED` error nor a host that cannot
/// deny leaves a temp tree behind.
fn cleaned_unless_denied(denied: Result<bool, String>, root: &Path) -> Result<bool, String> {
    if !matches!(denied, Ok(true)) {
        let _ = std::fs::remove_dir_all(root);
    }
    denied
}

/// Denies file creation in `dir` while (on Windows) leaving
/// subdirectory creation allowed: Windows ACL `(WD)` deny, Unix
/// mode `0o555` (which denies both there).
fn deny_file_creation(dir: &Path) -> Result<bool, String> {
    deny_creation(dir, "(WD)")
}

fn deny_creation(dir: &Path, windows_deny: &str) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let user = icacls_user()?;
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .arg("/deny")
            .arg(format!("{user}:{windows_deny}"))
            .status()
            .map_err(|error| format!("run icacls deny: {error}"))?;
        if !status.success() {
            return Err(format!("icacls deny failed with {status}"));
        }
        // A successful icacls exit does not prove this process is denied
        // (hosted runners were observed creating through the ACE), so
        // establish the denial first. An unenforced deny fails closed with
        // a named reason rather than passing: a captured early return is
        // indistinguishable from a pass in the Windows receipts. The
        // injected-refusal tests carry the oracle on every host (#9688).
        if creation_is_denied(dir, windows_deny == "(WD)") {
            return Ok(true);
        }
        restore_subdirectory_creation(dir)?;
        Err(format!(
            "NOT_ESTABLISHED: icacls {windows_deny} deny is not enforced for this process (#9688); {}",
            privilege_diagnostic()
        ))
    }
    #[cfg(unix)]
    {
        let _ = windows_deny;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555))
            .map_err(|error| format!("chmod deny dir: {error}"))?;
        // Root bypasses mode bits; detect that instead of faking a pass.
        Ok(creation_is_denied(dir, false))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (dir, windows_deny);
        Ok(false)
    }
}

/// Whether creating a scratch entry in `dir` actually fails for this
/// process: a file when `file` is set, otherwise a subdirectory. A
/// scratch entry that could be created is removed again.
#[cfg(any(windows, unix))]
fn creation_is_denied(dir: &Path, file: bool) -> bool {
    let scratch = dir.join(".ripr-doctor-deny-check");
    if file {
        match std::fs::File::create(&scratch) {
            Ok(_) => {
                let _ = std::fs::remove_file(&scratch);
                false
            }
            Err(_) => true,
        }
    } else {
        match std::fs::create_dir(&scratch) {
            Ok(()) => {
                let _ = std::fs::remove_dir(&scratch);
                false
            }
            Err(_) => true,
        }
    }
}

fn restore_subdirectory_creation(dir: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let user = icacls_user()?;
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .arg("/remove:d")
            .arg(&user)
            .status()
            .map_err(|error| format!("run icacls remove: {error}"))?;
        if !status.success() {
            return Err(format!("icacls remove failed with {status}"));
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("chmod restore dir: {error}"))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = dir;
        Ok(())
    }
}

/// The backup and restore privileges let a directory open with backup
/// intent bypass an ACL deny, which is one hypothesis for #9688. Record
/// their state so a hosted failure says which token it ran with.
#[cfg(windows)]
fn privilege_diagnostic() -> String {
    let output = match std::process::Command::new("whoami")
        .args(["/priv", "/fo", "csv", "/nh"])
        .output()
    {
        Ok(output) => output,
        Err(error) => return format!("whoami /priv unavailable: {error}"),
    };
    let rows: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|row| {
            [
                "SeBackupPrivilege",
                "SeRestorePrivilege",
                "SeTakeOwnershipPrivilege",
            ]
            .iter()
            .any(|name| row.contains(name))
        })
        .map(|row| row.replace('"', ""))
        .collect();
    format!("whoami /priv: [{}]", rows.join("; "))
}

#[cfg(windows)]
fn icacls_user() -> Result<String, String> {
    let user = std::env::var("USERNAME").map_err(|_err| "USERNAME unset".to_string())?;
    match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => Ok(format!("{domain}\\{user}")),
        _ => Ok(user),
    }
}

/// A `create_dir` that refuses inside `denied` with a permission error
/// and otherwise creates for real, standing in for an enforced
/// subdirectory deny on every host (#9688).
fn refuse_creation_in(denied: PathBuf) -> impl Fn(&Path) -> std::io::Result<()> {
    move |path: &Path| {
        if path.parent() == Some(denied.as_path()) {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        } else {
            std::fs::create_dir(path)
        }
    }
}

#[test]
fn probe_creatable_dir_names_an_injected_creation_refusal() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-injected-dir");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let reason = probe_creatable_dir_with(&root, &refuse_creation_in(root.clone()));
    // Control: the same directory with a real create_dir is creatable
    // and the probe leaves no residue.
    let control = probe_creatable_dir(&root);
    let residue = std::fs::read_dir(&root)
        .map_err(|error| error.to_string())?
        .count();
    let _ = std::fs::remove_dir_all(&root);
    let expected = format!("cannot create a directory in {}", root.display());
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.starts_with(&expected)),
        "{reason:?}"
    );
    assert_eq!(control, None);
    assert_eq!(residue, 0);
    Ok(())
}

#[test]
fn cache_unwritable_reason_routes_an_injected_sharded_dir_refusal() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-injected-sharded");
    let base = root.join("cache");
    let sharded = first_sharded_entry_dir(&base)?;
    std::fs::create_dir_all(&sharded).map_err(|error| error.to_string())?;
    let reason = cache_unwritable_reason_with(&base, &refuse_creation_in(sharded.clone()));
    // Control: a refusal outside every probed directory changes nothing.
    let control = cache_unwritable_reason_with(&base, &refuse_creation_in(root.join("elsewhere")));
    let _ = std::fs::remove_dir_all(&root);
    let expected = format!("cannot create a directory in {}", sharded.display());
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.starts_with(&expected)),
        "{reason:?}"
    );
    assert_eq!(control, None);
    Ok(())
}

#[test]
fn cache_unwritable_reason_routes_an_injected_key_dir_refusal() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-injected-key");
    let base = root.join("cache");
    let key_dir = first_sharded_entry_dir(&base)?.join("some-cache-key");
    std::fs::create_dir_all(&key_dir).map_err(|error| error.to_string())?;
    // Only the per-key probe (#6707) creates inside the key directory,
    // so this reason exists only while that probe is routed.
    let reason = cache_unwritable_reason_with(&base, &refuse_creation_in(key_dir.clone()));
    let control = cache_unwritable_reason(&base);
    let _ = std::fs::remove_dir_all(&root);
    let expected = format!("cannot create a directory in {}", key_dir.display());
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.starts_with(&expected)),
        "{reason:?}"
    );
    assert_eq!(control, None);
    Ok(())
}

#[test]
fn probe_creatable_dir_reports_a_directory_that_denies_creation() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-deny-dir");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    if !cleaned_unless_denied(deny_subdirectory_creation(&root), &root)? {
        return Ok(());
    }
    // On Windows the ACL denies only subdirectory creation, so the
    // file probe must still pass: the two probes are separable there.
    #[cfg(windows)]
    assert_eq!(probe_writable(&root), None);
    let reason = probe_creatable_dir(&root);
    restore_subdirectory_creation(&root)?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.contains("cannot create a directory")),
        "{reason:?}"
    );
    Ok(())
}

#[test]
fn cache_unwritable_reason_reports_existing_sharded_dir_denying_subdirectories()
-> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-sharded-deny");
    let base = root.join("cache");
    let sharded = first_sharded_entry_dir(&base)?;
    std::fs::create_dir_all(&sharded).map_err(|error| error.to_string())?;
    if !cleaned_unless_denied(deny_subdirectory_creation(&sharded), &root)? {
        return Ok(());
    }
    let reason = cache_unwritable_reason(&base);
    restore_subdirectory_creation(&sharded)?;
    let _ = std::fs::remove_dir_all(&root);
    // Windows separates file creation (allowed) from subdirectory
    // creation (denied), so the directory probe names the failure.
    // Unix mode bits deny both and the file probe answers first.
    #[cfg(windows)]
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.contains("cannot create a directory")),
        "{reason:?}"
    );
    #[cfg(not(windows))]
    assert!(reason.is_some(), "{reason:?}");
    Ok(())
}

#[test]
fn cache_unwritable_reason_reports_key_dir_denying_subdirectories() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-key-deny");
    let base = root.join("cache");
    let sharded = first_sharded_entry_dir(&base)?;
    let key_dir = sharded.join("some-cache-key");
    std::fs::create_dir_all(&key_dir).map_err(|error| error.to_string())?;
    assert_eq!(cache_unwritable_reason(&base), None);
    if !cleaned_unless_denied(deny_subdirectory_creation(&key_dir), &root)? {
        return Ok(());
    }
    let reason = cache_unwritable_reason(&base);
    restore_subdirectory_creation(&key_dir)?;
    let _ = std::fs::remove_dir_all(&root);
    // Windows separates subdirectory creation (denied) from file
    // creation (allowed), so the directory probe names the failure.
    // Unix mode bits deny both and the file probe answers first.
    #[cfg(windows)]
    assert!(
        reason.as_deref().is_some_and(|text| {
            text.contains("cannot create a directory") && text.contains("some-cache-key")
        }),
        "{reason:?}"
    );
    #[cfg(not(windows))]
    assert!(
        reason
            .as_deref()
            .is_some_and(|text| text.contains("some-cache-key")),
        "{reason:?}"
    );
    Ok(())
}

#[test]
fn cache_unwritable_reason_reports_key_dir_denying_file_writes() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-key-deny-file");
    let base = root.join("cache");
    let sharded = first_sharded_entry_dir(&base)?;
    let key_dir = sharded.join("some-cache-key");
    std::fs::create_dir_all(&key_dir).map_err(|error| error.to_string())?;
    assert_eq!(cache_unwritable_reason(&base), None);
    if !cleaned_unless_denied(deny_file_creation(&key_dir), &root)? {
        return Ok(());
    }
    // On Windows the ACL denies only file creation, so the
    // subdirectory probe must still pass: the two probes are
    // separable there, and production writes its manifest file
    // directly in the key directory.
    #[cfg(windows)]
    assert_eq!(probe_creatable_dir(&key_dir), None);
    let reason = cache_unwritable_reason(&base);
    restore_subdirectory_creation(&key_dir)?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        reason.as_deref().is_some_and(|text| {
            text.contains("cannot write in") && text.contains("some-cache-key")
        }),
        "{reason:?}"
    );
    Ok(())
}

#[test]
fn failed_probe_write_reports_residue_when_removal_also_fails() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-write-residue");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    // A directory at the probe path makes `remove_file` fail on
    // every supported platform, standing in for an undeletable file.
    let probe = root.join(".ripr-doctor-probe-file-0-0");
    std::fs::create_dir_all(&probe).map_err(|error| error.to_string())?;
    let error = std::io::Error::other("injected write failure");
    let reason = failed_probe_write_reason(&probe, &root, &error);
    assert!(probe.exists(), "residue must remain for this control");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        reason.contains("cannot write in")
            && reason.contains("cannot remove probe file")
            && reason.contains(".ripr-doctor-probe-file-0-0"),
        "{reason}"
    );
    // When removal succeeds, only the write failure is reported and
    // no probe file is left behind.
    let root = unique_command_test_dir("cache-probe-write-cleanup");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let probe = root.join(".ripr-doctor-probe-file-0-1");
    std::fs::write(&probe, b"x").map_err(|error| error.to_string())?;
    let reason = failed_probe_write_reason(&probe, &root, &error);
    let probe_left = probe.exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(!probe_left, "probe file must be removed");
    assert!(
        reason.contains("cannot write in") && !reason.contains("cannot remove"),
        "{reason}"
    );
    Ok(())
}

#[test]
fn probe_removal_failure_is_reported_not_left_silent() -> Result<(), String> {
    let root = unique_command_test_dir("cache-probe-removal");
    let probe = root.join(".ripr-doctor-probe-dir-0-0");
    std::fs::create_dir_all(&probe).map_err(|error| error.to_string())?;
    std::fs::write(probe.join("occupant"), "x").map_err(|error| error.to_string())?;
    // A non-empty probe directory cannot be removed with `remove_dir`.
    let dir_reason = remove_probe_dir(&probe);
    let file_reason = remove_probe_file(&root.join(".ripr-doctor-probe-file-0-0"));
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        dir_reason
            .as_deref()
            .is_some_and(|text| text.contains("cannot remove probe directory")),
        "{dir_reason:?}"
    );
    assert!(
        file_reason
            .as_deref()
            .is_some_and(|text| text.contains("cannot remove probe file")),
        "{file_reason:?}"
    );
    Ok(())
}

#[test]
fn doctor_screen_skips_the_cache_probe_when_the_root_is_missing() -> Result<(), String> {
    let root = unique_command_test_dir("doctor-screen-missing-root");
    if root.exists() {
        return Err(format!("test root unexpectedly exists: {}", root.display()));
    }
    let binary = quiet_binary();
    let config = Ok(RiprConfig::default());
    let environment = empty_environment();
    let report = passing_report();
    let lines = render_doctor_human_screen(DoctorHumanScreen {
        root: &root,
        profile: output::doctor::DoctorProfile::Analysis,
        report: &report,
        config: &config,
        environment: &environment,
        binary: &binary,
        verbose: false,
        passed: true,
    });
    assert!(
        !lines.iter().any(|line| line.contains("Cache not writable")),
        "{lines:?}"
    );
    assert!(
        !root.exists(),
        "missing root must not be created by probing"
    );
    Ok(())
}

/// The artifact-root list the production probes build for a default
/// (non-relocated) workspace, without reading the process environment
/// (#8751 keeps the cache base a parameter so tests stay env-independent).
fn default_artifact_roots(root: &Path) -> Vec<PathBuf> {
    analysis::ripr_artifact_roots(root, &root.join("target/ripr/cache"), None)
}

#[test]
fn ripr_artifact_ignore_names_the_gitignore_entry() -> Result<(), String> {
    use output::doctor::DoctorArtifactIgnore;
    let root = unique_command_test_dir("artifact-unignored");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    // No artifact root: nothing to warn about, and no git probe needed.
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::NoArtifacts
    );

    let artifact = root.join("target").join("ripr").join("pilot");
    std::fs::create_dir_all(&artifact).map_err(|error| error.to_string())?;
    // Establish the repository before asserting coverage: outside a
    // repository the probe's outcome depends on the machine (an
    // ancestor worktree or a global exclude file can answer for a
    // directory that is not itself a repo), so the NotChecked arm is
    // not pinned here.
    // Pin the repository-local excludes file to an empty file: a host
    // whose global `core.excludesFile` ignores `target/` would otherwise
    // make the Unignored arm below read as Ignored for a valid host
    // configuration (#8257 review).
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
    // A repository whose ignore rules do not cover target/ripr warns and
    // names the exact entry to add (#7663). The typed evidence is what
    // both the human line and the JSON report carry (#8257 review).
    match ripr_artifact_ignore(&root, &default_artifact_roots(&root)) {
        DoctorArtifactIgnore::Unignored { warning } => {
            assert!(warning.contains("/target/ripr/"), "{warning}");
            // #9033: an advisory never wears the blocking `!` mark.
            assert!(warning.starts_with("~ "), "{warning}");
        }
        other => return Err(format!("expected Unignored, got {other:?}")),
    }
    // The covering entry silences it.
    std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::Ignored
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ripr_artifact_ignore_advises_the_whole_target_dir_for_a_cargo_project() -> Result<(), String> {
    use output::doctor::DoctorArtifactIgnore;
    let root = unique_command_test_dir("artifact-cargo-target");
    std::fs::create_dir_all(root.join("target/ripr/pilot")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    let empty_excludes = root.join("empty-excludes");
    std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
    for args in [
        ["init"].as_slice(),
        [
            "config",
            "core.excludesFile",
            empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
        ]
        .as_slice(),
    ] {
        crate::git::run_git(&root, args).map_err(|error| error.to_string())?;
    }
    // The repair preflight needs `target/` itself ignored, so the advice
    // for a Cargo project is `/target/`, not the child-only `/target/ripr/`.
    let DoctorArtifactIgnore::Unignored { warning } =
        ripr_artifact_ignore(&root, &default_artifact_roots(&root))
    else {
        return Err("expected Unignored".to_string());
    };
    let entry = warning
        .split_once("Add this line to .gitignore: ")
        .ok_or("missing advice")?
        .1;
    assert_eq!(entry, "/target/", "{warning}");
    // A child-only ignore file inside `target/` (git applies it to the
    // contents, not to `target` itself) does not satisfy the preflight
    // either, so the ripr self-ignore fallback must not read it as
    // coverage of the build directory.
    std::fs::write(root.join("target/.gitignore"), "*\n").map_err(|error| error.to_string())?;
    assert!(
        matches!(
            ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
            DoctorArtifactIgnore::Unignored { .. }
        ),
        "a child-only target/.gitignore must keep the /target/ advice"
    );
    std::fs::remove_file(root.join("target/.gitignore")).map_err(|error| error.to_string())?;
    // A child-only `/target/ripr/` rule (the old advice) does not satisfy
    // the preflight, so doctor still flags it and names `/target/`.
    std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    let DoctorArtifactIgnore::Unignored { warning } =
        ripr_artifact_ignore(&root, &default_artifact_roots(&root))
    else {
        return Err("expected Unignored for a child-only rule".to_string());
    };
    assert!(warning.ends_with("/target/"), "{warning}");
    assert!(!warning.contains("would commit"), "{warning}");
    assert!(warning.contains("Rust repair requires"), "{warning}");
    std::fs::write(root.join(".gitignore"), format!("{entry}\n"))
        .map_err(|error| error.to_string())?;
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::Ignored
    );
    let build_output = crate::git::run_git_output_with_deadline(
        &root,
        &["check-ignore", "--no-index", "-q", "--", "target"],
        Some(std::time::Duration::from_secs(5)),
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(build_output.status.code(), Some(0), "{build_output:?}");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn first_check_note_names_the_entry_only_while_unignored() -> Result<(), String> {
    let root = unique_command_test_dir("artifact-first-check");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let empty_excludes = root.join("empty-excludes");
    std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
    for args in [
        ["init"].as_slice(),
        [
            "config",
            "core.excludesFile",
            empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
        ]
        .as_slice(),
    ] {
        crate::git::run_git(&root, args).map_err(|error| error.to_string())?;
    }
    // With no output yet, the default root needs no chore: ripr marks the
    // tree it creates as self-ignoring (#14315).
    assert_eq!(first_check_artifact_ignore_note(&root), None);
    // An older, unmarked tree is still uncovered and gets the note.
    std::fs::create_dir_all(root.join("target/ripr/reports")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("target/ripr/reports/old.json"), "{}")
        .map_err(|error| error.to_string())?;
    let note = first_check_artifact_ignore_note(&root).ok_or("expected a note")?;
    assert!(note.contains("/target/ripr/"), "{note}");
    // Nothing under the roots is tracked here, so the note must not name
    // a cure whose command would fail with "did not match any files"
    // (#12432 wrong-repair-signal control).
    assert!(
        !note.contains("rm --cached"),
        "untracked artifacts must not get the untrack clause: {note}"
    );
    std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    assert_eq!(first_check_artifact_ignore_note(&root), None);
    // Outside a repository nothing is established, so nothing is said.
    let bare = unique_command_test_dir("artifact-first-check-bare");
    std::fs::create_dir_all(&bare).map_err(|error| error.to_string())?;
    assert_eq!(first_check_artifact_ignore_note(&bare), None);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&bare);
    Ok(())
}

/// A minimal Cargo scratch repository whose ignore rules cover nothing;
/// `commit_target` decides whether the index already holds a file under
/// `target/` — the trap's committed state (#12432).
fn cargo_scratch_repo(label: &str, commit_target: bool) -> Result<PathBuf, String> {
    let root = unique_command_test_dir(label);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("target/ripr/cache")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("target/ripr/cache/committed-entry.json"), "{}")
        .map_err(|error| error.to_string())?;
    let empty_excludes = root.join("empty-excludes");
    std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
    for args in [
        ["init", "-b", "main"].as_slice(),
        [
            "config",
            "core.excludesFile",
            empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
        ]
        .as_slice(),
        ["config", "user.email", "ripr@example.invalid"].as_slice(),
        ["config", "user.name", "ripr tests"].as_slice(),
    ] {
        crate::git::run_git(&root, args).map_err(|error| error.to_string())?;
    }
    crate::git::run_git(&root, &["add", "Cargo.toml", "src/lib.rs"])
        .map_err(|error| error.to_string())?;
    if commit_target {
        crate::git::run_git(&root, &["add", "--", "target"]).map_err(|error| error.to_string())?;
    }
    crate::git::run_git(&root, &["commit", "-q", "-m", "base"])
        .map_err(|error| error.to_string())?;
    Ok(root)
}

/// #12432 red/green: with a file under `target/` already committed, the
/// first-`check` note keeps the entry advice AND names the exact bound
/// untrack command — adding the ignore line alone cannot cure the trap.
/// The shared builder's `--literal-pathspecs` + `--` shape is pinned here
/// because a bare `git rm -r --cached target` pasted from another
/// directory untracks the wrong repository (#8301).
#[test]
fn first_check_note_names_the_untrack_cure_once_artifacts_are_tracked() -> Result<(), String> {
    let root = cargo_scratch_repo("artifact-first-check-tracked", true)?;
    let note = first_check_artifact_ignore_note(&root).ok_or("expected a note")?;
    assert!(
        note.contains("Add this line to .gitignore: /target/"),
        "{note}"
    );
    assert!(
        note.contains("git -C ")
            && note.contains("--literal-pathspecs rm --cached -r -- target/ripr"),
        "{note}"
    );
    assert!(note.contains("already tracked by git"), "{note}");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #12432 control: the same setup without the committed target file
/// keeps today's note — no untrack command, because on a first run
/// nothing is committed and the command would fail.
#[test]
fn first_check_note_without_tracked_artifacts_has_no_untrack_clause() -> Result<(), String> {
    let root = cargo_scratch_repo("artifact-first-check-untracked", false)?;
    let note = first_check_artifact_ignore_note(&root).ok_or("expected a note")?;
    assert!(
        note.contains("Add this line to .gitignore: /target/"),
        "{note}"
    );
    assert!(
        !note.contains("rm --cached"),
        "untracked artifacts must not get the untrack clause: {note}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn init_artifact_ignore_repo(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let empty_excludes = root.join("empty-excludes");
    std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
    for args in [
        ["init", "-q"].as_slice(),
        [
            "config",
            "core.excludesFile",
            empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
        ]
        .as_slice(),
        ["config", "user.email", "ripr@example.invalid"].as_slice(),
        ["config", "user.name", "ripr tests"].as_slice(),
    ] {
        crate::git::run_git(root, args).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// #12100: relocated in-repository cache bases join the first-`check` ignore
/// verdict; Cargo projects stay silent for the default tree before the first
/// write while still warning on relocated bases; bases outside the repo stay
/// out of scope.
#[test]
fn first_check_ignore_verdict_covers_relocated_cache_and_cargo_silence() -> Result<(), String> {
    use output::doctor::DoctorArtifactIgnore;

    let root = unique_command_test_dir("first-check-relocated-verdict");
    init_artifact_ignore_repo(&root)?;
    let relocated_roots = analysis::ripr_artifact_roots(&root, &root.join(".ripr-cache"), None);
    let DoctorArtifactIgnore::Unignored { warning } =
        artifact_ignore_verdict(&root, &relocated_roots)
    else {
        return Err("expected a pre-emptive warning for relocated layers".to_string());
    };
    assert!(warning.contains("will write artifacts under"), "{warning}");
    assert!(warning.contains(".ripr-cache"), "{warning}");
    assert!(
        !warning.contains("/target/ripr/"),
        "default root must not be named in the pre-emptive warning: {warning}"
    );
    let advice_lines = warning
        .split_once("Add these lines to .gitignore:\n")
        .map(|(_, lines)| lines.to_string())
        .or_else(|| {
            warning
                .split_once("Add this line to .gitignore: ")
                .map(|(_, line)| line.to_string())
        })
        .ok_or("missing gitignore advice")?;
    assert!(
        !advice_lines.contains(", /"),
        "comma-joined patterns are not pasteable: {advice_lines}"
    );
    assert!(
        advice_lines.contains(".ripr-cache"),
        "entries must name only relocated roots: {advice_lines}"
    );
    assert!(
        !advice_lines.contains("/target/ripr/"),
        "entries must not name the default root: {advice_lines}"
    );

    std::fs::write(root.join(".gitignore"), "/.ripr-cache/\n")
        .map_err(|error| error.to_string())?;
    assert_eq!(
        artifact_ignore_verdict(&root, &relocated_roots),
        DoctorArtifactIgnore::Ignored
    );

    let outside = std::env::temp_dir().join(format!(
        "ripr-first-check-outside-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let outside_roots = analysis::ripr_artifact_roots(&root, &outside, None);
    assert_eq!(outside_roots, vec![PathBuf::from("target").join("ripr")]);
    assert_eq!(
        artifact_ignore_verdict(&root, &outside_roots),
        DoctorArtifactIgnore::NoArtifacts
    );

    let cargo_root = unique_command_test_dir("first-check-cargo-silent");
    init_artifact_ignore_repo(&cargo_root)?;
    std::fs::write(
        cargo_root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    let cargo_roots =
        analysis::ripr_artifact_roots(&cargo_root, &cargo_root.join("target/ripr/cache"), None);
    assert_eq!(
        artifact_ignore_verdict(&cargo_root, &cargo_roots),
        DoctorArtifactIgnore::NoArtifacts
    );

    let cargo_reloc = unique_command_test_dir("first-check-cargo-relocated");
    init_artifact_ignore_repo(&cargo_reloc)?;
    std::fs::write(
        cargo_reloc.join("Cargo.toml"),
        "[package]\nname = \"y\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    let cargo_reloc_roots =
        analysis::ripr_artifact_roots(&cargo_reloc, &cargo_reloc.join(".ripr-cache"), None);
    let DoctorArtifactIgnore::Unignored { warning } =
        artifact_ignore_verdict(&cargo_reloc, &cargo_reloc_roots)
    else {
        return Err("cargo project must still warn on relocated bases".to_string());
    };
    assert!(
        warning.contains(".ripr-cache"),
        "relocated entries must be named: {warning}"
    );
    assert!(
        !warning.contains("/target/ripr/"),
        "cargo first-run silence for default root: {warning}"
    );

    let both = unique_command_test_dir("first-check-covered-default");
    init_artifact_ignore_repo(&both)?;
    std::fs::write(both.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    let both_roots = analysis::ripr_artifact_roots(&both, &both.join(".ripr-cache"), None);
    let DoctorArtifactIgnore::Unignored { warning } = artifact_ignore_verdict(&both, &both_roots)
    else {
        return Err("relocated roots must still warn when default is covered".to_string());
    };
    assert!(warning.contains(".ripr-cache"), "{warning}");
    assert!(
        !warning.contains("/target/ripr/"),
        "covered default must not reappear in the note: {warning}"
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&cargo_root);
    let _ = std::fs::remove_dir_all(&cargo_reloc);
    let _ = std::fs::remove_dir_all(&both);
    Ok(())
}

/// #12432 control matrix for the clause builder itself: only a positive
/// `Tracked` probe adds the cure; `Untracked` and `NotChecked` keep the
/// entry advice without claiming a fact the probe did not establish.
#[test]
fn note_cure_clause_follows_the_tracking_verdict() -> Result<(), String> {
    let warning = "warning text".to_string();
    assert_eq!(
        note_with_tracking_probe(
            warning.clone(),
            ArtifactTrackingProbe::Tracked(vec![PathBuf::from("target")]),
            Path::new("."),
        ),
        format!(
            "{warning}\n\nThese files are already tracked by git, so adding the line alone \
                 will not remove them; untrack them with: git --literal-pathspecs rm \
                 --cached -r -- target"
        )
    );
    assert_eq!(
        note_with_tracking_probe(
            warning.clone(),
            ArtifactTrackingProbe::Untracked,
            Path::new("."),
        ),
        warning
    );
    assert_eq!(
        note_with_tracking_probe(
            warning.clone(),
            ArtifactTrackingProbe::NotChecked,
            Path::new("."),
        ),
        warning
    );
    Ok(())
}

#[test]
fn preemptive_artifact_ignore_needs_no_chore_for_the_self_ignoring_default_root()
-> Result<(), String> {
    use output::doctor::DoctorArtifactIgnore;
    let root = unique_command_test_dir("artifact-preemptive");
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
    // Nothing exists yet: the existing verdict has nothing to probe.
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::NoArtifacts
    );
    // A non-Cargo project needs no ignore chore before the first write:
    // the default `target/ripr` tree ignores itself when a command first
    // writes there, so the pre-emptive arm reports nothing to cover. The
    // relocated-base arm keeps the #9858 warning (tested below).
    assert_eq!(
        preemptive_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::NoArtifacts
    );
    // The guard alone creates nothing; the first write into the guarded
    // tree gives it the self-ignore file, and the existing-artifact
    // verdict then reads the tree as ignored even though no rule names
    // `target/ripr` itself.
    crate::atomic_file::ensure_report_output_contained(&root)?;
    assert!(!root.join("target").exists());
    crate::atomic_file::write(&root.join("target/ripr/reports/x.json"), b"{}", "test")?;
    assert!(root.join("target/ripr/.gitignore").is_file());
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::Ignored
    );
    std::fs::remove_dir_all(root.join("target")).map_err(|error| error.to_string())?;
    // A Cargo project keeps first-run silence for the default tree only.
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(
        preemptive_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::NoArtifacts
    );
    // Relocated bases still warn inside a Cargo project (#12100).
    let cargo_relocated = analysis::ripr_artifact_roots(&root, &root.join(".ripr-cache"), None);
    match preemptive_artifact_ignore(&root, &cargo_relocated) {
        DoctorArtifactIgnore::Unignored { warning } => {
            assert!(warning.contains("will write artifacts under"), "{warning}");
            assert!(warning.contains(".ripr-cache"), "{warning}");
            assert!(!warning.contains("/target/ripr/"), "{warning}");
            assert!(
                warning.contains("Add these lines to .gitignore:"),
                "multiple relocated layers need line-per-pattern advice: {warning}"
            );
        }
        other => return Err(format!("expected Unignored, got {other:?}")),
    }
    // A relocated in-repository base is not self-ignoring, so the
    // pre-emptive arm still warns for it, naming only that root.
    std::fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
    let relocated = analysis::ripr_artifact_roots(&root, &root.join(".ripr-cache"), None);
    let warned = match preemptive_artifact_ignore(&root, &relocated) {
        DoctorArtifactIgnore::Unignored { warning } => warning,
        other => return Err(format!("expected Unignored, got {other:?}")),
    };
    assert!(warned.contains("will write artifacts under"), "{warned}");
    assert!(warned.contains("/.ripr-cache/"), "{warned}");
    assert!(!warned.contains("/target/ripr/"), "{warned}");
    assert!(
        warned.contains("Add these lines to .gitignore:"),
        "{warned}"
    );
    let paste = warned
        .split_once("Add these lines to .gitignore:\n")
        .ok_or("missing multi-line advice")?
        .1;
    assert!(
        !paste.contains(", /"),
        "comma-joined patterns are not pasteable: {paste}"
    );
    let lines: Vec<String> = paste
        .lines()
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    assert!(
        lines.len() > 1,
        "relocated cache layers must each get a line: {paste}"
    );
    let mut gitignore = String::new();
    for line in &lines {
        gitignore.push_str(line);
        gitignore.push('\n');
    }
    std::fs::write(root.join(".gitignore"), gitignore).map_err(|error| error.to_string())?;
    for line in &lines {
        let relative = line.trim_start_matches('/').trim_end_matches('/');
        let probe_path = root.join(relative).join(".gitkeep");
        std::fs::create_dir_all(probe_path.parent().ok_or("missing parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(&probe_path, "").map_err(|error| error.to_string())?;
        let probe = format!("{relative}/.gitkeep");
        let check = crate::git::run_git_output_with_deadline(
            &root,
            &["check-ignore", "--no-index", "-q", "--", probe.as_str()],
            Some(std::time::Duration::from_secs(5)),
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(
            check.status.code(),
            Some(0),
            "advised line {line} must ignore {relative}: {check:?}"
        );
    }
    // A covering entry silences it.
    // (already written from the pasteable advice above)
    assert_eq!(
        preemptive_artifact_ignore(&root, &relocated),
        DoctorArtifactIgnore::Ignored
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ripr_artifact_ignore_probes_a_relocated_cache_root() -> Result<(), String> {
    // #8751: when RIPR_CACHE_DIR moves the artifact base inside the
    // repository (e.g. `.ripr-cache` to keep `target/` clean), the
    // ignore verdict must probe the relocated writer layer, not the
    // default root, and name it in the warning. PR #8901 review
    // (devin #3): the probe targets the writer's layer directories
    // (what ripr actually creates and owns), not the whole base.
    use output::doctor::DoctorArtifactIgnore;
    let root = unique_command_test_dir("artifact-relocated");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let relocated_layer = root.join(".ripr-cache").join("repo-seam-facts");
    std::fs::create_dir_all(&relocated_layer).map_err(|error| error.to_string())?;
    let artifact_roots = analysis::ripr_artifact_roots(&root, &root.join(".ripr-cache"), None);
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
    // The default `target/ripr` does not exist, so only the relocated
    // layer drives the verdict: it is uncovered, and the warning names
    // `/.ripr-cache/repo-seam-facts/` rather than the default entry.
    match ripr_artifact_ignore(&root, &artifact_roots) {
        DoctorArtifactIgnore::Unignored { warning } => {
            assert!(
                warning.contains("/.ripr-cache/repo-seam-facts/"),
                "{warning}"
            );
            assert!(!warning.contains("/target/ripr/"), "{warning}");
        }
        other => return Err(format!("expected Unignored, got {other:?}")),
    }
    std::fs::write(root.join(".gitignore"), "/.ripr-cache/repo-seam-facts/\n")
        .map_err(|error| error.to_string())?;
    assert_eq!(
        ripr_artifact_ignore(&root, &artifact_roots),
        DoctorArtifactIgnore::Ignored
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ripr_artifact_tracking_names_the_untrack_command() -> Result<(), String> {
    use output::doctor::{DoctorArtifactIgnore, DoctorArtifactTracking};
    let root = unique_command_test_dir("artifact-tracked");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    // Outside a repository nothing is established.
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
    // A repository with an empty index is positively untracked.
    assert_eq!(
        ripr_artifact_tracking(&root, &default_artifact_roots(&root)),
        DoctorArtifactTracking::Untracked
    );

    let artifact = root.join("target").join("ripr").join("pilot");
    std::fs::create_dir_all(&artifact).map_err(|error| error.to_string())?;
    std::fs::write(artifact.join("report.json"), "{}").map_err(|error| error.to_string())?;
    std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
        .map_err(|error| error.to_string())?;
    // Ignored but never added: the ignore rule is not tracking.
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::Ignored
    );
    assert_eq!(
        ripr_artifact_tracking(&root, &default_artifact_roots(&root)),
        DoctorArtifactTracking::Untracked
    );

    // Force-add past the ignore rule: the exact state of an earlier
    // commit that predates the rule. The ignore verdict stays Ignored.
    crate::git::run_git(&root, &["add", "-f", "--", "target/ripr/pilot/report.json"])
        .map_err(|error| error.to_string())?;
    assert_eq!(
        ripr_artifact_ignore(&root, &default_artifact_roots(&root)),
        DoctorArtifactIgnore::Ignored
    );
    match ripr_artifact_tracking(&root, &default_artifact_roots(&root)) {
        DoctorArtifactTracking::Tracked { warning } => {
            // A non-cwd root must be named in the remedy, so pasting it
            // elsewhere cannot untrack another repository's files.
            assert!(
                warning.contains("git -C ") && warning.contains("rm --cached -r -- target/ripr"),
                "{warning}"
            );
            assert!(
                warning.contains(&crate::agent::loop_commands::shell_arg(
                    &output::path::human_path(&root)
                )),
                "{warning}"
            );
        }
        other => return Err(format!("expected Tracked, got {other:?}")),
    }
    let _ = std::fs::remove_dir_all(&root);

    // A root git cannot even run in establishes nothing: the spawn
    // fails and doctor reports NotChecked rather than a verdict.
    assert_eq!(
        ripr_artifact_tracking(&root, &default_artifact_roots(&root)),
        DoctorArtifactTracking::NotChecked
    );
    Ok(())
}

#[test]
fn untrack_command_binds_non_default_roots_and_quotes_them() {
    let default_roots = vec![PathBuf::from("target").join("ripr")];
    // The default root keeps the short form: there is no other repository
    // to confuse it with.
    assert_eq!(
        analysis::untrack_artifacts_command(Path::new("."), &default_roots),
        "git --literal-pathspecs rm --cached -r -- target/ripr"
    );
    // Any other root is named, so the command cannot act elsewhere.
    assert_eq!(
        analysis::untrack_artifacts_command(Path::new("other-repo"), &default_roots),
        "git -C other-repo --literal-pathspecs rm --cached -r -- target/ripr"
    );
    // A root with spaces must stay one shell word.
    let spaced = analysis::untrack_artifacts_command(Path::new("my repo"), &default_roots);
    assert!(
        spaced.starts_with("git -C ") && !spaced.starts_with("git -C my repo "),
        "{spaced}"
    );
    assert!(
        spaced.ends_with(" --literal-pathspecs rm --cached -r -- target/ripr"),
        "{spaced}"
    );
    // A relocated root joins the pathspec list (#8751).
    let relocated = vec![
        PathBuf::from("target").join("ripr"),
        PathBuf::from(".ripr-cache"),
    ];
    assert_eq!(
        analysis::untrack_artifacts_command(Path::new("."), &relocated),
        "git --literal-pathspecs rm --cached -r -- target/ripr .ripr-cache"
    );
    // PR #8901 security review (devin #9): shell metacharacters in a
    // configured root must stay inside one quoted shell word, so pasting
    // the printed remedy cannot execute injected text.
    let hostile = "build/cache;touch ripr-pwned";
    let hostile_command =
        analysis::untrack_artifacts_command(Path::new("."), &[PathBuf::from(hostile)]);
    let raw_suffix = format!("-- {hostile}");
    assert!(
        !hostile_command.ends_with(raw_suffix.as_str()),
        "raw metacharacters reached the command: {hostile_command}"
    );
    let quoted_posix = format!(
        "-- {}",
        crate::agent::loop_commands::shell_arg_for(hostile, false)
    );
    let quoted_windows = format!(
        "-- {}",
        crate::agent::loop_commands::shell_arg_for(hostile, true)
    );
    assert!(
        hostile_command.ends_with(quoted_posix.as_str())
            || hostile_command.ends_with(quoted_windows.as_str()),
        "hostile root is not a single quoted word: {hostile_command}"
    );
}

#[cfg(unix)]
#[test]
fn ripr_artifact_ignore_advice_covers_only_the_literal_root() -> Result<(), String> {
    use output::doctor::DoctorArtifactIgnore;
    let root = unique_command_test_dir("literal-ignore-advice");
    std::fs::create_dir_all(root.join("build/cache*/nested")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("empty-excludes"), "").map_err(|error| error.to_string())?;
    crate::git::run_git(&root, &["init"]).map_err(|error| error.to_string())?;
    // Use an absolute excludes path so neither the test host nor Git's
    // relative config-path interpretation can supply the expected rule.
    let excludes = root.join("empty-excludes");
    crate::git::run_git(
        &root,
        &[
            "config",
            "core.excludesFile",
            excludes.to_str().ok_or("non-UTF-8 path")?,
        ],
    )
    .map_err(|error| error.to_string())?;
    let roots = [PathBuf::from("build/cache*")];
    let DoctorArtifactIgnore::Unignored { warning } = ripr_artifact_ignore(&root, &roots) else {
        return Err("expected missing ignore rule".to_string());
    };
    let entry = warning
        .split_once("Add this line to .gitignore: ")
        .ok_or("missing advice")?
        .1;
    assert_eq!(entry, r"/build/cache\*/");
    std::fs::write(root.join(".gitignore"), format!("{entry}\n"))
        .map_err(|error| error.to_string())?;
    for (path, expected) in [
        ("build/cache*/nested/a.json", Some(0)),
        ("build/cache1/user.rs", Some(1)),
        ("build/cache-other/user.rs", Some(1)),
    ] {
        let probe = crate::git::run_git_output_with_deadline(
            &root,
            &["check-ignore", "--no-index", "-q", "--", path],
            Some(std::time::Duration::from_secs(5)),
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(probe.status.code(), expected, "{path}: {probe:?}");
    }
    assert_eq!(
        ripr_artifact_ignore(&root, &roots),
        DoctorArtifactIgnore::Ignored
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ripr_artifact_tracking_treats_configured_roots_as_literal_paths() -> Result<(), String> {
    // Owner P1 (PR #8901): a configured root such as `build/cache*` is a
    // literal directory name, never a git pathspec glob. With only
    // `build/cache1/user.rs` tracked, the probe must not wildcard-match
    // it under the configured root — doctor and diff intake agree on
    // literal component semantics.
    use output::doctor::DoctorArtifactTracking;
    let root = unique_command_test_dir("artifact-literal-pathspec");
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
    std::fs::create_dir_all(root.join("build").join("cache1"))
        .map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("build").join("cache1").join("user.rs"),
        "fn f() {}\n",
    )
    .map_err(|error| error.to_string())?;
    crate::git::run_git(&root, ["add", "--", "build/cache1/user.rs"].as_slice())
        .map_err(|error| error.to_string())?;
    let literal_roots = vec![PathBuf::from("build").join("cache*")];
    assert_eq!(
        ripr_artifact_tracking(&root, &literal_roots),
        DoctorArtifactTracking::Untracked,
        "a tracked build/cache1 file must not match the literal build/cache* root"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn ripr_artifact_tracking_matches_literal_star_directory_descendants() -> Result<(), String> {
    // PR #8901 review (coderabbit): the POSITIVE side of the literal
    // root contract — a tracked file beneath a directory literally
    // named `build/cache*` must match the configured `build/cache*`
    // root. The earlier glob-escaped pathspec (`build/cache\*`) failed
    // this on git 2.47 (no match at all), silently dropping real
    // artifacts from the tracking warning; plain roots under the
    // global `--literal-pathspecs` switch match both literal-star
    // directories and glob-free roots. Windows cannot create a `*`
    // directory name at all, so the positive case is unix-only (the
    // negative case above runs everywhere).
    use output::doctor::DoctorArtifactTracking;
    let root = unique_command_test_dir("artifact-literal-star-positive");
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
    std::fs::create_dir_all(root.join("build").join("cache*"))
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("build").join("cache*").join("a.json"), "{}\n")
        .map_err(|error| error.to_string())?;
    crate::git::run_git(&root, ["add", "--", "build/cache*/a.json"].as_slice())
        .map_err(|error| error.to_string())?;
    let literal_roots = vec![PathBuf::from("build").join("cache*")];
    match ripr_artifact_tracking(&root, &literal_roots) {
        DoctorArtifactTracking::Tracked { warning } => {
            assert!(
                warning.contains("rm --cached -r -- 'build/cache*'")
                    || warning.contains("rm --cached -r -- build/cache*"),
                "the remedy must name the literal-star root: {warning}"
            );
        }
        other => return Err(format!("expected Tracked, got {other:?}")),
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ripr_artifact_tracking_untrack_names_only_indexed_roots() -> Result<(), String> {
    // PR #8901 review (devin #4): when only relocated artifacts are
    // tracked, the printed `git rm --cached` must name only the indexed
    // roots — an unmatched default-root pathspec would make git reject
    // the whole command.
    use output::doctor::DoctorArtifactTracking;
    let root = unique_command_test_dir("artifact-relocated-only");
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
    let layer_dir = root.join(".ripr-cache").join("repo-seam-facts");
    std::fs::create_dir_all(&layer_dir).map_err(|error| error.to_string())?;
    std::fs::write(layer_dir.join("a.json"), "{}").map_err(|error| error.to_string())?;
    crate::git::run_git(
        &root,
        ["add", "--", ".ripr-cache/repo-seam-facts/a.json"].as_slice(),
    )
    .map_err(|error| error.to_string())?;
    let artifact_roots = vec![
        PathBuf::from("target").join("ripr"),
        PathBuf::from(".ripr-cache").join("repo-seam-facts"),
    ];
    match ripr_artifact_tracking(&root, &artifact_roots) {
        DoctorArtifactTracking::Tracked { warning } => {
            // #9033: an advisory never wears the blocking `!` mark.
            assert!(warning.starts_with("~ "), "{warning}");
            assert!(
                warning.contains("rm --cached -r -- .ripr-cache/repo-seam-facts"),
                "{warning}"
            );
            // Match the root as a pathspec only: the `git -C <root>`
            // prefix legitimately embeds the temp checkout path, which on
            // Linux CI lives under `target/ripr-command-...` and would
            // false-positive a bare substring check.
            assert!(
                !warning.contains("-- target/ripr"),
                "untracked default root must not reach the remedy: {warning}"
            );
        }
        other => return Err(format!("expected Tracked, got {other:?}")),
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn generated_workflow_line_flags_unpinned_and_other_version_installs() {
    // The exact install step `ripr 0.10.0 init --ci github` wrote.
    let v010 = "      - name: Install ripr\n        run: cargo install ripr --locked\n";
    let pinned =
        "      - name: Install ripr\n        run: cargo install ripr --version 0.11.0 --locked\n";

    let unpinned = generated_workflow_line(Path::new("."), v010, "0.11.0");
    assert!(
        unpinned
            .as_deref()
            .is_some_and(|line| line.contains("without a version")
                && line.contains("ripr init --ci github --force")),
        "{unpinned:?}"
    );
    // #5208: keep this leg release-proof: the stale pin must differ
    // from both the current version and its computed fallback, or the
    // next release bump flips this case into the fallback arm.
    let current = "99.0.0";
    let fallback = crate::cli::commands::init_workflow::workflow_install_version(current);
    assert_ne!(
        fallback, current,
        "test setup: {current} must stay unreleased"
    );
    let stale = "98.0.0";
    assert_ne!(
        stale, fallback,
        "test setup: stale pin must not equal the fallback"
    );
    let stale_workflow = format!(
        "      - name: Install ripr\n        run: cargo install ripr --version {stale} --locked\n"
    );
    let older = generated_workflow_line(Path::new("."), &stale_workflow, current);
    assert!(
        older.as_deref().is_some_and(|line| line.contains(&format!(
            "installs ripr {stale}, but this is ripr {current}"
        ))),
        "{older:?}"
    );
    assert_eq!(
        generated_workflow_line(Path::new("."), pinned, "0.11.0"),
        None
    );
    assert_eq!(
        generated_workflow_line(Path::new("."), "jobs: {}\n", "0.11.0"),
        None
    );
    // #5409: the template installs through the release's ripr-check
    // action, so its tag is the pin doctor compares.
    let action = |tag: &str| {
        format!(
            "      - name: Install ripr\n        id: install\n        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{tag}\n        with:\n          version: {tag}\n"
        )
    };
    assert_eq!(
        generated_workflow_line(Path::new("."), &action("0.11.0"), "0.11.0"),
        None
    );
    // The `version` input is what CI installs: a hand-edited input
    // that leaves the tag behind is named, not hidden behind the tag.
    let split = "      - name: Install ripr\n        id: install\n        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v0.11.0\n        with:\n          version: 0.12.0\n          install-only: true\n\n      - name: Run RIPR\n        run: ripr reports ci-packet --root .\n";
    let split_line = generated_workflow_line(Path::new("."), split, "0.11.0");
    assert!(
        split_line.as_deref().is_some_and(|line| line
            .contains("runs the ripr-check action from v0.11.0 but installs ripr 0.12.0")),
        "{split_line:?}"
    );
    assert_eq!(generated_workflow_pin(split), Some(Some("0.12.0")));
    let stale_action = generated_workflow_line(Path::new("."), &action(stale), current);
    assert!(
        stale_action
            .as_deref()
            .is_some_and(|line| line.contains(&format!(
                "installs ripr {stale}, but this is ripr {current}"
            ))),
        "{stale_action:?}"
    );
    assert_eq!(
        generated_workflow_line(
            Path::new("."),
            "        run: cargo install ripr-tools --locked\n",
            "0.11.0"
        ),
        None
    );
}

#[test]
fn generated_workflow_line_names_the_fallback_pin_without_a_refresh_loop() {
    // #5208 (Codex P2): an unreleased ripr intentionally pins the latest
    // release. Doctor must recognize that pin and prescribe upgrading
    // ripr first: a bare "refresh now" would rewrite the identical pin.
    let current = "99.0.0";
    let fallback = crate::cli::commands::init_workflow::workflow_install_version(current);
    assert_ne!(
        fallback, current,
        "test setup: {current} must stay unreleased"
    );
    let workflow = format!(
        "      - name: Install ripr\n        run: cargo install ripr --version {fallback} --locked\n"
    );
    let line = generated_workflow_line(Path::new("."), &workflow, current);
    assert!(
        line.as_deref().is_some_and(|line| {
            line.contains("latest-release fallback pin")
                && line.contains("upgrade ripr to a release")
                && line.contains("refreshing now would rewrite the same pin")
        }),
        "{line:?}"
    );
}

#[test]
fn generated_workflow_advisory_reads_only_a_bounded_regular_file() -> Result<(), String> {
    let root = unique_command_test_dir("workflow-advisory");
    let workflows = root.join(".github/workflows");
    std::fs::create_dir_all(&workflows).map_err(|err| format!("create dir: {err}"))?;
    let path = root.join(GENERATED_WORKFLOW_PATH);
    std::fs::write(&path, "        run: cargo install ripr --locked\n")
        .map_err(|err| format!("write workflow: {err}"))?;
    let unpinned = generated_workflow_advisory(&root);
    let mut oversized = "        run: cargo install ripr --locked\n".to_string();
    oversized.push_str(&"#".repeat(GENERATED_WORKFLOW_MAX_BYTES as usize));
    std::fs::write(&path, oversized).map_err(|err| format!("write workflow: {err}"))?;
    let too_big = generated_workflow_advisory(&root);
    #[cfg(unix)]
    let through_link = {
        std::fs::remove_file(&path).map_err(|err| format!("remove workflow: {err}"))?;
        // A link to a real workflow outside the checkout is still not a
        // file `ripr init` wrote.
        let outside = root.join("outside.yml");
        std::fs::write(&outside, "        run: cargo install ripr --locked\n")
            .map_err(|err| format!("write outside: {err}"))?;
        std::os::unix::fs::symlink(&outside, &path).map_err(|err| format!("symlink: {err}"))?;
        generated_workflow_advisory(&root)
    };
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    assert!(
        unpinned
            .as_deref()
            .is_some_and(|line| line
                .starts_with(".github/workflows/ripr.yml installs ripr without a version")),
        "{unpinned:?}"
    );
    assert_eq!(too_big, None);
    #[cfg(unix)]
    assert_eq!(through_link, None);
    Ok(())
}

/// Historical forced redirect; other workspaces may still use this shape.
const REPO_SHAPED_CARGO_CONFIG: &str = "[env]\n\
        TEMP = { value = \"target\", relative = true, force = true }\n\
        TMP = { value = \"target\", relative = true, force = true }\n\
        TMPDIR = { value = \"target\", relative = true, force = true }\n";

#[test]
fn linker_temp_redirect_parses_only_relative_table_entries() {
    // The historical shape: three variables, one distinct directory, all forced.
    let redirect = linker_temp_redirect(REPO_SHAPED_CARGO_CONFIG);
    assert!(
        redirect.as_ref().is_some_and(|redirect| {
            redirect.vars == ["TEMP", "TMP", "TMPDIR"]
                && redirect.dirs == ["target"]
                && redirect.all_forced
        }),
        "the forced [env] shape must parse as a redirect: {redirect:?}"
    );

    // Plain-string entries (never tables, so never `relative`) do not
    // redirect into the workspace; unrelated variables are ignored; a
    // non-forced entry keeps all_forced honest for the override note.
    let mixed = "[env]\n\
            TEMP = \"elsewhere\"\n\
            TMPDIR = { value = \"target\", relative = true }\n";
    let redirect = linker_temp_redirect(mixed);
    assert!(
        redirect.as_ref().is_some_and(|redirect| {
            redirect.vars == ["TMPDIR"] && redirect.dirs == ["target"] && !redirect.all_forced
        }),
        "the relative TMPDIR entry must redirect: {redirect:?}"
    );

    // Absolute and parent-escaping values are not workspace-relative
    // directories, so they are not recorded at all — not as variables,
    // directories, or force summary — even when a valid entry coexists.
    let escaping = "[env]\n\
            TEMP = { value = \"/elsewhere\", relative = true }\n\
            TMP = { value = \"../outside\", relative = true, force = true }\n\
            TMPDIR = { value = \"target\", relative = true }\n";
    let redirect = linker_temp_redirect(escaping);
    assert!(
        redirect.as_ref().is_some_and(|redirect| {
            redirect.vars == ["TMPDIR"] && redirect.dirs == ["target"] && !redirect.all_forced
        }),
        "absolute and parent-escaping entries must be rejected, valid ones kept: {redirect:?}"
    );
    assert_eq!(
        linker_temp_redirect("[env]\nTEMP = { value = \"../outside\", relative = true }\n",),
        None
    );
    // Windows drive-relative values ("C:target") carry a Prefix component
    // without a root, and joining them discards the workspace base too.
    #[cfg(windows)]
    assert_eq!(
        linker_temp_redirect("[env]\nTEMP = { value = \"C:target\", relative = true }\n",),
        None
    );

    assert_eq!(linker_temp_redirect("[env]\nTEMP = \"target\"\n"), None);
    assert_eq!(linker_temp_redirect("[env]\nRUST_LOG = \"debug\"\n"), None);
    assert_eq!(linker_temp_redirect("[profile.dev]\nopt-level = 0\n"), None);
    assert_eq!(linker_temp_redirect("not toml ["), None);
}

#[test]
fn linker_temp_redirect_advisory_names_the_missing_dir_and_repair() -> Result<(), String> {
    let root = unique_command_test_dir("linker-temp-redirect");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    let config = root.join(".cargo/config.toml");
    std::fs::write(&config, REPO_SHAPED_CARGO_CONFIG)
        .map_err(|err| format!("write config: {err}"))?;
    // The issue's setup (#5280): redirect present, workspace-local
    // target/ absent — a fresh worktree about to build with an isolated
    // CARGO_TARGET_DIR.
    let absent = linker_temp_redirect_advisory(&root);
    // Once the directory exists (a normal workspace build creates it
    // itself) the failure cannot occur and the preflight is silent.
    std::fs::create_dir_all(root.join("target")).map_err(|err| format!("create target: {err}"))?;
    let present = linker_temp_redirect_advisory(&root);
    // No redirect, no warning: the config's presence alone is not the
    // defect, the redirect into a missing directory is.
    std::fs::write(&config, "[alias]\nxtask = \"run -p xtask --\"\n")
        .map_err(|err| format!("write plain config: {err}"))?;
    std::fs::remove_dir_all(root.join("target")).map_err(|err| format!("remove target: {err}"))?;
    let no_redirect = linker_temp_redirect_advisory(&root);
    // The legacy extensionless name is the config Cargo reads when
    // config.toml does not exist.
    std::fs::remove_file(&config).map_err(|err| format!("remove config: {err}"))?;
    std::fs::write(root.join(".cargo/config"), REPO_SHAPED_CARGO_CONFIG)
        .map_err(|err| format!("write legacy config: {err}"))?;
    let legacy = linker_temp_redirect_advisory(&root);
    // Cargo's precedence: when both names exist, the extensionless file
    // wins, so the advisory must reflect its redirect, not config.toml's.
    std::fs::write(
        &config,
        "[env]\nTMP = { value = \"other\", relative = true }\n",
    )
    .map_err(|err| format!("write conflicting config.toml: {err}"))?;
    let conflicting = linker_temp_redirect_advisory(&root);
    // An unreadable (here: oversized) config stays silent: with the
    // extensionless file removed, the oversized config.toml is the first
    // existing name, and an unreadable first name is never traded for a
    // later readable one.
    std::fs::remove_file(root.join(".cargo/config"))
        .map_err(|err| format!("remove legacy config: {err}"))?;
    let mut oversized = REPO_SHAPED_CARGO_CONFIG.to_string();
    oversized.push_str(&"#".repeat(CARGO_CONFIG_MAX_BYTES as usize));
    std::fs::write(&config, oversized).map_err(|err| format!("write oversized: {err}"))?;
    let too_big = linker_temp_redirect_advisory(&root);
    // A root whose path contains a space must get a shell-quoted repair,
    // so the example stays one argument instead of splitting.
    let spaced_root = root.join("dir with spaces");
    std::fs::create_dir_all(spaced_root.join(".cargo"))
        .map_err(|err| format!("create spaced root: {err}"))?;
    std::fs::write(
        spaced_root.join(".cargo/config.toml"),
        REPO_SHAPED_CARGO_CONFIG,
    )
    .map_err(|err| format!("write spaced config: {err}"))?;
    let spaced = linker_temp_redirect_advisory(&spaced_root);
    // Compute the rooted-repair expectations before the tree is removed.
    let rooted_target = output::path::human_path(&root.join("target"));
    let spaced_target = crate::agent::loop_commands::shell_arg(&output::path::human_path(
        &spaced_root.join("target"),
    ));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let absent = absent.unwrap_or_default();
    assert!(
        absent.starts_with(".cargo/config.toml redirects linker temp variables"),
        "absent workspace target must warn, got: {absent:?}"
    );
    assert!(absent.contains("(TEMP, TMP, TMPDIR)"), "{absent}");
    assert!(absent.contains("workspace-relative target/"), "{absent}");
    assert!(absent.contains("which does not exist"), "{absent}");
    assert!(absent.contains("LNK1104"), "{absent}");
    assert!(
        absent.contains(&format!("mkdir {rooted_target}")),
        "the repair must name the workspace-rooted directory, not a cwd-relative one: {absent}"
    );
    let spaced = spaced.unwrap_or_default();
    assert!(
        spaced.contains(&format!("mkdir {spaced_target}")),
        "a root with spaces must get a quoted repair argument: {spaced}"
    );
    assert!(
        absent.contains("exported TEMP/TMP/TMPDIR cannot override these entries (force = true)"),
        "{absent}"
    );
    assert_eq!(present, None);
    assert_eq!(no_redirect, None);
    let legacy = legacy.unwrap_or_default();
    assert!(
        legacy.starts_with(".cargo/config redirects linker temp variables"),
        "legacy extensionless config must be read, got: {legacy:?}"
    );
    let conflicting = conflicting.unwrap_or_default();
    assert!(
        conflicting.starts_with(".cargo/config redirects linker temp variables")
            && conflicting.contains("workspace-relative target/")
            && !conflicting.contains("other"),
        "when both config names exist the extensionless redirect must win: {conflicting:?}"
    );
    assert_eq!(too_big, None);
    Ok(())
}

fn mcp_verdict_for(name: &str, text: Option<&str>) -> Result<Option<(bool, String)>, String> {
    let root = unique_command_test_dir(name);
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    if let Some(text) = text {
        std::fs::write(root.join(".mcp.json"), text)
            .map_err(|err| format!("write .mcp.json: {err}"))?;
    }
    let verdict = mcp_config_verdict(&root).map(|verdict| (verdict.ok, verdict.text));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(verdict)
}

#[test]
fn mcp_config_verdict_accepts_what_init_writes_and_names_each_problem() -> Result<(), String> {
    // Absent file: nothing to verify, no line.
    assert_eq!(mcp_verdict_for("mcp-cfg-absent", None)?, None);

    // The exact entry `ripr init --mcp` writes, beside another server.
    let ok = mcp_verdict_for(
        "mcp-cfg-ok",
        Some(
            r#"{"mcpServers":{"other":{"command":"x"},"ripr":{"command":"ripr","args":["mcp","--stdio"]}}}"#,
        ),
    )?;
    assert!(
        ok.as_ref()
            .is_some_and(|(ok, text)| *ok && text.contains("specifies `ripr mcp --stdio`")),
        "{ok:?}"
    );

    let cases = [
        ("mcp-cfg-bad-json", "{ not json", "is not valid JSON"),
        (
            "mcp-cfg-no-servers",
            r#"{"mcpServers":[]}"#,
            "`mcpServers` that is not an object",
        ),
        ("mcp-cfg-root-array", "[]", "is not a JSON object"),
        ("mcp-cfg-no-key", "{}", "has no `mcpServers` object"),
        (
            "mcp-cfg-other-server",
            r#"{"mcpServers":{"other":{"command":"ripr","args":["mcp","--stdio"]}}}"#,
            "no `ripr` server entry",
        ),
        (
            "mcp-cfg-wrong-args",
            r#"{"mcpServers":{"ripr":{"command":"ripr","args":["mcp"]}}}"#,
            "runs `ripr mcp`, not `ripr mcp --stdio`",
        ),
        (
            "mcp-cfg-wrong-command",
            r#"{"mcpServers":{"ripr":{"command":"/opt/ripr","args":["mcp","--stdio"]}}}"#,
            "runs `/opt/ripr mcp --stdio`, not `ripr mcp --stdio`",
        ),
        (
            "mcp-cfg-extra-leading-arg",
            r#"{"mcpServers":{"ripr":{"command":"ripr","args":["bogus","mcp","--stdio"]}}}"#,
            "runs `ripr bogus mcp --stdio`",
        ),
        (
            "mcp-cfg-non-string-arg",
            r#"{"mcpServers":{"ripr":{"command":"ripr","args":[1,"mcp","--stdio"]}}}"#,
            "runs `ripr 1 mcp --stdio`",
        ),
        (
            "mcp-cfg-no-command",
            r#"{"mcpServers":{"ripr":{"args":["mcp","--stdio"]}}}"#,
            "runs `<no command> mcp --stdio`",
        ),
    ];
    for (name, text, expected) in cases {
        let verdict = mcp_verdict_for(name, Some(text))?;
        assert!(
            verdict
                .as_ref()
                .is_some_and(|(ok, line)| !*ok && line.contains(expected)),
            "{name}: {verdict:?}"
        );
    }
    // Repair advice matches what `ripr init --mcp` can actually do.
    for (name, text, advice) in [
        ("mcp-cfg-fix-json", "{ not json", "fix or remove the file"),
        (
            "mcp-cfg-fix-servers",
            r#"{"mcpServers":[]}"#,
            "fix or remove the file",
        ),
        (
            "mcp-cfg-fix-missing",
            r#"{"mcpServers":{}}"#,
            "run `ripr init --mcp`",
        ),
        ("mcp-cfg-fix-no-key", "{}", "run `ripr init --mcp`"),
        ("mcp-cfg-fix-root", "[]", "fix or remove the file"),
        (
            "mcp-cfg-fix-custom",
            r#"{"mcpServers":{"ripr":{"command":"x"}}}"#,
            "`ripr init --mcp --force`",
        ),
    ] {
        let verdict = mcp_verdict_for(name, Some(text))?;
        assert!(
            verdict
                .as_ref()
                .is_some_and(|(_, line)| line.contains(advice)),
            "{name}: {verdict:?}"
        );
        // Advice that only needs `ripr init --mcp` must not tell the user
        // to fix the file first (that wording also contains the command).
        if !advice.contains("fix or remove") {
            assert!(
                verdict
                    .as_ref()
                    .is_some_and(|(_, line)| !line.contains("fix or remove")),
                "{name}: {verdict:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn linker_temp_advisory_uses_effective_environment_overrides() -> Result<(), String> {
    let root = unique_command_test_dir("linker-temp-environment");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    let fallback = REPO_SHAPED_CARGO_CONFIG.replace("force = true", "force = false");
    let cwd = std::env::current_dir().map_err(|err| format!("read cwd: {err}"))?;
    let default_root =
        linker_temp_redirect_with_env(&fallback, Path::new("."), |_| Some(cwd.join("target")));
    std::fs::write(root.join(".cargo/config.toml"), &fallback)
        .map_err(|err| format!("write config: {err}"))?;
    let absent = linker_temp_redirect_advisory_with_env(&root, |_| None);
    let same_path = linker_temp_redirect_advisory_with_env(&root, |_| Some(root.join("target")));
    let overridden =
        linker_temp_redirect_advisory_with_env(&root, |_| Some(root.join("managed-temp")));
    let partial = linker_temp_redirect_advisory_with_env(&root, |name| {
        (name == "TMPDIR").then(|| root.join("managed-temp"))
    });
    let tmpdir_only = linker_temp_redirect_advisory_with_env(&root, |name| {
        (name != "TMPDIR").then(|| root.join("managed-temp"))
    });
    std::fs::write(
        root.join(".cargo/config.toml"),
        "[env]\nTEMP = { value = \"target\", relative = true, force = true }\n\
         TMP = { value = \"unused\", relative = true, force = false }\n",
    )
    .map_err(|err| format!("write mixed config: {err}"))?;
    let forced = linker_temp_redirect_advisory_with_env(&root, |_| Some(root.join("managed-temp")));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    assert!(
        absent
            .as_deref()
            .is_some_and(|text| text.contains("(TEMP, TMP, TMPDIR)")),
        "missing fallback must remain actionable: {absent:?}"
    );
    assert_eq!(
        same_path, absent,
        "the same selected missing path still needs repair"
    );
    assert_eq!(
        default_root,
        linker_temp_redirect(&fallback),
        "the default relative root must recognize the same absolute temp path"
    );
    assert_eq!(overridden, None, "caller-owned temp never selects target/");
    assert!(
        partial
            .as_deref()
            .is_some_and(|text| text.contains("(TEMP, TMP)") && text.contains("LNK1104")),
        "only absent variables select the fallback: {partial:?}"
    );
    assert!(
        tmpdir_only.as_deref().is_some_and(|text| {
            text.contains("(TMPDIR)")
                && text.contains("exported TMPDIR values override")
                && !text.contains("MSVC")
                && !text.contains("LNK1104")
        }),
        "a TMPDIR-only fallback does not select the MSVC linker's TMP path: {tmpdir_only:?}"
    );
    assert!(
        forced.as_deref().is_some_and(|text| {
            text.contains("(TEMP)") && text.contains("force = true") && !text.contains("unused")
        }),
        "a forced entry still wins over the environment: {forced:?}"
    );
    Ok(())
}

/// The local workspace compiler runs at the workspace root, so an inherited
/// relative temp path selects a directory under `--root`, not under the
/// directory doctor was invoked from (#13964, review 5830592377).
#[test]
fn linker_temp_advisory_resolves_inherited_paths_from_the_workspace() -> Result<(), String> {
    let root = unique_command_test_dir("linker-temp-workspace-base");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    std::fs::create_dir_all(root.join("child")).map_err(|err| format!("create child: {err}"))?;
    std::fs::write(
        root.join(".cargo/config.toml"),
        "[env]\nTMP = { value = \"target\", relative = true, force = false }\n",
    )
    .map_err(|err| format!("write config: {err}"))?;
    let cwd = std::env::current_dir().map_err(|err| format!("read cwd: {err}"))?;
    assert_ne!(
        cwd, root,
        "the control needs a caller outside the workspace"
    );
    let advisory = |tmp: PathBuf| {
        linker_temp_redirect_advisory_with_env(&root, |name| (name == "TMP").then(|| tmp.clone()))
    };
    let selecting = [
        "target",
        "./target",
        "target/",
        "target/.",
        "child/../target",
    ]
    .map(|spelling| (spelling, advisory(PathBuf::from(spelling))));
    let elsewhere = [
        PathBuf::from("other"),
        PathBuf::from("child/../other"),
        PathBuf::from("missing/../target"),
        PathBuf::from(""),
        cwd.join("target"),
    ]
    .map(|path| (path.clone(), advisory(path)));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    for (spelling, text) in selecting {
        assert!(
            text.as_deref()
                .is_some_and(|text| text.contains("(TMP)") && text.contains("LNK1104")),
            "inherited TMP={spelling} selects the missing workspace target: {text:?}"
        );
    }
    for (path, text) in elsewhere {
        assert_eq!(
            text,
            None,
            "inherited TMP={} does not select the workspace target",
            path.display()
        );
    }
    Ok(())
}

/// A link into the workspace names the same directory as the fallback.
#[cfg(unix)]
#[test]
fn linker_temp_advisory_follows_a_link_into_the_workspace() -> Result<(), String> {
    let base = unique_command_test_dir("linker-temp-workspace-alias");
    let root = base.join("package");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    std::fs::write(
        root.join(".cargo/config.toml"),
        "[env]\nTMP = { value = \"target\", relative = true, force = false }\n",
    )
    .map_err(|err| format!("write config: {err}"))?;
    std::os::unix::fs::symlink(&root, base.join("package alias"))
        .map_err(|err| format!("link alias: {err}"))?;
    let advisory = |tmp: PathBuf| {
        linker_temp_redirect_advisory_with_env(&root, |name| (name == "TMP").then(|| tmp.clone()))
    };
    let relative = advisory(PathBuf::from("../package alias/target"));
    let absolute = advisory(base.join("package alias/target"));
    let sibling = advisory(base.join("target"));
    std::fs::remove_dir_all(&base).map_err(|err| format!("remove base: {err}"))?;

    for text in [relative, absolute] {
        assert!(
            text.as_deref().is_some_and(|text| text.contains("(TMP)")),
            "an alias of the workspace selects its missing target: {text:?}"
        );
    }
    assert_eq!(sibling, None, "a sibling target is a different directory");
    Ok(())
}

#[test]
fn linker_temp_advisory_attributes_msvc_only_to_the_missing_tmp_path() -> Result<(), String> {
    let root = unique_command_test_dir("linker-temp-attribution");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    std::fs::write(
        root.join(".cargo/config.toml"),
        "[env]\nTMP = { value = \"linker-temp\", relative = true }\n\
         TMPDIR = { value = \"other-temp\", relative = true }\n",
    )
    .map_err(|err| format!("write config: {err}"))?;
    std::fs::create_dir(root.join("linker-temp"))
        .map_err(|err| format!("create linker temp: {err}"))?;
    let present_tmp = linker_temp_redirect_advisory_with_env(&root, |_| None)
        .ok_or("the missing TMPDIR path must remain actionable")?;
    assert!(present_tmp.contains("other-temp/"), "{present_tmp}");
    assert!(!present_tmp.contains("LNK1104"), "{present_tmp}");
    std::fs::remove_dir(root.join("linker-temp"))
        .map_err(|err| format!("remove linker temp: {err}"))?;
    let absent_tmp = linker_temp_redirect_advisory_with_env(&root, |_| None)
        .ok_or("the missing TMP path must remain actionable")?;
    let linker_path = output::path::human_path(&root.join("linker-temp"));
    let other_path = output::path::human_path(&root.join("other-temp"));
    assert!(
        absent_tmp.contains(&format!("LNK1104 naming {linker_path}/lnk*.tmp")),
        "{absent_tmp}"
    );
    assert!(
        !absent_tmp.contains(&format!("LNK1104 naming {other_path}/lnk*.tmp")),
        "{absent_tmp}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn linker_temp_redirect_advisory_pluralizes_multiple_absent_dirs() -> Result<(), String> {
    // Two variables redirected into two distinct absent directories:
    // the evidence must read as plural and the repair must name every
    // directory, not just the first.
    let config_text = "[env]\n\
            TEMP = { value = \"target\", relative = true, force = true }\n\
            TMPDIR = { value = \"elsewhere\", relative = true }\n";
    let redirect = linker_temp_redirect(config_text);
    assert!(
        redirect.as_ref().is_some_and(|redirect| {
            redirect.dirs == ["target", "elsewhere"] && !redirect.all_forced
        }),
        "distinct directories must both be recorded: {redirect:?}"
    );
    let root = unique_command_test_dir("linker-temp-redirect-multi");
    std::fs::create_dir_all(root.join(".cargo")).map_err(|err| format!("create .cargo: {err}"))?;
    std::fs::write(root.join(".cargo/config.toml"), config_text)
        .map_err(|err| format!("write config: {err}"))?;
    let advisory = linker_temp_redirect_advisory_with_env(&root, |_| None).unwrap_or_default();
    // Compute both rooted-repair expectations before the tree is removed.
    let target_arg =
        crate::agent::loop_commands::shell_arg(&output::path::human_path(&root.join("target")));
    let elsewhere_arg =
        crate::agent::loop_commands::shell_arg(&output::path::human_path(&root.join("elsewhere")));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    assert!(
        advisory.contains("target/, elsewhere/, which do not exist"),
        "{advisory}"
    );
    assert!(
        advisory.contains(&format!("mkdir {target_arg} {elsewhere_arg}")),
        "the plural repair must name every absent directory: {advisory}"
    );
    assert!(advisory.contains("until they exist"), "{advisory}");
    assert!(
        advisory.contains("Create each before building"),
        "{advisory}"
    );
    Ok(())
}

#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn language_runtime_probes_follow_detected_languages() -> Result<(), String> {
    // #2071: rust-only roots get no probes; a python root with pytest
    // markers gets python3 + pytest; a bun workspace adds bun.
    let root = unique_command_test_dir("probe-rust");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    assert!(language_runtime_probes(&root).is_empty());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_command_test_dir("probe-python");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(tests_dir.join("test_x.py"), "import unittest\n")
        .map_err(|err| format!("write test: {err}"))?;
    std::fs::write(root.join("conftest.py"), "").map_err(|err| format!("write conftest: {err}"))?;
    let tools: Vec<&str> = language_runtime_probes(&root)
        .iter()
        .map(|(_, tool, _)| *tool)
        .collect();
    let host_python = python_runtime_for_os(std::env::consts::OS).0;
    assert_eq!(tools, vec![host_python, "pytest"]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_command_test_dir("probe-bun");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("package.json"), "{}").map_err(|err| format!("write pkg: {err}"))?;
    std::fs::write(root.join("bun.lockb"), "").map_err(|err| format!("write lock: {err}"))?;
    let tools: Vec<&str> = language_runtime_probes(&root)
        .iter()
        .map(|(_, tool, _)| *tool)
        .collect();
    assert_eq!(tools, vec!["node", "node_modules", "bun"]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // #2183 review: a bare pyproject.toml is PEP 517 packaging, not
    // pytest evidence — only python3 is probed.
    let root = unique_command_test_dir("probe-pyproject-only");
    std::fs::create_dir_all(root.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    std::fs::write(root.join("pyproject.toml"), "[project]\nname = \"x\"\n")
        .map_err(|err| format!("write pyproject: {err}"))?;
    std::fs::write(root.join("tests/test_x.py"), "import unittest\n")
        .map_err(|err| format!("write test: {err}"))?;
    let tools: Vec<&str> = language_runtime_probes(&root)
        .iter()
        .map(|(_, tool, _)| *tool)
        .collect();
    assert_eq!(tools, vec![host_python]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A JS-only workspace is labeled javascript, not typescript (#2183
    // review).
    let root = unique_command_test_dir("probe-js-only");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("index.js"), "console.log(1);\n")
        .map_err(|err| format!("write js: {err}"))?;
    let labels: Vec<&str> = language_runtime_probes(&root)
        .iter()
        .map(|(language, _, _)| *language)
        .collect();
    assert_eq!(labels, vec!["javascript"]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // pnpm and yarn lockfiles add their runners.
    for (lockfile, tool) in [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn")] {
        let root = unique_command_test_dir("probe-pm");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        std::fs::write(root.join("package.json"), "{}")
            .map_err(|err| format!("write pkg: {err}"))?;
        std::fs::write(root.join(lockfile), "").map_err(|err| format!("write lock: {err}"))?;
        let tools: Vec<&str> = language_runtime_probes(&root)
            .iter()
            .map(|(_, candidate, _)| *candidate)
            .collect();
        assert_eq!(
            tools,
            vec!["node", "node_modules", tool],
            "lockfile {lockfile}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    Ok(())
}

/// A detected-language entry with every field the human screen reads.
fn detected_entry(
    language: LanguageId,
    adapter_available: bool,
) -> output::doctor::DoctorDetectedLanguage {
    output::doctor::DoctorDetectedLanguage {
        language: language.as_str().to_string(),
        status: language_status(language),
        adapter_available,
        enabled: Some(true),
        availability_state: Some("detected_compiled_enabled"),
        remediation: Vec::new(),
    }
}

/// The doctor entry carries the shared availability state and its ordered
/// remediation, so a detected-but-disabled language names the enable step
/// and an unconfigured one stays unknown instead of reading as disabled.
#[test]
fn detected_entries_carry_the_shared_availability_state() {
    // Rust is always compiled in, so the disabled branch is exercised on
    // every feature set rather than only where the Python adapter exists.
    let disabled =
        detected_language_entries(&[LanguageId::Rust], Some(&[LanguageId::Python]), false);
    assert_eq!(
        disabled[0].availability_state,
        Some("detected_compiled_disabled")
    );
    assert!(
        disabled[0]
            .remediation
            .iter()
            .any(|step| step.contains("[languages]")),
        "{:?}",
        disabled[0].remediation
    );
    // JavaScript reads enablement through its `typescript` entry, so the
    // availability state follows the same mapping as `enabled`.
    if LanguageId::JavaScript.is_available() {
        let js = detected_language_entries(
            &[LanguageId::JavaScript],
            Some(&[LanguageId::TypeScript]),
            false,
        );
        assert_eq!(js[0].enabled, Some(true));
        assert_eq!(js[0].availability_state, Some("detected_compiled_enabled"));
    }
    let enabled = detected_language_entries(&[LanguageId::Rust], Some(&[LanguageId::Rust]), false);
    assert_eq!(
        enabled[0].availability_state,
        Some("detected_compiled_enabled")
    );
    assert!(enabled[0].remediation.is_empty());
    let unknown = detected_language_entries(&[LanguageId::Rust], None, false);
    assert_eq!(unknown[0].enabled, None);
    // Unknown enablement publishes no state and no enable step.
    assert_eq!(unknown[0].availability_state, None);
    assert!(unknown[0].remediation.is_empty());
}

/// Without a loaded `ripr.toml` the enabled list is the built-in default plus
/// marker detection, so an enabled Python or TypeScript reads as
/// `auto_detected_enabled`. The same list from a real `ripr.toml` is explicit.
#[test]
fn auto_defaulted_python_reads_as_auto_detected_not_configured() {
    if !LanguageId::Python.is_available() {
        return;
    }
    let auto = detected_language_entries(&[LanguageId::Python], Some(&[LanguageId::Python]), true);
    assert_eq!(auto[0].enabled, Some(true));
    assert_eq!(auto[0].availability_state, Some("auto_detected_enabled"));
    let configured =
        detected_language_entries(&[LanguageId::Python], Some(&[LanguageId::Python]), false);
    assert_eq!(
        configured[0].availability_state,
        Some("detected_compiled_enabled")
    );
    // Rust is enabled by the built-in default, not by detection.
    let rust = detected_language_entries(&[LanguageId::Rust], Some(&[LanguageId::Rust]), true);
    assert_eq!(
        rust[0].availability_state,
        Some("detected_compiled_enabled")
    );
    // A disabled entry stays disabled whatever the origin.
    let disabled =
        detected_language_entries(&[LanguageId::Python], Some(&[LanguageId::Rust]), true);
    assert_eq!(
        disabled[0].availability_state,
        Some("detected_compiled_disabled")
    );
}

#[test]
fn detected_entries_map_javascript_to_its_typescript_entry() {
    let entries = detected_language_entries(
        &[LanguageId::JavaScript],
        Some(&[LanguageId::TypeScript]),
        false,
    );
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].language, "javascript");
    assert_eq!(
        entries[0].enabled,
        Some(true),
        "the typescript entry analyzes javascript, so it reads as enabled"
    );
    let entries =
        detected_language_entries(&[LanguageId::JavaScript], Some(&[LanguageId::Rust]), false);
    assert_eq!(
        entries[0].enabled,
        Some(false),
        "without the typescript entry nothing analyzes javascript"
    );
}

#[test]
fn detected_entries_stay_unknown_without_a_loaded_configuration() {
    let entries = detected_language_entries(&[LanguageId::Rust, LanguageId::Python], None, false);
    assert!(
        entries.iter().all(|entry| entry.enabled.is_none()),
        "an unloadable config must not read as disabled: {entries:?}"
    );
}

fn unanalyzed_entry(language: &str, file_count: usize) -> output::doctor::DoctorUnanalyzedLanguage {
    output::doctor::DoctorUnanalyzedLanguage {
        language: language.to_string(),
        file_count,
    }
}

#[test]
fn unanalyzed_languages_line_names_go_as_not_analyzed() {
    assert_eq!(unanalyzed_languages_line(&[]), None);
    let line =
        unanalyzed_languages_line(&[unanalyzed_entry("Go", 2), unanalyzed_entry("Shell", 1)])
            .unwrap_or_default();
    assert!(
        line.starts_with("~ Unanalyzed languages: Go (2 file(s)), Shell (1 file(s));"),
        "{line}"
    );
    assert!(line.contains("never as clean"), "{line}");

    // Mixed workspace: the Go half is named beside the detected Rust.
    let lines = detected_languages_lines(
        &[detected_entry(LanguageId::Rust, true)],
        &[unanalyzed_entry("Go", 2)],
        &[],
    );
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("- Detected languages: rust"),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("~ Unanalyzed languages: Go (2 file(s))"),
        "{lines:?}"
    );
    let lines = detected_languages_lines(&[], &[unanalyzed_entry("Go", 2)], &[]);
    assert_eq!(lines[0], "- Detected languages: none detected", "{lines:?}");
    // #15195: a loaded config that enables languages the shallow scan
    // missed is named instead of "none detected"; detected languages
    // keep the ordinary line whatever the config says.
    let configured =
        detected_languages_lines(&[], &[], &[LanguageId::Rust, LanguageId::TypeScript]);
    assert_eq!(configured.len(), 1, "{configured:?}");
    assert!(
        configured[0].ends_with("ripr.toml enables rust, typescript"),
        "{configured:?}"
    );
    assert!(!configured[0].contains("none detected"), "{configured:?}");
    let found = detected_languages_lines(
        &[detected_entry(LanguageId::Rust, true)],
        &[],
        &[LanguageId::Rust, LanguageId::TypeScript],
    );
    assert!(
        found[0].starts_with("- Detected languages: rust"),
        "{found:?}"
    );
    assert!(!found[0].contains("enables"), "{found:?}");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(
        detected_languages_lines(&[detected_entry(LanguageId::Rust, true)], &[], &[]).len(),
        1
    );
    // An adapter that was not compiled into this binary says so on the
    // same line; the typed `adapter_available` field is what says it in JSON.
    // The expectation follows the compiled features: `--all-features`
    // builds (like CI's JUnit job) compile the Perl adapter (#7137).
    let unavailable = detected_language_entries(&[LanguageId::Perl], Some(&[]), false);
    let first = &detected_languages_lines(&unavailable, &[], &[])[0];
    if cfg!(feature = "lang-perl") {
        assert!(unavailable[0].adapter_available);
        assert!(!first.contains("[adapter not compiled]"), "{first}");
    } else {
        assert!(!unavailable[0].adapter_available);
        assert!(first.contains("[adapter not compiled]"), "{first}");
    }
}

#[test]
fn detect_languages_finds_a_cpan_layout_perl_project() -> Result<(), String> {
    // A module two levels under `lib/` is below the shallow scan, yet
    // the Perl preview counts it; detection must agree, or doctor prints
    // "none detected" beside a Perl section counting files. Files under a
    // skipped directory (`target/`, `node_modules/`) detect nothing.
    let cases: [(&str, &[&str]); 4] = [
        ("deep", &["lib/Acme/Calc.pm", "README"]),
        ("tests", &["t/calc.t"]),
        ("marker", &["Makefile.PL"]),
        ("none", &["target/example.t", "node_modules/pkg/lib/X.pm"]),
    ];
    for (name, files) in cases {
        let root = unique_command_test_dir(&format!("detect-perl-{name}"));
        for file in files {
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
            }
            std::fs::write(&path, "1;\n").map_err(|err| format!("write {file}: {err}"))?;
        }
        let expected = if name == "none" {
            Vec::new()
        } else {
            vec![LanguageId::Perl]
        };
        assert_eq!(detect_languages(&root), expected, "{name}");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    Ok(())
}

#[test]
fn perl_framework_ignores_the_order_test_files_are_listed() -> Result<(), String> {
    // #14103: `read_dir` order is filesystem-defined. A mixed suite must
    // name one framework whichever file is read first.
    let more = "use Test::More;\nok(1);\ndone_testing;\n";
    let v0 = "use Test2::V0;\nok(1);\ndone_testing;\n";
    let fatal = "use Test::Fatal;\n";
    let exception = "use Test::Exception;\n";
    let plain = "print qq(ok 1\\n);\n";

    // Fixture: each source alone names exactly its own framework, so the
    // mixed answers below come from combining them, not from one file.
    assert_eq!(perl_framework_in([more]), Some("Test::More"));
    assert_eq!(perl_framework_in([v0]), Some("Test2::V0"));
    assert_eq!(perl_framework_in([fatal]), Some("Test::Fatal"));
    assert_eq!(perl_framework_in([exception]), Some("Test::Exception"));
    assert_eq!(perl_framework_in([plain]), None);
    assert_eq!(perl_framework_in(Vec::<&str>::new()), None);

    let mixed: [(&[&str], &str); 4] = [
        (&[more, v0], "Test2::V0"),
        (&[fatal, more, plain], "Test::More"),
        (&[fatal, exception], "Test::Exception"),
        (&[plain, fatal, exception, more, v0], "Test2::V0"),
    ];
    for (sources, expected) in mixed {
        // Every rotation and its reverse: each source takes each position.
        for start in 0..sources.len() {
            let mut order = sources.to_vec();
            order.rotate_left(start);
            assert_eq!(perl_framework_in(&order), Some(expected), "{order:?}");
            order.reverse();
            assert_eq!(perl_framework_in(&order), Some(expected), "{order:?}");
        }
    }

    // Through the directory read, in both creation orders. A filesystem
    // that lists in creation order (tmpfs) reported two answers here.
    let mut answers = Vec::new();
    for (name, files) in [
        ("more-first", [("more.t", more), ("v0.t", v0)]),
        ("v0-first", [("v0.t", v0), ("more.t", more)]),
    ] {
        let root = unique_command_test_dir(&format!("perl-framework-order-{name}"));
        let t_dir = root.join("t");
        std::fs::create_dir_all(&t_dir).map_err(|err| format!("mkdir: {err}"))?;
        for (file, source) in files {
            std::fs::write(t_dir.join(file), source)
                .map_err(|err| format!("write {file}: {err}"))?;
        }
        answers.push(detect_perl_framework(&root));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    assert_eq!(answers, ["Test2::V0", "Test2::V0"]);

    // The two not-detected spellings keep their meaning.
    let root = unique_command_test_dir("perl-framework-order-none");
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    assert_eq!(
        detect_perl_framework(&root),
        "not detected (no t/ directory)"
    );
    std::fs::create_dir_all(root.join("t")).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("t/plain.t"), plain).map_err(|err| format!("write: {err}"))?;
    assert_eq!(detect_perl_framework(&root), "not detected");
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// Plant a FIFO at `path` and prove it is one, so a test cannot pass on a
/// fixture that silently fell back to a regular file or nothing.
#[cfg(unix)]
fn plant_fifo(path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
    }
    nix::unistd::mkfifo(path, nix::sys::stat::Mode::S_IRWXU)
        .map_err(|err| format!("mkfifo {} failed: {err}", path.display()))?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_fifo() => Ok(()),
        other => Err(format!("{} is not a FIFO: {other:?}", path.display())),
    }
}

#[test]
#[cfg(unix)]
fn perl_detect_perl_framework_skips_fifo_at_t_dot_t() -> Result<(), String> {
    // #18897: a FIFO at `t/*.t` blocked `read_to_string` forever in doctor.
    let more = "use Test::More;\nok(1);\ndone_testing;\n";
    let root = unique_command_test_dir("perl-framework-fifo-t");
    std::fs::create_dir_all(root.join("lib/Acme")).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("lib/Acme/Calc.pm"), "package Acme::Calc;\n1;\n")
        .map_err(|err| format!("write Calc.pm: {err}"))?;
    std::fs::create_dir_all(root.join("t")).map_err(|err| format!("mkdir: {err}"))?;
    plant_fifo(&root.join("t/x.t"))?;
    std::fs::write(root.join("t/real.t"), more).map_err(|err| format!("write real.t: {err}"))?;
    assert_eq!(detect_perl_framework(&root), "Test::More");
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(unix)]
fn perl_detect_perl_frameworks_skips_fifo_in_t_and_t2() -> Result<(), String> {
    // #18897: FIFOs at `t/*.t` and `t2/*.t` must not block framework detection.
    let root = unique_command_test_dir("perl-frameworks-fifo");
    std::fs::create_dir_all(root.join("lib/Acme")).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(root.join("lib/Acme/Calc.pm"), "package Acme::Calc;\n1;\n")
        .map_err(|err| format!("write Calc.pm: {err}"))?;
    for dir in ["t", "t2"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|err| format!("mkdir {dir}: {err}"))?;
        plant_fifo(&root.join(dir).join("x.t"))?;
    }
    std::fs::write(
        root.join("t/real.t"),
        "use Test::More;\nok(1);\ndone_testing;\n",
    )
    .map_err(|err| format!("write t/real.t: {err}"))?;
    std::fs::write(
        root.join("t2/other.t"),
        "use Test2::V0;\nok(1);\ndone_testing;\n",
    )
    .map_err(|err| format!("write t2/other.t: {err}"))?;
    let frameworks = detect_perl_frameworks(&root);
    assert!(
        frameworks.contains(&"Test::More"),
        "expected Test::More in {frameworks:?}"
    );
    assert!(
        frameworks.contains(&"Test2::V0"),
        "expected Test2::V0 in {frameworks:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(unix)]
fn perl_walks_do_not_follow_directory_symlink_loops() -> Result<(), String> {
    use crate::config::language_detection::perl_project_detected;

    // A `src/loop -> .` link made `ripr doctor` descend forever. The Perl
    // and cache-size walks must terminate, and a `.pm` reachable only
    // through a link does not count, matching the Rust/Python/TypeScript
    // walkers.
    let root = unique_command_test_dir("perl-symlink-loop");
    let src = root.join("src");
    std::fs::create_dir_all(&src).map_err(|err| format!("mkdir: {err}"))?;
    std::os::unix::fs::symlink(".", src.join("loop")).map_err(|err| format!("symlink: {err}"))?;
    std::os::unix::fs::symlink("../src", src.join("up"))
        .map_err(|err| format!("symlink: {err}"))?;
    assert!(!perl_project_detected(&root));
    assert_eq!(count_perl_files(&root).pm, 0);

    // A directory link whose name ends in `.pm` is not a Perl file.
    let other = root.join("other");
    std::fs::create_dir_all(&other).map_err(|err| format!("mkdir: {err}"))?;
    std::os::unix::fs::symlink("../other", src.join("linked.pm"))
        .map_err(|err| format!("symlink: {err}"))?;
    assert!(!perl_project_detected(&root));
    assert_eq!(count_perl_files(&root).pm, 0);
    // The cache-size walk terminates on the same loops.
    let size_before = dir_size_bytes(&root);

    std::fs::write(src.join("Real.pm"), "1;\n").map_err(|err| format!("write: {err}"))?;
    assert!(perl_project_detected(&root));
    assert_eq!(count_perl_files(&root).pm, 1);
    assert_eq!(dir_size_bytes(&root), size_before + 3);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn cache_size_stops_at_entry_budget_and_marks_partial() -> Result<(), String> {
    let root = unique_command_test_dir("cache-size-budget");
    std::fs::create_dir_all(root.join("sub")).map_err(|err| format!("mkdir: {err}"))?;
    for index in 0..6 {
        std::fs::write(root.join(format!("f{index}.bin")), "x")
            .map_err(|err| format!("write: {err}"))?;
    }
    let (complete, complete_partial) = dir_size_bytes_bounded(&root, 100);
    assert_eq!(complete, 6);
    assert!(!complete_partial);
    let (capped, capped_partial) = dir_size_bytes_bounded(&root, 3);
    assert!(capped_partial);
    assert!(capped <= 3);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn unanalyzed_scan_stops_at_entry_budget_and_marks_partial() -> Result<(), String> {
    let root = unique_command_test_dir("unanalyzed-budget");
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    let (extension, _) = crate::analysis::language::UNREAD_LANGUAGE_FOR_TESTS;
    for index in 0..6 {
        std::fs::write(root.join(format!("M{index}.{extension}")), "package main\n")
            .map_err(|err| format!("write: {err}"))?;
    }
    let (complete, complete_partial) =
        crate::analysis::workspace_unanalyzed_source_languages_bounded(&root, 100);
    assert!(!complete_partial, "{complete:?}");
    assert!(
        complete.iter().map(|(_, n)| n).sum::<usize>() == 6,
        "{complete:?}"
    );
    let (_, capped_partial) =
        crate::analysis::workspace_unanalyzed_source_languages_bounded(&root, 3);
    assert!(capped_partial);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn perl_file_count_stops_at_entry_budget_and_marks_partial() -> Result<(), String> {
    let root = unique_command_test_dir("perl-budget");
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    for index in 0..6 {
        std::fs::write(root.join(format!("M{index}.pm")), "1;\n")
            .map_err(|err| format!("write: {err}"))?;
    }
    let complete = count_perl_files_with_budget(&root, 100);
    assert_eq!(complete.pm, 6);
    assert!(!complete.partial);
    let capped = count_perl_files_with_budget(&root, 3);
    assert!(capped.partial);
    assert!(capped.pm <= 3);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

fn joined_path(dirs: &[&str]) -> Result<std::ffi::OsString, String> {
    std::env::join_paths(dirs.iter().copied().map(Path::new))
        .map_err(|err| format!("join PATH: {err}"))
}

fn windows_pathext() -> &'static str {
    ".COM;.EXE;.BAT;.CMD"
}

#[test]
fn path_command_in_ignores_a_repo_local_prove_cmd() -> Result<(), String> {
    // Windows `where prove` searches the process cwd first, so a checkout
    // `prove.cmd` would otherwise read as "prove available on PATH" (#5103).
    let cwd_cmd = PathBuf::from("").join("prove.cmd");
    let path = joined_path(&["", "."])?;
    let found = path_command_in(
        "prove",
        &path,
        Some(windows_pathext()),
        true,
        &|candidate| candidate == cwd_cmd || candidate == Path::new(".").join("prove.cmd"),
    );
    assert_eq!(
        found, None,
        "cwd prove.cmd must not count as PATH: {found:?}"
    );
    Ok(())
}

#[test]
fn path_command_in_prefers_path_prove_over_repo_local_prove_cmd() -> Result<(), String> {
    let cwd_cmd = PathBuf::from("").join("prove.cmd");
    let path_dir = PathBuf::from("strawberry-bin");
    let path_cmd = path_dir.join("prove.cmd");
    let path = joined_path(&["", path_dir.to_str().ok_or("path dir utf-8")?])?;
    let found = path_command_in(
        "prove",
        &path,
        Some(windows_pathext()),
        true,
        &|candidate| candidate == cwd_cmd || candidate == path_cmd.as_path(),
    );
    assert_eq!(found, Some(path_cmd), "PATH prove.cmd must win: {found:?}");
    Ok(())
}

#[test]
fn path_command_in_windows_prefers_pathext_over_extensionless() -> Result<(), String> {
    let path_dir = PathBuf::from("bin");
    let bare = path_dir.join("prove");
    let cmd = path_dir.join("prove.cmd");
    let path = joined_path(&[path_dir.to_str().ok_or("path dir utf-8")?])?;
    let found = path_command_in("prove", &path, Some(".CMD"), true, &|candidate| {
        candidate == bare.as_path() || candidate == cmd.as_path()
    });
    assert_eq!(
        found,
        Some(cmd),
        "Windows PATHEXT prove.cmd must beat extensionless prove: {found:?}"
    );
    let bare_only = path_command_in("prove", &path, Some(".CMD"), true, &|candidate| {
        candidate == bare.as_path()
    });
    assert_eq!(
        bare_only,
        Some(bare),
        "extensionless PATH prove remains a fallback: {bare_only:?}"
    );
    Ok(())
}

#[test]
fn path_command_in_windows_skips_interpreter_only_pathext() -> Result<(), String> {
    // Customized PATHEXT lists `.PS1` ahead of `.EXE`; `perllsp.ps1` cannot
    // be spawned directly, so the working `perllsp.exe` must win (#5351).
    let path_dir = PathBuf::from("bin");
    let ps1 = path_dir.join("perllsp.ps1");
    let exe = path_dir.join("perllsp.exe");
    let path = joined_path(&[path_dir.to_str().ok_or("path dir utf-8")?])?;
    let pathext = Some(".PS1;.VBS;.JS;.COM;.EXE;.BAT;.CMD");
    let found = path_command_in("perllsp", &path, pathext, true, &|candidate| {
        candidate == ps1.as_path() || candidate == exe.as_path()
    });
    assert_eq!(found, Some(exe), "perllsp.exe must beat .ps1: {found:?}");
    let ps1_only = path_command_in("perllsp", &path, pathext, true, &|candidate| {
        candidate == ps1.as_path()
    });
    assert_eq!(
        ps1_only, None,
        "interpreter-only script is not launchable: {ps1_only:?}"
    );
    let candidates = path_command_candidates(&path_dir, "perllsp", pathext, true);
    assert!(
        !candidates.contains(&ps1),
        "candidates must exclude .ps1: {candidates:?}"
    );
    Ok(())
}

#[test]
fn is_cwd_path_entry_treats_empty_dot_and_backslash_dot_as_cwd() {
    assert!(is_cwd_path_entry(Path::new("")));
    assert!(is_cwd_path_entry(Path::new(".")));
    assert!(is_cwd_path_entry(Path::new("./")));
    assert!(is_cwd_path_entry(Path::new(".\\")));
    assert!(!is_cwd_path_entry(Path::new("bin")));
    assert!(!is_cwd_path_entry(Path::new("strawberry-bin")));
}

#[test]
fn path_command_in_unix_prove_cmd_is_not_a_prove_binary() -> Result<(), String> {
    let path_dir = PathBuf::from("bin");
    let decoy = path_dir.join("prove.cmd");
    let prove = path_dir.join("prove");
    let path = joined_path(&[path_dir.to_str().ok_or("path dir utf-8")?])?;
    let from_cmd = path_command_in("prove", &path, None, false, &|candidate| {
        candidate == decoy.as_path()
    });
    assert_eq!(
        from_cmd, None,
        "Unix prove.cmd is not `prove`: {from_cmd:?}"
    );
    let from_prove = path_command_in("prove", &path, None, false, &|candidate| {
        candidate == prove.as_path()
    });
    assert_eq!(
        from_prove,
        Some(prove),
        "Unix PATH prove must resolve: {from_prove:?}"
    );
    Ok(())
}

#[test]
fn perl_path_exporter_refused_only_inside_root_without_opt_in() -> Result<(), String> {
    // #5349: canonical location decides, not the PATH spelling.
    let root = unique_command_test_dir("doctor-perl-refused-root");
    let inside = root.join("bin");
    std::fs::create_dir_all(&inside).map_err(|e| format!("mkdir inside: {e}"))?;
    let inside_bin = inside.join("perllsp");
    std::fs::write(&inside_bin, "x").map_err(|e| format!("write inside: {e}"))?;
    let outside = unique_command_test_dir("doctor-perl-outside");
    std::fs::create_dir_all(&outside).map_err(|e| format!("mkdir outside: {e}"))?;
    let outside_bin = outside.join("perllsp");
    std::fs::write(&outside_bin, "x").map_err(|e| format!("write outside: {e}"))?;
    assert!(perl_path_exporter_refused(&inside_bin, &root, false));
    assert!(!perl_path_exporter_refused(&inside_bin, &root, true));
    assert!(!perl_path_exporter_refused(&outside_bin, &root, false));
    // Fail-closed (finding 5): an unresolvable candidate whose
    // ancestor-resolved location is inside the root is refused,
    // while one provably outside is not.
    assert!(perl_path_exporter_refused(
        &root.join("missing").join("perllsp"),
        &root,
        false
    ));
    assert!(!perl_path_exporter_refused(
        &outside.join("missing").join("perllsp"),
        &root,
        false
    ));
    assert_eq!(
        judged_exporter_path(&inside_bin),
        std::fs::canonicalize(&inside_bin).map_err(|e| e.to_string())?
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[cfg(unix)]
#[test]
fn perl_path_exporter_refused_unresolvable_symlink_ancestor_into_root() -> Result<(), String> {
    // Finding 5: final component missing, but an intermediate
    // symlink resolves into the root; textual spelling is outside.
    let root = unique_command_test_dir("doctor-perl-ancestor-root");
    let inside = root.join("bin");
    std::fs::create_dir_all(&inside).map_err(|e| format!("mkdir inside: {e}"))?;
    let outside = unique_command_test_dir("doctor-perl-ancestor-out");
    std::fs::create_dir_all(&outside).map_err(|e| format!("mkdir outside: {e}"))?;
    let link = outside.join("link");
    std::os::unix::fs::symlink(&inside, &link).map_err(|e| format!("symlink: {e}"))?;
    let candidate = link.join("missing-perllsp");
    assert!(perl_path_exporter_refused(&candidate, &root, false));
    assert_eq!(
        judged_exporter_path(&candidate),
        std::fs::canonicalize(&inside)
            .map_err(|e| e.to_string())?
            .join("missing-perllsp")
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn compact_screen_discloses_refused_perl_exporter() {
    let report = passing_report();
    let mut environment = empty_environment();
    environment.facts.perl_preview = Some(output::doctor::DoctorPerlPreview {
        pm_files: 1,
        counts_partial: false,
        pl_files: 0,
        t_files: 0,
        adapter_compiled: false,
        producer: None,
        ignored_configured_executable: None,
        canonical_exporter_on_path: false,
        exporter: output::doctor::DoctorPerlExporter {
            state: output::doctor::DoctorPerlExporterState::Refused,
            executable: Some("/repo/bin/perllsp".to_string()),
            version: None,
        },
        expected_schema: "1".to_string(),
        test_roots: Vec::new(),
        frameworks: Vec::new(),
        runners: Vec::new(),
        next_command: "next".to_string(),
    });
    let compact = render_screen(&report, &environment, false, true);
    assert_fits_one_screen(&compact);
    let text = compact.join("\n");
    assert!(
        text.contains("exporter: refused `/repo/bin/perllsp` (not run)")
            && text.contains("RIPR_ALLOW_REPO_PERL_EXECUTABLE=1"),
        "default doctor must surface the exporter refusal:\n{text}"
    );
    assert!(
        !text.contains("- Perl preview:"),
        "full Perl preview stays behind --verbose:\n{text}"
    );
}

#[cfg(unix)]
#[test]
fn perl_path_exporter_refused_follows_symlink_into_root() -> Result<(), String> {
    let root = unique_command_test_dir("doctor-perl-symlink-root");
    let inside = root.join("bin");
    std::fs::create_dir_all(&inside).map_err(|e| format!("mkdir inside: {e}"))?;
    let target = inside.join("perllsp");
    std::fs::write(&target, "x").map_err(|e| format!("write target: {e}"))?;
    let outside = unique_command_test_dir("doctor-perl-symlink-out");
    std::fs::create_dir_all(&outside).map_err(|e| format!("mkdir outside: {e}"))?;
    let link = outside.join("perllsp");
    std::os::unix::fs::symlink(&target, &link).map_err(|e| format!("symlink: {e}"))?;
    assert!(perl_path_exporter_refused(&link, &root, false));
    assert!(!perl_path_exporter_refused(&link, &root, true));
    // Findings 2/6: the judged (and reported/executed) path is the
    // canonical target, not the symlink spelling.
    assert_eq!(
        judged_exporter_path(&link),
        std::fs::canonicalize(&target).map_err(|e| e.to_string())?
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn perl_exporter_lines_report_refused_hit_with_next_step() {
    let lines = perl_exporter_lines(&exporter_typed(&PerlExporterProbe::Refused {
        bin: "/repo/bin/perllsp".to_string(),
    }));
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].contains("refused")
            && lines[0].contains("(not run)")
            && lines[0].contains("inside the analyzed checkout"),
        "{lines:?}"
    );
    assert!(
        lines[1].contains("RIPR_ALLOW_REPO_PERL_EXECUTABLE=1")
            && lines[1].contains("outside the repo"),
        "{lines:?}"
    );
}

#[test]
fn doctor_program_keeps_explicit_paths_and_skips_bare_names_off_path() {
    assert_eq!(
        doctor_program("/opt/perl/bin/perllsp"),
        Some(PathBuf::from("/opt/perl/bin/perllsp"))
    );
    assert_eq!(
        doctor_program(r"fixture-bin\perllsp"),
        Some(PathBuf::from(r"fixture-bin\perllsp"))
    );
    assert_eq!(doctor_program(""), None);
    // A bare name is PATH-only; this process PATH is not under test here.
    assert!(program_name_is_explicit_path("/usr/bin/prove"));
    assert!(program_name_is_explicit_path(r"tools\prove.cmd"));
    assert!(!program_name_is_explicit_path("prove"));
    assert!(!program_name_is_explicit_path("prove.cmd"));
}

#[test]
fn detect_languages_treats_modern_ts_js_extensions_as_language_markers() -> Result<(), String> {
    // #4116: .mts/.cts are TypeScript markers and .mjs/.cjs are
    // JavaScript markers through the shared extension authority; a
    // mixed root is labeled TypeScript only, and near-misses stay
    // undetected.
    for (extension, expected) in [
        ("mts", LanguageId::TypeScript),
        ("cts", LanguageId::TypeScript),
        ("mjs", LanguageId::JavaScript),
        ("cjs", LanguageId::JavaScript),
    ] {
        let root = unique_command_test_dir(&format!("detect-{extension}"));
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        std::fs::write(root.join(format!("index.{extension}")), "export {};\n")
            .map_err(|err| format!("write source: {err}"))?;
        assert_eq!(detect_languages(&root), vec![expected], ".{extension} root");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }

    let root = unique_command_test_dir("detect-mixed-ts-js");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("index.ts"), "export {};\n")
        .map_err(|err| format!("write source: {err}"))?;
    std::fs::write(root.join("helper.mjs"), "export {};\n")
        .map_err(|err| format!("write source: {err}"))?;
    assert_eq!(detect_languages(&root), vec![LanguageId::TypeScript]);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // #13618: a monorepo root with nested Python packages detects Python
    // and, with no Rust at all, must not demand `cargo init`.
    let root = unique_command_test_dir("detect-python-monorepo");
    std::fs::create_dir_all(root.join("services/a"))
        .map_err(|err| format!("create package: {err}"))?;
    std::fs::write(
        root.join("services/a/pyproject.toml"),
        "[project]\nname='a'\n",
    )
    .map_err(|err| format!("write marker: {err}"))?;
    let detected = detect_languages(&root);
    assert_eq!(detected, vec![LanguageId::Python]);
    // The scratch dir may sit under this repository's own Cargo.toml, so
    // judge the scope decision directly with no manifest found.
    let config = crate::config::load_for_root(&root);
    assert!(matches!(
        output::doctor::rust_toolchain_scope(&config, &detected, false),
        output::doctor::RustToolchainScope::NotInScope(_)
    ));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // Negative control: the same tree without the nested marker has no
    // Python, so the Rust manifest demand stays.
    let root = unique_command_test_dir("detect-no-python-monorepo");
    std::fs::create_dir_all(root.join("services/a"))
        .map_err(|err| format!("create package: {err}"))?;
    std::fs::write(root.join("services/a/README.md"), "docs\n")
        .map_err(|err| format!("write readme: {err}"))?;
    let detected = detect_languages(&root);
    assert!(detected.is_empty());
    let config = crate::config::load_for_root(&root);
    assert_eq!(
        output::doctor::rust_toolchain_scope(&config, &detected, false),
        output::doctor::RustToolchainScope::Required
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_command_test_dir("detect-near-miss");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("index.mjsx"), "export {};\n")
        .map_err(|err| format!("write source: {err}"))?;
    assert!(
        !detect_languages(&root).contains(&LanguageId::TypeScript)
            && !detect_languages(&root).contains(&LanguageId::JavaScript),
        ".mjsx must not detect as a TS/JS marker"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #7506 fence: nested `rust/Cargo.toml` does not become a Rust language
/// marker. Scope uses the cargo-only locator; `detect_languages` stays
/// a shallow root scan.
#[test]
fn detect_languages_stays_shallow_when_nested_rust_lives_under_typescript_root()
-> Result<(), String> {
    let root = unique_command_test_dir("detect-polyglot-ts-nested-rust");
    std::fs::create_dir_all(root.join("rust/crates/x/src"))
        .map_err(|err| format!("create nested crate: {err}"))?;
    std::fs::write(root.join("package.json"), "{\"name\": \"site\"}\n")
        .map_err(|err| format!("write package.json: {err}"))?;
    std::fs::write(
        root.join("rust/Cargo.toml"),
        "[workspace]\nmembers = [\"crates/x\"]\n",
    )
    .map_err(|err| format!("write workspace manifest: {err}"))?;
    std::fs::write(
        root.join("rust/crates/x/Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write package manifest: {err}"))?;
    std::fs::write(root.join("rust/crates/x/src/lib.rs"), "pub fn f() {}\n")
        .map_err(|err| format!("write lib.rs: {err}"))?;
    let detected = detect_languages(&root);
    let _ = std::fs::remove_dir_all(&root);
    if detected != vec![LanguageId::TypeScript] {
        return Err(format!(
            "detect_languages must stay shallow (TypeScript only): {detected:?}"
        ));
    }
    Ok(())
}

#[test]
fn enabled_language_still_probes_primary_runtime_when_other_tool_is_detected() {
    let mut probes = vec![("typescript", "yarn", "install Yarn")];
    append_missing_primary_runtime_probes(&mut probes, &[LanguageId::TypeScript]);
    assert_eq!(
        probes,
        vec![
            ("typescript", "yarn", "install Yarn"),
            ("typescript", "node", "install Node.js"),
        ]
    );
}

/// An enabled Go project needs `go` for the analysis itself, so doctor says
/// when it is missing. A project without Go gets no such line.
#[test]
fn enabled_go_reports_a_missing_toolchain() -> Result<(), String> {
    let root = unique_command_test_dir("go-toolchain");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).map_err(|err| format!("mkdir: {err}"))?;
    let (status, evidence) = go_toolchain_probe(&root, &bin);
    assert_eq!(status, output::doctor::DoctorStatus::Fail);
    assert_eq!(evidence, "no `go` command on PATH");
    let mut probe = output::doctor::DoctorRuntimeProbe {
        language: "go".to_string(),
        tool: "go".to_string(),
        status,
        evidence,
        required: false,
        hint: "install Go".to_string(),
        elapsed_ms: None,
    };
    assert!(primary_runtime_probe(&probe), "shown on the compact screen");
    let line = language_runtime_probe_display_line(&probe);
    assert_eq!(
        line,
        "! go toolchain: no `go` command on PATH — `ripr check` cannot read Go files without it; install Go"
    );
    probe.status = output::doctor::DoctorStatus::Pass;
    probe.evidence = "/usr/bin/go".to_string();
    assert_eq!(
        language_runtime_probe_display_line(&probe),
        "✓ go toolchain: /usr/bin/go"
    );

    let probes = |enabled: &[LanguageId]| {
        language_runtime_probes_for(&root, &[], enabled)
            .iter()
            .any(|(language, _, _)| *language == "go")
    };
    assert!(probes(&[LanguageId::Go]));
    assert!(!probes(&[LanguageId::Rust, LanguageId::Python]));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))
}

/// #4378: `ripr doctor` on Windows suggested `apt install python3` and
/// failed a host whose installer put `python` (not `python3`) on PATH.
#[test]
fn python_runtime_probe_and_hint_follow_the_host() {
    let (windows_tool, windows_hint) = python_runtime_for_os("windows");
    assert_eq!(windows_tool, "python");
    assert!(windows_hint.contains("winget install"), "{windows_hint}");
    assert!(!windows_hint.contains("apt"), "{windows_hint}");

    let (macos_tool, macos_hint) = python_runtime_for_os("macos");
    assert_eq!(macos_tool, "python3");
    assert!(macos_hint.contains("brew install"), "{macos_hint}");
    assert!(!macos_hint.contains("apt"), "{macos_hint}");

    assert_eq!(
        python_runtime_for_os("linux"),
        ("python3", "install python3 (e.g. apt install python3)")
    );

    // The configured-language probe and the detected-language probe use
    // the same host answer, so a Windows root is never probed twice.
    let host = python_runtime_for_os(std::env::consts::OS);
    assert_eq!(primary_runtime("python"), Some(host));
}

#[test]
fn language_runtime_probe_line_names_labels_evidence_and_hint() {
    // #2183 review: the emitted contract is pinned, not just the list.
    let pass = language_runtime_probe_line(
        "python",
        output::doctor::DoctorStatus::Pass,
        "Python 3.12.3",
        "install python3",
    );
    assert!(pass.starts_with('✓'));
    assert!(pass.contains("python verify-route runtime: Python 3.12.3"));
    assert!(!pass.contains("install python3"));
    let fail = language_runtime_probe_line(
        "python",
        output::doctor::DoctorStatus::Fail,
        "python3 not available",
        "install python3 (e.g. apt install python3)",
    );
    assert!(fail.starts_with('!'));
    assert!(fail.contains("python3 not available — install python3 (e.g. apt install python3)"));
}

#[test]
fn configured_primary_runtime_failure_stays_advisory() -> Result<(), String> {
    // #17341 / #17615: `ripr check` never runs node or python, and its
    // findings are identical without them, so a missing primary runtime of an
    // enabled language is reported but does not fail the analysis profile.
    let missing_runtime = |tool: &str| {
        (
            output::doctor::DoctorStatus::Fail,
            format!("{tool} not available"),
        )
    };
    let root = unique_command_test_dir("runtime-probe-requirement");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("package.json"), "{}")
        .map_err(|err| format!("write package marker: {err}"))?;
    for enabled in [[LanguageId::TypeScript], [LanguageId::Rust]] {
        let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
        add_language_runtime_probes(
            &root,
            &[LanguageId::TypeScript],
            &enabled,
            &mut report,
            false,
            missing_runtime,
        );
        assert_eq!(report.status, output::doctor::DoctorStatus::Pass);
        output::doctor::doctor_report_result(&report)
            .map_err(|error| format!("missing node failed doctor for {enabled:?}: {error}"))?;
        let node_probe = report
            .runtime_probes
            .iter()
            .find(|probe| probe.tool == "node")
            .ok_or_else(|| format!("missing node runtime probe for {enabled:?}"))?;
        assert!(!node_probe.required);
        assert_eq!(node_probe.status, output::doctor::DoctorStatus::Fail);
        let line = language_runtime_probe_display_line(node_probe);
        assert_eq!(
            line,
            "~ typescript verify-route runtime: node not available — optional for `ripr check`; \
             install Node.js to run the verify commands ripr prints"
        );
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    // A configured language with no marker is still probed, and still
    // advisory.
    let configured_only_root = unique_command_test_dir("runtime-probe-configured-only");
    std::fs::create_dir_all(&configured_only_root)
        .map_err(|err| format!("create configured-only root: {err}"))?;
    let mut configured_only_report =
        output::doctor::DoctorReport::new(&configured_only_root.display().to_string());
    add_language_runtime_probes(
        &configured_only_root,
        &[],
        &[LanguageId::Python],
        &mut configured_only_report,
        false,
        missing_runtime,
    );
    assert_eq!(
        configured_only_report.status,
        output::doctor::DoctorStatus::Pass
    );
    assert!(
        configured_only_report
            .runtime_probes
            .iter()
            .any(|probe| probe.language == "python"
                && probe.tool == python_runtime_for_os(std::env::consts::OS).0
                && !probe.required)
    );
    std::fs::remove_dir_all(&configured_only_root)
        .map_err(|err| format!("remove configured-only root: {err}"))?;
    Ok(())
}

#[test]
fn source_build_profile_keeps_enabled_language_runtime_failure_advisory() -> Result<(), String> {
    // PR #4196 review, then #17341: an enabled TypeScript root with no node
    // is not a RIPR source-build prerequisite, and analysis does not run
    // node either. Both profiles report the probe and both stay passing.
    let root = unique_command_test_dir("runtime-probe-source-build");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("package.json"), "{}")
        .map_err(|err| format!("write package marker: {err}"))?;
    let missing_node = |tool: &str| {
        if tool == "node" {
            (
                output::doctor::DoctorStatus::Fail,
                "node not available".to_string(),
            )
        } else {
            (
                output::doctor::DoctorStatus::Pass,
                format!("{tool} available"),
            )
        }
    };
    let mut outcomes = Vec::new();
    for profile in [
        output::doctor::DoctorProfile::Analysis,
        output::doctor::DoctorProfile::SourceBuild,
    ] {
        let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
        report.profile = profile;
        add_language_runtime_probes(
            &root,
            &[LanguageId::TypeScript],
            &[LanguageId::TypeScript],
            &mut report,
            false,
            missing_node,
        );
        let node = report
            .runtime_probes
            .iter()
            .find(|probe| probe.tool == "node")
            .ok_or_else(|| format!("missing node probe for {profile:?}"))?;
        outcomes.push((
            profile,
            report.status,
            node.required,
            node.status,
            output::doctor::doctor_report_result(&report).is_ok(),
        ));
    }
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    assert_eq!(
        outcomes,
        vec![
            (
                output::doctor::DoctorProfile::Analysis,
                output::doctor::DoctorStatus::Pass,
                false,
                output::doctor::DoctorStatus::Fail,
                true,
            ),
            (
                output::doctor::DoctorProfile::SourceBuild,
                output::doctor::DoctorStatus::Pass,
                false,
                output::doctor::DoctorStatus::Fail,
                true,
            ),
        ]
    );
    Ok(())
}

#[test]
#[cfg(all(feature = "lang-python", feature = "lang-typescript"))]
fn doctor_reports_unittest_and_package_only_ts_frameworks() -> Result<(), String> {
    // #2106 review: doctor output coverage for frameworks only visible
    // through the shared detectors.
    let root = unique_command_test_dir("doctor-unittest");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_pricing.py"), "import unittest\n")
        .map_err(|err| format!("write test file: {err}"))?;
    let lines = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert!(
        lines
            .iter()
            .any(|surface| surface.evidence == "python: unittest"
                && surface.framework.as_deref() == Some("unittest")),
        "expected python: unittest in {lines:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;

    let root = unique_command_test_dir("doctor-ava");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"ky","scripts":{"test":"xo && npm run build && ava"}}"#,
    )
    .map_err(|err| format!("write package.json: {err}"))?;
    let lines = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert!(
        lines
            .iter()
            .any(|surface| surface.evidence == "typescript: ava"
                && surface.framework.as_deref() == Some("ava")),
        "expected typescript: ava in {lines:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_reports_pytest_from_zero_config_test_file_import() -> Result<(), String> {
    // #7662: doctor must agree with check on a zero-config pytest repo
    // whose tests import pytest without pytest.ini/conftest/section markers.
    let root = unique_command_test_dir("doctor-pytest-import");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_module.py"),
        "import pytest\n\ndef test_n():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    let lines = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert!(
        lines
            .iter()
            .any(|surface| surface.evidence == "python: pytest"
                && surface.framework.as_deref() == Some("pytest")),
        "expected python: pytest in {lines:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[cfg(feature = "lang-python")]
fn python_surface_evidence(surfaces: &[output::doctor::DoctorTestSurface]) -> Vec<&str> {
    surfaces
        .iter()
        .filter(|surface| surface.language == "python")
        .map(|surface| surface.evidence.as_str())
        .collect()
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_reports_both_pytest_and_unittest_surfaces_for_mixed_imports() -> Result<(), String> {
    // #7664: mixed pytest+unittest imports, no config markers. After
    // #7995 the primary Option is pytest; unittest must still appear as
    // its own catalog entry.
    let root = unique_command_test_dir("doctor-mixed-py");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_pytest_style.py"),
        "import pytest\n\ndef test_multiply():\n    assert 2 * 3 == 6\n",
    )
    .map_err(|err| format!("write pytest file: {err}"))?;
    std::fs::write(
        tests_dir.join("test_unit_style.py"),
        "import unittest\n\nclass TestClamp(unittest.TestCase):\n    def test_clamp_lower(self):\n        self.assertEqual(1, 1)\n",
    )
    .map_err(|err| format!("write unittest file: {err}"))?;
    let surfaces = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert_eq!(
        python_surface_evidence(&surfaces),
        vec!["python: pytest", "python: unittest"],
        "mixed imports must emit both Python surfaces, got {surfaces:?}"
    );
    assert!(
        surfaces.iter().any(|surface| {
            surface.language == "python" && surface.framework.as_deref() == Some("unittest")
        }),
        "unittest must be typed, not only present in evidence: {surfaces:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_reports_both_when_pytest_config_and_unittest_imports_coexist() -> Result<(), String> {
    // #7664: pytest.ini adds pytest; it must not skip the unittest scan.
    let root = unique_command_test_dir("doctor-mixed-cfg");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_unit_style.py"),
        "import unittest\n\nclass TestClamp(unittest.TestCase):\n    def test_clamp_lower(self):\n        self.assertEqual(1, 1)\n",
    )
    .map_err(|err| format!("write unittest file: {err}"))?;
    let surfaces = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert_eq!(
        python_surface_evidence(&surfaces),
        vec!["python: pytest", "python: unittest"],
        "config markers must not hide unittest, got {surfaces:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_does_not_invent_a_second_python_surface_for_pytest_only() -> Result<(), String> {
    // Negative: a pytest-only repo must not grow a unittest row.
    let root = unique_command_test_dir("doctor-pytest-only");
    let tests_dir = root.join("tests");
    std::fs::create_dir_all(&tests_dir).map_err(|err| format!("create tests dir: {err}"))?;
    std::fs::write(
        tests_dir.join("test_module.py"),
        "import pytest\n\ndef test_n():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    let surfaces = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert_eq!(
        python_surface_evidence(&surfaces),
        vec!["python: pytest"],
        "pytest-only must stay a single surface, got {surfaces:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_does_not_treat_pytest_lookalike_import_as_a_second_surface() -> Result<(), String> {
    // Negative: `import pytesting` is not pytest evidence (#7662).
    let root = unique_command_test_dir("doctor-lookalike-mixed");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("test_lookalike.py"), "import pytesting\n")
        .map_err(|err| format!("write lookalike: {err}"))?;
    std::fs::write(root.join("test_unit_style.py"), "import unittest\n")
        .map_err(|err| format!("write unittest: {err}"))?;
    let surfaces = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert_eq!(
        python_surface_evidence(&surfaces),
        vec!["python: unittest"],
        "lookalike pytest import must not mint a pytest surface, got {surfaces:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn doctor_does_not_treat_unittest_mock_as_a_second_surface() -> Result<(), String> {
    // #7664 review: pytest.ini + `from unittest import mock` is pytest-only.
    let root = unique_command_test_dir("doctor-unittest-mock");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::write(root.join("pytest.ini"), "[pytest]\n")
        .map_err(|err| format!("write pytest.ini: {err}"))?;
    std::fs::write(
        root.join("test_api.py"),
        "from unittest import mock\n\ndef test_api():\n    assert True\n",
    )
    .map_err(|err| format!("write test file: {err}"))?;
    let surfaces = detect_test_surfaces(&root, &detect_languages(&root)).0;
    assert_eq!(
        python_surface_evidence(&surfaces),
        vec!["python: pytest"],
        "unittest.mock must not mint a unittest surface, got {surfaces:?}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn doctor_requires_root_value() {
    assert_eq!(
        doctor(&args(&["--root"])),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
}

#[test]
fn perl_next_command_never_recommends_a_flag_check_rejects() {
    // #2105: `ripr check` has no --languages flag; every doctor
    // recommendation must stay within the check parser's contract.
    for compiled in [true, false] {
        for (producer, found) in [
            (Some("perllsp"), Some("perllsp")),
            (Some("perllsp"), None),
            (Some("perl-ripr-facts"), None),
            (None, None),
        ] {
            let command = perl_next_command(compiled, producer, found);
            assert!(
                !command.contains("--languages"),
                "recommendation must not name --languages: {command}"
            );
        }
    }
    // The managed-present branch points at the config-driven route.
    let managed = perl_next_command(true, Some("perllsp"), Some("perllsp"));
    assert!(managed.contains("[languages]"));
    // #3886: a bare `ripr check` resolves the default branch; `check`
    // has no `--head`, and `origin/main` need not exist.
    assert!(managed.ends_with("then: ripr check"));
    let unpublished = perl_next_command(true, Some("perllsp"), None);
    assert!(unpublished.ends_with("then: ripr check"));
    // A repo `[perl].executable` is ignored without the user opt-in, so
    // recommending it must name the opt-in.
    assert!(
        unpublished.contains("set [perl].executable and RIPR_ALLOW_REPO_PERL_EXECUTABLE=1"),
        "{unpublished}"
    );
    // The packet-mode branch is unchanged.
    let packet = perl_next_command(true, None, None);
    assert!(packet.contains("--perl-facts"));
}

#[test]
fn perl_next_command_names_the_unpublished_exporter_not_perllsp() {
    // Managed mode without a compatible exporter: the install hint must
    // name the canonical exporter and say it is not published, not the
    // argv-incompatible `perllsp` LSP server.
    let missing = perl_next_command(true, Some("perllsp"), None);
    assert!(
        !missing.contains("install perllsp"),
        "must not recommend installing perllsp: {missing}"
    );
    assert!(
        missing.contains("`perl-ripr-facts`") && missing.contains("not yet published"),
        "must name the unpublished canonical exporter: {missing}"
    );
}

#[test]
fn perl_next_command_without_adapter_never_suggests_a_rejected_edit() {
    // In a build without `lang-perl`, adding perl to [languages] makes
    // `ripr check` exit 2, and --perl-facts cannot be analyzed either,
    // so every branch must return the shared prerequisite text.
    for (producer, found) in [
        (Some("perllsp"), Some("perllsp")),
        (Some("perl-ripr-facts"), None),
        (None, None),
    ] {
        let command = perl_next_command(false, producer, found);
        assert_eq!(command, LanguageId::Perl.unavailable_adapter_recovery());
        assert!(
            !command.contains("then: ripr check") && !command.contains("--perl-facts <"),
            "uncompiled adapter must not get a runnable-looking next step: {command}"
        );
    }
}

/// #7434: the Perl recovery paragraph belongs on `next:`. The
/// test-surfaces catalog is a semicolon-joined detection list; embedding
/// the same paragraph there prints it twice on one human screen.
#[test]
fn uncompiled_perl_adapter_recovery_prints_once_on_the_human_doctor_screen() -> Result<(), String> {
    let root = unique_command_test_dir("doctor-perl-recovery-once");
    std::fs::create_dir_all(root.join("lib")).map_err(|err| format!("create lib: {err}"))?;
    std::fs::create_dir_all(root.join("t")).map_err(|err| format!("create t: {err}"))?;
    std::fs::write(root.join("lib/Pricing.pm"), "package Pricing;\n1;\n")
        .map_err(|err| format!("write pm: {err}"))?;
    std::fs::write(
        root.join("t/pricing.t"),
        "use Test::More;\nok(1);\ndone_testing();\n",
    )
    .map_err(|err| format!("write t: {err}"))?;

    let detected = detect_languages(&root);
    assert!(
        detected.contains(&LanguageId::Perl),
        "fixture must detect Perl: {detected:?}"
    );
    let (surfaces, counts) = detect_test_surfaces(&root, &detected);
    assert!(
        !surfaces.is_empty(),
        "fixture must produce test-surface evidence"
    );
    let catalog = surfaces
        .iter()
        .map(|surface| surface.evidence.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let recovery = LanguageId::Perl.unavailable_adapter_recovery();
    let counts = counts.ok_or_else(|| format!("fixture must produce Perl counts: {catalog}"))?;
    let preview = probe_perl_preview(&root, None, counts);
    let preview_text = perl_preview_lines(&preview).join("\n");
    let screen = format!("- Detected test surfaces: {catalog}\n{preview_text}");
    let occurrences = screen.matches(recovery.as_str()).count();

    assert!(
        !catalog.contains(&recovery),
        "the test-surfaces catalog must not embed the recovery paragraph: {catalog}"
    );

    if cfg!(feature = "lang-perl") {
        assert_eq!(
            occurrences, 0,
            "a lang-perl build has no recovery paragraph to print: {screen}"
        );
        assert!(
            catalog.contains("perl: adapter compiled (lang-perl feature ON)"),
            "compiled adapter must stay a catalog fact: {catalog}"
        );
    } else {
        assert_eq!(
            occurrences, 1,
            "the recovery paragraph must appear once, on next:, not twice: {screen}"
        );
        assert!(
            catalog.contains("perl: adapter NOT compiled (see Perl preview below)"),
            "the catalog must name adapter state and point at the preview: {catalog}"
        );
        assert!(
            preview_text.contains(&format!("next: {recovery}")),
            "next: must keep the recovery paragraph: {preview_text}"
        );
        assert_eq!(
            preview.next_command, recovery,
            "JSON next_command must keep the recovery paragraph"
        );
    }

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn perl_exporter_lines_never_call_an_incompatible_binary_found() {
    let incompatible = perl_exporter_lines(&exporter_typed(&PerlExporterProbe::Incompatible {
        bin: "/opt/bin/perllsp".to_string(),
        version: "perllsp 0.17.0".to_string(),
    }));
    let first = incompatible.first().map(String::as_str).unwrap_or("");
    assert!(
        first.contains("does not accept `ripr-facts`")
            && first.contains("not a compatible exporter")
            && !first.starts_with("exporter: found at"),
        "incompatible exporter must not read as found/working: {incompatible:?}"
    );
    // The second line is the prerequisite pointer: the argv ripr sends and
    // the exporter that would accept it.
    assert_eq!(incompatible.len(), 2, "{incompatible:?}");
    let note = incompatible.get(1).map(String::as_str).unwrap_or("");
    assert!(
        note.starts_with("note: ")
            && note.contains(crate::app::PERL_FACT_PACKET_SCHEMA)
            && note.contains(crate::domain::PERL_FACT_EXPORTER)
            && note.contains("not yet published"),
        "incompatible exporter must name the argv and the compatible exporter: {note:?}"
    );
    let compatible = perl_exporter_lines(&exporter_typed(&PerlExporterProbe::Compatible {
        bin: "/opt/bin/perl-ripr-facts".to_string(),
        version: "perl-ripr-facts 0.1.0".to_string(),
    }));
    assert!(
        compatible
            .first()
            .is_some_and(|line| line.starts_with("exporter: compatible")),
        "compatible exporter line: {compatible:?}"
    );
}

#[test]
fn doctor_rejects_unknown_arguments() {
    assert_eq!(
        doctor(&args(&["--bogus"])),
        Err(CommandError::Failure(
            "unknown doctor argument \"--bogus\". Run `ripr doctor --help`.".to_string()
        ))
    );
}

/// #4318: a repeated documented flag is not an unknown argument; #9008:
/// a *conflicting* second `--root` is a usage error naming both values
/// (an identical repeat is absorbed per #10542, so only the conflict
/// refuses).
#[test]
fn doctor_rejects_a_second_root_by_naming_the_condition() {
    assert_eq!(
        doctor(&args(&["--root", "a", "--root", "b"])),
        Err(CommandError::Failure(
            "doctor takes --root once (got 'a' and 'b')".to_string()
        ))
    );
}

/// #4318: a positional is not an unknown flag either; the error points at
/// the flag that carries a root instead of the help screen alone.
#[test]
fn doctor_rejects_positional_arguments_by_naming_the_condition() {
    assert_eq!(
        doctor(&args(&["some/path"])),
        Err(CommandError::Failure(
            "doctor does not accept positional arguments; got \"some/path\"; pass the workspace root with `--root <path>`. Run `ripr doctor --help`."
                .to_string()
        ))
    );
}

/// #4318 review: a known doctor flag in the `--root` value position means
/// the root was omitted, not that a directory named `--json` was chosen.
/// The report must not run against a path named after a flag.
#[test]
fn doctor_reports_a_missing_root_value_when_a_known_flag_follows() {
    for flag in [
        "--json",
        "--timings",
        "--quiet",
        "--profile",
        "--root",
        "--help",
        "-h",
    ] {
        assert_eq!(
            doctor(&args(&["--root", flag])),
            Err(CommandError::Failure(
                "missing value for --root; pass a value right after it".to_string()
            )),
            "a known flag cannot be the --root value: {flag}"
        );
    }
}

/// Doctor on the default root reads this repository's own `ripr.toml`, which
/// enables TypeScript and Python. A `--no-default-features` build refuses that
/// config as its own (only an inherited config degrades), so the pass these
/// tests assert needs both adapters compiled.
#[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
#[test]
fn doctor_accepts_default_root() {
    assert_eq!(doctor(&args(&[])), Ok(()));
}

/// #5214 review (B1): the registered verification subject
/// `tests/fixtures/verification/ripr/doctor.valid.json` must describe a
/// state the producer can actually emit, not merely a shape the schema
/// tolerates. Replaying the fixture's declared `adapter_compiled`,
/// `producer` and `exporter.state` through the producer's own branch is
/// what establishes that. The first draft of the fixture paired
/// `adapter_compiled: false` with the packet-mode `next_command`, which
/// `perl_next_command` can never return.
#[test]
fn registered_doctor_fixture_perl_state_is_reachable_from_the_producer() -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verification/ripr/doctor.valid.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    let fixture: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    let preview = fixture
        .get("perl_preview")
        .ok_or_else(|| format!("fixture carries no perl_preview: {fixture}"))?;

    let adapter_compiled = preview["adapter_compiled"]
        .as_bool()
        .ok_or_else(|| format!("fixture perl_preview.adapter_compiled is not a bool: {preview}"))?;
    let producer = preview["producer"].as_str().map(str::to_string);
    // `PerlExporterProbe::compatible_bin` is the producer's own answer per
    // exporter state; replay it rather than restating the rule here.
    let exporter_state = preview["exporter"]["state"]
        .as_str()
        .ok_or_else(|| format!("fixture exporter.state is not a string: {preview}"))?;
    let compatible_bin = match exporter_state {
        "compatible" => Some(
            preview["exporter"]["executable"]
                .as_str()
                .ok_or_else(|| {
                    format!("a compatible exporter must name its executable: {preview}")
                })?
                .to_string(),
        ),
        "incompatible" | "not_found" => None,
        other => {
            return Err(format!(
                "fixture declares an unknown exporter state `{other}`"
            ));
        }
    };
    let expected = preview["next_command"]
        .as_str()
        .ok_or_else(|| format!("fixture perl_preview.next_command is not a string: {preview}"))?;
    let produced = perl_next_command(
        adapter_compiled,
        producer.as_deref(),
        compatible_bin.as_deref(),
    );
    if produced != expected {
        return Err(format!(
            "the registered fixture's perl_preview is not producible: adapter_compiled={adapter_compiled} \
                 producer={producer:?} exporter.state={exporter_state} makes the producer emit \
                 {produced:?}, but the fixture declares {expected:?}"
        ));
    }

    // Cross-field coherence: `adapter_available` on the detected-language
    // entry and `perl_preview.adapter_compiled` read the same build
    // constant, so a fixture that disagrees with itself describes no build.
    let perl_detected = fixture["detected_languages"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["language"] == "perl"))
        .ok_or_else(|| format!("fixture must declare perl as detected: {fixture}"))?;
    if perl_detected["adapter_available"] != preview["adapter_compiled"] {
        return Err(format!(
            "the fixture's detected_languages[perl].adapter_available ({}) disagrees with \
                 perl_preview.adapter_compiled ({}); both read the same lang-perl build constant",
            perl_detected["adapter_available"], preview["adapter_compiled"]
        ));
    }

    // Every branch the producer can take must be one of the states this
    // document vocabulary names, or the fixture asserts a state space the
    // producer does not have.
    for compiled in [false, true] {
        for configured in [
            None,
            Some("perl-ripr-facts"),
            Some("perllsp"),
            Some("custom"),
        ] {
            for found in [None, Some("perl-ripr-facts")] {
                let command = perl_next_command(compiled, configured, found);
                let classified = command == LanguageId::Perl.unavailable_adapter_recovery()
                    || command
                        == "add \"perl\" to [languages] enabled in ripr.toml, then: ripr check"
                    || command.starts_with("install a compatible Perl fact exporter")
                    || command
                        == "ripr check --perl-facts <packet.json> --diff <diff.patch> --json";
                if !classified {
                    return Err(format!(
                        "perl_next_command produced an unclassified state for compiled={compiled} \
                             producer={configured:?} exporter={found:?}: {command}"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn doctor_core_report_fails_closed_for_invalid_config() -> Result<(), String> {
    let dir = unique_command_test_dir("doctor-invalid-config");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    std::fs::write(dir.join(CONFIG_FILE_NAME), "[invalid\n")
        .map_err(|err| format!("write invalid config: {err}"))?;

    let report = output::doctor::evaluate_doctor_core(&dir, &detect_languages(&dir));
    if report.status != output::doctor::DoctorStatus::Fail {
        return Err(format!(
            "invalid config should fail, got {:?}",
            report.status
        ));
    }
    let config_check = report
        .checks
        .iter()
        .find(|check| check.name == "config")
        .ok_or_else(|| "missing config check".to_string())?;
    if config_check.status != output::doctor::DoctorCheckStatus::Fail {
        return Err(format!(
            "invalid config check should fail, got {:?}",
            config_check.status
        ));
    }
    if !config_check
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.contains("invalid ripr.toml"))
    {
        return Err(format!(
            "invalid config evidence was not actionable: {:?}",
            config_check.evidence
        ));
    }

    let json = report.render_json()?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("parse report JSON: {err}"))?;
    // Found by name, not by position: the check list grows, and an index
    // pins the order rather than the claim.
    let config_in_json = value["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|check| check["name"] == "config");
    if value["status"] != "fail" || config_in_json.is_none_or(|check| check["status"] != "fail") {
        return Err(format!("unexpected invalid-config JSON report: {value}"));
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn doctor_core_report_fails_closed_for_missing_root() -> Result<(), String> {
    let root = unique_command_test_dir("doctor-missing-root");
    if root.exists() {
        return Err(format!("test root unexpectedly exists: {}", root.display()));
    }

    let report = output::doctor::evaluate_doctor_core(&root, &detect_languages(&root));
    if report.status != output::doctor::DoctorStatus::Fail {
        return Err(format!("missing root should fail, got {:?}", report.status));
    }
    let root_check = report
        .checks
        .iter()
        .find(|check| check.name == "root_directory")
        .ok_or_else(|| "missing root-directory check".to_string())?;
    if root_check.status != output::doctor::DoctorCheckStatus::Fail {
        return Err(format!(
            "missing root check should fail, got {:?}",
            root_check.status
        ));
    }
    if !root_check
        .evidence
        .as_deref()
        .is_some_and(|evidence| evidence.contains("does not exist"))
    {
        return Err(format!(
            "missing root evidence was not actionable: {:?}",
            root_check.evidence
        ));
    }
    Ok(())
}

#[test]
fn doctor_core_report_fails_closed_for_file_root() -> Result<(), String> {
    // #5101: an existing file passed as --root must fail as "not a
    // directory", not as "does not exist".
    let dir = unique_command_test_dir("doctor-file-root");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let root = dir.join("Cargo.toml");
    std::fs::write(&root, "[package]\nname = \"file-root\"\n")
        .map_err(|err| format!("write file root: {err}"))?;
    if !root.is_file() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "file-root fixture is not a file: {}",
            root.display()
        ));
    }

    let report = output::doctor::evaluate_doctor_core(&root, &detect_languages(&root));
    let root_check = report
        .checks
        .iter()
        .find(|check| check.name == "root_directory")
        .ok_or_else(|| "missing root-directory check".to_string())?;
    let evidence = root_check.evidence.as_deref().unwrap_or_default();
    let result = if report.status != output::doctor::DoctorStatus::Fail
        || root_check.status != output::doctor::DoctorCheckStatus::Fail
        || !evidence.contains("is not a directory")
        || evidence.contains("does not exist")
    {
        Err(format!(
            "file root should fail as not-a-directory, got status={:?} check={root_check:?}",
            report.status
        ))
    } else {
        Ok(())
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// Deterministic missing-tool and empty-report-passes assertions live with
// the moved model in `output::doctor::tests` now
// (`doctor_tool_check_fails_closed_for_guaranteed_missing_tool`,
// `empty_report_is_pass`). This test keeps the integration-level proof
// that the `--json` doctor path fails closed for a malformed config.
#[test]
fn doctor_json_and_tool_failures_return_errors() -> Result<(), String> {
    let dir = unique_command_test_dir("doctor-json-invalid-config");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    std::fs::write(dir.join(CONFIG_FILE_NAME), "[invalid\n")
        .map_err(|err| format!("write invalid config: {err}"))?;
    // #5102: the JSON report was rendered, so failed checks are a
    // Decision (3), not could-not-complete (2).
    let mut progress = ProgressRun::new(None, AnalysisProgressScope::Repo);
    assert_eq!(
        doctor_json(
            &dir,
            output::doctor::DoctorProfile::Analysis,
            &detect_languages_with_outcome(&dir),
            std::time::Instant::now(),
            std::time::Duration::ZERO,
            false,
            &mut progress,
        ),
        Err(CommandError::Decision("doctor found issues".to_string()))
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn doctor_human_projection_fails_for_missing_root() -> Result<(), String> {
    let root = unique_command_test_dir("doctor-human-missing-root");
    if root.exists() {
        return Err(format!("test root unexpectedly exists: {}", root.display()));
    }
    let root_arg = root.to_string_lossy().into_owned();
    // #5102: a completed diagnosis of a missing root is a Decision (3).
    assert_eq!(
        doctor(&args(&["--root", &root_arg])),
        Err(CommandError::Decision("doctor found issues".to_string()))
    );
    Ok(())
}

#[test]
fn doctor_human_projection_fails_for_file_root() -> Result<(), String> {
    let dir = unique_command_test_dir("doctor-human-file-root");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let root = dir.join("afile.txt");
    std::fs::write(&root, "not a workspace\n").map_err(|err| format!("write file root: {err}"))?;
    let root_arg = root.to_string_lossy().into_owned();
    let result = doctor(&args(&["--root", &root_arg]));
    let _ = std::fs::remove_dir_all(&dir);
    if result.is_ok() {
        return Err("human doctor unexpectedly passed for a file root".to_string());
    }
    Ok(())
}

#[test]
fn doctor_json_flag_accepts_explicit_root() -> Result<(), String> {
    doctor(&args(&["--json", "--root", "."])).map_err(|error| error.message().to_string())
}

/// #9807: `--timings` is a documented flag in every position doctor
/// accepts flags: alongside `--json` it opts into the volatile timing
/// fields, and alone it leaves the human output (which already prints
/// its run-time summary) unchanged.
#[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
#[test]
fn doctor_timings_flag_is_accepted_with_and_without_json() -> Result<(), String> {
    doctor(&args(&["--json", "--timings", "--root", "."]))
        .map_err(|error| error.message().to_string())?;
    doctor(&args(&["--timings"])).map_err(|error| error.message().to_string())
}

// --- preview_language_enable_suggestions tests ---

/// The run's preview-enablement inputs, computed the way `doctor`
/// computes them, so a test exercises the shared probe rather than a
/// second derivation.
fn test_preview_enablement(root: &Path) -> Option<PreviewEnablement> {
    preview_languages_to_enable(
        root,
        &detect_languages(root),
        &crate::config::load_for_root(root),
    )
}

fn test_enablement_suggestions(root: &Path) -> Vec<String> {
    preview_language_enable_suggestions(test_preview_enablement(root).as_ref())
}

fn test_enable_before_first_command(root: &Path) -> Option<String> {
    enable_before_first_command_line(
        test_preview_enablement(root).as_ref(),
        output::doctor::DoctorFirstCommand::DefaultCheck,
    )
}

/// #13788: after `ripr init` writes its config for a root package.json
/// with TypeScript under `web/`, doctor has no TypeScript enablement tip
/// left to give. Before the fix init wrote `["rust", "python"]` and doctor
/// told the user to hand-edit the file init had just written.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_has_no_typescript_tip_after_init_for_typescript_under_web() -> Result<(), String> {
    let dir = unique_command_test_dir("init-then-doctor-ts-web");
    std::fs::create_dir_all(dir.join("web")).map_err(|err| format!("create dir: {err}"))?;
    for (path, text) in [
        ("package.json", "{}\n"),
        ("web/pricing.ts", "export const p = 1;\n"),
        ("web/pricing.test.ts", "test(\"p\", () => {});\n"),
    ] {
        std::fs::write(dir.join(path), text).map_err(|err| format!("write {path}: {err}"))?;
    }
    // Control: with no config at all doctor does suggest TypeScript.
    let before = test_enablement_suggestions(&dir);
    std::fs::write(
        dir.join(crate::config::CONFIG_FILE_NAME),
        crate::config::generated_init_config_for_root(&dir),
    )
    .map_err(|err| format!("write config: {err}"))?;
    let after = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        before.iter().any(|line| line.contains("typescript")),
        "control: {before:?}"
    );
    assert!(
        !after.iter().any(|line| line.contains("typescript")),
        "{after:?}"
    );
    Ok(())
}

/// A mixed repository keeps its crate under `backend/`: the root has no
/// Rust marker, `ripr check` analyzes the Rust all the same, and the list
/// the tip prints must keep `rust`. The control drops the crate.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_tip_keeps_rust_for_a_crate_nested_below_the_root() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-keeps-nested-rust");
    std::fs::create_dir_all(dir.join("backend/src")).map_err(|err| format!("create dir: {err}"))?;
    std::fs::create_dir_all(dir.join("web")).map_err(|err| format!("create dir: {err}"))?;
    for (path, text) in [
        ("backend/Cargo.toml", "[package]\nname = \"backend\"\n"),
        ("backend/src/lib.rs", "pub fn f() {}\n"),
        ("package.json", "{}\n"),
        ("web/pricing.ts", "export const p = 1;\n"),
    ] {
        std::fs::write(dir.join(path), text).map_err(|err| format!("write {path}: {err}"))?;
    }
    let nested = test_enablement_suggestions(&dir);
    std::fs::remove_dir_all(dir.join("backend")).map_err(|err| format!("remove: {err}"))?;
    let control = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        nested
            .iter()
            .any(|line| line.contains("`enabled = [\"rust\", \"typescript\"]`")),
        "{nested:?}"
    );
    assert!(
        control
            .iter()
            .any(|line| line.contains("`enabled = [\"typescript\"]`")),
        "{control:?}"
    );
    Ok(())
}

/// #20828: Python packages below a root no other language claims are on
/// without a `ripr.toml`, beside a nested crate too, so doctor asks for no
/// edit. The control's config leaves Python out and gets the tip.
#[cfg(feature = "lang-python")]
#[test]
fn doctor_has_no_tip_for_python_packages_that_are_already_on() -> Result<(), String> {
    let dir = unique_command_test_dir("nested-python-on");
    std::fs::create_dir_all(dir.join("backend/src")).map_err(|err| format!("create dir: {err}"))?;
    std::fs::create_dir_all(dir.join("scripts")).map_err(|err| format!("create dir: {err}"))?;
    for (path, text) in [
        ("backend/Cargo.toml", "[package]\nname = \"backend\"\n"),
        ("backend/src/lib.rs", "pub fn f() {}\n"),
        ("scripts/pyproject.toml", "[project]\nname = \"tools\"\n"),
    ] {
        std::fs::write(dir.join(path), text).map_err(|err| format!("write {path}: {err}"))?;
    }
    let on = test_enablement_suggestions(&dir);
    std::fs::write(
        dir.join(crate::config::CONFIG_FILE_NAME),
        "[languages]\nenabled = [\"rust\"]\n",
    )
    .map_err(|err| format!("write config: {err}"))?;
    let control = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(on.is_empty(), "{on:?}");
    assert!(
        control
            .iter()
            .any(|line| line.contains("`enabled = [\"rust\", \"python\"]`")),
        "{control:?}"
    );
    Ok(())
}

/// When TypeScript files are detected in a directory that has no ripr.toml
/// (so the config defaults to `["rust"]`) AND the `lang-typescript` feature
/// was compiled in, we expect a suggestion line containing the copy-paste
/// TOML block.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_suggests_typescript_when_detected_and_not_enabled() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-ts-detected");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    // Drop a .ts file so TypeScript is detected.
    std::fs::write(dir.join("index.ts"), "export const x = 1;\n")
        .map_err(|err| format!("write ts: {err}"))?;
    // No ripr.toml → defaults to enabled = ["rust"] only.
    let suggestions = test_enablement_suggestions(&dir);
    let before = test_enable_before_first_command(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        !suggestions.is_empty(),
        "expected a suggestion when TS detected and not enabled"
    );
    assert!(
        before
            .as_deref()
            .is_some_and(|line| line.contains("enable typescript in ripr.toml")),
        "the first command must name the enable step; got {before:?}"
    );
    let joined = suggestions.join("\n");
    assert!(
        joined.contains("typescript"),
        "suggestion must name the language; got:\n{joined}"
    );
    assert!(
        joined.contains(r#"enabled = ["typescript"]"#),
        "a TypeScript-only root must not be told to enable Rust; got:\n{joined}"
    );
    assert!(
        !joined.contains(r#""rust""#),
        "default rust must not leak into a TypeScript-only tip; got:\n{joined}"
    );
    Ok(())
}

/// A mixed Rust + TypeScript root still names both languages, so following
/// the tip does not disable Rust.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_enable_tip_keeps_rust_when_rust_is_detected() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-ts-with-rust");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"mixed\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    std::fs::write(dir.join("index.ts"), "export const x = 1;\n")
        .map_err(|err| format!("write ts: {err}"))?;
    let suggestions = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(suggestions.len(), 1, "one tip: {suggestions:?}");
    assert!(
        !suggestions[0].contains('\n')
            && !suggestions[0].contains('\r')
            && !suggestions[0].contains("[languages] enabled"),
        "compact tip must stay one physical line of valid TOML instructions:\n{}",
        suggestions[0]
    );
    assert!(
        suggestions[0].contains(r#"enabled = ["rust", "typescript"]"#),
        "mixed repos keep rust; got:\n{}",
        suggestions[0]
    );
    Ok(())
}

/// A mixed repository must get one snippet that keeps the languages
/// already enabled: a `["rust", "typescript"]` snippet would switch off
/// Python, and the next doctor run would then suggest `["rust",
/// "python"]`, undoing the first edit. The `rust` written in
/// `[languages].enabled` is kept too, though no Rust marker is found:
/// markers are shallow, and dropping an explicit entry would switch off
/// Rust in a repository that keeps it below `rust/` (#15304). Only the
/// built-in default is left out (#7648).
#[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
#[test]
fn doctor_enable_tip_keeps_already_enabled_languages() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-mixed-keeps-enabled");
    std::fs::create_dir_all(dir.join("src")).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(dir.join("src/index.ts"), "export const x = 1;\n")
        .map_err(|err| format!("write ts: {err}"))?;
    std::fs::write(dir.join("src/calc.py"), "def a():\n    return 1\n")
        .map_err(|err| format!("write py: {err}"))?;
    std::fs::write(
        dir.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"python\"]\n",
    )
    .map_err(|err| format!("write ripr.toml: {err}"))?;
    let suggestions = test_enablement_suggestions(&dir);
    let before = test_enable_before_first_command(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(suggestions.len(), 1, "one combined tip: {suggestions:?}");
    assert!(
        !suggestions[0].contains('\n')
            && suggestions[0].contains("[languages]")
            && !suggestions[0].contains("[languages] enabled"),
        "compact tip must stay one physical line of valid TOML instructions:\n{}",
        suggestions[0]
    );
    assert!(
        suggestions[0].contains(r#"enabled = ["rust", "python", "typescript"]"#),
        "the snippet must keep the explicitly enabled rust and python; got:\n{}",
        suggestions[0]
    );
    assert_eq!(
        before.as_deref(),
        Some(
            "- Before that: enable typescript in ripr.toml (see the Tip above); until then `ripr check` skips those files"
        )
    );
    Ok(())
}

/// JavaScript has no `[languages].enabled` entry of its own: the
/// TypeScript adapter analyzes it. A JavaScript-only root must get a
/// snippet that config loading accepts, and JavaScript with `typescript`
/// already enabled needs no tip at all.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_enable_tip_maps_javascript_to_the_typescript_entry() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-javascript-only");
    std::fs::create_dir_all(dir.join("src")).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(dir.join("src/index.js"), "export const x = 1;\n")
        .map_err(|err| format!("write js: {err}"))?;
    let suggestions = test_enablement_suggestions(&dir);
    let before = test_enable_before_first_command(&dir);
    assert_eq!(suggestions.len(), 1, "one tip: {suggestions:?}");
    assert!(
        suggestions[0].starts_with("- Tip: javascript files detected")
            && suggestions[0].contains(r#"enabled = ["typescript"]"#)
            && !suggestions[0].contains(r#""javascript""#)
            && !suggestions[0].contains(r#""rust""#),
        "the snippet must name the typescript entry without rust; got:\n{}",
        suggestions[0]
    );
    assert_eq!(
        before.as_deref(),
        Some(
            "- Before that: enable typescript in ripr.toml (see the Tip above); until then `ripr check` skips those files"
        )
    );
    // The printed snippet must load, and after it the tip goes away.
    std::fs::write(
        dir.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\"]\n",
    )
    .map_err(|err| format!("write ripr.toml: {err}"))?;
    let loaded =
        crate::config::load_for_root(&dir).map(|config| config.languages().enabled().to_vec());
    let after = test_enablement_suggestions(&dir);
    let after_before = test_enable_before_first_command(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        loaded,
        Ok(vec![LanguageId::TypeScript]),
        "the suggested snippet must load"
    );
    assert!(after.is_empty(), "typescript covers javascript: {after:?}");
    assert_eq!(after_before, None);
    Ok(())
}

/// Without a detected-but-disabled preview language there is no enable
/// step to name beside the first command.
#[test]
fn doctor_first_command_has_no_enable_step_for_rust_only() -> Result<(), String> {
    let dir = unique_command_test_dir("first-command-rust-only");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"test\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    let before = test_enable_before_first_command(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(before, None);
    Ok(())
}

/// When TypeScript is explicitly listed in ripr.toml `enabled`, no
/// suggestion should appear even if .ts files are present.
#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_no_suggestion_when_typescript_already_enabled() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-ts-already-enabled");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(dir.join("index.ts"), "export const x = 1;\n")
        .map_err(|err| format!("write ts: {err}"))?;
    // ripr.toml explicitly enables typescript.
    std::fs::write(
        dir.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )
    .map_err(|err| format!("write ripr.toml: {err}"))?;
    let suggestions = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        suggestions.is_empty(),
        "expected no suggestions when typescript already enabled; got: {suggestions:?}"
    );
    Ok(())
}

/// When no preview-language files are detected (only Rust), the suggestion
/// list must be empty regardless of config.
#[test]
fn doctor_no_suggestion_when_no_preview_language_detected() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-no-preview");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    // Only a Cargo.toml → Rust only, no preview language detected.
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"test\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    let suggestions = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        suggestions.is_empty(),
        "expected no suggestions for Rust-only dir; got: {suggestions:?}"
    );
    Ok(())
}

/// When the binary was built WITHOUT the `lang-typescript` feature (adapter
/// not compiled in), the suggestion must be suppressed even if .ts files are
/// present. The user cannot enable an adapter that isn't in the binary.
#[cfg(not(feature = "lang-typescript"))]
#[test]
fn doctor_no_suggestion_when_typescript_adapter_not_compiled() -> Result<(), String> {
    let dir = unique_command_test_dir("suggest-ts-not-compiled");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create dir: {err}"))?;
    std::fs::write(dir.join("index.ts"), "export const x = 1;\n")
        .map_err(|err| format!("write ts: {err}"))?;
    // No ripr.toml → defaults to enabled = ["rust"] only.
    let suggestions = test_enablement_suggestions(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        suggestions.is_empty(),
        "expected no suggestions when lang-typescript feature is not compiled; got: {suggestions:?}"
    );
    Ok(())
}

#[test]
fn format_bytes_pins_unit_boundaries_and_never_prints_1024_of_a_unit() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(1_023), "1023 B");
    assert_eq!(format_bytes(1_024), "1.00 KB");
    assert_eq!(format_bytes(1_536), "1.50 KB");
    assert_eq!(format_bytes(1_048_576), "1.00 MB");
    assert_eq!(format_bytes(1_073_741_824), "1.00 GB");
    assert_eq!(format_bytes(5_368_709_120), "5.00 GB");
    // One byte under a boundary rounds to 1024.00 of the smaller unit;
    // it must promote to the next unit instead.
    assert_eq!(format_bytes(1_048_575), "1.00 MB");
    assert_eq!(format_bytes(1_073_741_823), "1.00 GB");
    assert_eq!(format_bytes(1_048_000), "1023.44 KB");
    // The promotion threshold is where two-decimal rounding reaches
    // 1024.00: 1_048_570 B is 1023.994 KB, 1_048_571 B is 1023.995 KB.
    assert_eq!(format_bytes(1_048_570), "1023.99 KB");
    assert_eq!(format_bytes(1_048_571), "1.00 MB");
    // The same threshold one unit up: 1023.995 MB is 1_073_736_581.12 B.
    assert_eq!(format_bytes(1_073_736_581), "1023.99 MB");
    assert_eq!(format_bytes(1_073_736_582), "1.00 GB");
}

#[test]
fn doctor_duration_switches_to_seconds_at_one_second() {
    assert_eq!(doctor_duration(0), "0ms");
    assert_eq!(doctor_duration(999), "999ms");
    assert_eq!(doctor_duration(1_000), "1.0s");
    assert_eq!(doctor_duration(4_949), "4.9s");
    assert_eq!(doctor_duration(12_000), "12.0s");
}

#[test]
fn doctor_timing_suffix_is_empty_without_total_and_names_slowest_with_one() {
    let mut report = output::doctor::DoctorReport::new(".");
    assert_eq!(doctor_timing_suffix(&report), "");
    report.elapsed_ms = Some(4_900);
    assert_eq!(doctor_timing_suffix(&report), " in 4.9s");
    report.segments.push(output::doctor::DoctorSegmentTiming {
        name: "tool_cargo".to_string(),
        elapsed_ms: 3_100,
    });
    report.segments.push(output::doctor::DoctorSegmentTiming {
        name: "cache".to_string(),
        elapsed_ms: 40,
    });
    assert_eq!(
        doctor_timing_suffix(&report),
        " in 4.9s (slowest: tool_cargo 3.1s)"
    );
}

#[test]
fn split_state_and_fix_splits_on_first_separator_and_drops_empty_fix() {
    assert_eq!(
        split_state_and_fix("cargo missing; install rustup; then retry"),
        ("cargo missing", Some("install rustup; then retry"))
    );
    assert_eq!(split_state_and_fix("cargo 1.95"), ("cargo 1.95", None));
    assert_eq!(
        split_state_and_fix("cargo missing; "),
        ("cargo missing; ", None)
    );
}

#[test]
fn failure_block_prefers_explicit_fix_then_renderer_fix_for_tool_probes() {
    assert_eq!(
        failure_block("git missing; install git"),
        vec![
            "! git missing".to_string(),
            "  Fix: install git".to_string()
        ]
    );
    assert_eq!(
        failure_block("cargo --version failed with status 1"),
        vec![
            "! cargo --version failed with status 1".to_string(),
            "  Fix: the binary on PATH ran but `--version` failed; repair or replace it so the probe can succeed".to_string(),
        ]
    );
    assert_eq!(
        failure_block("rustc timed out after 5s"),
        vec![
            "! rustc timed out after 5s".to_string(),
            "  Fix: retry after reducing load, or repair the binary on PATH so `--version` answers in time".to_string(),
        ]
    );
    assert_eq!(
        failure_block("git could not be launched: denied"),
        vec![
            "! git could not be launched: denied".to_string(),
            "  Fix: repair permissions or replace the binary on PATH so doctor can spawn it"
                .to_string(),
        ]
    );
    assert_eq!(
        failure_block("git could not be waited on: gone"),
        vec![
            "! git could not be waited on: gone".to_string(),
            "  Fix: retry the probe; doctor could not confirm the process ended".to_string(),
        ]
    );
    // Unknown tools and unknown suffixes get no invented repair.
    assert_eq!(
        failure_block("node --version failed"),
        vec!["! node --version failed".to_string()]
    );
    assert_eq!(
        failure_block("cargo exploded"),
        vec!["! cargo exploded".to_string()]
    );
}

#[test]
fn failure_block_escapes_terminal_control_characters() {
    assert_eq!(
        failure_block("git bad\u{1b}[2J; fix\nme"),
        vec![
            "! git bad\\u{1b}[2J".to_string(),
            "  Fix: fix\\u{0a}me".to_string()
        ]
    );
}

#[test]
fn artifact_roots_display_wording_by_root_count() {
    let roots = |values: &[&str]| -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    };
    assert_eq!(artifact_roots_display(&roots(&[])), "the artifact roots");
    assert_eq!(
        artifact_roots_display(&roots(&["target/ripr"])),
        "target/ripr"
    );
    assert_eq!(
        artifact_roots_display(&roots(&["target/ripr", "build/ripr"])),
        "target/ripr and build/ripr"
    );
    assert_eq!(artifact_roots_display(&roots(&["a", "b", "c"])), "a, b, c");
}

#[test]
fn join_compact_is_none_for_no_parts_and_dot_joins_otherwise() {
    assert_eq!(join_compact("Tools", &[]), None);
    assert_eq!(
        join_compact("Tools", &["git 2.47".to_string(), "cargo 1.95".to_string()]),
        Some("\u{2713} Tools: git 2.47 \u{b7} cargo 1.95".to_string())
    );
}

#[test]
fn mcp_config_problem_classifies_each_refusal_with_its_repair() {
    assert_eq!(
        mcp_config_problem(
            r#"{"mcpServers":{"ripr":{"command":"ripr","args":["mcp","--stdio"]}}}"#
        ),
        Ok(())
    );
    assert_eq!(
        mcp_config_problem(
            r#"{"mcpServers":{"ripr":{"type":"stdio","command":"ripr","args":["mcp","--stdio"]}}}"#
        ),
        Ok(())
    );
    let problem = |text: &str| mcp_config_problem(text).err();
    let fix_file = "fix or remove the file, then run `ripr init --mcp`";
    let init = "run `ripr init --mcp`";
    let force = "run `ripr init --mcp --force` to replace the customized entry";
    for entry in [
        r#"{"mcpServers":{"ripr":{"type":"http","command":"ripr","args":["mcp","--stdio"]}}}"#,
        r#"{"mcpServers":{"ripr":{"url":"https://example.invalid","command":"ripr","args":["mcp","--stdio"]}}}"#,
    ] {
        assert_eq!(
            problem(entry),
            Some((
                "`ripr` server entry specifies a URL or a transport other than stdio".to_string(),
                force
            ))
        );
    }
    assert_eq!(
        problem("[]"),
        Some(("is not a JSON object".to_string(), fix_file))
    );
    assert_eq!(
        problem("{}"),
        Some(("has no `mcpServers` object".to_string(), init))
    );
    assert_eq!(
        problem(r#"{"mcpServers":[]}"#),
        Some((
            "has an `mcpServers` that is not an object".to_string(),
            fix_file
        ))
    );
    assert_eq!(
        problem(r#"{"mcpServers":{"other":{}}}"#),
        Some(("has no `ripr` server entry".to_string(), init))
    );
    assert_eq!(
        problem(r#"{"mcpServers":{"ripr":{"command":"ripr","args":["mcp"]}}}"#),
        Some((
            "`ripr` server entry runs `ripr mcp`, not `ripr mcp --stdio`".to_string(),
            force
        ))
    );
    assert_eq!(
        problem(r#"{"mcpServers":{"ripr":{"command":"node","args":["mcp","--stdio"]}}}"#),
        Some((
            "`ripr` server entry runs `node mcp --stdio`, not `ripr mcp --stdio`".to_string(),
            force
        ))
    );
    assert_eq!(
        problem(r#"{"mcpServers":{"ripr":{"args":[1,"--stdio"]}}}"#),
        Some((
            "`ripr` server entry runs `<no command> 1 --stdio`, not `ripr mcp --stdio`".to_string(),
            force
        ))
    );
    let invalid = problem("{not json")
        .map(|(message, repair)| (message.starts_with("is not valid JSON ("), repair));
    assert_eq!(invalid, Some((true, fix_file)));
}

#[test]
fn workspace_relative_value_rejects_absolute_and_parent_escaping_paths() {
    assert!(is_workspace_relative_value("target/tmp"));
    assert!(is_workspace_relative_value("tmp"));
    assert!(is_workspace_relative_value("a/./b"));
    assert!(!is_workspace_relative_value("../tmp"));
    assert!(!is_workspace_relative_value("a/../../tmp"));
    assert!(!is_workspace_relative_value("/var/tmp"));
}

/// #14114: end to end through evaluation and the human screen, a root
/// outside a Git work tree with a refused output location prints the
/// `output_location` failure and no `ripr pilot --root` command. The same
/// root with a usable output location keeps the pilot route as control.
/// The fixture is a broken `.git` gitfile, which Git refuses the same way
/// as a plain directory outside any checkout.
#[cfg(unix)]
#[test]
fn outside_git_root_with_refused_output_prints_no_pilot_command() -> Result<(), String> {
    let screen = |root: &Path| -> (output::doctor::DoctorReport, String) {
        let evaluation = output::doctor::evaluate_doctor_core_with_config(root, &[]);
        let config = evaluation.config.clone();
        let environment = empty_environment();
        let binary = quiet_binary();
        let text = render_doctor_human_screen(DoctorHumanScreen {
            root,
            profile: output::doctor::DoctorProfile::Analysis,
            report: &evaluation.report,
            config: &config,
            environment: &environment,
            binary: &binary,
            verbose: false,
            passed: false,
        })
        .join("\n");
        (evaluation.report, text)
    };
    let has_check = |report: &output::doctor::DoctorReport, name: &str| {
        report.checks.iter().any(|check| {
            check.name == name && check.status == output::doctor::DoctorCheckStatus::Fail
        })
    };

    let usable = unique_command_test_dir("outside-git-usable-output");
    let refused = unique_command_test_dir("outside-git-refused-output");
    for root in [&usable, &refused] {
        std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
        std::fs::write(root.join(".git"), "not a gitfile\n").map_err(|error| error.to_string())?;
    }
    std::os::unix::fs::symlink(refused.join("no-such-directory"), refused.join("target"))
        .map_err(|error| error.to_string())?;

    let (usable_report, usable_text) = screen(&usable);
    let (refused_report, refused_text) = screen(&refused);

    // Fixture premises: both roots are outside Git; only one is refused.
    assert!(has_check(&usable_report, "git_repository"), "{usable_text}");
    assert!(
        has_check(&refused_report, "git_repository"),
        "{refused_text}"
    );
    assert!(
        !has_check(&usable_report, output::doctor::OUTPUT_LOCATION_CHECK),
        "{usable_text}"
    );
    assert!(
        has_check(&refused_report, output::doctor::OUTPUT_LOCATION_CHECK),
        "{refused_text}"
    );

    assert!(usable_text.contains("ripr pilot --root"), "{usable_text}");
    assert!(
        refused_text.contains("not inside a Git work tree"),
        "{refused_text}"
    );
    assert!(
        refused_text.contains("! `ripr check` and `ripr pilot` refuse to run here"),
        "{refused_text}"
    );
    assert!(
        !refused_text.contains("ripr pilot --root"),
        "{refused_text}"
    );
    for root in [&usable, &refused] {
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// #14114: the verbose start-here block follows the same rule as the
/// compact screen. A present packet is the next artifact only while no
/// `!` check blocks every command; a refused output location gets the
/// recovery line, not packet-opening or refresh advice.
#[test]
fn verbose_packet_advice_yields_to_a_refused_output_location() -> Result<(), String> {
    let root = unique_command_test_dir("packet-refused-output");
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|error| error.to_string())?;
    std::fs::write(reports.join("start-here.md"), "# start here\n")
        .map_err(|error| error.to_string())?;

    let healthy = doctor_start_here_lines(&root, &passing_report(), None).join("\n");
    let mut refused_report = passing_report();
    refused_report.add_check(
        output::doctor::OUTPUT_LOCATION_CHECK,
        output::doctor::DoctorStatus::Fail,
        Some("`ripr check` and `ripr pilot` refuse to run here: refused".to_string()),
    );
    let refused = doctor_start_here_lines(&root, &refused_report, None).join("\n");

    assert!(healthy.contains("ripr first-pr --root"), "{healthy}");
    assert!(!refused.contains("ripr first-pr"), "{refused}");
    assert!(!refused.contains("open that packet"), "{refused}");
    assert!(
        refused.contains("- Safe next action: fix the `!` checks above"),
        "{refused}"
    );
    assert!(
        refused.contains("refresh it after the `!` checks pass"),
        "{refused}"
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

/// #14114: when `ripr check` refuses the output location, the screen
/// shows the `!` line with its fix and drops the cache lines that
/// described a run that cannot happen.
#[test]
fn refused_output_location_replaces_the_cache_lines_with_a_failure() {
    let environment = empty_environment();
    let healthy = render_screen(&passing_report(), &environment, false, true).join("\n");
    assert!(healthy.contains("✓ Cache:"), "{healthy}");
    assert!(!healthy.contains("refuse to run here"), "{healthy}");

    let mut report = passing_report();
    report.add_check(
        output::doctor::OUTPUT_LOCATION_CHECK,
        output::doctor::DoctorStatus::Fail,
        Some(
            "`ripr check` and `ripr pilot` refuse to run here: ./target cannot be resolved; replace it with a real directory"
                .to_string(),
        ),
    );
    let text = render_screen(&report, &environment, false, false).join("\n");
    assert!(
        text.contains(
            "! `ripr check` and `ripr pilot` refuse to run here: ./target cannot be resolved"
        ),
        "{text}"
    );
    assert!(
        text.contains("  Fix: replace it with a real directory"),
        "{text}"
    );
    assert!(!text.contains("✓ Cache:"), "{text}");
    assert!(!text.contains("Cache not writable"), "{text}");
    assert!(
        text.contains("- Cache check skipped: the default output location is refused"),
        "{text}"
    );
}

/// #16387: `--quiet` is accepted alongside `--json` and alone, matching `pilot`.
/// Acceptance means the flag parses and doctor runs; a findings decision
/// (exit 3) on the scratch root is a completed run, not a refusal (#17168
/// review: do not depend on the checkout's own health).
#[test]
fn doctor_quiet_flag_is_accepted_with_and_without_json() -> Result<(), String> {
    let dir = unique_command_test_dir("doctor-quiet-flag");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let root_arg = dir.to_string_lossy().into_owned();
    let accepted = |result: Result<(), CommandError>| match result {
        Ok(()) => Ok(()),
        Err(error) if error.message() == "doctor found issues" => Ok(()),
        Err(error) => Err(error.message().to_string()),
    };
    let human = accepted(doctor(&args(&["--quiet", "--root", &root_arg])));
    let json = accepted(doctor(&args(&["--json", "--quiet", "--root", &root_arg])));
    let _ = std::fs::remove_dir_all(&dir);
    human?;
    json
}

/// #16387: when language detection hits its entry budget, both the human
/// screen and the JSON report disclose "language detection partial" as an
/// advisory without failing the report.
#[test]
fn doctor_partial_language_detection_discloses_in_human_and_json() -> Result<(), String> {
    let complete = LanguageDetectionOutcome {
        languages: vec![LanguageId::Rust],
        partial: false,
        entries_visited: 12,
        entry_budget: 25_000,
    };
    assert!(language_detection_partial_advisory(&complete).is_none());

    let partial = LanguageDetectionOutcome {
        languages: vec![LanguageId::Rust],
        partial: true,
        entries_visited: 25_000,
        entry_budget: 25_000,
    };
    let advisory = language_detection_partial_advisory(&partial)
        .ok_or("partial outcome must emit an advisory")?;
    assert!(
        advisory.contains("language detection partial"),
        "advisory must name partial disclosure: {advisory}"
    );

    let mut report = passing_report();
    report.add_advisory_check(LANGUAGE_DETECTION_PARTIAL_CHECK, advisory);
    assert_eq!(report.status, output::doctor::DoctorStatus::Pass);

    let human = render_screen(&report, &empty_environment(), false, true).join("\n");
    assert!(
        human.contains("~ language detection partial:"),
        "human screen must render partial disclosure advisory: {human}"
    );

    let json = report.render_json_stable()?;
    assert!(
        json.contains("language detection partial"),
        "JSON report must carry partial disclosure advisory: {json}"
    );
    Ok(())
}

/// #17168 review: a capped unanalyzed-source walk makes its counts lower
/// bounds. Both human screens must say so, distinctly from the
/// language-marker advisory, and a complete walk adds no such line.
#[test]
fn human_screens_disclose_a_partial_unanalyzed_source_scan() -> Result<(), String> {
    let mut environment = empty_environment();
    environment.unanalyzed_partial = true;
    let advisories = bounded_scan_advisories(&environment);
    let (name, advisory) = advisories
        .iter()
        .find(|(name, _)| *name == UNANALYZED_SCAN_PARTIAL_CHECK)
        .ok_or("a partial unanalyzed scan must emit its advisory")?;
    let mut report = passing_report();
    report.add_advisory_check(name, advisory.clone());
    for verbose in [false, true] {
        let human = render_screen(&report, &environment, verbose, true).join("\n");
        assert!(
            human.contains("~ unanalyzed-source scan partial:"),
            "verbose={verbose}: the counts must be marked as lower bounds: {human}"
        );
        assert!(
            !human.contains("language detection partial"),
            "verbose={verbose}: the two partial scans stay distinct: {human}"
        );
    }

    let complete = empty_environment();
    assert!(bounded_scan_advisories(&complete).is_empty());
    let human = render_screen(&passing_report(), &complete, false, true).join("\n");
    assert!(!human.contains("unanalyzed-source scan partial"), "{human}");
    Ok(())
}

/// #16387: a cancelled token interrupts `doctor` promptly with `Interrupted`
/// (exit code 130) instead of running through the rest of the workspace walk.
#[test]
fn doctor_aborts_promptly_when_cancellation_token_is_cancelled() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};

    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let result = with_token(&token, || doctor(&args(&["--quiet", "--root", "."])));
    match result {
        Err(CommandError::Interrupted(message)) => {
            assert!(
                message.contains("doctor interrupted"),
                "unexpected message: {message}"
            );
            Ok(())
        }
        other => Err(format!("expected CommandError::Interrupted, got {other:?}")),
    }
}

/// #16387: `doctor` progress suppression follows the shared `pilot` policy:
/// `--quiet` silences progress, and non-quiet human runs wire the stderr sink.
#[test]
fn doctor_progress_sink_honors_quiet_flag() {
    assert!(
        doctor_progress_sink(true, false).is_none(),
        "--quiet must suppress human progress sink"
    );
    assert!(
        doctor_progress_sink(true, true).is_none(),
        "--quiet must suppress json progress sink"
    );
}

/// A manifest with something to install: a package that declares no
/// dependency has nothing to install and reads as passing (#20301).
const DECLARED_DEV_DEPENDENCY: &str = r#"{"devDependencies":{"vitest":"^2.0.0"}}"#;

/// A TypeScript package root without installed dependencies cannot run the
/// printed `npx --no-install <runner>` verify command, so doctor names the
/// missing node_modules with the lockfile's install command, on the compact
/// screen, without failing the run. Installed dependencies read as found.
#[test]
fn node_modules_probe_names_missing_dependencies_with_the_install_command() -> Result<(), String> {
    for (lockfile, install) in [
        (None, "npm install"),
        (Some("pnpm-lock.yaml"), "pnpm install"),
        (Some("yarn.lock"), "yarn install"),
        (Some("bun.lock"), "bun install"),
    ] {
        let root = unique_command_test_dir("probe-node-modules");
        // Its own repository top, so a node_modules in the checkout that
        // holds the test directory is never inherited.
        std::fs::create_dir_all(root.join(".git")).map_err(|err| format!("create root: {err}"))?;
        std::fs::write(root.join("package.json"), DECLARED_DEV_DEPENDENCY)
            .map_err(|err| format!("write pkg: {err}"))?;
        if let Some(lockfile) = lockfile {
            std::fs::write(root.join(lockfile), "").map_err(|err| format!("write lock: {err}"))?;
        }
        let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
        add_language_runtime_probes(
            &root,
            &[LanguageId::TypeScript],
            &[LanguageId::Rust, LanguageId::TypeScript],
            &mut report,
            false,
            |_| (output::doctor::DoctorStatus::Pass, "v22.0.0".to_string()),
        );
        let probe = report
            .runtime_probes
            .iter()
            .find(|p| p.tool == "node_modules")
            .ok_or_else(|| "missing node_modules probe".to_string())?;
        assert_eq!(probe.status, output::doctor::DoctorStatus::Fail);
        assert!(!probe.required);
        assert!(
            probe
                .evidence
                .contains(&format!("install dependencies with `{install}`")),
            "{lockfile:?}: {}",
            probe.evidence
        );
        let compact = render_screen(&report, &empty_environment(), false, true).join("\n");
        assert!(
            compact.contains("node_modules not found at the package root"),
            "the missing dependencies stay on the compact screen:\n{compact}"
        );

        std::fs::create_dir_all(root.join("node_modules"))
            .map_err(|err| format!("create node_modules: {err}"))?;
        let mut report = output::doctor::DoctorReport::new(&root.display().to_string());
        add_language_runtime_probes(
            &root,
            &[LanguageId::TypeScript],
            &[LanguageId::TypeScript],
            &mut report,
            false,
            |_| (output::doctor::DoctorStatus::Pass, "v22.0.0".to_string()),
        );
        let probe = report
            .runtime_probes
            .iter()
            .find(|p| p.tool == "node_modules")
            .ok_or_else(|| "missing node_modules probe".to_string())?;
        assert_eq!(probe.status, output::doctor::DoctorStatus::Pass);
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    }
    Ok(())
}

/// Yarn Plug'n'Play and dependencies hoisted to a parent workspace inside the
/// repository count as installed; a node_modules above the repository top
/// does not.
#[test]
fn node_modules_probe_accepts_pnp_and_hoisted_workspace_dependencies() -> Result<(), String> {
    let outer = unique_command_test_dir("probe-node-modules-hoisted");
    let repo = outer.join("repo");
    let member = repo.join("packages/app");
    std::fs::create_dir_all(&member).map_err(|err| format!("create member: {err}"))?;
    std::fs::create_dir_all(repo.join(".git")).map_err(|err| format!("create .git: {err}"))?;
    std::fs::write(member.join("package.json"), DECLARED_DEV_DEPENDENCY)
        .map_err(|err| format!("write: {err}"))?;
    // Above the repository top: never counts.
    std::fs::create_dir_all(outer.join("node_modules"))
        .map_err(|err| format!("create outer node_modules: {err}"))?;
    let (status, evidence) = node_modules_runtime_probe(&member);
    assert_eq!(status, output::doctor::DoctorStatus::Fail, "{evidence}");

    std::fs::create_dir_all(repo.join("node_modules"))
        .map_err(|err| format!("create hoisted node_modules: {err}"))?;
    let (status, evidence) = node_modules_runtime_probe(&member);
    assert_eq!(status, output::doctor::DoctorStatus::Pass, "{evidence}");
    assert!(evidence.contains("parent directory"), "{evidence}");
    // The repository top itself has no parent to inherit from.
    std::fs::remove_dir_all(repo.join("node_modules"))
        .map_err(|err| format!("remove hoisted node_modules: {err}"))?;
    std::fs::write(repo.join("package.json"), DECLARED_DEV_DEPENDENCY)
        .map_err(|err| format!("write: {err}"))?;
    let (status, _) = node_modules_runtime_probe(&repo);
    assert_eq!(status, output::doctor::DoctorStatus::Fail);

    std::fs::write(member.join(".pnp.cjs"), "").map_err(|err| format!("write pnp: {err}"))?;
    let (status, evidence) = node_modules_runtime_probe(&member);
    assert_eq!(status, output::doctor::DoctorStatus::Pass, "{evidence}");
    assert!(evidence.contains("Plug'n'Play"), "{evidence}");

    std::fs::remove_dir_all(&outer).map_err(|err| format!("remove: {err}"))?;
    Ok(())
}

/// The writability probe creates a file, so a linked cache folder is reported
/// before it: the producers refuse that link too.
#[cfg(unix)]
#[test]
fn a_cache_folder_linked_out_of_the_repository_is_reported_unprobed() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!("ripr-doctor-cache-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("repo");
    let outside = base.join("outside");
    let cache = root.join("target/ripr/cache");
    std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let clean = default_cache_link_reason(&root, false);
    let (layer, _) = analysis::seam_cache::production_entry_dirs(&cache).remove(0);
    let parent = layer.parent().ok_or("the layer needs a parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside, &layer).map_err(|e| e.to_string())?;
    let linked = default_cache_link_reason(&root, false);
    let relocated = default_cache_link_reason(&root, true);
    // One level down: a sharded store writes in every per-key folder.
    let (sharded, _) = analysis::seam_cache::production_entry_dirs(&cache)
        .into_iter()
        .find(|(dir, makes_subdirs)| *makes_subdirs && !dir.starts_with(&layer))
        .ok_or("a sharded store is expected")?;
    std::fs::remove_file(&layer).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(sharded.join("real-key")).map_err(|e| e.to_string())?;
    let real_key = default_cache_link_reason(&root, false);
    std::os::unix::fs::symlink(&outside, sharded.join("key")).map_err(|e| e.to_string())?;
    let linked_key = default_cache_link_reason(&root, false);
    std::fs::remove_dir_all(&base).map_err(|e| e.to_string())?;
    assert_eq!(clean, None);
    assert!(
        linked
            .as_deref()
            .is_some_and(|reason| reason.contains("outside")),
        "{linked:?}"
    );
    assert_eq!(relocated, None);
    assert_eq!(real_key, None);
    assert!(
        linked_key
            .as_deref()
            .is_some_and(|reason| reason.contains("outside")),
        "{linked_key:?}"
    );
    Ok(())
}
