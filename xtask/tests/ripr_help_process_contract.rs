//! Native controls for the bounded help-proof adapter, separate from guide counts.

#[path = "common/ripr_help.rs"]
pub mod ripr_help;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FIXTURE_ROLE: &str = "RIPR_HELP_PROCESS_FIXTURE_ROLE";
const FIXTURE_ROOT: &str = "RIPR_HELP_PROCESS_FIXTURE_ROOT";
const BUDGET: Duration = Duration::from_secs(8);

fn fixture_command(root: &Path, role: &str) -> Result<Command, String> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command
        .args([
            "--exact",
            "timeout_reaps_primary_and_terminates_descendant",
            "--nocapture",
        ])
        .env(FIXTURE_ROLE, role)
        .env(FIXTURE_ROOT, root)
        .current_dir(root);
    Ok(command)
}

fn fixture(role: &str) -> Result<(), String> {
    let root = PathBuf::from(std::env::var_os(FIXTURE_ROOT).ok_or("fixture root missing")?);
    if role == "partial-packed" {
        let result = ripr_help::candidate_binary_using(|command| {
            assert_eq!(command.get_program(), "python3");
            assert_eq!(command.get_args().last(), Some("select-guide".as_ref()));
            Err("packed selector refused".into())
        });
        assert_eq!(result, Err("packed selector refused".to_string()));
        println!("refused without Cargo");
        return Ok(());
    }
    if role == "answer" {
        println!("answered");
        return Ok(());
    }
    if role == "stall_always" {
        std::thread::sleep(Duration::from_secs(25));
        return Ok(());
    }
    if role == "stall_once" {
        // The first attempt stalls past the budget; the retry answers at once.
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("stall_once.started"))
            .is_ok()
        {
            std::thread::sleep(Duration::from_secs(25));
        }
        println!("answered after a stall");
        return Ok(());
    }
    let mut marker = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(format!("{role}.pid")))
        .map_err(|e| e.to_string())?;
    writeln!(marker, "{}", std::process::id()).map_err(|e| e.to_string())?;
    // Raw child spawn deliberately inherits the adapter's group/Job Object.
    // The fixture's safety exit bounds a broken-containment negative control.
    let mut descendant = if role == "primary" {
        Some(
            fixture_command(&root, "descendant")?
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?,
        )
    } else if role == "descendant" || role == "single" {
        None
    } else {
        return Err(format!("unknown fixture role: {role}"));
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(25) {
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(child) = &mut descendant {
        child.kill().map_err(|e| e.to_string())?;
        child.wait().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Absent,
    #[cfg(unix)]
    Zombie,
    Live,
}

fn state(pid: u32) -> Result<State, String> {
    #[cfg(unix)]
    let mut command = Command::new("ps");
    #[cfg(unix)]
    command.args(["-o", "stat=", "-p", &pid.to_string()]);
    #[cfg(windows)]
    let mut command = Command::new("tasklist");
    #[cfg(windows)]
    command.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
    let output = ripr_help::capture_with_cleanup(command, Duration::from_secs(2), true, |_, _| {})?;
    let text = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        if output.status.code() == Some(1) && text.trim().is_empty() && output.stderr.is_empty() {
            return Ok(State::Absent);
        }
        if !output.status.success() || text.trim().is_empty() {
            return Err(format!("ps failed for owned PID {pid}: {output:?}"));
        }
        if text.trim().starts_with('Z') {
            Ok(State::Zombie)
        } else {
            Ok(State::Live)
        }
    }
    #[cfg(windows)]
    {
        if !output.status.success() {
            return Err(format!("tasklist failed for owned PID {pid}: {output:?}"));
        }
        if text.lines().any(|line| {
            line.split(',')
                .nth(1)
                .is_some_and(|value| value.trim_matches('"') == pid.to_string())
        }) {
            Ok(State::Live)
        } else {
            Ok(State::Absent)
        }
    }
}

/// Descendants are terminated by the group signal but exit asynchronously, so a
/// single probe straight after cleanup can still read the dying process as
/// Live. Poll until it leaves Live; a genuinely leaked descendant stays Live
/// through the whole deadline and is still reported.
const SETTLE: Duration = Duration::from_secs(5);

fn settled_state(pid: u32) -> Result<State, String> {
    let start = Instant::now();
    loop {
        let actual = state(pid)?;
        if actual != State::Live || start.elapsed() >= SETTLE {
            return Ok(actual);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn marker(root: &Path, role: &str) -> Option<u32> {
    std::fs::read_to_string(root.join(format!("{role}.pid")))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn observe(root: &Path, roles: &[&str]) -> Result<Vec<u32>, String> {
    let start = Instant::now();
    loop {
        let pids: Option<Vec<u32>> = roles.iter().map(|role| marker(root, role)).collect();
        if let Some(pids) = pids {
            if pids
                .iter()
                .any(|pid| *pid == 0 || *pid == std::process::id())
            {
                return Err(format!("invalid owned fixture PIDs: {pids:?}"));
            }
            for pid in &pids {
                if state(*pid)? != State::Live {
                    return Err(format!("fixture PID {pid} was not live before timeout"));
                }
            }
            return Ok(pids);
        }
        if start.elapsed() >= SETTLE {
            return Err("fixture readiness deadline exceeded".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Emergency<'a> {
    root: &'a Path,
    roles: &'a [&'a str],
}
impl Drop for Emergency<'_> {
    fn drop(&mut self) {
        for role in self.roles {
            if let Some(pid) = marker(self.root, role)
                && pid != 0
                && pid != std::process::id()
                && matches!(state(pid), Ok(State::Live))
            {
                #[cfg(unix)]
                let mut command = Command::new("kill");
                #[cfg(unix)]
                command.args(["-KILL", "--", &pid.to_string()]);
                #[cfg(windows)]
                let mut command = Command::new("taskkill");
                #[cfg(windows)]
                command.args(["/PID", &pid.to_string(), "/F"]);
                if let Err(error) = ripr_help::capture_with_cleanup(
                    command,
                    Duration::from_secs(2),
                    true,
                    |_, _| {},
                ) {
                    eprintln!("emergency cleanup of owned fixture {pid} failed: {error}");
                }
            }
        }
    }
}

fn timeout_control(
    descendant: bool,
    group_error: bool,
    reap_error: bool,
) -> Result<String, String> {
    let scratch = ripr_help::Scratch::new("help-process-control")?;
    let roles: &[&str] = if descendant {
        &["primary", "descendant"]
    } else {
        &["single"]
    };
    let _emergency = Emergency {
        root: &scratch.0,
        roles,
    };
    let command = fixture_command(&scratch.0, roles[0])?;
    std::thread::scope(|scope| {
        let observer = scope.spawn(|| observe(&scratch.0, roles));
        let start = Instant::now();
        let mut real_cleanup = None;
        let result = ripr_help::capture_with_cleanup(command, BUDGET, true, |group, reap| {
            real_cleanup = Some((group.clone(), reap.clone()));
            if group_error {
                *group = Err("injected group cleanup failure".into());
            }
            if reap_error {
                *reap = Err("injected reap failure".into());
            }
        });
        // Join on every outcome, including setup/error and unexpected success.
        let observed = observer.join().map_err(|panic_payload| {
            let detail = panic_payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| panic_payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic payload");
            format!("PID observer panicked: {detail}")
        })?;
        let pids = observed?;
        if start.elapsed() >= Duration::from_secs(18) {
            return Err("timeout control exceeded its return bound".into());
        }
        if real_cleanup != Some((Ok(()), Ok(()))) {
            return Err(format!(
                "real cleanup attempts did not both succeed: {real_cleanup:?}"
            ));
        }
        for (index, pid) in pids.iter().enumerate() {
            let actual = if index == 0 {
                // The primary is waited by cleanup itself: it must be Absent now.
                state(*pid)?
            } else {
                settled_state(*pid)?
            };
            if actual == State::Live || (index == 0 && actual != State::Absent) {
                return Err(format!(
                    "owned PID {pid} persisted after cleanup: {actual:?}"
                ));
            }
            eprintln!("owned fixture PID {pid}: live before timeout, {actual:?} after cleanup");
        }
        result
            .err()
            .ok_or_else(|| "fixture completed instead of reaching timeout".into())
    })
}

#[test]
fn timeout_reaps_primary_and_terminates_descendant() -> Result<(), String> {
    if let Ok(role) = std::env::var(FIXTURE_ROLE) {
        return fixture(&role);
    }
    let error = timeout_control(true, false, false)?;
    if !error.contains("help proof command exceeded 8s") || !error.contains("Ok(None)") {
        return Err(format!("primary timeout observation missing: {error}"));
    }
    Ok(())
}

#[test]
fn timeout_retains_primary_and_every_cleanup_error() -> Result<(), String> {
    let mut failures = Vec::new();
    // Each control waits out the whole budget in its own scratch root with
    // its own fixture process, so the three waits run side by side.
    let controls = [(true, false), (false, true), (true, true)];
    let outcomes = std::thread::scope(|scope| {
        let running =
            controls.map(|(group, reap)| scope.spawn(move || timeout_control(false, group, reap)));
        running.map(|control| {
            control
                .join()
                .map_err(|_panic| "timeout control thread panicked".to_string())
        })
    });
    for ((group, reap), outcome) in controls.into_iter().zip(outcomes) {
        let error = outcome??;
        if !error.contains("help proof command exceeded 8s")
            || !error.contains("Ok(None)")
            || (group && !error.contains("injected group cleanup failure"))
            || (reap && !error.contains("injected reap failure"))
        {
            failures.push(format!("group={group}, reap={reap}: {error}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn counted_fixture(
    root: &Path,
    role: &'static str,
    spawns: &std::cell::Cell<u32>,
) -> impl FnMut() -> Result<Command, String> {
    move || {
        spawns.set(spawns.get() + 1);
        fixture_command(root, role)
    }
}

#[test]
fn a_stalled_help_command_is_retried_once_with_the_longer_budget() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("help-stall-retry")?;
    let records = ripr_help::Scratch::new("help-stall-retry-records")?;
    let spawns = std::cell::Cell::new(0);
    let output = ripr_help::capture_retrying_a_stall(
        counted_fixture(&scratch.0, "stall_once", &spawns),
        Duration::from_secs(2),
        BUDGET,
        Some(&records.0),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if spawns.get() != 2 || !output.status.success() || !stdout.contains("answered after a stall") {
        return Err(format!(
            "stall retry did not answer on its second spawn: spawns={}, {output:?}",
            spawns.get()
        ));
    }
    // #19761: the recovery leaves exactly one record a passing run keeps.
    let written = recovery_records(&records.0)?;
    let [record] = written.as_slice() else {
        return Err(format!("expected one recovery record, got {written:?}"));
    };
    if record["route"] != "help_retry_recovered"
        || record["first_attempt_outcome"]
            != "help proof command exceeded 2s or could not be observed: Ok(None)"
        || !record["first_attempt_elapsed_seconds"]
            .as_f64()
            .is_some_and(|seconds| seconds >= 2.0)
        || !record["retry_elapsed_seconds"].is_f64()
        || !record["retry_exit_status"]
            .as_str()
            .is_some_and(|status| status.ends_with(": 0"))
    {
        return Err(format!("unexpected recovery record: {record}"));
    }
    Ok(())
}

#[test]
fn a_help_command_that_stalls_twice_fails_naming_both_attempts() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("help-stall-twice")?;
    let spawns = std::cell::Cell::new(0);
    let records = ripr_help::Scratch::new("help-stall-twice-records")?;
    let result = ripr_help::capture_retrying_a_stall(
        counted_fixture(&scratch.0, "stall_always", &spawns),
        Duration::from_secs(1),
        Duration::from_secs(2),
        Some(&records.0),
    );
    // A retry that also stalls fails with both attempts named; it is no
    // recovery, so it leaves no record.
    let written = recovery_records(&records.0)?;
    if !written.is_empty() {
        return Err(format!("a failed retry left recovery records: {written:?}"));
    }
    let error = match result {
        Err(error) => error,
        Ok(output) => return Err(format!("a twice-stalled command answered: {output:?}")),
    };
    if spawns.get() != 2
        || !error.starts_with("help proof command exceeded 2s or could not be observed: Ok(None)")
        || !error.contains("this was the one retry")
        || !error.contains("(help proof command exceeded 1s or could not be observed: Ok(None))")
    {
        return Err(format!("spawns={}: {error}", spawns.get()));
    }
    Ok(())
}

#[test]
fn a_help_command_that_exits_is_not_retried() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("help-no-retry")?;
    let spawns = std::cell::Cell::new(0);
    // An unknown role makes the fixture test fail at once with a non-zero exit.
    let records = ripr_help::Scratch::new("help-no-retry-records")?;
    let output = ripr_help::capture_retrying_a_stall(
        counted_fixture(&scratch.0, "unknown-role", &spawns),
        BUDGET,
        BUDGET,
        Some(&records.0),
    )?;
    if spawns.get() != 1 || output.status.success() {
        return Err(format!(
            "an exited command was retried or succeeded: spawns={}, {output:?}",
            spawns.get()
        ));
    }
    let written = recovery_records(&records.0)?;
    if !written.is_empty() {
        return Err(format!(
            "a first-attempt exit left recovery records: {written:?}"
        ));
    }
    Ok(())
}

/// The JSON recovery records under `dir` (#19761).
fn recovery_records(dir: &Path) -> Result<Vec<serde_json::Value>, String> {
    let mut records = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        records.push(
            serde_json::from_slice(&bytes)
                .map_err(|error| format!("{}: {error}", path.display()))?,
        );
    }
    Ok(records)
}

#[test]
fn missing_command_names_spawn_boundary_without_environment() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("help-missing-command")?;
    let program = scratch.0.join("missing-program");
    let mut command = Command::new(&program);
    command
        .arg("--control")
        .current_dir(&scratch.0)
        .env("DIAGNOSTIC_SECRET", "must-not-appear");
    let mut observed_cleanup = false;
    let error = ripr_help::capture_with_cleanup(command, Duration::from_secs(1), true, |_, _| {
        observed_cleanup = true;
    })
    .err()
    .ok_or("missing command unexpectedly ran")?;
    for expected in [
        "spawn owned command".into(),
        format!("{program:?}"),
        "--control".into(),
        format!("cwd=Some({:?})", scratch.0),
        "scratch=".into(),
        "kind=NotFound".into(),
        "raw_os_error=Some(".into(),
    ] {
        if !error.contains(&expected) {
            return Err(format!("missing {expected:?}: {error}"));
        }
    }
    if observed_cleanup || error.contains("DIAGNOSTIC_SECRET") || error.contains("must-not-appear")
    {
        return Err(format!(
            "spawn setup invoked cleanup observer or exposed environment: {error}"
        ));
    }
    Ok(())
}

fn guide_file(root: &Path, relative: &str, contents: &str) -> Result<PathBuf, String> {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().ok_or("guide fixture file has no parent")?)
        .map_err(|error| error.to_string())?;
    std::fs::write(&path, contents).map_err(|error| error.to_string())?;
    Ok(path)
}

fn prepared_guide_path(root: &Path) -> PathBuf {
    root.join("target/guide-candidate/debug")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn guide_routes_preserve_cargo_arguments_and_validate_each_consumer() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("guide-candidate-routes")?;
    let prepared = prepared_guide_path(&scratch.0);
    guide_file(
        &scratch.0,
        &format!(
            "target/guide-candidate/debug/ripr{}",
            std::env::consts::EXE_SUFFIX
        ),
        "path identity is not freshness evidence",
    )?;
    let alias = prepared
        .parent()
        .ok_or("prepared fixture has no parent")?
        .join("../debug")
        .join(prepared.file_name().ok_or("prepared fixture has no name")?);
    for supplied in [None, Some(prepared.as_os_str()), Some(alias.as_os_str())] {
        let mut expected: Vec<std::ffi::OsString> = [
            "build",
            "-p",
            "ripr",
            "--bin",
            "ripr",
            "--locked",
            "--offline",
            "--message-format=json",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        if supplied.is_some() {
            expected.push("--target-dir".into());
            // The guide spells its target directory the way this host spells a
            // path; a mixed-separator expectation stopped Windows (#17055).
            expected.push(
                scratch
                    .0
                    .join("target")
                    .join("guide-candidate")
                    .into_os_string(),
            );
        }
        // Re-enter without the process-local OnceLock, as independent nextest
        // consumers do. Neither a valid path nor a prior call can skip Cargo.
        for _ in 0..2 {
            let mut calls = 0;
            let result = ripr_help::build_candidate(&scratch.0, supplied, |command| {
                calls += 1;
                assert_eq!(command.get_program(), std::ffi::OsStr::new(env!("CARGO")));
                assert_eq!(command.get_current_dir(), Some(scratch.0.as_path()));
                assert_eq!(
                    command
                        .get_args()
                        .map(std::ffi::OsStr::to_os_string)
                        .collect::<Vec<_>>(),
                    expected
                );
                assert!(command.get_envs().any(|(key, value)| {
                    key == "RUSTUP_AUTO_INSTALL" && value == Some(std::ffi::OsStr::new("0"))
                }));
                Err("observed required Cargo validation".into())
            });
            assert_eq!(calls, 1);
            assert_eq!(result, Err("observed required Cargo validation".into()));
        }
    }
    Ok(())
}

#[test]
fn partial_packed_guide_inputs_never_request_a_build() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("partial-packed")?;
    let markers = [
        "RIPR_PACKED_TEST_PARTITION",
        "RIPR_PACKED_CLI_SHA256",
        "RIPR_PACKED_PARTITION_TMP",
    ];
    for marker in markers {
        let mut child = fixture_command(&scratch.0, "partial-packed")?;
        for key in markers {
            child.env_remove(key);
        }
        child
            .env_remove("RIPR_GUIDE_CANDIDATE_BINARY")
            .env(marker, "present");
        let output = ripr_help::require_success(ripr_help::run(child)?, marker)?;
        assert!(String::from_utf8_lossy(&output.stdout).contains("refused without Cargo"));
    }
    Ok(())
}

#[test]
fn guide_candidate_refuses_missing_or_foreign_prepared_paths_before_cargo() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("guide-candidate-identity")?;
    let missing = scratch.0.join("missing-ripr");
    let foreign = guide_file(&scratch.0, "other-checkout/ripr", "foreign candidate")?;
    for (path, diagnostic) in [
        (&missing, "but that file does not exist"),
        (&foreign, "but the expected candidate binary"),
    ] {
        let mut cargo_calls = 0;
        let error = ripr_help::build_candidate(&scratch.0, Some(path.as_os_str()), |_| {
            cargo_calls += 1;
            Err("unexpected Cargo execution in invalid-path control".to_string())
        })
        .err()
        .ok_or("invalid prepared identity was accepted")?;
        assert_eq!(cargo_calls, 0, "invalid prepared identity reached Cargo");
        assert!(error.contains(diagnostic), "{error}");
    }
    guide_file(
        &scratch.0,
        &format!(
            "target/guide-candidate/debug/ripr{}",
            std::env::consts::EXE_SUFFIX
        ),
        "this checkout's candidate",
    )?;
    let mut cargo_calls = 0;
    let error = ripr_help::build_candidate(&scratch.0, Some(foreign.as_os_str()), |_| {
        cargo_calls += 1;
        Err("unexpected Cargo execution in foreign-path control".to_string())
    })
    .err()
    .ok_or("foreign prepared identity was accepted")?;
    assert_eq!(cargo_calls, 0, "foreign prepared identity reached Cargo");
    assert!(error.contains("binary for this workspace is"), "{error}");
    Ok(())
}

#[test]
fn guide_candidate_requires_one_cargo_artifact_matching_the_prepared_path() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("guide-candidate-artifacts")?;
    let expected = guide_file(&scratch.0, "expected-ripr", "candidate")?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let foreign = guide_file(&scratch.0, "foreign-ripr", "other candidate")?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let artifact = |path: &Path| {
        serde_json::json!({
            "reason": "compiler-artifact",
            "target": {"name": "ripr", "kind": ["bin"]},
            "executable": path,
        })
        .to_string()
    };
    let selected = artifact(&expected);
    assert_eq!(
        ripr_help::cargo_selected_executable(selected.as_bytes(), Some(&expected))?,
        expected
    );
    let wrong = artifact(&foreign);
    let error = ripr_help::cargo_selected_executable(wrong.as_bytes(), Some(&expected))
        .err()
        .ok_or("Cargo's foreign artifact replaced the prepared candidate")?;
    assert!(
        error.contains("instead of the prepared guide candidate"),
        "{error}"
    );
    for (output, count) in [
        (String::new(), 0),
        (format!("{selected}\n{wrong}\n"), 2),
        ("{\"reason\":\"build-finished\",\"success\":true}".into(), 0),
    ] {
        let error = ripr_help::cargo_selected_executable(output.as_bytes(), Some(&expected))
            .err()
            .ok_or("missing or ambiguous Cargo candidate was accepted")?;
        assert!(
            error.contains(&format!("Cargo selected {count} ripr executables")),
            "{error}"
        );
    }
    Ok(())
}

fn guide_cargo_fixture() -> Result<ripr_help::Scratch, String> {
    let scratch = ripr_help::Scratch::new("guide-candidate-cargo")?;
    guide_file(
        &scratch.0,
        "Cargo.toml",
        concat!(
            "[workspace]\n[package]\nname = \"ripr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            "[features]\ndefault = [\"default-marker\"]\ndefault-marker = []\noptional-marker = []\n",
        ),
    )?;
    guide_file(
        &scratch.0,
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"ripr\"\nversion = \"0.0.0\"\n",
    )?;
    guide_source(&scratch.0, "before")?;
    Ok(scratch)
}

fn guide_source(root: &Path, marker: &str) -> Result<(), String> {
    guide_file(
        root,
        "src/main.rs",
        &format!(
            concat!(
                "#[cfg(not(feature = \"default-marker\"))]\ncompile_error!(\"default feature missing\");\n",
                "#[cfg(feature = \"optional-marker\")]\ncompile_error!(\"all-features changed the candidate\");\n",
                "fn main() {{ println!({marker:?}); }}\n",
            ),
            marker = marker,
        ),
    )?;
    Ok(())
}

fn run_guide_cargo(root: &Path, mut command: Command) -> Result<std::process::Output, String> {
    // Only this owned, dependency-free fixture overrides its Cargo environment.
    // The ordinary route must honor Cargo's target choice, while an explicit
    // prepared route must select its private target even with this ambient one.
    command
        .env("CARGO_TARGET_DIR", root.join("ordinary-target"))
        .env("CARGO_BUILD_BUILD_DIR", root.join("build"))
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("CARGO_BUILD_TARGET")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER");
    ripr_help::run(command)
}

fn guide_marker(binary: &Path) -> Result<String, String> {
    let command = Command::new(binary);
    let output = ripr_help::require_success(ripr_help::run(command)?, "guide fixture binary")?;
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

#[test]
fn ordinary_guide_candidate_retains_cargo_target_selection() -> Result<(), String> {
    let scratch = guide_cargo_fixture()?;
    let candidate = ripr_help::build_candidate(&scratch.0, None, |command| {
        run_guide_cargo(&scratch.0, command)
    })?;
    let expected = scratch
        .0
        .join("ordinary-target/debug")
        .join(format!("ripr{}", std::env::consts::EXE_SUFFIX))
        .canonicalize()
        .map_err(|error| error.to_string())?;
    assert_eq!(candidate, expected);
    assert_eq!(guide_marker(&candidate)?, "before\n");
    assert!(!scratch.0.join("target/guide-candidate").exists());
    Ok(())
}

#[test]
fn prepared_guide_consumers_refresh_source_and_refuse_a_failed_rebuild() -> Result<(), String> {
    let scratch = guide_cargo_fixture()?;
    let prepared = guide_file(
        &scratch.0,
        &format!(
            "target/guide-candidate/debug/ripr{}",
            std::env::consts::EXE_SUFFIX
        ),
        "an existing path must never bypass Cargo",
    )?;
    let mut freshness = Vec::new();
    for marker in ["before", "before", "after source change"] {
        if marker != "before" {
            guide_source(&scratch.0, marker)?;
        }
        let mut calls = 0;
        let candidate =
            ripr_help::build_candidate(&scratch.0, Some(prepared.as_os_str()), |command| {
                calls += 1;
                let output = run_guide_cargo(&scratch.0, command)?;
                for line in output
                    .stdout
                    .split(|byte| *byte == b'\n')
                    .filter(|line| !line.is_empty())
                {
                    let value: serde_json::Value =
                        serde_json::from_slice(line).map_err(|error| error.to_string())?;
                    if value["reason"] == "compiler-artifact" && value["target"]["name"] == "ripr" {
                        freshness.push(
                            value["fresh"]
                                .as_bool()
                                .ok_or("Cargo artifact omitted freshness")?,
                        );
                    }
                }
                Ok(output)
            })?;
        assert_eq!(calls, 1);
        assert_eq!(
            candidate,
            prepared.canonicalize().map_err(|error| error.to_string())?
        );
        assert_eq!(guide_marker(&candidate)?, format!("{marker}\n"));
    }
    assert_eq!(freshness, [false, true, false]);
    assert!(!scratch.0.join("ordinary-target").exists());
    guide_file(
        &scratch.0,
        "src/main.rs",
        "compile_error!(\"guide rebuild must fail\");\n",
    )?;
    let error = ripr_help::build_candidate(&scratch.0, Some(prepared.as_os_str()), |command| {
        run_guide_cargo(&scratch.0, command)
    })
    .err()
    .ok_or("stale same-path binary was accepted after Cargo failed")?;
    assert!(prepared.is_file(), "the stale-path witness disappeared");
    assert!(error.contains("candidate ripr build failed"), "{error}");
    assert!(error.contains("guide rebuild must fail"), "{error}");
    Ok(())
}

#[test]
fn guide_prepared_help_scope_excludes_product_actions_and_extra_arguments() {
    for args in [
        &[][..],
        &["--help"][..],
        &["doctor", "--help"][..],
        &["calibrate", "cargo-mutants", "--help"][..],
        &["check", "--help", "--all"][..],
        &["cache", "clear", "--help"][..],
    ] {
        assert!(ripr_help::prepared_help_arguments(args), "{args:?}");
    }
    for args in [
        &["agent", "repair"][..],
        &["agent", "repair", "--help", "--apply"][..],
        &["check", "--base", "main", "--help"][..],
        &["cache", "clear"][..],
        &["--", "--help"][..],
        &["lsp"][..],
        &["unknown", "--help"][..],
        &["help", "check"][..],
    ] {
        assert!(!ripr_help::prepared_help_arguments(args), "{args:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn guide_prepared_help_handoff_requires_fresh_source_and_product() -> Result<(), String> {
    let root = ripr_help::workspace();
    let mut command = Command::new("python3");
    command
        .arg("-B")
        .arg(root.join("tools/ci/test_guide_help.py"))
        .current_dir(&root)
        .env("GUIDE_TEST_CARGO", env!("CARGO"))
        .env("RUSTUP_AUTO_INSTALL", "0");
    let output = ripr_help::require_success(
        ripr_help::run(command)?,
        "prepared guide help native fixture controls",
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Ran 26 tests in"), "{stderr}");
    assert!(stderr.contains("\nOK\n"), "{stderr}");
    Ok(())
}

#[cfg(unix)]
fn custody_output(code: i32, stdout: &str, stderr: &str) -> std::process::Output {
    use std::os::unix::process::ExitStatusExt;
    std::process::Output {
        status: std::process::ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

/// #19637: a custody check that ran out of time selects no prepared binary
/// and does not fail the proof; a refusal, or an exit 3 that does not carry
/// the unobserved receipt alone, still fails it.
#[cfg(unix)]
#[test]
fn an_unobserved_custody_check_keeps_cargo_and_a_refusal_still_fails() -> Result<(), String> {
    use ripr_help::{Custody, custody_selection};
    let unobserved = "guide_help=verify_unobserved reason=git ls-files exceeded 10s \
                      (observed 10.0s); time this command on the runner if it repeats";
    assert_eq!(
        custody_selection(custody_output(3, "", &format!("{unobserved}\n")))?,
        Custody::Unobserved(unobserved.to_string())
    );
    assert_eq!(
        custody_selection(custody_output(
            0,
            "/runner/ripr-guide-help/nonce/ripr\n",
            ""
        ))?,
        Custody::Prepared(PathBuf::from("/runner/ripr-guide-help/nonce/ripr"))
    );
    assert_eq!(
        custody_selection(custody_output(0, "", ""))?,
        Custody::Unavailable
    );
    let refused = "guide_help=verify_refused reason=changed checkout source contents\n";
    for (code, stdout, stderr) in [
        (2, "", refused),
        (3, "", refused),
        (3, "/runner/ripr-guide-help/nonce/ripr\n", unobserved),
        (3, "", ""),
        (1, "", unobserved),
    ] {
        let error = match custody_selection(custody_output(code, stdout, stderr)) {
            Err(error) => error,
            Ok(selection) => return Err(format!("exit {code} `{stderr}` selected {selection:?}")),
        };
        assert!(
            error.starts_with("prepared guide help custody failed (exit status: "),
            "{error}"
        );
    }
    Ok(())
}

/// #19806: one total budget across a test's child steps. A stalled step
/// fails within what is left of the total, naming itself and the steps
/// before it, and a step after the budget is spent never starts.
#[test]
fn a_step_deadline_names_the_stalled_step_and_the_steps_before_it() -> Result<(), String> {
    let scratch = ripr_help::Scratch::new("help-step-deadline")?;
    let mut deadline = ripr_help::StepDeadline::new(Duration::from_secs(4));
    ripr_help::require_success(
        deadline.run("quick step", fixture_command(&scratch.0, "answer")?)?,
        "quick step",
    )?;
    let started = Instant::now();
    let error = match deadline.run("slow step", fixture_command(&scratch.0, "stall_always")?) {
        Ok(_) => {
            return Err(format!(
                "the stalled step finished instead of timing out after {:?}",
                started.elapsed()
            ));
        }
        Err(error) => error,
    };
    if started.elapsed() >= Duration::from_secs(20) {
        return Err(format!(
            "the total budget did not bound the stalled step ({:?})",
            started.elapsed()
        ));
    }
    if !error.starts_with("slow step: help proof command exceeded")
        || !error.contains("steps so far: quick step ")
        || !error.contains(", slow step ")
        || !error.contains("of the 4s total used")
    {
        return Err(format!("stall error lacks the step timeline: {error}"));
    }
    match deadline.run("late step", fixture_command(&scratch.0, "answer")?) {
        Err(error) if error.starts_with("late step: the 4s total budget was spent") => Ok(()),
        other => Err(format!(
            "a step after the spent budget still ran: {other:?}"
        )),
    }
}
