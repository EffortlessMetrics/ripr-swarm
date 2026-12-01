use super::*;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU64, Ordering};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REF: &str =
    "refs/heads/gh-readonly-queue/main/pr-42-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn output(value: &Value) -> TimedOutput {
    TimedOutput {
        status: Some(ExitStatus::from_raw(256)),
        stdout: value.to_string(),
        stderr: String::new(),
        duration: Duration::ZERO,
        timed_out: false,
    }
}
fn observation() -> Value {
    json!({"protocol": PROTOCOL, "repository": REPOSITORY, "head_ref": REF,
        "head_sha": SHA, "observed": "absent", "status": "superseded",
        "reason": "exact_ref_absent", "api_reads": 1})
}

#[test]
fn only_one_consistent_exact_subject_observation_can_request_stop() {
    let valid = observation();
    assert_eq!(
        known_supersession(&output(&valid), REF, SHA),
        Some("exact_ref_absent")
    );
    let mut moved = valid.clone();
    moved["reason"] = json!("exact_ref_changed");
    moved["observed"] = json!("cccccccccccccccccccccccccccccccccccccccc");
    assert_eq!(
        known_supersession(&output(&moved), REF, SHA),
        Some("exact_ref_changed")
    );
    for (key, value) in [
        ("protocol", json!("other")),
        ("repository", json!("other/repo")),
        ("head_ref", json!(format!("{REF}-neighbor"))),
        ("head_sha", json!("b".repeat(40))),
        ("observed", json!(SHA)),
        ("status", json!("unknown")),
        ("reason", json!("api_read_failed")),
        ("api_reads", json!(0)),
        ("extra", json!(true)),
    ] {
        let mut changed = valid.clone();
        changed[key] = value;
        assert_eq!(
            known_supersession(&output(&changed), REF, SHA),
            None,
            "accepted changed {key}"
        );
    }
    for observed in [
        SHA,
        "ABSENT",
        "xyz",
        "Cccccccccccccccccccccccccccccccccccccccc",
    ] {
        moved["observed"] = json!(observed);
        assert_eq!(known_supersession(&output(&moved), REF, SHA), None);
    }
    for bytes in [
        format!("{}\n{}", valid, valid),
        format!("prefix\n{valid}"),
        format!(
            "{},\"status\":\"superseded\"}}",
            valid.to_string().trim_end_matches('}')
        ),
        valid.to_string().trim_end_matches('}').to_string(),
    ] {
        let mut changed = output(&valid);
        changed.stdout = bytes;
        assert_eq!(known_supersession(&changed, REF, SHA), None);
    }
    for code in [0, 2, 37] {
        let mut changed = output(&valid);
        changed.status = Some(ExitStatus::from_raw(code * 256));
        assert_eq!(known_supersession(&changed, REF, SHA), None);
    }
    let mut changed = output(&valid);
    changed.timed_out = true;
    assert_eq!(known_supersession(&changed, REF, SHA), None);
    changed.timed_out = false;
    changed.stderr = "shell failure".into();
    assert_eq!(known_supersession(&changed, REF, SHA), None);
}

#[test]
fn action_extraction_refuses_ambiguous_or_changed_block_shape() -> Result<(), String> {
    let script =
        action_script(ACTION).ok_or("current action must expose its one reviewed run block")?;
    assert!(script.starts_with("# Unavailable metadata"));
    assert!(script.contains("git/matching-refs/"));
    assert!(action_script(&format!("{ACTION}\n      run: |\n        exit 0\n")).is_none());
    assert!(action_script(&format!("{ACTION}\n  another-step:\n")).is_none());
    assert!(action_script("no native script").is_none());
    Ok(())
}

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    head: String,
    base: String,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Fixture {
    fn new() -> Result<Self, String> {
        let root = env::temp_dir().join(format!(
            "ripr-queue-probe-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = root.join("repo");
        fs::create_dir_all(&repo).map_err(|error| error.to_string())?;
        fs::create_dir_all(root.join("bin")).map_err(|error| error.to_string())?;
        let mut fixture = Self {
            root,
            repo,
            head: String::new(),
            base: String::new(),
        };
        fixture.git(&["-c", "init.templateDir=", "init", "-q"])?;
        fs::write(fixture.repo.join("README.md"), "fixture\n")
            .map_err(|error| error.to_string())?;
        fixture.git(&["add", "README.md"])?;
        fixture.commit()?;
        fixture.base = fixture.git(&["rev-parse", "HEAD"])?.trim().into();
        fs::write(fixture.repo.join("lib.rs"), "pub fn x() {}\n")
            .map_err(|error| error.to_string())?;
        fixture.git(&["add", "lib.rs"])?;
        fixture.commit()?;
        fixture.head = fixture.git(&["rev-parse", "HEAD"])?.trim().into();
        let gh = fixture.root.join("bin/gh");
        fs::write(&gh, "#!/bin/sh\nif [ -n \"${FIXTURE_READY:-}\" ]; then while [ ! -f \"$FIXTURE_READY\" ]; do sleep 0.01; done; fi\ncat \"$FIXTURE_FRAME\"\nexit \"${FIXTURE_EXIT:-0}\"\n").map_err(|error| error.to_string())?;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
        Ok(fixture)
    }
    fn git(&self, args: &[&str]) -> Result<String, String> {
        let captured = capture_output_with_stop_probe(
            "git",
            &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(),
            Some(&self.repo),
            &[],
            Duration::from_secs(10),
            &mut || None,
            "queue observer fixture Git setup",
        )?;
        if captured.output.timed_out
            || captured
                .output
                .status
                .is_none_or(|status| !status.success())
        {
            return Err(format!("Git setup failed: {}", captured.output.stderr));
        }
        Ok(captured.output.stdout)
    }
    fn commit(&self) -> Result<(), String> {
        self.git(&[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        ])
        .map(|_| ())
    }
    fn frame(&self, body: &str, status: &str) -> Result<(), String> {
        fs::write(
            self.root.join("frame"),
            format!("HTTP/2.0 {status}\r\nContent-Type: application/json\r\n\r\n{body}\n"),
        )
        .map_err(|error| error.to_string())
    }
    fn guard(&self) -> Result<QueueGuard, String> {
        let values = vec![
            ("GH_TOKEN".into(), "fixture-not-a-credential".into()),
            ("QUEUE_EVENT".into(), "merge_group".into()),
            ("QUEUE_ACTION".into(), "checks_requested".into()),
            ("QUEUE_SERVER".into(), "https://github.com".into()),
            ("QUEUE_REPOSITORY".into(), REPOSITORY.into()),
            ("QUEUE_BASE_REF".into(), "refs/heads/main".into()),
            ("QUEUE_HEAD_REF".into(), REF.into()),
            ("QUEUE_HEAD_SHA".into(), self.head.clone()),
            ("QUEUE_NATIVE_REF".into(), REF.into()),
            ("QUEUE_NATIVE_SHA".into(), self.head.clone()),
            (
                "PATH".into(),
                format!(
                    "{}:{}",
                    self.root.join("bin").display(),
                    env::var("PATH").unwrap_or_default()
                ),
            ),
            ("RUNNER_TEMP".into(), self.root.display().to_string()),
            (
                "FIXTURE_FRAME".into(),
                self.root.join("frame").display().to_string(),
            ),
            ("BASH_ENV".into(), "/dev/null".into()),
        ];
        QueueGuard::from_values(&self.head, values, Duration::ZERO)
            .ok_or("fixture native binding refused".into())
    }
}

#[test]
fn native_adapter_runs_shared_action_for_absent_current_unknown_and_wrong_command_head()
-> Result<(), String> {
    let fixture = Fixture::new()?;
    let mut guard = fixture.guard()?;
    fixture.frame("[]", "200 OK")?;
    assert_eq!(
        guard.probe(&fixture.repo),
        Some(ChildStopReason::Superseded)
    );
    let body = json!([{"ref": REF, "url": format!("https://api.github.com/repos/{REPOSITORY}/git/refs/{}", REF.trim_start_matches("refs/")),
        "object": {"type": "commit", "sha": fixture.head, "url": format!("https://api.github.com/repos/{REPOSITORY}/git/commits/{}", fixture.head)}}]);
    fixture.frame(&body.to_string(), "200 OK")?;
    assert_eq!(guard.probe(&fixture.repo), None);
    fixture.frame("[]", "503 Unavailable")?;
    assert_eq!(guard.probe(&fixture.repo), None);
    fixture.frame("[{\"ref\":\"bad\"}]", "200 OK")?;
    assert_eq!(guard.probe(&fixture.repo), None);
    assert!(QueueGuard::from_values(SHA, guard.environment, Duration::ZERO).is_none());
    Ok(())
}

#[test]
fn superseded_scoped_child_publishes_diagnostics_and_both_evidence_consumers_refuse()
-> Result<(), String> {
    let fixture = Fixture::new()?;
    fixture.frame("[]", "200 OK")?;
    let mut guard = fixture.guard()?;
    let ready = fixture.root.join("analysis-ready").display().to_string();
    guard
        .environment
        .push(("FIXTURE_READY".into(), ready.clone()));
    let options = PrEvidenceOptions {
        root: ".".into(),
        base: fixture.base.clone(),
        head: fixture.head.clone(),
        check: false,
    };
    let produced = super::super::write_pr_evidence_with_preparer(
        &fixture.repo,
        &options,
        |_| Err("fixture has no canonical analyzer".into()),
        |repo, _, _, _| {
            capture_guarded(
                "bash",
                &[
                    "-c".into(),
                    "printf captured; printf diagnostic >&2; : > \"$FIXTURE_READY\"; exec sleep 30"
                        .into(),
                ],
                repo,
                Duration::from_secs(10),
                &[("FIXTURE_READY", ready.as_str())],
                &mut guard,
            )
            .map(|output| output.stdout)
        },
    );
    let error = produced
        .err()
        .ok_or("superseded scoped output became successful PR evidence")?;
    assert!(error.contains("review-comments must not run"));
    let packet: Value = serde_json::from_slice(
        &fs::read(fixture.repo.join(super::super::PR_EVIDENCE_JSON))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(packet["status"], "error");
    assert!(
        packet["warnings"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("NOT_PROVEN"))
    );
    let error = super::super::check_pr_evidence(&fixture.repo, &options)
        .err()
        .ok_or("error packet passed --check")?;
    assert!(error.contains("review-comments must not run"));
    let diagnostic: Value = serde_json::from_slice(
        &fs::read(fixture.repo.join(PR_QUEUE_STOP_JSON)).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    assert_eq!(diagnostic["status"], "not_proven");
    assert_eq!(diagnostic["timed_out"], false);
    assert_eq!(diagnostic["stdout"], "captured");
    assert_eq!(diagnostic["stderr"], "diagnostic");
    super::super::remove_stale_check_artifact(&fixture.repo)?;
    assert!(!fixture.repo.join(PR_QUEUE_STOP_JSON).exists());
    Ok(())
}

#[test]
fn capture_error_is_retained_and_diagnostic_failure_keeps_the_original_error() -> Result<(), String>
{
    let fixture = Fixture::new()?;
    let binary = fixture
        .root
        .join("missing-analysis-binary")
        .display()
        .to_string();
    let mut guard = fixture.guard()?;
    let error = capture_guarded(
        &binary,
        &[],
        &fixture.repo,
        Duration::from_secs(10),
        &[],
        &mut guard,
    )
    .err()
    .ok_or("missing analysis binary unexpectedly ran")?;
    let path = fixture.repo.join(PR_QUEUE_STOP_JSON);
    let diagnostic: Value =
        serde_json::from_slice(&fs::read(&path).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
    assert_eq!(diagnostic["capture_error"], error);
    assert_eq!(diagnostic["status"], "not_proven");
    assert_eq!(diagnostic["observations"], 0);
    fs::remove_file(&path).map_err(|error| error.to_string())?;
    fs::create_dir(&path).map_err(|error| error.to_string())?;
    let failed_write = capture_guarded(
        &binary,
        &[],
        &fixture.repo,
        Duration::from_secs(10),
        &[],
        &mut guard,
    )
    .err()
    .ok_or("missing analysis binary unexpectedly ran during diagnostic failure")?;
    assert!(failed_write.starts_with(&error));
    assert!(failed_write.contains("additionally could not retain scoped capture diagnostics"));
    Ok(())
}
