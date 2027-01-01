//! Execute the production Actions shell against real Git DAGs, not a copied classifier.
//! The Ubuntu subprocess fixtures require Bash, Git, and GNU timeout on Linux.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

const WORKFLOW: &str = include_str!("../../../.github/workflows/ci.yml");
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

/// Limit on a step that can only exceed it by hanging. It is not a speed
/// limit: healthy steps finish in milliseconds and return at once (#11602).
const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(60);

fn job(name: &str) -> TestResult<&str> {
    let marker = format!("\n  {name}:\n");
    let (_, tail) = WORKFLOW
        .split_once(&marker)
        .ok_or("production job exists")?;
    let end = tail
        .match_indices('\n')
        .find_map(|(offset, _)| {
            let next = &tail[offset + 1..];
            (next.starts_with("  ") && !next.starts_with("   ") && !next.starts_with("  #"))
                .then_some(offset)
        })
        .unwrap_or(tail.len());
    Ok(&tail[..end])
}

fn shell(name: &str) -> TestResult<String> {
    let source = job(name)?;
    assert_eq!(source.matches("        run: |\n").count(), 1);
    let (_, body) = source.split_once("        run: |\n").ok_or("shell block")?;
    let script = body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !script.trim().is_empty(),
        "production script must be nonempty"
    );
    Ok(script)
}

struct Fixture {
    root: PathBuf,
    retained: bool,
}

impl Fixture {
    fn new() -> TestResult<Self> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-rust-routing-{}-{nonce}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(std::env::temp_dir())?;
        fs::create_dir(&root)?;
        let fixture = Self {
            root,
            retained: false,
        };
        fixture.git(&["init", "--object-format=sha1", "-b", "main"])?;
        fixture.git(&["config", "user.name", "Routing Fixture"])?;
        fixture.git(&["config", "user.email", "fixture@example.invalid"])?;
        fixture.git(&["config", "commit.gpgsign", "false"])?;
        fixture.write("seed.txt", "seed\n")?;
        fixture.commit()?;
        Ok(fixture)
    }

    fn command(&self, executable: &str) -> TestResult<Command> {
        let hang_guard = format!("{}s", HANG_GUARD.as_secs());
        self.command_with_timeout_options(executable, &hang_guard, &[])
    }

    fn command_with_timeout_options(
        &self,
        executable: &str,
        deadline: &str,
        options: &[&str],
    ) -> TestResult<Command> {
        // GNU timeout owns the whole subprocess group, including Bash's Git
        // children. Killing only the direct shell can leave a fixture in use.
        let mut command = self.owned_command(gnu_timeout()?)?;
        command
            .args(options)
            .args(["--kill-after=1s", deadline, executable]);
        Ok(command)
    }

    fn owned_command(&self, executable: impl AsRef<std::ffi::OsStr>) -> TestResult<Command> {
        let mut command = Command::new(executable);
        command
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").ok_or("PATH is available")?)
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C");
        Ok(command)
    }

    fn output(&self, command: &mut Command) -> TestResult<Output> {
        Ok(command.output()?)
    }

    fn git(&self, args: &[&str]) -> TestResult<String> {
        let output = self.output(self.command("git")?.args(args))?;
        assert!(output.status.success(), "git {args:?}: {output:?}");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }

    fn write(&self, path: &str, text: &str) -> TestResult {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().ok_or("fixture parent")?)?;
        fs::write(path, text)?;
        Ok(())
    }

    fn commit(&self) -> TestResult<String> {
        self.git(&["add", "--all"])?;
        self.git(&["commit", "-m", "fixture", "--allow-empty"])?;
        self.git(&["rev-parse", "HEAD"])
    }

    fn run(
        &self,
        script: &str,
        env: &[(&str, &str)],
        wrapper: Option<&Path>,
    ) -> TestResult<Output> {
        let output_file = self.root.join(".git/actions-output");
        let summary_file = self.root.join(".git/actions-summary");
        fs::write(&output_file, "")?;
        fs::write(&summary_file, "")?;
        let mut command = self.command("bash")?;
        command
            .args([
                "--noprofile",
                "--norc",
                "-e",
                "-o",
                "pipefail",
                "-c",
                script,
            ])
            .env("GITHUB_OUTPUT", output_file)
            .env("GITHUB_STEP_SUMMARY", summary_file)
            .envs(env.iter().copied());
        if let Some(wrapper) = wrapper {
            let mut paths = vec![wrapper.to_path_buf()];
            paths.extend(std::env::split_paths(
                &std::env::var_os("PATH").ok_or("PATH")?,
            ));
            command.env("PATH", std::env::join_paths(paths)?);
        }
        self.output(&mut command)
    }

    fn detect(
        &self,
        script: &str,
        event: &str,
        base: &str,
        head: &str,
        wrapper: Option<&Path>,
    ) -> TestResult<bool> {
        let output = self.run(
            script,
            &[
                ("EVENT_NAME", event),
                ("BASE_SHA", base),
                ("HEAD_SHA", head),
            ],
            wrapper,
        )?;
        assert!(
            output.status.success(),
            "detector must emit conservative output: {output:?}"
        );
        let outputs = fs::read_to_string(self.root.join(".git/actions-output"))?;
        let values = outputs
            .lines()
            .filter_map(|line| line.strip_prefix("rust="))
            .collect::<Vec<_>>();
        assert_eq!(values.len(), 1, "exactly one routing decision: {outputs}");
        assert!(
            matches!(values[0], "true" | "false"),
            "boolean routing output"
        );
        let summary = fs::read_to_string(self.root.join(".git/actions-summary"))?;
        assert!(summary.contains(&format!("- rust: `{}`", values[0])));
        assert!(
            summary.contains("- reason: `"),
            "visible routing reason: {summary}"
        );
        Ok(values[0] == "true")
    }

    fn wrapper(&self, intervention: &str) -> TestResult<PathBuf> {
        let real_git = self.output(self.command("bash")?.args(["-c", "command -v git"]))?;
        assert!(real_git.status.success());
        let real_git = String::from_utf8(real_git.stdout)?;
        assert!(Path::new(real_git.trim()).is_absolute());
        let dir = self.root.join(".git/wrapper");
        fs::create_dir_all(&dir)?;
        let path = dir.join("git");
        let quoted_git = real_git.trim().replace('\'', "'\\''");
        fs::write(
            &path,
            format!("#!/bin/bash\n{intervention}\nexec '{quoted_git}' \"$@\"\n"),
        )?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        Ok(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if !self.retained {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn verify_guarded_rust_only_steps(source: &str) -> TestResult {
    let steps = source.split("\n      - ").collect::<Vec<_>>();
    for (header, command) in [
        (
            "uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8 # v1",
            None,
        ),
        (
            "uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2",
            None,
        ),
        (
            "name: Prepare locked owner-return fixture dependencies",
            Some(
                "cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml",
            ),
        ),
        ("name: Install nextest", None),
        (
            "name: Test --no-default-features --features lang-rust",
            Some(
                "cargo nextest run -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --profile ci",
            ),
        ),
        (
            "name: Doctest --no-default-features --features lang-rust",
            Some(
                "cargo test -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --doc",
            ),
        ),
    ] {
        let matching = steps
            .iter()
            .filter(|step| step.lines().next() == Some(header))
            .collect::<Vec<_>>();
        let [step] = matching.as_slice() else {
            return Err(format!("expected one guarded Rust step: {header}").into());
        };
        let guards = step
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("if:"))
            .collect::<Vec<_>>();
        // nextest runs no doctests, so the doctest step also reports after a
        // test failure; `!cancelled()` widens nothing about the surface guard.
        let guard = if header.starts_with("name: Doctest ") {
            "if: ${{ !cancelled() && steps.surface.outputs.rust == 'true' }}"
        } else {
            "if: steps.surface.outputs.rust == 'true'"
        };
        if guards != [guard] {
            return Err(format!("Rust surface guard must belong to step: {header}").into());
        }
        if let Some(command) = command {
            let runs = step
                .lines()
                .map(str::trim)
                .filter(|line| line.starts_with("run:"))
                .collect::<Vec<_>>();
            if runs != [format!("run: {command}")] {
                return Err(format!("exact command must belong to guarded step: {header}").into());
            }
        }
    }
    Ok(())
}

#[test]
fn rust_step_contract_refuses_missing_guards_and_misplaced_commands() -> TestResult {
    let source = job("rust-only-features")?;
    verify_guarded_rust_only_steps(source)?;
    for header in [
        "uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8 # v1",
        "uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2",
        "name: Prepare locked owner-return fixture dependencies",
        "name: Install nextest",
        "name: Test --no-default-features --features lang-rust",
    ] {
        let prefix =
            format!("\n      - {header}\n        if: steps.surface.outputs.rust == 'true'\n");
        assert!(
            source.contains(&prefix),
            "production guarded step setup: {header}"
        );
        let missing = source.replacen(&prefix, &format!("\n      - {header}\n"), 1);
        assert!(
            verify_guarded_rust_only_steps(&missing).is_err(),
            "{header}"
        );
        let weakened = source.replacen(
            &prefix,
            &format!("\n      - {header}\n        if: always()\n"),
            1,
        );
        assert!(
            verify_guarded_rust_only_steps(&weakened).is_err(),
            "{header}"
        );
    }
    for command in [
        "cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml",
        "cargo nextest run -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --profile ci",
    ] {
        let moved = source.replacen(
            &format!("        run: {command}"),
            "        run: echo misplaced-command",
            1,
        ) + &format!("\n      - name: Unrelated step\n        run: {command}\n");
        assert!(verify_guarded_rust_only_steps(&moved).is_err(), "{command}");
    }
    // Losing the doctest step, or the guard that reports it after a test
    // failure, is refused.
    let doctest = "cargo test -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --doc";
    let dropped = source.replacen(&format!("        run: {doctest}"), "        run: true", 1);
    assert!(verify_guarded_rust_only_steps(&dropped).is_err());
    let narrowed = source.replacen(
        "if: ${{ !cancelled() && steps.surface.outputs.rust == 'true' }}",
        "if: steps.surface.outputs.rust == 'true'",
        1,
    );
    assert!(verify_guarded_rust_only_steps(&narrowed).is_err());
    Ok(())
}

#[test]
fn event_commit_bindings_are_exact_and_history_is_available() -> TestResult {
    let detector = job("rust-only-features")?;
    let (step, _) = detector
        .split_once("        run: |\n")
        .ok_or("detector step")?;
    let (_, env) = step
        .split_once("        env:\n")
        .ok_or("detector step env")?;
    for binding in [
        "          EVENT_NAME: ${{ github.event_name }}",
        "          BASE_SHA: ${{ github.event.pull_request.base.sha }}",
        "          HEAD_SHA: ${{ github.event.pull_request.head.sha }}",
    ] {
        assert_eq!(
            env.lines().filter(|line| *line == binding).count(),
            1,
            "{binding}"
        );
    }
    assert_eq!(
        env.lines()
            .filter(|line| line.trim_start().starts_with("HEAD_SHA:"))
            .count(),
        1
    );
    assert_eq!(
        env.lines()
            .filter(|line| line.trim_start().starts_with("BASE_SHA:"))
            .count(),
        1
    );
    assert!(
        detector
            .lines()
            .any(|line| line == "          fetch-depth: 0")
    );
    assert!(
        detector
            .contains("    needs: source-identity\n    if: >-\n      always() && !cancelled() &&")
    );
    assert!(detector.contains("(!contains(toJSON(inputs), '\"subject_sha\"') && (github.event_name != 'pull_request' || (contains(github.event.pull_request.labels.*.name, 'merge-ready') && (github.event.action == 'labeled' && github.event.label.name == 'merge-ready'))))"));
    assert!(
        detector.contains("          ref: ${{ inputs.subject_sha || github.sha }}"),
        "legacy checkout retains the event integration commit; calls use the admitted subject"
    );
    verify_guarded_rust_only_steps(detector)?;
    Ok(())
}

const GATED: [(&str, &str); 12] = [
    ("ci.yml", include_str!("../../../.github/workflows/ci.yml")),
    (
        "coverage.yml",
        include_str!("../../../.github/workflows/coverage.yml"),
    ),
    (
        "future-clippy.yml",
        include_str!("../../../.github/workflows/future-clippy.yml"),
    ),
    (
        "macos-advisory.yml",
        include_str!("../../../.github/workflows/macos-advisory.yml"),
    ),
    (
        "npm-launcher.yml",
        include_str!("../../../.github/workflows/npm-launcher.yml"),
    ),
    (
        "pilot-ranking.yml",
        include_str!("../../../.github/workflows/pilot-ranking.yml"),
    ),
    (
        "printed-command-paste.yml",
        include_str!("../../../.github/workflows/printed-command-paste.yml"),
    ),
    (
        "public-proof.yml",
        include_str!("../../../.github/workflows/public-proof.yml"),
    ),
    (
        "security.yml",
        include_str!("../../../.github/workflows/security.yml"),
    ),
    (
        "test-analytics.yml",
        include_str!("../../../.github/workflows/test-analytics.yml"),
    ),
    (
        "windows-advisory.yml",
        include_str!("../../../.github/workflows/windows-advisory.yml"),
    ),
    (
        "zed-extension.yml",
        include_str!("../../../.github/workflows/zed-extension.yml"),
    ),
];

fn gated_jobs(workflow: &str) -> &[&str] {
    match workflow {
        "ci.yml" => &["release-proof", "rust-only-features", "msrv"],
        "coverage.yml" => &["coverage"],
        "future-clippy.yml" => &["future-clippy", "stable-repo-policy"],
        "macos-advisory.yml" => &["macos-advisory", "macos-advisory-lib-tests"],
        "npm-launcher.yml" => &["launcher"],
        "pilot-ranking.yml" => &["ranking"],
        "printed-command-paste.yml" => &["paste"],
        "public-proof.yml" => &["drift"],
        "security.yml" => &["cargo-deny", "dependency-review"],
        "test-analytics.yml" => &["rust-tests"],
        "windows-advisory.yml" => &["windows-advisory-integration", "windows-advisory"],
        "zed-extension.yml" => &["zed-extension"],
        _ => &[],
    }
}

fn named_job<'a>(source: &'a str, name: &str) -> &'a str {
    let marker = format!("\n  {name}:\n");
    let tail = source.split_once(&marker).map_or("", |(_, tail)| tail);
    assert!(!tail.is_empty(), "named job must exist: {name}");
    let end = tail
        .match_indices('\n')
        .find_map(|(offset, _)| {
            let next = &tail[offset + 1..];
            (next.starts_with("  ") && !next.starts_with("   ") && !next.starts_with("  #"))
                .then_some(offset)
        })
        .unwrap_or(tail.len());
    &tail[..end]
}

fn job_condition(source: &str, name: &str) -> Option<String> {
    let mut lines = named_job(source, name).lines().peekable();
    let mut condition = None;
    while let Some(line) = lines.next() {
        if let Some(value) = line.strip_prefix("    if:") {
            assert!(condition.is_none(), "duplicate job condition: {name}");
            let value = value.trim();
            condition = Some(if matches!(value, ">" | ">-" | "|" | "|-") {
                let mut folded = Vec::new();
                while let Some(line) = lines.next_if(|line| line.starts_with("      ")) {
                    folded.push(line.trim());
                }
                folded.join(" ")
            } else {
                value.to_string()
            });
        }
    }
    condition
}

fn verify_job_admission(workflow: &str, source: &str) {
    const EXPLICIT: &str =
        "github.event.action == 'labeled' && github.event.label.name == 'merge-ready'";
    let jobs = gated_jobs(workflow);
    assert!(!jobs.is_empty(), "unknown gated workflow: {workflow}");
    for name in jobs {
        let condition = job_condition(source, name).unwrap_or_default();
        assert!(
            !condition.is_empty(),
            "named job admission is mandatory: {name}"
        );
        assert!(
            condition.contains(EXPLICIT),
            "{workflow}/{name}: {condition}"
        );
        for event in ["opened", "synchronize", "reopened", "ready_for_review"] {
            assert!(
                !condition.contains(&format!("'{event}'")),
                "{workflow}/{name} re-admits {event}"
            );
        }
    }
}

fn without_job_condition(source: &str, name: &str) -> String {
    let block = named_job(source, name);
    let mut lines = block.split_inclusive('\n').peekable();
    let mut removed = String::new();
    while let Some(line) = lines.next() {
        if let Some(value) = line.strip_prefix("    if:") {
            removed.push_str(line);
            if matches!(value.trim(), ">" | ">-" | "|" | "|-") {
                while let Some(line) = lines.next_if(|line| line.starts_with("      ")) {
                    removed.push_str(line);
                }
            }
        }
    }
    assert!(
        !removed.is_empty(),
        "guard removal must change source: {name}"
    );
    let changed_block = block.replacen(&removed, "", 1);
    source.replacen(block, &changed_block, 1)
}

#[test]
fn each_named_job_guard_removal_is_rejected_with_concurrency_unchanged() {
    for (workflow, source) in GATED {
        verify_job_admission(workflow, source);
        for name in gated_jobs(workflow) {
            let mutant = without_job_condition(source, name);
            assert!(job_condition(&mutant, name).is_none());
            for line in source.lines().filter(|line| {
                line.starts_with("  group:") || line.starts_with("  cancel-in-progress:")
            }) {
                assert!(mutant.lines().any(|retained| retained == line));
            }
            assert!(
                std::panic::catch_unwind(|| verify_job_admission(workflow, &mutant)).is_err(),
                "missing named job guard must reject: {workflow}/{name}"
            );
        }
    }
}

#[test]
fn named_job_conditions_handle_folding_and_ignore_step_or_neighbor_conditions() {
    let source = "jobs:\n  first:\n    if: >-\n      explicit &&\n      fresh\n    steps:\n      - if: step_only\n  second:\n    steps:\n      - if: unrelated\n";
    assert_eq!(
        job_condition(source, "first").as_deref(),
        Some("explicit && fresh")
    );
    assert!(job_condition(source, "second").is_none());
}

/// Every merge-ready-gated lane admits a pull request only through an explicit
/// `labeled` event for `merge-ready`; no gated `if:` re-admits opened,
/// synchronize or reopened events while the label is still attached.
#[test]
fn gated_lanes_admit_pull_requests_only_on_the_merge_ready_labeled_event() {
    for (name, source) in GATED {
        verify_job_admission(name, source);
        if source.contains("\nconcurrency:\n") {
            const REQUEST: &str = "github.event_name == 'pull_request' && github.event.action == 'labeled' && github.event.label.name == 'merge-ready'";
            // Staged callable leaves key the group by admitted request/subject
            // first; direct events fall through to the merge-ready group rule.
            let callable_leaf = matches!(name, "ci.yml" | "printed-command-paste.yml");
            let prefix = match name {
                "pilot-ranking.yml" => "pilot-ranking",
                "public-proof.yml" => "public-proof",
                "printed-command-paste.yml" => "printed-command-paste",
                _ => "${{ github.workflow }}",
            };
            let cancels_non_pr = matches!(name, "pilot-ranking.yml" | "public-proof.yml");
            let expected_group = if callable_leaf {
                format!(
                    "  group: {prefix}-${{{{ inputs.request_id || github.event.pull_request.number || github.ref }}}}-${{{{ inputs.subject_sha || ((github.event_name == 'pull_request' && !(github.event.action == 'labeled' && github.event.label.name == 'merge-ready')) && github.run_id || 'run') }}}}"
                )
            } else {
                format!(
                    "  group: {prefix}-${{{{ github.event.pull_request.number || github.ref }}}}-${{{{ (github.event_name == 'pull_request' && !(github.event.action == 'labeled' && github.event.label.name == 'merge-ready')) && github.run_id || 'run' }}}}"
                )
            };
            let expected_cancel = if callable_leaf {
                format!(
                    "  cancel-in-progress: ${{{{ !contains(toJSON(inputs), '\"subject_sha\"') && ({REQUEST}) }}}}"
                )
            } else if cancels_non_pr {
                format!(
                    "  cancel-in-progress: ${{{{ ({REQUEST}) || github.event_name != 'pull_request' }}}}"
                )
            } else {
                format!("  cancel-in-progress: ${{{{ ({REQUEST}) }}}}")
            };
            assert!(
                source.lines().any(|line| line == expected_group),
                "{name}: group must give non-request pull_request events a unique group"
            );
            assert!(
                source.lines().any(|line| line == expected_cancel),
                "{name}: only a merge-ready request may cancel pull_request runs"
            );
        }
        let violations = job_guard_violations(name, source);
        assert!(violations.is_empty(), "{name}: {violations:?}");
    }
}

/// Enumerate every job, including those after column-zero comments. Ordinary
/// jobs require explicit request admission; callable and diagnostic jobs retain
/// their exact separate authority. Folded conditions belong to their named job.
fn job_guard_violations(workflow: &str, source: &str) -> Vec<String> {
    const EXPLICIT: &str =
        "github.event.action == 'labeled' && github.event.label.name == 'merge-ready'";
    let mut violations = Vec::new();
    let mut guarded = Vec::new();
    let mut in_jobs = false;
    for line in source.lines() {
        if line == "jobs:" {
            in_jobs = true;
        } else if in_jobs
            && !line.starts_with(' ')
            && !line.starts_with('#')
            && !line.trim().is_empty()
        {
            in_jobs = false;
        }
        if !in_jobs {
            continue;
        }
        if let Some(key) = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' '))
            .and_then(|rest| rest.strip_suffix(':'))
            .filter(|key| {
                key.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
        {
            guarded.push(key);
        }
    }
    if guarded.is_empty() {
        violations.push("declares no jobs".to_string());
    }
    for job in guarded {
        let condition = job_condition(source, job).unwrap_or_default();
        let exact = match (workflow, job) {
            ("ci.yml", "source-identity") => Some("contains(toJSON(inputs), '\"subject_sha\"')"),
            ("ci.yml", "ci-result") => {
                Some("always() && contains(toJSON(inputs), '\"subject_sha\"')")
            }
            // #12252: pull requests run the extension e2e from routed-rust.yml, so this
            // job runs for pushes, manual dispatch and a frozen callable selection only.
            ("ci.yml", "vscode") => Some(
                "always() && !cancelled() && ((contains(toJSON(inputs), '\"subject_sha\"') && needs.source-identity.result == 'success' && inputs.run_vscode) || (!contains(toJSON(inputs), '\"subject_sha\"') && github.event_name != 'pull_request'))",
            ),
            ("windows-advisory.yml", "windows-advisory-subset") => {
                // The standalone advisory subset is unchanged from main: it runs on
                // schedule/manual and on an explicit merge-ready labeled request.
                Some(
                    "${{ !inputs.runner_probe_only && (github.event_name != 'pull_request' || (contains(github.event.pull_request.labels.*.name, 'merge-ready') && (github.event.action == 'labeled' && github.event.label.name == 'merge-ready'))) }}",
                )
            }
            _ => None,
        };
        if let Some(expected) = exact {
            if condition != expected {
                violations.push(format!(
                    "job `{job}` changed its exact authority: {condition}"
                ));
            }
        } else if !condition.contains(EXPLICIT) {
            violations.push(format!(
                "job `{job}` has no explicit merge-ready guard: {condition}"
            ));
        } else {
            for event in ["opened", "synchronize", "reopened", "ready_for_review"] {
                if condition.contains(&format!("'{event}'")) {
                    violations.push(format!("job `{job}` re-admits {event}: {condition}"));
                }
            }
        }
    }
    violations
}

#[test]
fn job_guard_scanner_rejects_unguarded_jobs_even_after_column_zero_comments() {
    const GUARD: &str = "    if: github.event_name != 'pull_request' || (github.event.action == 'labeled' && github.event.label.name == 'merge-ready')";
    let guarded = format!("jobs:\n  first:\n{GUARD}\n    runs-on: x\n");
    assert!(job_guard_violations("fixture", &guarded).is_empty());

    let unguarded = "jobs:\n  first:\n    runs-on: x\n";
    assert_eq!(job_guard_violations("fixture", unguarded).len(), 1);

    let after_comment =
        format!("jobs:\n  first:\n{GUARD}\n# a column-zero comment\n  second:\n    runs-on: x\n");
    let violations = job_guard_violations("fixture", &after_comment);
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].contains("`second`"), "{violations:?}");

    let readmits = "jobs:\n  first:\n    if: github.event.action == 'opened' || (github.event.action == 'labeled' && github.event.label.name == 'merge-ready')\n";
    assert_eq!(job_guard_violations("fixture", readmits).len(), 1);
}

#[test]
fn callable_and_diagnostic_job_authorities_are_exact_and_unknown_jobs_are_checked() {
    for (workflow, job) in [
        ("ci.yml", "source-identity"),
        ("ci.yml", "ci-result"),
        ("windows-advisory.yml", "windows-advisory-subset"),
    ] {
        let source = GATED
            .iter()
            .find(|(name, _)| *name == workflow)
            .map_or("", |(_, source)| *source);
        assert!(!source.is_empty());
        assert!(job_guard_violations(workflow, source).is_empty());
        let removed = without_job_condition(source, job);
        assert!(!job_guard_violations(workflow, &removed).is_empty());
        let condition = job_condition(source, job).unwrap_or_default();
        assert!(!condition.is_empty());
        let block = named_job(source, job);
        let broadened = source.replacen(block, &block.replacen(&condition, "true", 1), 1);
        assert_ne!(broadened, source);
        assert!(!job_guard_violations(workflow, &broadened).is_empty());
    }
    // #12252: `vscode` is no longer a pull-request lane, so its exact authority is
    // checked on its own (the multi-line condition cannot be swapped in place).
    let removed = without_job_condition(WORKFLOW, "vscode");
    assert!(!job_guard_violations("ci.yml", &removed).is_empty());
    let widened = WORKFLOW.replacen(
        "(!contains(toJSON(inputs), '\"subject_sha\"') && github.event_name != 'pull_request'))",
        "(!contains(toJSON(inputs), '\"subject_sha\"')))",
        1,
    );
    assert_ne!(widened, WORKFLOW);
    assert!(!job_guard_violations("ci.yml", &widened).is_empty());
    let unknown = format!("{WORKFLOW}\n# keep enumerating\n  surprise:\n    runs-on: fixture\n");
    assert!(
        job_guard_violations("ci.yml", &unknown)
            .iter()
            .any(|error| error.contains("`surprise`"))
    );
}

#[test]
fn stale_event_base_and_synthetic_merge_checkout_use_pr_head() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?; // B
    fixture.git(&["checkout", "-b", "docs"])?;
    fixture.write("docs/change.md", "documentation\n")?;
    let head = fixture.commit()?; // D
    fixture.git(&["checkout", "main"])?;
    fixture.write("crates/ripr/src/unrelated.rs", "fn later_main() {}\n")?;
    let later_main = fixture.commit()?; // C
    fixture.git(&["merge", "--no-ff", "docs", "-m", "synthetic PR checkout"])?; // M
    let merge = fixture.git(&["rev-parse", "HEAD"])?;
    assert_ne!(merge, head);
    assert_ne!(later_main, base);
    assert_eq!(fixture.git(&["merge-base", &base, &head])?, base);
    assert_eq!(
        fixture.git(&["diff", "--name-only", &format!("{base}...{head}")])?,
        "docs/change.md"
    );
    assert!(
        fixture
            .git(&["diff", "--name-only", &format!("{base}...HEAD")])?
            .contains("crates/ripr/src/unrelated.rs")
    );
    let production = shell("rust-only-features")?;
    assert!(!fixture.detect(&production, "pull_request", &base, &head, None)?);
    let range = "\"$BASE_SHA\"...\"$HEAD_SHA\"";
    assert_eq!(
        production.matches(range).count(),
        1,
        "mutant targets actual diff range"
    );
    let mutant = production.replace(range, "\"$BASE_SHA\"...HEAD");
    // The same drift oracle rejects the historical checkout-based detector.
    assert!(fixture.detect(&mutant, "pull_request", &base, &head, None)?);
    assert_eq!(
        fixture.git(&["rev-parse", "HEAD"])?,
        merge,
        "classification preserves integration checkout"
    );
    Ok(())
}

#[test]
fn filename_records_deletions_and_both_sides_of_renames_are_classified() -> TestResult {
    let production = shell("rust-only-features")?;
    for (path, expected) in [
        ("README.md", false),
        (".github/workflows/example.yml", false),
        ("docs/ordinary.md", false),
        ("docs/a\ncrates/not-rust.md", false),
        ("docs/tab\tquote\"slash\\.md", false),
        ("crates/ripr/src/main.rs", true),
        ("crates/a\nfile.rs", true),
        ("fixtures/rust/example.rs", true),
        ("Cargo.toml", true),
        ("Cargo.lock", true),
        ("crates/ripr/Cargo.toml", true),
        ("rust-toolchain.toml", true),
        ("rust-toolchain", true),
        (".cargo/config.toml", true),
        ("Cargo.toml.backup", false),
    ] {
        let fixture = Fixture::new()?;
        let base = fixture.git(&["rev-parse", "HEAD"])?;
        fixture.write(path, "content\n")?;
        let head = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            expected,
            "added {path:?}"
        );
        fs::remove_file(fixture.root.join(path))?;
        let deleted = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &head, &deleted, None)?,
            expected,
            "deleted {path:?}"
        );
    }
    for (from, to, expected) in [
        ("old.md", "new.md", false),
        ("old.md", "crates/ripr/new.rs", true),
        ("crates/ripr/old.rs", "new.md", true),
        ("old.md", "Cargo.toml", true),
        ("Cargo.lock", "new.md", true),
        (".cargo/config.toml", "docs/config.md", true),
    ] {
        let fixture = Fixture::new()?;
        fixture.write(from, "unchanged rename payload\n")?;
        let base = fixture.commit()?;
        fs::create_dir_all(fixture.root.join(to).parent().ok_or("rename parent")?)?;
        fixture.git(&["mv", from, to])?;
        let head = fixture.commit()?;
        assert_eq!(
            fixture.detect(&production, "pull_request", &base, &head, None)?,
            expected,
            "rename {from} -> {to}"
        );
    }
    Ok(())
}

#[test]
fn invalid_identities_empty_diff_and_non_pr_events_use_full_proof() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("change.md", "docs\n")?;
    let head = fixture.commit()?;
    let production = shell("rust-only-features")?;
    let missing = "ffffffffffffffffffffffffffffffffffffffff";
    let blob = fixture.git(&["rev-parse", "HEAD:change.md"])?;
    for invalid in [
        "",
        "HEAD",
        "--all",
        "not-a-sha",
        &head[..12],
        missing,
        &blob,
    ] {
        assert!(
            fixture.detect(&production, "pull_request", invalid, &head, None)?,
            "invalid base {invalid}"
        );
        assert!(
            fixture.detect(&production, "pull_request", &base, invalid, None)?,
            "invalid head {invalid}"
        );
    }
    assert!(fixture.detect(&production, "pull_request", &head, &head, None)?);
    fixture.write("crates/ripr/mixed.rs", "fn mixed() {}\n")?;
    let mixed = fixture.commit()?;
    assert!(fixture.detect(&production, "pull_request", &base, &mixed, None)?);
    for event in ["push", "workflow_dispatch"] {
        assert!(
            fixture.detect(&production, event, &base, &head, None)?,
            "{event}"
        );
    }
    Ok(())
}

#[test]
fn missing_disjoint_ambiguous_merge_bases_and_partial_diff_fail_closed() -> TestResult {
    let fixture = Fixture::new()?;
    let base = fixture.git(&["rev-parse", "HEAD"])?;
    fixture.write("change.md", "docs\n")?;
    let head = fixture.commit()?;
    let production = shell("rust-only-features")?;
    assert!(!fixture.detect(&production, "pull_request", &base, &head, None)?);
    let shallow = fixture.wrapper("if [ \"$1\" = rev-parse ] && [ \"$2\" = --is-shallow-repository ]; then echo true; exit 0; fi")?;
    assert!(fixture.detect(&production, "pull_request", &base, &head, Some(&shallow))?);
    let wrapper = fixture.wrapper("if [ \"$1\" = merge-base ]; then exit 2; fi")?;
    assert!(fixture.detect(&production, "pull_request", &base, &head, Some(&wrapper))?);
    let wrapper =
        fixture.wrapper("if [ \"$1\" = diff ]; then printf 'partial.md\\0'; exit 23; fi")?;
    assert!(fixture.detect(&production, "pull_request", &base, &head, Some(&wrapper))?);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"])?;
    let disjoint = fixture.git(&["commit-tree", &tree, "-m", "unrelated root"])?;
    assert!(fixture.detect(&production, "pull_request", &disjoint, &head, None)?);
    let left = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "left"])?;
    let right = fixture.git(&["commit-tree", &tree, "-p", &base, "-m", "right"])?;
    let merge_left = fixture.git(&[
        "commit-tree",
        &tree,
        "-p",
        &left,
        "-p",
        &right,
        "-m",
        "left merge",
    ])?;
    // Whichever best base Git chooses, a docs diff would otherwise pass.
    fixture.write("ambiguous.md", "requires a unique comparison base\n")?;
    fixture.commit()?;
    let changed_tree = fixture.git(&["rev-parse", "HEAD^{tree}"])?;
    let merge_right = fixture.git(&[
        "commit-tree",
        &changed_tree,
        "-p",
        &right,
        "-p",
        &left,
        "-m",
        "right merge",
    ])?;
    let bases = fixture.git(&["merge-base", "--all", &merge_left, &merge_right])?;
    assert_eq!(bases.lines().count(), 2, "real criss-cross fixture");
    assert_eq!(
        fixture.git(&[
            "diff",
            "--name-only",
            &format!("{merge_left}...{merge_right}")
        ])?,
        "ambiguous.md",
        "without unique-base validation this would skip the Rust lane"
    );
    assert!(fixture.detect(&production, "pull_request", &merge_left, &merge_right, None)?);
    Ok(())
}

#[test]
fn missing_event_objects_can_be_recovered_without_changing_checkout() -> TestResult {
    let remote = Fixture::new()?;
    remote.write("remote-seed.txt", "distinct remote history\n")?;
    let base = remote.commit()?;
    remote.write("docs/change.md", "docs-only remote candidate\n")?;
    let head = remote.commit()?;
    let local = Fixture::new()?;
    let checkout = local.git(&["rev-parse", "HEAD"])?;
    local.git(&[
        "remote",
        "add",
        "origin",
        remote.root.to_str().ok_or("fixture path")?,
    ])?;
    let missing = local.output(local.command("git")?.args(["cat-file", "-e", &head]))?;
    assert!(
        !missing.status.success(),
        "the event head starts unavailable"
    );
    assert!(!local.detect(
        &shell("rust-only-features")?,
        "pull_request",
        &base,
        &head,
        None
    )?);
    assert_eq!(local.git(&["cat-file", "-t", &head])?, "commit");
    assert_eq!(local.git(&["rev-parse", "HEAD"])?, checkout);
    Ok(())
}

// Follow xtask's /proc observer semantics: split after the final ')' and keep
// unreadable/malformed observations distinct from a terminated process.
fn witness_identity(stat: &str) -> TestResult<(u32, u64, char)> {
    let (prefix, rest) = stat.rsplit_once(')').ok_or("process stat delimiter")?;
    let pid = prefix
        .split_ascii_whitespace()
        .next()
        .ok_or("process PID")?
        .parse()?;
    let fields = rest.split_ascii_whitespace().collect::<Vec<_>>();
    let state = fields.first().ok_or("process state")?;
    if state.len() != 1 {
        return Err("invalid process state".into());
    }
    let state = state.chars().next().ok_or("process state")?;
    let start = fields.get(19).ok_or("process start time")?.parse()?;
    Ok((pid, start, state))
}

fn witness_is_live(stat: Result<&str, &std::io::Error>, pid: u32, start: u64) -> TestResult<bool> {
    match stat {
        Ok(stat) => {
            let (observed_pid, observed_start, state) = witness_identity(stat)?;
            Ok(observed_pid == pid && observed_start == start && !matches!(state, 'Z' | 'X'))
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound || error.raw_os_error() == Some(3) =>
        {
            Ok(false)
        }
        Err(error) => Err(format!("cannot observe witness: {error}").into()),
    }
}

#[test]
fn witness_observer_distinguishes_identity_state_and_incomplete_evidence() -> TestResult {
    let stat = |pid, state, start| {
        format!(
            "{pid} (name with ) parentheses) {state} {} {start}",
            vec!["0"; 18].join(" ")
        )
    };
    assert!(witness_is_live(Ok(&stat(42, 'S', 123)), 42, 123)?);
    for (pid, state, start) in [
        (42, 'Z', 123),
        (42, 'X', 123),
        (42, 'S', 124),
        (43, 'S', 123),
    ] {
        assert!(!witness_is_live(Ok(&stat(pid, state, start)), 42, 123)?);
    }
    for malformed in ["", "42 (broken", "42 (broken) S", "42 (broken) invalid"] {
        if let Ok(observed) = witness_is_live(Ok(malformed), 42, 123) {
            return Err(format!("malformed observation became live={observed}").into());
        }
    }
    for error in [
        std::io::Error::from(std::io::ErrorKind::NotFound),
        std::io::Error::from_raw_os_error(3),
    ] {
        assert!(!witness_is_live(Err(&error), 42, 123)?);
    }
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    if let Ok(observed) = witness_is_live(Err(&denied), 42, 123) {
        return Err(format!("unreadable observation became live={observed}").into());
    }
    Ok(())
}

/// GNU `timeout` is this file's declared prerequisite: only it signals the whole
/// process group on `--kill-after`. Ubuntu 26 images default `timeout` to uutils
/// and keep GNU reachable as `gnutimeout`, so select by what the binary reports,
/// never by name, and fail explicitly when no GNU implementation is present.
fn gnu_timeout() -> TestResult<&'static str> {
    static GNU: OnceLock<Option<&'static str>> = OnceLock::new();
    GNU.get_or_init(|| {
        ["timeout", "gnutimeout"]
            .into_iter()
            .find(|program| command_first_line(program, &["--version"]).contains("GNU coreutils"))
    })
    .ok_or_else(|| {
        format!(
            "GNU timeout prerequisite not available on PATH (tried timeout, gnutimeout): {}",
            runner_diagnostics()
        )
        .into()
    })
}

fn command_first_line(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.lines().next().map(str::to_owned))
        .unwrap_or_else(|| "unavailable".to_owned())
}

/// Runner facts that explain a termination failure (hosted images change
/// their coreutils and Bash builds).
fn runner_diagnostics() -> String {
    let os = fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME=").map(str::to_owned))
        })
        .unwrap_or_else(|| "unavailable".to_owned());
    // Resolve `timeout` the way the fixture does (PATH order), without another
    // process, and report where any symlink chain ends.
    let resolved = std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join("timeout"))
                .find(|candidate| candidate.is_file())
        })
        .map(|candidate| {
            let target = fs::canonicalize(&candidate).map_or_else(
                |_| "unresolvable".to_owned(),
                |path| path.display().to_string(),
            );
            format!("{} -> {target}", candidate.display())
        })
        .unwrap_or_else(|| "not found on PATH".to_owned());
    format!(
        "os={os}, timeout={resolved} [{}], gnutimeout=[{}], bash={}",
        command_first_line("timeout", &["--version"]),
        command_first_line("gnutimeout", &["--version"]),
        command_first_line("bash", &["--version"])
    )
}

// Only the reexecuted single-test process becomes a subreaper. It owns no
// unrelated children; orphaned fixture descendants are adopted and reaped here.
struct TimeoutTree {
    primary: std::process::Child,
    signaled: bool,
    cleaned: bool,
}

impl TimeoutTree {
    fn cleanup(&mut self) -> TestResult {
        use rustix::process::{Pid, Signal, WaitOptions, kill_process_group, waitpid};
        if self.cleaned {
            return Ok(());
        }
        if !self.signaled {
            // The unreaped primary reserves the private group's numeric ID.
            // Never signal this group again after releasing that custody.
            let group = Pid::from_raw(i32::try_from(self.primary.id())?).ok_or("group PID")?;
            match kill_process_group(group, Signal::KILL) {
                Ok(()) | Err(rustix::io::Errno::SRCH) => {}
                Err(error) => return Err(error.into()),
            }
            self.signaled = true;
        }
        let end = std::time::Instant::now() + HANG_GUARD;
        loop {
            // Reap the primary through Child first, then every adopted descendant.
            if self.primary.try_wait()?.is_some() {
                match waitpid(None, WaitOptions::NOHANG) {
                    Err(rustix::io::Errno::CHILD) => {
                        self.cleaned = true;
                        return Ok(());
                    }
                    Ok(_) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            if std::time::Instant::now() >= end {
                return Err("owned timeout tree did not reap within cleanup cap".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

impl Drop for TimeoutTree {
    fn drop(&mut self) {
        if !self.cleaned {
            let _ = self.cleanup();
        }
    }
}

/// Whether the witness shells and GNU timeout are all ready for the expiry.
///
/// `child-stat` is complete once it ends in a newline, and `shell-ready` follows
/// the primary shell's trap. timeout itself sleeps only in its final signal
/// wait, after it has recorded the child and armed its own timer.
fn witness_tree_is_ready(git_dir: &Path, timeout_pid: u32) -> TestResult<bool> {
    let child_ready =
        fs::read_to_string(git_dir.join("child-stat")).is_ok_and(|stat| stat.ends_with('\n'));
    if !child_ready || !git_dir.join("shell-ready").exists() {
        return Ok(false);
    }
    let (_, _, state) =
        witness_identity(&fs::read_to_string(format!("/proc/{timeout_pid}/stat"))?)?;
    Ok(state == 'S')
}

fn observe_timeout_descendant(stubborn: bool, primary_only: bool) -> TestResult {
    use rustix::process::{
        Pid, Signal, WaitId, WaitIdOptions, getpid, kill_process, set_child_subreaper, waitid,
    };
    set_child_subreaper(Some(getpid()))?;
    let mut fixture = Fixture::new()?;
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        fixture.root.join(".git/witness-lifetime"),
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )?;
    let trap = if stubborn { "trap \"\" TERM; " } else { "" };
    // Opening both FIFO ends prevents EOF. This shell has no natural expiry and
    // spawns no further children: only a signal can terminate the live witness.
    let script = format!(
        "{trap}bash -c '{trap}exec 3<> .git/witness-lifetime; IFS= read -r stat < /proc/$BASHPID/stat; printf \"%s\\n\" \"$stat\" > .git/child-stat; while :; do IFS= read -r line <&3 || exit 93; done' </dev/null >/dev/null 2>&1 & child=$!; {}: > .git/shell-ready; wait \"$child\"",
        if stubborn {
            ""
        } else {
            "trap 'wait \"$child\"; exit 0' TERM; "
        }
    );
    // The witness must exist before the deadline expires, so the expiry is an
    // event: GNU timeout handles SIGALRM, its timer's own signal, by running the
    // ordinary TERM and --kill-after path. A short real deadline instead raced
    // Bash startup on a loaded runner (#11602). The nominal deadline is longer
    // than every guard below and is never reached.
    //
    // Mutant: a real wrong implementation where timeout signals only the primary
    // shell, leaving its descendant untouched, including on KILL escalation.
    let options: &[&str] = if primary_only { &["--foreground"] } else { &[] };
    let mut command = fixture.command_with_timeout_options("bash", "600s", options)?;
    command.args(["-c", &script]).process_group(0);
    command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut tree = TimeoutTree {
        primary: command.spawn()?,
        signaled: false,
        cleaned: false,
    };
    let observation = (|| -> TestResult<bool> {
        let primary = Pid::from_raw(i32::try_from(tree.primary.id())?).ok_or("primary PID")?;
        let end = std::time::Instant::now() + HANG_GUARD;
        while !witness_tree_is_ready(&fixture.root.join(".git"), tree.primary.id())? {
            if std::time::Instant::now() >= end {
                return Err("timeout witness never became ready".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        kill_process(primary, Signal::ALARM)?;
        let end = std::time::Instant::now() + HANG_GUARD;
        loop {
            // Observe without reaping: cleanup must retain group-ID custody.
            if waitid(
                WaitId::Pid(primary),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            )?
            .is_some()
            {
                break;
            }
            if std::time::Instant::now() >= end {
                return Err("timeout primary exceeded containment cap".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let original = fs::read_to_string(fixture.root.join(".git/child-stat"))?;
        let (pid, start, _) = witness_identity(&original)?;
        let process = Path::new("/proc").join(pid.to_string()).join("stat");
        // A healthy witness ends this wait by exiting. The mutant's witness never
        // exits, so that row always spends its whole window and keeps it short.
        let window = if primary_only {
            std::time::Duration::from_secs(5)
        } else {
            HANG_GUARD
        };
        let end = std::time::Instant::now() + window;
        loop {
            let stat = fs::read_to_string(&process);
            if !witness_is_live(stat.as_deref(), pid, start)? {
                return Ok(false);
            }
            if std::time::Instant::now() >= end {
                return Ok(true);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    })();
    // Cleanup precedes all assertions and propagating observation errors. The
    // verdict was captured before this independent containment kill.
    if let Err(error) = tree.cleanup() {
        fixture.retained = true;
        return Err(format!("{error}; fixture retained at {}", fixture.root.display()).into());
    }
    eprintln!("owned timeout tree reaped");
    let failed_termination = observation?;
    let status = tree.primary.wait()?;
    assert!(
        !failed_termination,
        "timeout left a live owned descendant (stubborn={stubborn}); {}",
        runner_diagnostics()
    );
    if stubborn {
        assert_eq!(
            status.signal(),
            Some(9),
            "timeout escalated to group SIGKILL: {status:?}"
        );
    } else {
        assert_eq!(status.code(), Some(124), "actual timeout: {status:?}");
    }
    Ok(())
}

#[test]
fn timeout_terminates_shell_descendants() -> TestResult {
    const MODE: &str = "RIPR_TIMEOUT_WITNESS_CASE";
    if let Ok(mode) = std::env::var(MODE) {
        return observe_timeout_descendant(
            mode.contains("stubborn"),
            mode.contains("primary-only"),
        );
    }
    let fixture = Fixture::new()?;
    let executable = std::env::current_exe()?;
    for mode in [
        "ordinary",
        "stubborn",
        "ordinary-primary-only",
        "stubborn-primary-only",
    ] {
        // The helper's observation/cleanup loops and its setup commands have
        // finite caps. An outer timeout could kill the subreaper before it
        // cleans the nested timeout's separate group, so do not wrap it again.
        let output = fixture.output(
            fixture
                .owned_command(&executable)?
                .args([
                    "--exact",
                    "timeout_terminates_shell_descendants",
                    "--nocapture",
                ])
                .env(MODE, mode),
        )?;
        let diagnostics = format!(
            "stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            diagnostics.contains("owned timeout tree reaped"),
            "cleanup receipt ({mode}): {diagnostics}"
        );
        if mode.contains("primary-only") {
            assert!(
                !output.status.success(),
                "primary-only mutant passed: {diagnostics}"
            );
            assert!(
                diagnostics.contains("timeout left a live owned descendant"),
                "mutant must fail the liveness assertion: {diagnostics}"
            );
        } else {
            assert!(
                output.status.success(),
                "healthy timeout ({mode}): {diagnostics}"
            );
        }
    }
    Ok(())
}

#[test]
fn fixture_retention_preserves_only_explicitly_retained_evidence() -> TestResult {
    for retained in [false, true] {
        let mut fixture = Fixture::new()?;
        let root = fixture.root.clone();
        fixture.retained = retained;
        drop(fixture);
        assert_eq!(root.exists(), retained);
        if retained {
            fs::remove_dir_all(root)?;
        }
    }
    Ok(())
}
