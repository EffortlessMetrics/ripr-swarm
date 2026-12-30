//! Replay the advisory producers: Cargo outcomes are advisory, capture errors are not.
//! Linux fixtures exercise Bash semantics; they do not qualify native macOS execution.
#[path = "../test_support.rs"]
mod test_support;

/// The consumer job's guard, on every platform: the shell replay below runs on
/// Linux only, and this guard is what decides whether a failed build leg
/// manufactures a second failure.
mod guard {
    use super::test_support;

    const WORKFLOW: &str = ".github/workflows/macos-advisory.yml";

    fn consumer_guard() -> Result<String, String> {
        let source = std::fs::read_to_string(test_support::workspace_root()?.join(WORKFLOW))
            .map_err(|e| e.to_string())?;
        let index = source
            .find("\n  macos-advisory-lib-tests:\n")
            .ok_or_else(|| format!("missing job macos-advisory-lib-tests in {WORKFLOW}"))?;
        source[index..]
            .lines()
            .find(|line| line.trim_start().starts_with("if:"))
            .map(str::to_string)
            .ok_or_else(|| "the consumer job has no `if:` guard".to_string())
    }

    /// A build leg that fails hands over no executable: its upload step is
    /// skipped with it. Starting the consumer job anyway fails it on the
    /// missing artifact, so one build timeout reads as two red jobs and the
    /// second says nothing about the product (run 52065603306). The guard has
    /// to require success, which leaves the consumer skipped instead.
    #[test]
    fn the_library_test_job_does_not_start_after_a_failed_build_leg() -> Result<(), String> {
        let guard = consumer_guard()?;
        assert!(
            guard.contains("success()"),
            "the consumer job must run only when its build legs succeeded: {guard}"
        );
        assert!(
            !guard.contains("!cancelled()"),
            "`!cancelled()` starts the consumer after a failed build leg: {guard}"
        );
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod shell {
    use super::test_support;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::process::{Command, Output};

    // (step name, evidence stem, expected Cargo invocation). The library test
    // step runs the prebuilt executable and starts no Cargo invocation.
    const PRODUCERS: [(&str, &str, &str); 3] = [
        (
            "Clippy (advisory outcome)",
            "clippy",
            "clippy -p ripr -p xtask --all-targets -- -D warnings",
        ),
        (
            "Build the library test executable (advisory outcome)",
            "lib-build",
            "test -p ripr --lib --no-run",
        ),
        ("Library tests (advisory outcome)", "lib-tests", ""),
    ];
    const CARGO: &str = r#"#!/bin/bash
printf '%s\n' "$*" >> "$RUNNER_TEMP/cargo-calls"
printf '%s\n' 'fixture diagnostic' 'running 1 test' 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'
exit "$CARGO_FIXTURE_STATUS"
"#;
    // Stands in for the prebuilt library test executable.
    const LIB_BINARY: &str = r#"#!/bin/bash
printf '%s\n' 'fixture diagnostic' 'running 1 test' 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'
exit "$CARGO_FIXTURE_STATUS"
"#;
    // Leave a nonempty, apparently complete log before failing. Existence-only
    // summary checks cannot detect this instrument failure.
    const TEE: &str = r#"#!/bin/bash
/usr/bin/tee "$@" || exit "$?"
exit "$TEE_FIXTURE_STATUS"
"#;

    fn step(name: &str) -> Result<String, String> {
        let source = fs::read_to_string(
            test_support::workspace_root()?.join(".github/workflows/macos-advisory.yml"),
        )
        .map_err(|e| e.to_string())?;
        let marker = format!("      - name: {name}\n");
        let mut sections = source.split(&marker);
        sections.next();
        let section = sections
            .next()
            .ok_or_else(|| format!("missing step {name}"))?;
        assert!(sections.next().is_none(), "duplicate step {name}");
        let end = section.find("\n      - ").unwrap_or(section.len());
        let blocks = repo_policy::extract_workflow_run_blocks(&section[..end]);
        match blocks.as_slice() {
            [block] => Ok(block.text.clone()),
            _ => Err(format!("expected one run block for {name}")),
        }
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Result<Self, String> {
            let fixture = Self(test_support::scratch("macos-capture")?);
            fs::create_dir_all(fixture.0.join("bin")).map_err(|e| e.to_string())?;
            fs::create_dir_all(fixture.0.join("macos-advisory")).map_err(|e| e.to_string())?;
            fs::create_dir_all(fixture.0.join("macos-lib-binary")).map_err(|e| e.to_string())?;
            fs::create_dir_all(fixture.0.join("workspace/crates/ripr"))
                .map_err(|e| e.to_string())?;
            for (name, source) in [("cargo", CARGO), ("tee", TEE)] {
                let path = fixture.0.join("bin").join(name);
                fs::write(&path, source).map_err(|e| e.to_string())?;
                fs::set_permissions(path, fs::Permissions::from_mode(0o755))
                    .map_err(|e| e.to_string())?;
            }
            let binary = fixture.0.join("macos-lib-binary/ripr-lib-tests");
            fs::write(&binary, LIB_BINARY).map_err(|e| e.to_string())?;
            fs::set_permissions(binary, fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
            Ok(fixture)
        }

        fn evidence(&self, stem: &str, suffix: &str) -> PathBuf {
            self.0
                .join("macos-advisory")
                .join(format!("{stem}.{suffix}"))
        }

        fn run(&self, name: &str, cargo: i32, tee: i32) -> Result<Output, String> {
            self.run_for(name, cargo, tee, "clippy")
        }

        fn run_for(&self, name: &str, cargo: i32, tee: i32, check: &str) -> Result<Output, String> {
            let script = self.0.join("step.sh");
            fs::write(&script, step(name)?).map_err(|e| e.to_string())?;
            let mut paths = vec![self.0.join("bin")];
            paths.extend(std::env::split_paths(
                &std::env::var_os("PATH").ok_or("missing PATH")?,
            ));
            Command::new("timeout")
                .args([
                    "5s",
                    "bash",
                    "--noprofile",
                    "--norc",
                    "-e",
                    "-o",
                    "pipefail",
                ])
                .arg(script)
                .current_dir(&self.0)
                .env(
                    "PATH",
                    std::env::join_paths(paths).map_err(|e| e.to_string())?,
                )
                .env("RUNNER_TEMP", &self.0)
                .env("GITHUB_WORKSPACE", self.0.join("workspace"))
                .env("GITHUB_STEP_SUMMARY", self.0.join("summary.md"))
                .env("GITHUB_ENV", self.0.join("github-env"))
                .env("CHECK", check)
                .env("CARGO_FIXTURE_STATUS", cargo.to_string())
                .env("TEE_FIXTURE_STATUS", tee.to_string())
                .env_remove("BASH_ENV")
                .output()
                .map_err(|e| e.to_string())
        }

        fn check_producer(
            &self,
            stem: &str,
            argv: &str,
            status: Option<i32>,
        ) -> Result<(), String> {
            let calls = fs::read_to_string(self.0.join("cargo-calls")).unwrap_or_default();
            let expected = if argv.is_empty() {
                String::new()
            } else {
                format!("{argv}\n")
            };
            assert_eq!(calls, expected, "exactly the intended Cargo invocations");
            let log = fs::read_to_string(self.evidence(stem, "log")).map_err(|e| e.to_string())?;
            assert!(log.contains("fixture diagnostic"));
            assert!(log.contains("test result: ok. 1 passed;"));
            if let Some(status) = status {
                assert_eq!(
                    fs::read_to_string(self.evidence(stem, "status")).map_err(|e| e.to_string())?,
                    format!("{status}\n")
                );
            }
            Ok(())
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!("retaining fixture {}: {error}", self.0.display());
            }
        }
    }

    fn advisory(index: usize) -> Result<(), String> {
        let (name, stem, argv) = PRODUCERS[index];
        for cargo in [0, 41] {
            let fixture = Fixture::new()?;
            let output = fixture.run(name, cargo, 0)?;
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            fixture.check_producer(stem, argv, Some(cargo))?;
        }
        Ok(())
    }
    fn failed_tee(index: usize) -> Result<(), String> {
        let (name, stem, argv) = PRODUCERS[index];
        for cargo in [0, 41] {
            let fixture = Fixture::new()?;
            let output = fixture.run(name, cargo, 73)?;
            fixture.check_producer(stem, argv, Some(cargo))?;
            assert_eq!(
                output.status.code(),
                Some(1),
                "tee failure must fail the step: {output:?}"
            );
            assert!(String::from_utf8_lossy(&output.stderr).contains("evidence capture failed"));
        }
        Ok(())
    }
    fn failed_status(index: usize, full: bool) -> Result<(), String> {
        let (name, stem, argv) = PRODUCERS[index];
        let fixture = Fixture::new()?;
        let status = fixture.evidence(stem, "status");
        if full {
            symlink("/dev/full", status)
        } else {
            fs::create_dir(status)
        }
        .map_err(|e| e.to_string())?;
        let output = fixture.run(name, 0, 0)?;
        fixture.check_producer(stem, argv, None)?;
        assert_eq!(
            output.status.code(),
            Some(1),
            "status write failure must fail the step: {output:?}"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("evidence status write failed"));
        Ok(())
    }

    const SELECT: &str = "Select this part's library test areas";

    /// The areas a library build part selects from a source tree whose gated
    /// test modules carry `areas`. Each file also holds a NUL byte, as some
    /// real ones do, which makes `grep` read it as binary.
    fn selected(check: &str, areas: &[&str]) -> Result<Vec<String>, String> {
        let fixture = Fixture::new()?;
        let src = fixture.0.join("workspace/crates/ripr/src");
        fs::create_dir_all(&src).map_err(|e| e.to_string())?;
        for (index, area) in areas.iter().enumerate() {
            let gate = format!("#![cfg(not(ripr_lib_test_skip = \"{area}\"))]\n// \0\n");
            fs::write(src.join(format!("area_{index}.rs")), gate).map_err(|e| e.to_string())?;
        }
        let output = fixture.run_for(SELECT, 0, 0, check)?;
        if output.status.code() != Some(0) {
            return Err(format!("{check}: {output:?}"));
        }
        let env = fs::read_to_string(fixture.0.join("github-env")).map_err(|e| e.to_string())?;
        let value = env
            .strip_prefix("RIPR_LIB_TEST_AREAS=")
            .ok_or_else(|| format!("unexpected environment file: {env}"))?;
        Ok(value.trim().split(',').map(str::to_string).collect())
    }

    /// Every gated area belongs to exactly one part, by the same nesting rule
    /// `crates/ripr/build.rs` applies: an area the workflow does not name,
    /// including one that only shares a prefix with a named one, is in part 3.
    #[test]
    fn library_build_parts_cover_every_gated_area_once() -> Result<(), String> {
        let areas = [
            "output",
            "app",
            "application",
            "cli",
            "lsp",
            "analysis::language",
            "analysis::language::python",
            "analysis::language_outcome",
            "analysis::diff",
            "a_new_area",
        ];
        let mut parts = Vec::new();
        for check in ["lib-build-1", "lib-build-2", "lib-build-3"] {
            parts.push(selected(check, &areas)?);
        }
        for area in areas {
            let owners = parts
                .iter()
                .filter(|part| {
                    part.iter().any(|value| {
                        area == value
                            || area
                                .strip_prefix(value.as_str())
                                .is_some_and(|rest| rest.starts_with("::"))
                    })
                })
                .count();
            assert_eq!(owners, 1, "{area} in {parts:?}");
        }
        Ok(())
    }

    /// An empty selection would compile every area at once, which is the
    /// build that does not fit, so the step refuses instead.
    #[test]
    fn library_build_part_without_areas_refuses() -> Result<(), String> {
        for (check, areas) in [("lib-build-3", ["output"]), ("lib-build-4", ["domain"])] {
            match selected(check, &areas) {
                Err(error) if error.contains("no library test areas for") => {}
                other => return Err(format!("{check} was not refused: {other:?}")),
            }
        }
        Ok(())
    }

    #[test]
    fn clippy_outcomes_stay_advisory() -> Result<(), String> {
        advisory(0)
    }
    #[test]
    fn library_build_outcomes_stay_advisory() -> Result<(), String> {
        advisory(1)
    }
    #[test]
    fn library_outcomes_stay_advisory() -> Result<(), String> {
        advisory(2)
    }
    #[test]
    fn clippy_tee_failure_refuses_nonempty_log() -> Result<(), String> {
        failed_tee(0)
    }
    #[test]
    fn library_build_tee_failure_refuses_nonempty_log() -> Result<(), String> {
        failed_tee(1)
    }
    #[test]
    fn library_tee_failure_refuses_nonempty_log() -> Result<(), String> {
        failed_tee(2)
    }
    #[test]
    fn clippy_status_open_failure_refuses() -> Result<(), String> {
        failed_status(0, false)
    }
    #[test]
    fn library_build_status_open_failure_refuses() -> Result<(), String> {
        failed_status(1, false)
    }
    #[test]
    fn library_status_open_failure_refuses() -> Result<(), String> {
        failed_status(2, false)
    }
    #[test]
    fn clippy_status_write_failure_refuses() -> Result<(), String> {
        failed_status(0, true)
    }
    #[test]
    fn library_build_status_write_failure_refuses() -> Result<(), String> {
        failed_status(1, true)
    }
    #[test]
    fn library_status_write_failure_refuses() -> Result<(), String> {
        failed_status(2, true)
    }

    #[test]
    fn captured_advisory_failures_reach_summary() -> Result<(), String> {
        let fixture = Fixture::new()?;
        for (name, _, _) in PRODUCERS {
            let output = fixture.run(name, 41, 0)?;
            assert_eq!(output.status.code(), Some(0), "{output:?}");
        }
        for name in [
            "Summarize and enforce clippy evidence",
            "Summarize and enforce library test evidence",
        ] {
            let output = fixture.run(name, 0, 0)?;
            assert_eq!(output.status.code(), Some(0), "{output:?}");
        }
        let summary =
            fs::read_to_string(fixture.0.join("summary.md")).map_err(|e| e.to_string())?;
        assert!(summary.contains("| clippy -p ripr -p xtask --all-targets | 41 | advisory |"));
        assert!(
            summary.contains("| ripr library test executable | 41 | test result: ok. 1 passed;")
        );
        Ok(())
    }
}
