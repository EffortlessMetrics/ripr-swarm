//! Bounded source qualification; no product build or hosted admission is established.
#![cfg(target_os = "linux")]
use std::process::{Command, Output};
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const WORKFLOW: &str = include_str!("../../../../.github/workflows/ci.yml");
const VSCODE_E2E: &str = include_str!("../../../../.github/workflows/vscode-e2e.yml");
const ORIGINAL: &str =
    include_str!("../../../../fixtures/convergence/ci-exact-subject/original.yml");
const JOBS: &[(&str, &str)] = &[
    ("rust-only-features", "run_rust_only"),
    ("release-proof", "run_release_proof"),
    ("msrv", "run_msrv"),
    ("vscode", "run_vscode"),
];
fn job<'a>(source: &'a str, name: &str) -> &'a str {
    let marker = format!("\n  {name}:\n");
    let tail = source.split_once(&marker).unwrap_or_default().1;
    assert!(!tail.is_empty(), "missing job: {name}");
    let end = tail
        .lines()
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len() + 1;
            Some((start, line))
        })
        .find(|(_, line)| {
            line.starts_with("  ") && !line.starts_with("   ") && !line.starts_with("  #")
        })
        .map_or(tail.len(), |(offset, _)| offset);
    &tail[..end]
}
/// The job whose steps carry a lane's payload: the extension lane lives in the reusable
/// workflow (#12252), every other lane in ci.yml itself.
fn payload_job(name: &str) -> &'static str {
    if name == "vscode" {
        job(VSCODE_E2E, name)
    } else {
        job(WORKFLOW, name)
    }
}
fn body(step: &str) -> String {
    step.split_once("        run: |\n")
        .unwrap_or_default()
        .1
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkflowShell {
    ImplicitBash,
    Bash,
}

// Linux Actions shell templates, including the implicit/explicit Bash distinction:
// https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idstepsshell
fn run(script: &str, overrides: &[(&str, &str)]) -> TestResult<Output> {
    run_with_shell(WorkflowShell::ImplicitBash, script, overrides)
}

struct ShellScratch(std::path::PathBuf);

impl ShellScratch {
    fn new() -> TestResult<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        std::fs::create_dir_all(&parent)?;
        let path = parent.join(format!(
            "ripr-ci-leaf-shell-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for ShellScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_with_shell(
    shell: WorkflowShell,
    script: &str,
    overrides: &[(&str, &str)],
) -> TestResult<Output> {
    // Workflow blocks can contain real redirections even when commands such as
    // cd are stubbed. Keep those writes away from the source checkout.
    let scratch = ShellScratch::new()?;
    let mut cmd = Command::new("timeout");
    cmd.current_dir(&scratch.0);
    cmd.args(["--kill-after=1s", "5s", "bash"]);
    match shell {
        WorkflowShell::ImplicitBash => {
            cmd.arg("-e");
        }
        WorkflowShell::Bash => {
            cmd.args(["--noprofile", "--norc", "-eo", "pipefail"]);
        }
    }
    cmd.args(["-c", script])
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .env_remove("SHELLOPTS")
        .env_remove("BASHOPTS");
    for (key, value) in [
        ("PROFILE", "qualification"),
        ("REQUEST", "123-1"),
        ("HEAD_SHA", "2222222222222222222222222222222222222222"),
        ("BASE_SHA", "3333333333333333333333333333333333333333"),
        ("SUBJECT", "1111111111111111111111111111111111111111"),
        ("ACTUAL", "1111111111111111111111111111111111111111"),
        ("TREE", "4444444444444444444444444444444444444444"),
        ("ACTUAL_TREE", "4444444444444444444444444444444444444444"),
        ("GENERATION", "5555555555555555555555555555555555555555"),
        (
            "GITHUB_WORKFLOW_SHA",
            "5555555555555555555555555555555555555555",
        ),
        (
            "PARENTS",
            "3333333333333333333333333333333333333333 2222222222222222222222222222222222222222",
        ),
        ("SELECT_RUST", "true"),
        ("SELECT_RELEASE", "true"),
        ("SELECT_MSRV", "true"),
        ("SELECT_VSCODE", "true"),
        ("CANCELLED", "false"),
        ("IDENTITY_RESULT", "success"),
        ("RUST_RESULT", "success"),
        ("RELEASE_RESULT", "success"),
        ("MSRV_RESULT", "success"),
        ("VSCODE_RESULT", "success"),
        ("NATIVE_STATUS", "0"),
        ("GITHUB_OUTPUT", "/dev/null"),
        ("GITHUB_STEP_SUMMARY", "/dev/null"),
    ] {
        cmd.env(key, value);
    }
    for (key, value) in overrides {
        cmd.env(key, value);
    }
    let output = cmd.output()?;
    assert!(
        !matches!(output.status.code(), Some(124)),
        "timeout: {output:?}"
    );
    Ok(output)
}
#[test]
fn shell_redirections_are_owned_and_leave_the_caller_manifest_unchanged() -> TestResult {
    let before = std::fs::read("Cargo.toml").ok();
    let output = run(
        "printf 'owned shell fixture\\n' >> Cargo.toml; cat Cargo.toml",
        &[],
    )?;
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout)?, "owned shell fixture\n");
    assert_eq!(std::fs::read("Cargo.toml").ok(), before);
    Ok(())
}

fn mapping<'a>(scope: &'a str, indent: usize, key: &str) -> Option<&'a str> {
    let marker = format!("{}{key}:\n", " ".repeat(indent));
    let offset = scope
        .match_indices(&marker)
        .find(|(offset, _)| *offset == 0 || scope.as_bytes()[offset - 1] == b'\n')?
        .0
        + marker.len();
    let tail = &scope[offset..];
    let end = tail
        .lines()
        .scan(0, |offset, line| {
            let start = *offset;
            *offset += line.len() + 1;
            Some((start, line))
        })
        .find(|(_, line)| {
            !line.trim().is_empty()
                && !line.trim_start().starts_with('#')
                && line.len() - line.trim_start().len() <= indent
        })
        .map_or(tail.len(), |(offset, _)| offset);
    Some(&tail[..end])
}

fn default_shell(scope: &str, indent: usize) -> Option<&str> {
    let defaults = mapping(scope, indent, "defaults")?;
    let run = mapping(defaults, indent + 2, "run")?;
    let prefix = format!("{}shell: ", " ".repeat(indent + 4));
    run.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .map(str::trim)
}

fn effective_shell(source: &str, name: &str, step: &str) -> TestResult<WorkflowShell> {
    let declared = step
        .lines()
        .find_map(|line| line.strip_prefix("        shell: "))
        .map(str::trim)
        .or_else(|| default_shell(job(source, name), 4))
        .or_else(|| default_shell(source, 0));
    match declared {
        None => Ok(WorkflowShell::ImplicitBash),
        Some("bash") => Ok(WorkflowShell::Bash),
        Some(other) => Err(format!("Unmodelled workflow shell: {other}").into()),
    }
}

fn named_step<'a>(source: &'a str, name: &str, step: &str) -> &'a str {
    let prefix = format!("      - name: {step}");
    let tail = job(source, name).split_once(&prefix).unwrap_or_default().1;
    assert!(!tail.is_empty(), "missing step: {step}");
    tail.split_once("\n      - ").map_or(tail, |(step, _)| step)
}

fn guard(source: &str) -> String {
    format!(
        "git() {{ case \"$*\" in 'rev-parse HEAD') echo \"$ACTUAL\";; 'rev-parse HEAD^{{tree}}') echo \"$ACTUAL_TREE\";; 'show -s --format=%P HEAD') echo \"$PARENTS\";; *) return 91;; esac; }}\n{}",
        body(job(source, "source-identity"))
    )
}
#[test]
fn exact_subject_guard_rejects_missing_stale_malformed_and_wrong_parent_inputs() -> TestResult {
    let script = guard(WORKFLOW);
    assert!(run(&script, &[])?.status.success());
    for key in [
        "PROFILE",
        "REQUEST",
        "HEAD_SHA",
        "BASE_SHA",
        "SUBJECT",
        "TREE",
        "GENERATION",
        "GITHUB_WORKFLOW_SHA",
        "ACTUAL",
        "ACTUAL_TREE",
        "PARENTS",
        "SELECT_RUST",
    ] {
        for value in ["", "main", "0000000000000000000000000000000000000000"] {
            assert!(
                !run(&script, &[(key, value)])?.status.success(),
                "accepted {key}={value}"
            );
        }
    }
    assert!(
        !run(
            &script,
            &[
                ("SELECT_RUST", "false"),
                ("SELECT_RELEASE", "false"),
                ("SELECT_MSRV", "false"),
                ("SELECT_VSCODE", "false")
            ]
        )?
        .status
        .success()
    );
    let mutant = script.replace(
        "[[ \"$(git rev-parse HEAD)\" == \"$SUBJECT\" ]] || fail 'Wrong source checkout'",
        ":",
    );
    assert_ne!(mutant, script);
    assert!(
        run(
            &mutant,
            &[("ACTUAL", "0000000000000000000000000000000000000000")]
        )?
        .status
        .success(),
        "removal control must expose a false success"
    );
    Ok(())
}
#[test]
fn selected_child_missing_failed_cancelled_or_unexpected_cannot_pass() -> TestResult {
    let script = body(job(WORKFLOW, "ci-result"));
    assert!(run(&script, &[])?.status.success());
    for key in [
        "IDENTITY_RESULT",
        "RUST_RESULT",
        "RELEASE_RESULT",
        "MSRV_RESULT",
        "VSCODE_RESULT",
    ] {
        for value in ["", "skipped", "failure", "cancelled", "queued"] {
            assert!(
                !run(&script, &[(key, value)])?.status.success(),
                "accepted {key}={value}"
            );
        }
    }
    assert!(
        job(WORKFLOW, "ci-result").contains("if: always() && cancelled()\n        run: exit 1")
    );
    assert!(!run("exit 1", &[])?.status.success());
    for (select, result) in [
        ("SELECT_RUST", "RUST_RESULT"),
        ("SELECT_RELEASE", "RELEASE_RESULT"),
        ("SELECT_MSRV", "MSRV_RESULT"),
        ("SELECT_VSCODE", "VSCODE_RESULT"),
    ] {
        assert!(
            run(&script, &[(select, "false"), (result, "skipped")])?
                .status
                .success()
        );
        assert!(!run(&script, &[(select, "false")])?.status.success());
        let line = format!("require \"${select}\" \"${result}\"");
        assert!(script.contains(&line));
        assert!(
            run(&script.replace(&line, ":"), &[(result, "")])?
                .status
                .success(),
            "missing-child removal must expose false success"
        );
    }
    Ok(())
}
fn condition(source: &str) -> String {
    let tail = source.split_once("    if: >-\n").unwrap_or_default().1;
    tail.lines()
        .take_while(|line| line.starts_with("      "))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}
#[derive(Clone, Copy, Debug)]
struct Event<'a> {
    name: &'a str,
    action: &'a str,
    label: &'a str,
    labels: &'a [&'a str],
    // Output of the `vscode surface` job: "true", "false" or "" (the job failed).
    surface: &'a str,
}
fn predicate(
    expression: &str,
    called: bool,
    event: Event<'_>,
    selected: bool,
    identity: &str,
) -> TestResult<bool> {
    let flag = |v| if v { "true" } else { "false" };
    let mut expr=expression.replace("contains(toJSON(inputs), '\"subject_sha\"')",flag(called))
        .replace("contains(github.event.pull_request.labels.*.name, 'merge-ready')",flag(event.labels.contains(&"merge-ready")))
        .replace("github.event.action == 'labeled'",flag(event.action=="labeled"))
        .replace("github.event.label.name == 'merge-ready'",flag(event.label=="merge-ready"))
        .replace("contains(github.event.pull_request.labels.*.name, 'full-ci')",flag(event.labels.contains(&"full-ci")))
        .replace("contains(github.event.pull_request.labels.*.name, 'release-check')",flag(event.labels.contains(&"release-check")))
        .replace("contains(github.event.pull_request.labels.*.name, 'vscode')",flag(event.labels.contains(&"vscode")))
        .replace("needs.vscode-selection.outputs.selected != 'false'",flag(event.surface != "false"))
        .replace("contains(fromJSON('[\"opened\", \"synchronize\", \"reopened\"]'), github.event.action)",flag(["opened","synchronize","reopened"].contains(&event.action)))
        .replace("github.event_name",&format!("'{}'",event.name))
        .replace("github.ref", "'refs/heads/main'")
        .replace("needs.source-identity.result",&format!("'{identity}'"))
        .replace("always()","true").replace("!cancelled()","true");
    for (_, input) in JOBS {
        expr = expr.replace(&format!("inputs.{input}"), flag(selected));
    }
    assert!(
        !expr.contains("inputs.") && !expr.contains("github.") && !expr.contains("needs."),
        "untranslated {expr}"
    );
    // Translate Actions booleans to Bash comparisons, preserving the production operators.
    expr = expr
        .replace("!true", "false")
        .replace("!false", "true")
        .replace("true", "1 == 1")
        .replace("false", "1 == 0");
    let output = run(
        &format!("if [[ {expr} ]]; then exit 0; else exit 1; fi"),
        &[],
    )?;
    assert!(
        matches!(output.status.code(), Some(0 | 1)),
        "predicate syntax: {output:?}"
    );
    Ok(output.status.success())
}
#[test]
fn actual_predicates_preserve_legacy_events_and_use_only_frozen_callable_selection() -> TestResult {
    // Expected columns follow JOBS: Rust-only, release proof, MSRV, VS Code.
    // Event label is independent of the retained PR label collection.
    for (name, action, label, labels, expected) in [
        ("pull_request", "opened", "", vec![], [false; 4]),
        (
            "pull_request",
            "synchronize",
            "",
            vec!["merge-ready", "full-ci"],
            [false; 4],
        ),
        (
            "pull_request",
            "reopened",
            "",
            vec!["merge-ready", "full-ci"],
            [false; 4],
        ),
        (
            "pull_request",
            "ready_for_review",
            "",
            vec!["merge-ready", "full-ci"],
            [false; 4],
        ),
        (
            "pull_request",
            "labeled",
            "unrelated",
            vec!["merge-ready", "full-ci"],
            [false; 4],
        ),
        (
            "pull_request",
            "labeled",
            "full-ci",
            vec!["merge-ready", "full-ci"],
            [false; 4],
        ),
        (
            "pull_request",
            "labeled",
            "release-check",
            vec!["merge-ready", "release-check"],
            [false; 4],
        ),
        (
            "pull_request",
            "labeled",
            "merge-ready",
            vec!["merge-ready"],
            [true, false, false, false],
        ),
        (
            "pull_request",
            "labeled",
            "merge-ready",
            vec!["merge-ready", "full-ci"],
            [true, true, true, false],
        ),
        (
            "pull_request",
            "labeled",
            "merge-ready",
            vec!["merge-ready", "release-check"],
            [true, true, false, false],
        ),
        ("push", "", "", vec![], [true, true, false, true]),
        ("workflow_dispatch", "", "", vec![], [true; 4]),
    ] {
        let event = Event {
            name,
            action,
            label,
            labels: &labels,
            surface: "false",
        };
        for ((job_name, _), expected) in JOBS.iter().zip(expected) {
            let expression = condition(job(WORKFLOW, job_name));
            assert_eq!(
                predicate(&expression, false, event, false, "skipped")?,
                expected,
                "{job_name} {event:?}"
            );
            for selected in [true, false] {
                assert_eq!(
                    predicate(&expression, true, event, selected, "success")?,
                    selected,
                    "called {job_name} {event:?}"
                );
                assert!(!predicate(&expression, true, event, selected, "failure")?);
            }
        }
    }
    Ok(())
}
#[test]
fn ci_runs_the_extension_e2e_only_off_pull_requests_and_for_a_frozen_selection() -> TestResult {
    // #12252: a pull request's extension e2e is a job of routed-rust.yml's own run, read by
    // the Result as a `needs` result. ci.yml keeps push/dispatch and the callable lane.
    let expression = condition(job(WORKFLOW, "vscode"));
    for (action, label, labels) in [
        ("labeled", "merge-ready", &["merge-ready"][..]),
        ("labeled", "merge-ready", &["merge-ready", "vscode"][..]),
        ("labeled", "merge-ready", &["merge-ready", "full-ci"][..]),
        ("synchronize", "", &["merge-ready", "vscode"][..]),
    ] {
        let event = Event {
            name: "pull_request",
            action,
            label,
            labels,
            surface: "true",
        };
        assert!(
            !predicate(&expression, false, event, false, "skipped")?,
            "{action}/{label}/{labels:?}"
        );
    }
    let push = Event {
        name: "push",
        action: "",
        label: "",
        labels: &[],
        surface: "false",
    };
    assert!(predicate(&expression, false, push, false, "skipped")?);
    // A callable run takes its frozen selection and a successful identity check.
    let request = Event {
        name: "pull_request",
        action: "labeled",
        label: "merge-ready",
        labels: &["merge-ready"],
        surface: "true",
    };
    assert!(predicate(&expression, true, request, true, "success")?);
    assert!(!predicate(&expression, true, request, false, "success")?);
    assert!(!predicate(&expression, true, request, true, "failure")?);
    // The retired cross-workflow correlation stays gone from ci.yml.
    for retired in [
        "vscode surface",
        "vscode-selection",
        "CI merge-ready request",
    ] {
        assert!(
            !WORKFLOW.contains(retired),
            "ci.yml still carries {retired}"
        );
    }
    Ok(())
}
#[test]
fn independent_event_labels_reject_request_guard_removal() -> TestResult {
    const GUARD: &str =
        "(github.event.action == 'labeled' && github.event.label.name == 'merge-ready')";
    // The extension lane never runs for a pull request, so it has no request guard (#12252).
    for (name, _) in JOBS.iter().filter(|(name, _)| *name != "vscode") {
        let expression = condition(job(WORKFLOW, name));
        assert_eq!(expression.matches(GUARD).count(), 1, "{name}");
        let mutant = expression.replacen(GUARD, "true", 1);
        for (action, label) in [
            ("synchronize", ""),
            ("reopened", ""),
            ("labeled", "unrelated"),
        ] {
            let event = Event {
                name: "pull_request",
                action,
                label,
                labels: &["merge-ready", "full-ci"],
                surface: "false",
            };
            assert!(
                !predicate(&expression, false, event, false, "skipped")?,
                "{name} {event:?}"
            );
            assert!(
                predicate(&mutant, false, event, false, "skipped")?,
                "request guard removal must expose false admission: {name} {event:?}"
            );
        }
    }
    Ok(())
}
fn run_blocks(source: &str) -> Vec<String> {
    source
        .split("\n      - ")
        .skip(1)
        .filter_map(|step| {
            if step.contains("        run: |\n") {
                Some(body(step))
            } else if let Some(command) = step.strip_prefix("run: ") {
                Some(command.lines().next().unwrap_or_default().to_owned())
            } else {
                step.lines()
                    .find_map(|line| line.strip_prefix("        run: ").map(str::to_owned))
            }
        })
        .collect()
}
/// Steps added by a PR that are absent from the retained predecessor, allowed
/// only as an exact (job, whole run block) match so any other added or altered
/// step still fails the per-job equality below.
const PR_OWNED_STEPS: &[(&str, &str)] = &[
    (
        "release-proof",
        "cargo test -p xtask --features perl-identity reports::sarif::identity_tests",
    ),
    // #20634: nextest runs no doctests, so the lane runs them in its own step.
    (
        "rust-only-features",
        "cargo test -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --doc",
    ),
];
fn without_pr_owned_steps(job_name: &str, scripts: Vec<String>) -> Vec<String> {
    scripts
        .into_iter()
        .filter(|script| !PR_OWNED_STEPS.contains(&(job_name, script.as_str())))
        .filter(|script| !(SWAP_JOBS.contains(&job_name) && script == SWAP_HEADROOM))
        .collect()
}
#[test]
fn pr_owned_step_allowance_is_exact_and_job_scoped() {
    let step = PR_OWNED_STEPS[0].1.to_owned();
    let altered = format!("{step} --extra");
    let kept = without_pr_owned_steps("release-proof", vec![step.clone(), altered.clone()]);
    assert_eq!(kept, vec![altered.clone()]);
    assert_eq!(
        without_pr_owned_steps("other-job", vec![step.clone()]),
        vec![step]
    );
}
// #13201/#13212: the editor host must be verified before compilation and packaging.
// #16619: corepack activates the pinned npm before `npm ci` installs anything.
const VSCODE_PAYLOAD: &[&str] = &[
    "corepack enable npm",
    "npm ci",
    "hash xvfb-run Xvfb xauth 2>/dev/null || (sudo apt-get update && sudo apt-get install -y xvfb xauth)",
    "xvfb-run -a npm run setup:verify-editor",
    "npm run compile",
    "npm run package",
    "xvfb-run -a npm run test:e2e",
];

fn is_exact_vscode_payload(scripts: &[String]) -> bool {
    scripts.len() == VSCODE_PAYLOAD.len()
        && scripts
            .iter()
            .zip(VSCODE_PAYLOAD)
            .all(|(actual, expected)| actual.as_str() == *expected)
}

#[test]
fn vscode_payload_requires_every_command_in_order() {
    let actual = run_blocks(payload_job("vscode"));
    assert!(is_exact_vscode_payload(&actual));
    for (index, script) in actual.iter().enumerate() {
        let mut removed = actual.clone();
        removed.remove(index);
        assert!(!is_exact_vscode_payload(&removed), "removed {index}");

        let mut altered = actual.clone();
        altered[index].push_str(" --extra");
        assert!(!is_exact_vscode_payload(&altered), "altered {index}");

        let mut duplicated = actual.clone();
        duplicated.insert(index, script.clone());
        assert!(!is_exact_vscode_payload(&duplicated), "duplicated {index}");
    }
    for index in 0..actual.len() - 1 {
        let mut reordered = actual.clone();
        reordered.swap(index, index + 1);
        assert!(!is_exact_vscode_payload(&reordered), "reordered {index}");
    }
}

#[test]
fn feature_command_action_and_manual_denominators_are_unchanged() -> TestResult {
    for (name, _) in JOBS {
        if *name == "vscode" {
            let actual = run_blocks(payload_job(name));
            assert!(
                is_exact_vscode_payload(&actual),
                "payload {name}: actual {actual:?}; expected {VSCODE_PAYLOAD:?}"
            );
        } else {
            assert_eq!(
                without_pr_owned_steps(name, run_blocks(payload_job(name))).iter().filter(|script| !script.contains("proptest_singleton/input/Cargo.toml") && !script.contains("owner_return_pin_json_real_literal/input/Cargo.toml")).map(|script| script.replace("  [ \"${CALLED:-false}\" != true ] || return 0\n", "").replace("cargo package -p ripr --no-verify\npackage_id=\"$(cargo pkgid -p ripr)\"\npackage_version=\"${package_id##*#}\"\ntest -n \"$package_version\"\n", "cargo package -p ripr --no-verify\npackage_version=\"$(cargo pkgid -p ripr | sed 's/.*#//')\"\n").replace("cargo +1.95.0 check --locked --workspace --all-targets", "cargo check --workspace --all-targets").replace("cargo nextest run -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --profile ci", "cargo test -p ripr --locked --no-default-features --features lang-rust --no-fail-fast")).map(|script| if script.contains("unlocked-target") { "cargo publish -p ripr --dry-run".to_owned() } else { script }).collect::<Vec<_>>(),
                run_blocks(job(ORIGINAL, name)).iter().filter(|script| !script.contains("unlocked-target")).map(|script| script.replace(
                    "cargo package -p ripr --no-verify && tar xzf \"target/package/ripr-$(cargo pkgid -p ripr | sed 's/.*#//').crate\" -C \"$RUNNER_TEMP\"\ncd \"$RUNNER_TEMP/ripr-$(cargo pkgid -p ripr | sed 's/.*#//')\" && rm Cargo.lock && cargo generate-lockfile",
                    "cargo package -p ripr --no-verify\npackage_version=\"$(cargo pkgid -p ripr | sed 's/.*#//')\"\ntar xzf \"target/package/ripr-$package_version.crate\" -C \"$RUNNER_TEMP\"\ncd \"$RUNNER_TEMP/ripr-$package_version\"\nrm Cargo.lock\ncargo generate-lockfile"
                )).collect::<Vec<_>>(),
                "payload {name}"
            );
        }
        let actions = |s: &str| {
            s.lines()
                .filter(|l| l.trim_start().starts_with("- uses:"))
                .map(str::trim)
                // Mainline pins actions to a commit with the tag in a comment; the
                // retained predecessor names the tag. Compare the tag identity.
                .map(|line| match line.split_once(" # ") {
                    Some((pinned, tag))
                        if pinned
                            .rsplit_once('@')
                            .is_some_and(|(_, sha)| sha.len() == 40) =>
                    {
                        let name = pinned.rsplit_once('@').map_or(pinned, |(name, _)| name);
                        // A comment may carry the exact release (`v6.1.0`) while the
                        // predecessor names the major (`v6`); compare the major.
                        let tag = tag.trim();
                        let tag = if name == "- uses: dtolnay/rust-toolchain" && tag == "v1" {
                            // Build jobs now select 1.100.0 through generic v1.
                            // workflow_action_pins checks that exact step-local
                            // input; this retained fixture compares action roles.
                            "1.95.0"
                        } else if tag.starts_with('v') {
                            tag.split('.').next().unwrap_or(tag)
                        } else {
                            tag
                        };
                        format!("{name}@{tag}")
                    }
                    _ => line.to_owned(),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(actions(payload_job(name)), actions(job(ORIGINAL, name)));
        let child = payload_job(name);
        if name == &"vscode" {
            // The extension lane is a call of the reusable workflow (#12252).
            let call = job(WORKFLOW, name);
            assert!(
                call.contains("    needs: [source-identity]"),
                "{name} needs"
            );
            assert!(call.contains("    uses: ./.github/workflows/vscode-e2e.yml"));
            assert!(call.contains("      ref: ${{ inputs.subject_sha || github.sha }}"));
            assert!(child.contains("ref: ${{ inputs.ref || github.sha }}"));
        } else {
            assert!(child.contains("    needs: source-identity"), "{name} needs");
            assert!(child.contains("ref: ${{ inputs.subject_sha || github.sha }}"));
        }
        assert!(child.contains("persist-credentials: false"));
        // The callable qualification budget equals the retained predecessor's
        // budget for the same job; first-ever admitted runs must not fit a
        // tighter envelope than the lane they mirror.
        let timeout = |source: &str| {
            source
                .lines()
                .find_map(|line| line.trim().strip_prefix("timeout-minutes: "))
                .ok_or("timeout missing")
                .map(str::to_owned)
        };
        // #20634: the Rust-only lane could not finish within the predecessor's
        // 45 minutes (run 51703902944), so its one reviewed value is looser.
        let expected = if *name == "rust-only-features" {
            "60".to_owned()
        } else {
            timeout(job(ORIGINAL, name)).map_err(|e| e.to_string())?
        };
        assert_eq!(
            timeout(child).map_err(|e| e.to_string())?,
            expected,
            "budget {name}"
        );
    }
    assert!(WORKFLOW.contains("permissions:\n  contents: read\n"));
    assert!(!WORKFLOW.contains("continue-on-error:") && !WORKFLOW.contains("secrets:"));
    assert!(!WORKFLOW.contains("  pull_request:") && !WORKFLOW.contains("  push:"));
    assert!(WORKFLOW.contains("  workflow_dispatch:"));
    assert!(!WORKFLOW.contains("  schedule:") && !WORKFLOW.contains("merge_group:"));
    assert!(
        WORKFLOW
            .contains("needs: [source-identity, rust-only-features, release-proof, msrv, vscode]")
    );
    // The callable Rust lane must bypass event-diff pruning after the caller selected it.
    assert!(
        job(WORKFLOW, "rust-only-features")
            .contains("CALLED: ${{ contains(toJSON(inputs), '\"subject_sha\"') }}")
    );
    for step in job(WORKFLOW, "release-proof").split("\n      - ").skip(3) {
        if step.contains("release surface")
            || step.contains("release surface)")
            || step.contains("release-readiness receipts")
        {
            assert!(step.contains("contains(toJSON(inputs), '\"subject_sha\"') ||"));
        }
    }
    Ok(())
}

fn explicit_msrv_selection(source: &str) -> bool {
    let child = job(source, "msrv");
    child.contains("    env:\n      RUSTUP_TOOLCHAIN: 1.95.0\n")
        && child.matches("RUSTUP_TOOLCHAIN:").count() == 1
        && child.contains(
            "uses: dtolnay/rust-toolchain@035fceb3c12fb0c6a9461b52775e16473133e591 # 1.95.0",
        )
        && run_blocks(child)
            == [
                SWAP_HEADROOM.to_owned(),
                "cargo +1.95.0 check --locked --workspace --all-targets".to_owned(),
            ]
}

/// The 8 GB swap block of rust-test-shards.yml, for the jobs whose build of the
/// `ripr` lib tests can exhaust a hosted runner. It warns instead of failing.
const SWAP_HEADROOM: &str = r#"swapfile=/mnt/ci-swapfile-8g
if [ ! -d /mnt ]; then swapfile=/ci-swapfile-8g; fi
if sudo fallocate -l 8G "$swapfile" && sudo chmod 600 "$swapfile" && sudo mkswap "$swapfile" > /dev/null && sudo swapon "$swapfile"; then
  echo "swap enabled:"; swapon --show
else
  echo "::warning::could not enable swap; the lib-test build runs without extra headroom (#15935)"
fi
free -m"#;
const SWAP_JOBS: &[&str] = &["release-proof", "msrv"];

/// The first run block adds the swap, so every build in the job has it.
fn swap_precedes_every_build(source: &str, name: &str) -> bool {
    let scripts = run_blocks(job(source, name));
    scripts.first().map(String::as_str) == Some(SWAP_HEADROOM)
        && scripts
            .iter()
            .skip(1)
            .any(|script| script.starts_with("cargo "))
}

#[test]
fn lib_test_builds_get_swap_before_they_compile() {
    for name in SWAP_JOBS {
        assert!(swap_precedes_every_build(WORKFLOW, name), "{name}");
        let without = WORKFLOW.replace("fallocate -l 8G", "fallocate -l 1G");
        assert!(!swap_precedes_every_build(&without, name), "{name} smaller");
        let swap = "      - name: Add swap headroom for the ripr lib-test build\n";
        let late =
            job(WORKFLOW, name).replacen(swap, &format!("      - run: cargo build\n{swap}"), 1);
        let late = WORKFLOW.replace(job(WORKFLOW, name), &late);
        assert_ne!(late, WORKFLOW, "mutation must reach {name}");
        assert!(!swap_precedes_every_build(&late, name), "{name} late");
    }
}

#[test]
fn msrv_selection_cannot_follow_the_newer_build_toolchain() {
    assert!(explicit_msrv_selection(WORKFLOW));
    for (before, after) in [
        ("      RUSTUP_TOOLCHAIN: 1.95.0\n", ""),
        ("RUSTUP_TOOLCHAIN: 1.95.0", "RUSTUP_TOOLCHAIN: 1.100.0"),
        (
            "cargo +1.95.0 check --locked --workspace --all-targets",
            "cargo check --workspace --all-targets",
        ),
        (
            "cargo +1.95.0 check --locked --workspace --all-targets",
            "cargo +1.100.0 check --locked --workspace --all-targets",
        ),
        (
            "cargo +1.95.0 check --locked --workspace --all-targets",
            "cargo +1.95.0 check --workspace --all-targets",
        ),
    ] {
        let changed = WORKFLOW.replace(before, after);
        assert_ne!(changed, WORKFLOW, "mutation must reach the MSRV job");
        assert!(
            !explicit_msrv_selection(&changed),
            "accepted MSRV drift: {before} -> {after}"
        );
    }
}
#[test]
fn literal_runtime_commands_propagate_native_failure() -> TestResult {
    let stub = "cargo() { return \"$NATIVE_STATUS\"; }; npm() { return \"$NATIVE_STATUS\"; }; xvfb-run() { shift; \"$@\"; };\n";
    let mut count = 0;
    let mut early_host_checked = false;
    for (name, _) in JOBS {
        for script in run_blocks(payload_job(name)) {
            if script.starts_with("cargo ") && !script.contains('\n')
                || script.starts_with("npm ")
                || script.starts_with("xvfb-run ")
            {
                count += 1;
                assert!(run(&format!("{stub}{script}"), &[])?.status.success());
                for status in ["1", "101", "137"] {
                    assert!(
                        !run(&format!("{stub}{script}"), &[("NATIVE_STATUS", status)])?
                            .status
                            .success(),
                        "masked {script}"
                    );
                }
                if *name == "vscode" && script == "xvfb-run -a npm run setup:verify-editor" {
                    early_host_checked = true;
                }
            }
        }
    }
    assert!(
        early_host_checked,
        "early editor host was not failure-injected"
    );
    assert_eq!(count, 15, "nonempty payload denominator");
    Ok(())
}

fn binding_contract(source: &str) -> bool {
    let identity = job(source, "source-identity");
    let result = job(source, "ci-result");
    [
        "PROFILE: ${{ inputs.proof_profile }}",
        "REQUEST: ${{ inputs.request_id }}",
        "HEAD_SHA: ${{ inputs.head_sha }}",
        "BASE_SHA: ${{ inputs.base_sha }}",
        "SUBJECT: ${{ inputs.subject_sha }}",
        "TREE: ${{ inputs.subject_tree }}",
        "GENERATION: ${{ inputs.workflow_generation }}",
        "ref: ${{ inputs.subject_sha }}",
        "persist-credentials: false",
    ].iter().all(|binding| identity.contains(binding))
        && !identity.contains("continue-on-error:")
        && !identity.contains("        if:")
        && identity.contains("if: contains(toJSON(inputs), '\"subject_sha\"')")
        && source.contains("group: ${{ github.workflow }}-${{ inputs.request_id || github.event.pull_request.number || github.ref }}-${{ inputs.subject_sha || ((github.event_name == 'pull_request' && !(github.event.action == 'labeled' && github.event.label.name == 'merge-ready')) && github.run_id || 'run') }}")
        && source.contains("cancel-in-progress: ${{ !contains(toJSON(inputs), '\"subject_sha\"') && (github.event_name == 'pull_request' && github.event.action == 'labeled' && github.event.label.name == 'merge-ready') }}")
        && result.contains("if: always() && contains(toJSON(inputs), '\"subject_sha\"')")
        && result.contains("needs: [source-identity, rust-only-features, release-proof, msrv, vscode]")
        && result.contains("IDENTITY_RESULT: ${{ needs.source-identity.result }}")
        && [("RUST", "rust-only-features", "run_rust_only"), ("RELEASE", "release-proof", "run_release_proof"), ("MSRV", "msrv", "run_msrv"), ("VSCODE", "vscode", "run_vscode")].iter().all(|(variable, child, flag)| {
            let binding=format!("SELECT_{variable}: ${{{{ inputs.{flag} }}}}");
            identity.contains(&binding) && result.contains(&binding)
                && result.contains(&format!("{variable}_RESULT: ${{{{ needs.{child}.result }}}}"))
                && job(source, child).contains(&format!("needs.source-identity.result == 'success' && inputs.{flag}"))
        })
}

#[test]
fn wiring_rejects_mutable_subjects_fabricated_results_and_wrong_selections() -> TestResult {
    assert!(binding_contract(WORKFLOW));
    for (old, new) in [
        ("SUBJECT: ${{ inputs.subject_sha }}", "SUBJECT: main"),
        (
            "GENERATION: ${{ inputs.workflow_generation }}",
            "GENERATION: main",
        ),
        ("ref: ${{ inputs.subject_sha }}", "ref: main"),
        ("persist-credentials: false", "persist-credentials: true"),
        (
            "RUST_RESULT: ${{ needs.rust-only-features.result }}",
            "RUST_RESULT: success",
        ),
        (
            "SELECT_RELEASE: ${{ inputs.run_release_proof }}",
            "SELECT_RELEASE: false",
        ),
        (
            "needs.source-identity.result == 'success' && inputs.run_msrv",
            "inputs.run_msrv",
        ),
        (
            "needs: [source-identity, rust-only-features, release-proof, msrv, vscode]",
            "needs: [source-identity, rust-only-features, release-proof, msrv]",
        ),
        (
            "Verify exact admitted source\n",
            "Verify exact admitted source\n        if: false\n",
        ),
    ] {
        assert!(WORKFLOW.contains(old), "control must reach source");
        assert!(
            !binding_contract(&WORKFLOW.replace(old, new)),
            "accepted {old}"
        );
    }
    Ok(())
}

#[test]
fn selected_rust_runtime_cannot_be_pruned_by_event_diff_or_missing_history() -> TestResult {
    let detector = job(WORKFLOW, "rust-only-features")
        .split_once("      - uses: dtolnay")
        .unwrap_or_default()
        .0;
    let script = body(detector);
    for event in ["pull_request", "workflow_dispatch", "push"] {
        // If CALLED were ignored, git failure would widen too: require Git never be read.
        let source = format!("git() {{ echo called-git >&2; return 93; }};\n{script}");
        let output = run(
            &source,
            &[
                ("CALLED", "true"),
                ("EVENT_NAME", event),
                ("GITHUB_OUTPUT", "/dev/stdout"),
            ],
        )?;
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("rust=true"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("called-git"));
    }
    Ok(())
}

#[test]
fn unlocked_install_and_readiness_preserve_each_native_failure() -> TestResult {
    let stub = r#"
        cargo() {
          local stage="$1"
          printf 'reached:cargo-%s\n' "$stage" >&2
          if [[ "$stage" == pkgid && "$PKGID_STDOUT" != empty ]]; then printf 'ripr#0.11.0\n'; fi
          [[ "$FAIL_COMMAND" != "cargo-$stage" ]] || return 47
        }
        tar() { echo reached:tar >&2; [[ "$FAIL_COMMAND" != tar ]]; }
        cd() { echo reached:cd >&2; [[ "$FAIL_COMMAND" != cd ]]; }
        rm() { echo reached:rm >&2; [[ "$FAIL_COMMAND" != rm ]]; }
    "#;
    for (name, commands) in [
        (
            "Publish dry-run",
            &[
                "cargo-xtask",
                "cargo-pkgid",
                "tar",
                "cd",
                "rm",
                "cargo-generate-lockfile",
                "cargo-check",
            ][..],
        ),
        ("Release readiness", &["cargo-pkgid", "cargo-xtask"][..]),
    ] {
        let step = named_step(WORKFLOW, "release-proof", name);
        let shell = effective_shell(WORKFLOW, "release-proof", step)?;
        let script = format!("{stub}\n{}", body(step));
        assert!(
            run_with_shell(shell, &script, &[("FAIL_COMMAND", "")])?
                .status
                .success(),
            "positive setup: {name}"
        );
        for command in commands {
            let output = run_with_shell(shell, &script, &[("FAIL_COMMAND", command)])?;
            assert!(!output.status.success(), "masked {name}/{command}");
            let trace = String::from_utf8(output.stderr)?;
            assert!(
                trace.contains(&format!("reached:{command}")),
                "did not reach {name}/{command}"
            );
        }
        for stdout in ["valid", "empty"] {
            let output = run_with_shell(
                shell,
                &script,
                &[("FAIL_COMMAND", "cargo-pkgid"), ("PKGID_STDOUT", stdout)],
            )?;
            assert_eq!(
                output.status.code(),
                Some(47),
                "pkgid native status: {name}/{stdout}"
            );
            let trace = String::from_utf8(output.stderr)?;
            assert!(trace.contains("reached:cargo-pkgid"));
            // Commands after the pkgid call in this step. The publish step's
            // own xtask rehearsal runs before pkgid, so it is not downstream.
            let downstream_commands: &[&str] = if name == "Publish dry-run" {
                &[
                    "reached:tar",
                    "reached:cd",
                    "reached:rm",
                    "reached:cargo-generate-lockfile",
                    "reached:cargo-check",
                ]
            } else {
                &["reached:cargo-xtask"]
            };
            for downstream in downstream_commands {
                assert!(
                    !trace.contains(downstream),
                    "ran {downstream} after pkgid failed: {name}"
                );
            }
        }
    }
    // Original payload's package/cd masking remains a separate known-wrong control.
    let prior = named_step(ORIGINAL, "release-proof", "Unlocked install resolution");
    for command in ["cargo-package", "cd"] {
        assert!(
            run_with_shell(
                effective_shell(ORIGINAL, "release-proof", prior)?,
                &format!("{stub}\n{}", body(prior)),
                &[("FAIL_COMMAND", command)]
            )?
            .status
            .success()
        );
    }
    Ok(())
}

#[test]
fn effective_shell_precedence_matches_the_actual_workflow_declarations() -> TestResult {
    assert!(
        run_with_shell(WorkflowShell::ImplicitBash, "false | true", &[])?
            .status
            .success()
    );
    assert!(
        !run_with_shell(WorkflowShell::Bash, "false | true", &[])?
            .status
            .success()
    );
    let scope = "jobs:\n  release-proof:\n    steps:\n";
    assert_eq!(
        effective_shell(scope, "release-proof", "")?,
        WorkflowShell::ImplicitBash
    );
    let workflow_default = format!("defaults:\n  run:\n    shell: bash\n{scope}");
    assert_eq!(
        effective_shell(&workflow_default, "release-proof", "")?,
        WorkflowShell::Bash
    );
    let job_default =
        "jobs:\n  release-proof:\n    defaults:\n      run:\n        shell: bash\n    steps:\n";
    assert_eq!(
        effective_shell(job_default, "release-proof", "")?,
        WorkflowShell::Bash
    );
    let conflicting_job = format!("defaults:\n  run:\n    shell: unsupported\n{job_default}");
    assert_eq!(
        effective_shell(&conflicting_job, "release-proof", "")?,
        WorkflowShell::Bash
    );
    let unsupported_job = job_default.replace("shell: bash", "shell: unsupported");
    let error = effective_shell(&unsupported_job, "release-proof", "")
        .err()
        .ok_or("unsupported shell must refuse")?;
    assert!(error.to_string().contains("Unmodelled workflow shell"));
    assert_eq!(
        effective_shell(&unsupported_job, "release-proof", "        shell: bash\n")?,
        WorkflowShell::Bash
    );
    Ok(())
}

#[test]
fn removing_the_declared_shell_reproduces_masked_pkgid_failures() -> TestResult {
    let implicit = WORKFLOW.replace("        shell: bash\n", "");
    let stub = r#"
        cargo() {
          echo "reached:$1" >&2
          if [[ "$1" == pkgid ]]; then printf 'ripr#0.11.0\n'; return 47; fi
        }
        tar() { return 0; }
        cd() { return 0; }
        rm() { return 0; }
    "#;
    // The publish step's unlocked-install tail assigns `cargo pkgid`
    // directly, so even the implicit shell fails closed there; the readiness
    // pipeline through `sed` still masks a pkgid failure without pipefail.
    for (name, downstream, masked) in [
        ("Publish dry-run", "reached:check", false),
        ("Release readiness", "reached:xtask", true),
    ] {
        let step = named_step(&implicit, "release-proof", name);
        let shell = effective_shell(&implicit, "release-proof", step)?;
        assert_eq!(shell, WorkflowShell::ImplicitBash);
        let output = run_with_shell(shell, &format!("{stub}\n{}", body(step)), &[])?;
        assert_eq!(
            output.status.success(),
            masked,
            "missing-shell control for {name}"
        );
        assert_eq!(
            String::from_utf8(output.stderr)?.contains(downstream),
            masked,
            "downstream for {name}"
        );
    }
    Ok(())
}

#[test]
fn release_steps_preserve_manual_semantics_and_ignore_labels_on_calls() -> TestResult {
    let release = job(WORKFLOW, "release-proof");
    let mut count = 0;
    for step in release.split("\n      - ") {
        if let Some(expr) = step
            .lines()
            .find_map(|line| line.strip_prefix("        if: "))
        {
            count += 1;
            for event in ["pull_request", "push", "workflow_dispatch"] {
                for label in ["", "full-ci", "release-check", "unrelated"] {
                    let expected = event == "push" || ["full-ci", "release-check"].contains(&label);
                    let labels = [label];
                    let context = Event {
                        name: event,
                        action: "labeled",
                        label: "unrelated",
                        labels: &labels,
                        surface: "false",
                    };
                    assert_eq!(
                        predicate(expr, false, context, false, "skipped")?,
                        expected,
                        "{event}/{label}"
                    );
                    assert!(predicate(expr, true, context, true, "success")?);
                }
            }
        }
    }
    assert_eq!(count, 4, "three release steps and receipt upload");
    Ok(())
}

#[test]
fn callable_and_manual_leaf_rejects_development_event_reactivation() -> TestResult {
    let subscribed = |source: &str, event: &str| {
        source
            .split_once("on:\n")
            .unwrap_or_default()
            .1
            .split_once("\npermissions:")
            .unwrap_or_default()
            .0
            .lines()
            .any(|line| line == format!("  {event}:"))
    };
    for (_state, event) in [
        ("Draft open", "pull_request"),
        ("open", "pull_request"),
        ("push", "push"),
        ("Ready", "pull_request"),
        ("unrelated label", "pull_request"),
    ] {
        assert!(
            !subscribed(WORKFLOW, event),
            "development must not allocate auxiliary workflows"
        );
        let restored = WORKFLOW.replacen("on:\n", &format!("on:\n  {event}:\n"), 1);
        assert!(subscribed(&restored, event));
        assert!(
            !repo_policy::workflow_lifecycle::violations(".github/workflows/ci.yml", &restored)
                .is_empty()
        );
    }
    assert!(subscribed(WORKFLOW, "workflow_call"));
    assert!(subscribed(WORKFLOW, "workflow_dispatch"));
    assert!(!subscribed(WORKFLOW, "schedule"));
    assert!(!subscribed(WORKFLOW, "merge_group"));
    assert!(!subscribed(WORKFLOW, "pull_request_target"));
    assert!(
        !WORKFLOW.contains("ready_for_review"),
        "Ready was not an original trigger"
    );
    Ok(())
}
