//! Real-child discrimination for the optional scoped stop boundary.
use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Root(PathBuf);
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn root() -> Result<Root, String> {
    let path = std::env::temp_dir().join(format!(
        "ripr-scoped-stop-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    Ok(Root(path))
}
fn pid(root: &Path, name: &str) -> Result<Option<u32>, String> {
    match fs::read_to_string(root.join(name)) {
        Ok(value) => value
            .trim()
            .parse()
            .map(Some)
            .map_err(|error| format!("{name}: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
fn ready_tree(root: &Path) -> Result<Option<(u32, u32)>, String> {
    let (Some(primary), Some(descendant)) = (pid(root, "primary")?, pid(root, "descendant")?)
    else {
        return Ok(None);
    };
    if primary == descendant {
        return Err("fixture did not establish two distinct owned PIDs".into());
    }
    let live = process_group_live_members(primary)?;
    if live.contains(&primary) && live.contains(&descendant) {
        Ok(Some((primary, descendant)))
    } else {
        Err(format!(
            "fixture's primary/descendant were not both live: {live:?}"
        ))
    }
}
const TREE: &str = r#"
trap '' TERM
printf '%s\n' "$BASHPID" > primary.tmp; mv primary.tmp primary
printf 'scoped stdout\n'
printf 'scoped stderr\n' >&2
bash -c 'trap "" TERM; printf "%s\n" "$BASHPID" > descendant.tmp; mv descendant.tmp descendant; exec sleep 30' &
wait
"#;

#[test]
fn verified_stop_reaps_a_live_term_resistant_tree_and_retains_both_streams() -> Result<(), String> {
    let root = root()?;
    let mut unrelated_command = Command::new("sleep");
    unrelated_command.arg("30");
    let mut unrelated =
        OwnedProcess::spawn_isolated(unrelated_command).map_err(|error| error.to_string())?;
    let mut observed = None;
    let mut setup_error = None;
    let captured = capture_output_with_stop_probe(
        "bash",
        &["-c".into(), TREE.into()],
        Some(&root.0),
        &[],
        Duration::from_secs(10),
        &mut || match ready_tree(&root.0) {
            Ok(Some(identity)) => {
                observed = Some(identity);
                Some(ChildStopReason::Superseded)
            }
            Ok(None) => None,
            Err(error) => {
                setup_error = Some(error);
                Some(ChildStopReason::Superseded)
            }
        },
        "scoped stop fixture",
    )?;
    if let Some(error) = setup_error {
        return Err(error);
    }
    let (primary, descendant) =
        observed.ok_or("live owned tree was never observed before stopping")?;
    assert_eq!(captured.stopped, Some(ChildStopReason::Superseded));
    assert!(!captured.output.timed_out);
    assert!(
        captured
            .output
            .status
            .is_some_and(|status| !status.success())
    );
    assert!(captured.output.stdout.contains("scoped stdout"));
    assert!(captured.output.stderr.contains("scoped stderr"));
    assert!(
        process_group_live_members(primary)?.is_empty(),
        "owned descendant {descendant} survived"
    );
    assert!(
        !Path::new(&format!("/proc/{primary}")).exists(),
        "direct child was not reaped"
    );
    assert!(
        unrelated
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_none(),
        "unrelated process was stopped"
    );
    unrelated.terminate_tree()?;
    Ok(())
}

#[test]
fn unknown_observations_retain_original_native_exit_and_output() -> Result<(), String> {
    for exit in [0, 37] {
        let root = root()?;
        let script = format!(
            "printf ready > ready; while [ ! -f release ]; do sleep 0.01; done; printf preserved; printf diagnostic >&2; exit {exit}"
        );
        let mut observations = 0;
        let mut setup_error = None;
        let captured = capture_output_with_stop_probe(
            "bash",
            &["-c".into(), script],
            Some(&root.0),
            &[],
            Duration::from_secs(10),
            &mut || {
                if root.0.join("ready").is_file() {
                    observations += 1;
                    if observations == 3
                        && let Err(error) = fs::write(root.0.join("release"), b"continue")
                    {
                        setup_error = Some(error.to_string());
                    }
                }
                None
            },
            "unknown observation fixture",
        )?;
        if let Some(error) = setup_error {
            return Err(error);
        }
        assert!(
            observations >= 3,
            "child did not survive repeated unknown observations"
        );
        assert_eq!(captured.stopped, None);
        assert!(!captured.output.timed_out);
        assert_eq!(
            captured.output.status.and_then(|status| status.code()),
            Some(exit)
        );
        assert_eq!(captured.output.stdout, "preserved");
        assert_eq!(captured.output.stderr, "diagnostic");
    }
    Ok(())
}

#[test]
fn primary_exit_during_observation_keeps_native_status_and_settles_descendants()
-> Result<(), String> {
    for (exit, crosses_deadline) in [(0, false), (37, false), (0, true), (37, true)] {
        let root = root()?;
        let script = TREE.replace(
            "\nwait\n",
            &format!("\nwhile [ ! -f release ]; do sleep 0.01; done\nexit {exit}\n"),
        );
        let mut observed = None;
        let mut setup_error = None;
        let captured = capture_output_with_stop_probe(
            "bash",
            &["-c".into(), script],
            Some(&root.0),
            &[],
            Duration::from_secs(if crosses_deadline { 2 } else { 10 }),
            &mut || {
                let identity = match ready_tree(&root.0) {
                    Ok(Some(identity)) => identity,
                    Ok(None) => return None,
                    Err(error) => {
                        setup_error = Some(error);
                        return Some(ChildStopReason::Superseded);
                    }
                };
                observed = Some(identity);
                if let Err(error) = fs::write(root.0.join("release"), b"exit during observer") {
                    setup_error = Some(error.to_string());
                    return Some(ChildStopReason::Superseded);
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    let state = fs::read_to_string(format!("/proc/{}/stat", identity.0))
                        .ok()
                        .and_then(|value| {
                            value
                                .rsplit_once(") ")
                                .map(|(_, rest)| rest.starts_with("Z "))
                        });
                    if state == Some(true) {
                        break;
                    }
                    if Instant::now() >= deadline {
                        setup_error =
                            Some("primary did not become waitable during observation".into());
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                if crosses_deadline {
                    thread::sleep(Duration::from_millis(2100));
                }
                Some(ChildStopReason::Superseded)
            },
            "native exit during observation fixture",
        )?;
        if let Some(error) = setup_error {
            return Err(error);
        }
        let (primary, _) = observed.ok_or("race fixture never established its live tree")?;
        assert_eq!(
            captured.stopped,
            if crosses_deadline {
                None
            } else {
                Some(ChildStopReason::Superseded)
            }
        );
        assert_eq!(captured.output.timed_out, crosses_deadline);
        assert_eq!(
            captured.output.status.and_then(|status| status.code()),
            Some(exit)
        );
        assert!(captured.output.stdout.contains("scoped stdout"));
        assert!(captured.output.stderr.contains("scoped stderr"));
        assert!(process_group_live_members(primary)?.is_empty());
        assert!(!Path::new(&format!("/proc/{primary}")).exists());
    }
    Ok(())
}

#[test]
fn ordinary_deadline_wins_when_it_expires_during_the_bounded_observer() -> Result<(), String> {
    let mut observed = false;
    let captured = capture_output_with_stop_probe(
        "sleep",
        &["30".into()],
        None,
        &[],
        Duration::from_secs(2),
        &mut || {
            observed = true;
            thread::sleep(Duration::from_millis(2100));
            Some(ChildStopReason::Superseded)
        },
        "observer overlap with ordinary deadline fixture",
    )?;
    assert!(
        observed,
        "observer branch was never reached before the deadline"
    );
    assert_eq!(captured.stopped, None);
    assert!(captured.output.timed_out);
    assert!(
        captured
            .output
            .status
            .is_some_and(|status| !status.success())
    );
    Ok(())
}
