use super::{FIRST, LEDGER, ci, fs, generate, git, read, ripr};
use crate::fixture_command;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct ChildGuard {
    child: std::process::Child,
    // A packet owns a nested producer and git shim. Let the whole tree
    // unwind on a failed assertion before reaping the packet itself.
    abort: Option<PathBuf>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.child.try_wait().is_ok_and(|status| status.is_some()) {
            return;
        }
        if let Some(path) = &self.abort {
            let _ = fs::write(path, "");
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                if self.child.try_wait().is_ok_and(|status| status.is_some()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How long the test waits for a packet to reach the git barrier or publish
/// after it. Each wait ends as soon as the packet gets there; the bound only
/// decides how long a stuck packet takes to fail. A loaded hosted runner
/// needed more than the former 8 s here and 10 s in the shim (#19703).
const BARRIER_WAIT: Duration = Duration::from_secs(120);

/// Wait for a released barrier owner. The shim records how long it waited
/// and whether its caller was still alive when it gave up, so a timeout is
/// reported before the owner's own exit status.
fn released_owner_succeeds(
    owner: &mut ChildGuard,
    shim: &Path,
    label: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let status = owner.child.wait()?;
    let timeout = fs::read_to_string(shim.join("timeout")).ok();
    assert!(
        timeout.is_none(),
        "{label}: git barrier timed out: {timeout:?}"
    );
    assert!(status.success(), "{label}: {status}");
    Ok(())
}

/// Pause the actual packet reader or writer at a git query inside its critical
/// section. The git shim checks its caller's open descriptors, so queries from
/// CLI preflight cannot open the barrier early.
#[test]
fn reserved_ledger_competing_writers_and_readers() -> Result<(), Box<dyn std::error::Error>> {
    use std::process::Stdio;

    const SAVED: &str = "target/ripr/reports/first-run-gap-decision-ledger.json";
    const CHOICE: &str = "target/ripr/reports/first-run-ledger-choice.sha256";
    const EXPOSE: &str = "target/ripr/reports/repo-exposure.json";
    const PRODUCE: &str = "Render RIPR gap decision ledger";
    const CONSUME: &str = "Render RIPR first useful action";
    let fixture = crate::owned_fixture()?;
    let root = fixture.path().to_owned();
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD~1"])?;
    let python = generate(&root)?;
    fs::write(
        root.join(EXPOSE),
        ripr(
            &root,
            &["check", "--root", ".", "--format", "repo-exposure-json"],
        )?,
    )?;
    let event = root.join("event.json");
    fs::write(&event, br#"{"repository":{"default_branch":"main"}}"#)?;
    let step = |stage| {
        ci(
            &root,
            &["ci-packet", "--step", stage, "--root", ".", "--quiet"],
            Some(&event),
        )
    };
    step(PRODUCE)?;
    step(CONSUME)?;
    assert_eq!(read(&root, FIRST)?["inputs"]["gap_ledger"], SAVED);

    let (shim, path, real_git) = locked_git_barrier(&root)?;
    let snapshot = || {
        [LEDGER, SAVED, CHOICE, FIRST]
            .into_iter()
            .map(|p| fs::read(root.join(p)))
            .collect::<std::io::Result<Vec<_>>>()
    };
    for stage in [PRODUCE, CONSUME, "Render RIPR first-pr start-here"] {
        let original = snapshot()?;
        let child = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
            .args([
                "reports",
                "ci-packet",
                "--step",
                stage,
                "--root",
                ".",
                "--quiet",
            ])
            .env("PATH", &path)
            .env("REAL_GIT", &real_git)
            .env("BARRIER", &shim)
            .env("GITHUB_EVENT_PATH", &event)
            .env_remove("GITHUB_BASE_REF")
            .stdout(Stdio::null())
            .spawn()?;
        let mut owner = ChildGuard {
            child,
            abort: Some(shim.join("abort")),
        };
        let deadline = Instant::now() + BARRIER_WAIT;
        while !shim.join("owner").exists() {
            assert!(
                owner.child.try_wait()?.is_none() && Instant::now() < deadline,
                "{stage}: owner failed to reach locked git query"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        for dest in [LEDGER, SAVED] {
            for args in [
                vec![
                    "reports",
                    "gap-ledger",
                    "--check-output",
                    "target/check.json",
                    "--out",
                    dest,
                ],
                vec![
                    "first-pr",
                    "--base",
                    "HEAD~1",
                    "--check-output",
                    "target/check.json",
                    "--gap-ledger",
                    dest,
                ],
            ] {
                let result = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
                    .args(&args)
                    .output()?;
                assert_eq!(result.status.code(), Some(2), "{args:?}");
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("first-run ledger lock"),
                    "{args:?}"
                );
            }
        }
        ripr(
            &root,
            &[
                "reports",
                "gap-ledger",
                "--check-output",
                "target/check.json",
                "--out",
                "target/independent.json",
                "--out-md",
                "target/independent.md",
            ],
        )?;
        for contender in [PRODUCE, CONSUME] {
            assert!(step(contender)?.contains("cannot acquire first-run ledger lock"));
        }
        assert_eq!(snapshot()?, original);
        // Terminate the actual owner in the producer case. Its parent cannot
        // publish on its behalf, and the next reader can still use prior proof.
        if stage == PRODUCE {
            let pid = fs::read_to_string(shim.join("owner"))?;
            assert!(
                fixture_command(&root, "kill")
                    .args(["-KILL", pid.trim()])
                    .status()?
                    .success()
            );
        }
        fs::write(shim.join("release"), "")?;
        released_owner_succeeds(&mut owner, &shim, stage)?;
        fs::remove_file(shim.join("release"))?;
        fs::remove_file(shim.join("owner"))?;
        assert_eq!(read(&root, SAVED)?, python);
        assert_eq!(read(&root, FIRST)?["inputs"]["gap_ledger"], SAVED);
    }

    for (command, output) in [
        ("first-action", "post-read/action.json"),
        ("first-pr", "post-read/start-here.json"),
    ] {
        let mut cmd = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"));
        cmd.env("PATH", &path)
            .env("REAL_GIT", &real_git)
            .env("BARRIER", &shim);
        post_read_contention(&root, cmd, &shim, command, output, SAVED)?;
        fs::remove_file(shim.join("release"))?;
        fs::remove_file(shim.join("owner"))?;
    }
    let previous = fs::read(root.join(LEDGER))?;
    ripr(
        &root,
        &[
            "reports",
            "gap-ledger",
            "--check-output",
            "target/check.json",
        ],
    )?;
    assert_ne!(fs::read(root.join(LEDGER))?, previous);
    step(CONSUME)?;
    assert_eq!(read(&root, FIRST)?["inputs"]["gap_ledger"], LEDGER);
    assert_eq!(read(&root, FIRST)?["status"], "actionable");
    // The receipt cannot commit before the saved rename. A failed last
    // data write must withhold the choice even when the old bytes match.
    let saved = root.join(SAVED);
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o444))?;
    step(PRODUCE)?;
    assert!(fs::read_to_string(root.join(CHOICE))?.starts_with("pending\n"));
    assert!(step(CONSUME)?.contains("publication interrupted"));
    assert_eq!(read(&root, SAVED)?, python);
    fs::set_permissions(&saved, fs::Permissions::from_mode(0o644))?;
    // A different source now wins. A later failure after its JSON rename
    // leaves its transaction pending and the earlier saved evidence intact.
    let blocked = root.join("md-is-dir");
    fs::create_dir(&blocked)?;
    let previous_saved = fs::read(&saved)?;
    let failed = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
        .args([
            "reports",
            "gap-ledger",
            "--repo-exposure",
            EXPOSE,
            "--out",
            SAVED,
            "--out-md",
            "md-is-dir",
        ])
        .output()?;
    assert_eq!(failed.status.code(), Some(2));
    assert_eq!(fs::read(&saved)?, previous_saved);
    assert!(step(CONSUME)?.contains("publication interrupted"));
    // Restart from the on-disk boundary left by process death after the
    // saved rename. Use the actual preimage produced by the failing writer.
    use sha2::{Digest, Sha256};
    let backup = root.join("target/ripr/reports/.first-run-ledger-previous.json");
    assert_eq!(fs::read(&backup)?, previous_saved);
    fs::write(&saved, b"uncommitted replacement")?;
    fs::write(
        root.join(CHOICE),
        format!("pending sha256:{:x}\n", Sha256::digest(&previous_saved)),
    )?;
    assert!(step(CONSUME)?.contains("publication interrupted"));
    assert_eq!(fs::read(&saved)?, previous_saved);
    let writer = [
        "reports",
        "gap-ledger",
        "--repo-exposure",
        EXPOSE,
        "--out-md",
        "md-is-dir",
    ];
    let out = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
        .args(writer)
        .output()?;
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(fs::read(root.join(CHOICE))?, b"pending\n");
    assert!(step(CONSUME)?.contains("publication interrupted"));
    assert_eq!(read(&root, SAVED)?, python);
    step(PRODUCE)?;
    step(CONSUME)?;
    assert_eq!(read(&root, FIRST)?["inputs"]["gap_ledger"], LEDGER);
    assert!(read(&root, FIRST)?["commands"]["verify"].is_null());
    // First publication: another input is enough to launch first-action
    // before a canonical ledger exists. It still has to acquire ownership.
    let dir = root.join("target/ripr/reports");
    let canonical = fs::read(root.join(LEDGER))?;
    fs::remove_file(root.join(LEDGER))?;
    fs::write(dir.join("pr-evidence-ledger.json"), b"{}")?;
    let guard = fs::File::open(dir.join(".first-run-ledger.lock"))?;
    guard.try_lock()?;
    assert!(step(CONSUME)?.contains("cannot acquire first-run ledger lock"));
    drop(guard);
    fs::write(root.join(LEDGER), canonical)?;

    // Both the logical and direct spellings of an unrecognizable redirected
    // reports directory must refuse before mutation.
    let artifacts = root.join("artifacts");
    fs::rename(&dir, &artifacts)?;
    std::os::unix::fs::symlink(&artifacts, &dir)?;
    let before = snapshot()?;
    for dest in [LEDGER, "artifacts/gap-decision-ledger.json"] {
        let result = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
            .args([
                "reports",
                "gap-ledger",
                "--check-output",
                "target/check.json",
                "--out",
                dest,
            ])
            .output()?;
        assert_eq!(result.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("redirected first-run ledger directory")
        );
    }
    assert_eq!(snapshot()?, before);
    fs::remove_file(&dir)?;
    fs::rename(artifacts, &dir)?;
    let lock = root.join("target/ripr/reports/.first-run-ledger.lock");
    fs::remove_file(&lock)?;
    let witness = root.join("lock-witness");
    fs::write(&witness, b"untouched")?;
    std::os::unix::fs::symlink(&witness, &lock)?;
    let before = snapshot()?;
    let refused = fixture_command(&root, env!("CARGO_BIN_EXE_ripr"))
        .args([
            "reports",
            "gap-ledger",
            "--check-output",
            "target/check.json",
        ])
        .output()?;
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("open first-run ledger lock"));
    assert_eq!(snapshot()?, before);
    assert_eq!(fs::read(witness)?, b"untouched");
    fs::remove_dir_all(root)?;
    Ok(())
}

/// Stop each real consumer at its first stdout write, after the new report
/// records the selected ledger. A guard dropped immediately after select
/// lets the competing writer through here.
fn post_read_contention(
    root: &Path,
    mut cmd: std::process::Command,
    shim: &Path,
    command: &str,
    out: &str,
    saved: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    use std::process::Stdio;

    let (mut reader, mut writer) = UnixStream::pair()?;
    cmd.args([command, "--root", ".", "--gap-ledger", LEDGER]);
    if command == "first-action" {
        cmd.args(["--out", out, "--out-md", "post-read/action.md"]);
    } else {
        cmd.args(["--base", "origin/main", "--output-dir", "post-read"]);
    }
    cmd.env("RIPR_PACKET_FIRST_RUN_LEDGER_BASE", "origin/main")
        .stdout(Stdio::from(OwnedFd::from(writer.try_clone()?)));
    let mut owner = ChildGuard {
        child: cmd.spawn()?,
        abort: Some(shim.join("abort")),
    };
    drop(cmd);
    // first-pr prints its cost disclosure before reading the ledger. Let it
    // pass, then saturate stdout at the locked Git query in either consumer.
    let deadline = Instant::now() + BARRIER_WAIT;
    while !shim.join("owner").exists() {
        assert!(
            owner.child.try_wait()?.is_none() && Instant::now() < deadline,
            "{command} failed to reach locked git query"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    writer.set_nonblocking(true)?;
    let fill = [0u8; 8192];
    loop {
        match writer.write(&fill) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            result => {
                result?;
            }
        }
    }
    writer.set_nonblocking(false)?;
    drop(writer);
    fs::write(shim.join("release"), "")?;
    let deadline = Instant::now() + BARRIER_WAIT;
    while !root.join(out).is_file() {
        assert!(
            owner.child.try_wait()?.is_none() && Instant::now() < deadline,
            "{command} did not publish its report"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(read(root, out)?["inputs"]["gap_ledger"], saved);
    let contender = fixture_command(root, env!("CARGO_BIN_EXE_ripr"))
        .args([
            "reports",
            "gap-ledger",
            "--check-output",
            "target/check.json",
        ])
        .output()?;
    assert_eq!(contender.status.code(), Some(2), "{command}");
    assert!(
        String::from_utf8_lossy(&contender.stderr).contains("cannot acquire first-run ledger lock")
    );
    reader.set_read_timeout(Some(BARRIER_WAIT))?;
    let mut drained = Vec::new();
    reader.read_to_end(&mut drained)?;
    released_owner_succeeds(&mut owner, shim, command)?;
    Ok(())
}

fn locked_git_barrier(
    root: &Path,
) -> Result<(PathBuf, std::ffi::OsString, String), Box<dyn std::error::Error>> {
    let shim = root.join("shim");
    fs::create_dir(&shim)?;
    let git_path = fixture_command(root, "sh")
        .args(["-c", "command -v git"])
        .output()?;
    let real_git = std::str::from_utf8(&git_path.stdout)?.trim().to_owned();
    fs::write(
        shim.join("git"),
        r#"#!/bin/sh
if [ -n "${RIPR_TEST_BARRIER_LEDGER:-}" ] && ! cmp -s "$RIPR_TEST_BARRIER_LEDGER" "$BARRIER/expected-ledger"; then
    exec "$REAL_GIT" "$@"
fi
for fd in /proc/$PPID/fd/*; do
    case "$(readlink "$fd")" in
        */.first-run-ledger.lock)
            echo "$PPID" > "$BARRIER/owner.tmp"
            mv "$BARRIER/owner.tmp" "$BARRIER/owner"
            start=$(date +%s)
            while [ ! -f "$BARRIER/release" ] && [ $(($(date +%s) - start)) -lt 300 ]; do
                [ ! -f "$BARRIER/abort" ] || exit 1
                sleep .02
            done
            if [ ! -f "$BARRIER/release" ]; then
                if kill -0 "$PPID" 2>/dev/null; then state=alive; else state=gone; fi
                echo "waited $(($(date +%s) - start))s; owner $PPID $state" > "$BARRIER/timeout"
                exit 1
            fi
            break
            ;;
    esac
done
exec "$REAL_GIT" "$@"
"#,
    )?;
    fs::set_permissions(shim.join("git"), fs::Permissions::from_mode(0o755))?;
    let path = std::env::join_paths(std::iter::once(shim.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").ok_or("missing PATH")?,
    )))?;
    Ok((shim, path, real_git))
}

// Two path-scoped producers share a commit range and the implicit ledger.
// Keep the packet directories distinct so both outcomes remain observable.
#[test]
fn first_pr_same_destination_binds_each_check_to_its_own_ledger()
-> Result<(), Box<dyn std::error::Error>> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::process::Stdio;

    fn contents(dir: &Path) -> std::io::Result<BTreeMap<PathBuf, Option<Vec<u8>>>> {
        let mut entries = BTreeMap::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                entries.extend(contents(&path)?);
                entries.insert(path, None);
            } else {
                let bytes = fs::read(&path)?;
                entries.insert(path, Some(bytes));
            }
        }
        Ok(entries)
    }

    let fixture = crate::owned_fixture()?;
    let root = fixture.path();
    let module = fs::read_to_string(root.join("calculator.py"))?;
    for name in ["alpha", "bravo"] {
        fs::write(root.join(format!("{name}.py")), &module)?;
        fs::write(
            root.join(format!("tests/test_{name}.py")),
            crate::WEAK.replace("calculator", name),
        )?;
    }
    git(root, &["add", "."])?;
    git(root, &["commit", "-qm", "two modules"])?;
    for name in ["alpha", "bravo"] {
        fs::write(
            root.join(format!("{name}.py")),
            module.replace("> 100", ">= 100"),
        )?;
    }
    git(root, &["commit", "-qam", "change both boundaries"])?;
    let target = root.join("target");
    fs::create_dir(&target)?;
    let writer = |name: &str, phase: &str| {
        let mut cmd = fixture_command(root, env!("CARGO_BIN_EXE_ripr"));
        cmd.args([
            "first-pr",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--check-output",
            &format!("target/{name}.json"),
            "--out-dir",
            &format!("target/{phase}/{name}"),
        ]);
        cmd
    };
    let hash = |bytes: &[u8]| format!("sha256:{:x}", Sha256::digest(bytes));
    let control = |name: &str| -> Result<_, Box<dyn std::error::Error>> {
        let check = ripr(
            root,
            &[
                "check",
                "--root",
                crate::text(root)?,
                "--base",
                "HEAD~1",
                "--committed",
                "--path",
                &format!("{name}.py"),
                "--json",
            ],
        )?;
        fs::write(target.join(format!("{name}.json")), &check)?;
        let result = writer(name, "control").output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let ledger = fs::read(root.join(LEDGER))?;
        let packet = read(root, &format!("target/control/{name}/start-here.json"))?;
        assert_eq!(packet["status"], "actionable", "{}", packet["selected"]);
        assert_eq!(packet["inputs"]["check_output_text_sha256"], hash(&check));
        assert_eq!(packet["inputs"]["gap_ledger_sha256"], hash(&ledger));
        assert!(
            writer(name, "control")
                .arg("--check")
                .output()?
                .status
                .success()
        );
        Ok((hash(&check), ledger))
    };
    let (alpha_check, alpha_ledger) = control("alpha")?;
    let (bravo_check, bravo_ledger) = control("bravo")?;
    assert_ne!(alpha_check, bravo_check);
    assert_ne!(alpha_ledger, bravo_ledger);
    let before = contents(&target)?;
    let stale = writer("alpha", "control").arg("--check").output()?;
    assert_eq!(stale.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&stale.stderr).contains("stale_evidence"));
    assert_eq!(contents(&target)?, before);

    let (shim, path, real_git) = locked_git_barrier(root)?;
    fs::write(shim.join("expected-ledger"), &alpha_ledger)?;
    let mut owner = ChildGuard {
        child: writer("alpha", "pair")
            .env("PATH", path)
            .env("REAL_GIT", real_git)
            .env("BARRIER", &shim)
            .env("RIPR_TEST_BARRIER_LEDGER", root.join(LEDGER))
            .stdout(Stdio::null())
            .spawn()?,
        abort: Some(shim.join("abort")),
    };
    let deadline = Instant::now() + BARRIER_WAIT;
    while !shim.join("owner").exists() {
        assert!(
            owner.child.try_wait()?.is_none() && Instant::now() < deadline,
            "alpha failed to reach the locked git query after materializing its ledger"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read(root.join(LEDGER))?, alpha_ledger);
    let before = contents(&target)?;
    let refused = writer("bravo", "pair").output()?;
    assert_eq!(refused.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("cannot acquire first-run ledger lock")
    );
    assert_eq!(contents(&target)?, before);
    assert!(!target.join("pair/bravo").exists());
    fs::write(shim.join("release"), "")?;
    released_owner_succeeds(&mut owner, &shim, "alpha")?;
    let packet = read(root, "target/pair/alpha/start-here.json")?;
    assert_eq!(packet["inputs"]["check_output_text_sha256"], alpha_check);
    assert_eq!(packet["inputs"]["gap_ledger_sha256"], hash(&alpha_ledger));
    assert_eq!(fs::read(root.join(LEDGER))?, alpha_ledger);
    let before = contents(&target)?;
    assert!(
        writer("alpha", "pair")
            .arg("--check")
            .output()?
            .status
            .success()
    );
    assert_eq!(contents(&target)?, before);
    Ok(())
}
