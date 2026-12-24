#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-bounded-read-{label}-{}-{stamp}",
            std::process::id()
        ));
        let created = fs::create_dir_all(&root);
        assert!(
            created.is_ok(),
            "create temp dir {}: {:?}",
            root.display(),
            created.err()
        );
        Self(root)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let written = fs::write(self.0.join(name), bytes);
        assert!(
            written.is_ok(),
            "write temp file {name}: {:?}",
            written.err()
        );
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(any(
    windows,
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[test]
fn no_follow_open_rejects_symlink_and_accepts_regular_file() -> Result<(), String> {
    let dir = TempDir::new("no-follow-open");
    dir.write("real.ts", b"export const x: number = 1;\n");
    // A regular file opens cleanly through the guarded helper.
    let regular = open_source_read_no_follow(&dir.0.join("real.ts"));
    assert!(
        regular.is_ok(),
        "regular file must open, got {:?}",
        regular.err()
    );
    // A symlink must not be followed even when the pre-open path check
    // raced (issue #4356: nonblocking, no-follow open flags).
    #[cfg(unix)]
    {
        let link_target = dir.0.join("real.ts");
        let link = dir.0.join("linked.ts");
        let created = std::os::unix::fs::symlink(&link_target, &link);
        assert!(created.is_ok(), "create symlink: {:?}", created.err());
        let outcome = open_source_read_no_follow(&link);
        let Err(err) = &outcome else {
            return Err(format!("symlink open must fail, got {outcome:?}"));
        };
        assert!(
            err.reason().contains("not a regular file") || err.reason().contains("open"),
            "symlink refusal must name the cause: {}",
            err.reason()
        );
    }
    Ok(())
}

// Exercise the same open authority used after the pre-open path inspection.
// A separate process makes removal of O_NONBLOCK a bounded test failure,
// rather than leaving the test runner blocked on a FIFO without a writer.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn no_follow_open_rejects_fifo_without_waiting_for_writer() -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt as _;

    let dir = TempDir::new("fifo-open");
    let fifo = dir.0.join("replacement.ts");
    let mut create = std::process::Command::new("mkfifo");
    create.arg(&fifo);
    wait_fifo_test_process(create, "create FIFO")?;
    assert!(
        fs::symlink_metadata(&fifo)
            .map_err(|err| format!("inspect FIFO fixture: {err}"))?
            .file_type()
            .is_fifo(),
        "fixture must be a FIFO"
    );
    let executable =
        std::env::current_exe().map_err(|err| format!("locate test executable: {err}"))?;
    let module = module_path!()
        .split_once("::")
        .map(|(_, module)| module)
        .ok_or_else(|| "test module has no crate prefix".to_string())?;
    let mut child = std::process::Command::new(executable);
    let acknowledgement = dir.0.join("fifo-rejected.txt");
    child
        .args([
            "--exact",
            &format!("{module}::fifo_open_child"),
            "--nocapture",
        ])
        .env("RIPR_TS_FIFO_OPEN_CHILD", &fifo)
        .env("RIPR_TS_FIFO_OPEN_ACK", &acknowledgement);
    wait_fifo_test_process(child, "FIFO open without writer")?;
    assert_eq!(
        fs::read_to_string(&acknowledgement)
            .map_err(|err| format!("read child execution acknowledgement: {err}"))?,
        "FIFO refused by opened-handle inspection",
        "a zero-subject child run must not satisfy the nonblocking proof"
    );
    Ok(())
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn wait_fifo_test_process(command: std::process::Command, label: &str) -> Result<(), String> {
    let mut child = crate::process_owner::OwnedProcess::spawn(command)
        .map_err(|err| format!("spawn {label}: {err}"))?;
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| format!("observe {label}: {err}"))?
        {
            return if status.success() {
                Ok(())
            } else {
                Err(format!("{label} failed: {status}"))
            };
        }
        if started.elapsed() >= std::time::Duration::from_secs(5) {
            child
                .terminate_tree()
                .map_err(|err| format!("terminate {label}: {err}"))?;
            return Err(format!("{label} exceeded five seconds"));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn fifo_open_child() -> Result<(), String> {
    let Some(path) = std::env::var_os("RIPR_TS_FIFO_OPEN_CHILD") else {
        return Ok(());
    };
    let acknowledgement = std::env::var_os("RIPR_TS_FIFO_OPEN_ACK")
        .ok_or_else(|| "FIFO child is missing its execution acknowledgement path".to_string())?;
    let outcome = open_source_read_no_follow(Path::new(&path));
    match outcome {
        Err(CappedReadError::Io(message)) if message.contains("not a regular file after open") => {
            fs::write(acknowledgement, "FIFO refused by opened-handle inspection")
                .map_err(|err| format!("write child execution acknowledgement: {err}"))
        }
        other => Err(format!(
            "FIFO must be refused after handle inspection: {other:?}"
        )),
    }
}

#[test]
fn over_limit_file_is_rejected_with_named_reason() -> Result<(), String> {
    let dir = TempDir::new("over-limit");
    dir.write("big.ts", &[b'a'; 100]);
    let outcome = read_source_capped(&dir.0.join("big.ts"), 50, None);
    let Err(err) = &outcome else {
        return Err(format!("over-limit read must fail, got {outcome:?}"));
    };
    assert_eq!(err, &CappedReadError::OverFileLimit { limit: 50 });
    assert!(err.is_size_limit());
    assert!(err.reason().contains("file_read_capped"));
    assert!(err.reason().contains("50"));
    Ok(())
}

#[test]
fn under_limit_file_reads_and_reports_budget() {
    let dir = TempDir::new("under-limit");
    dir.write("ok.ts", b"export const value = 1;\n");
    let mut remaining = 100u64;
    let outcome = read_source_capped(&dir.0.join("ok.ts"), 1024, Some(&mut remaining));
    assert!(outcome.is_ok(), "under-limit read must succeed");
    let text = outcome.unwrap_or_default();
    assert!(text.contains("value = 1"));
    assert_eq!(remaining, 100 - text.len() as u64);
}

#[test]
fn workspace_budget_exhaustion_is_distinguishable() -> Result<(), String> {
    let dir = TempDir::new("budget");
    dir.write("a.ts", &[b'a'; 40]);
    dir.write("b.ts", &[b'b'; 40]);
    let mut remaining = 50u64;
    let first_outcome = read_source_capped(&dir.0.join("a.ts"), 1024, Some(&mut remaining));
    assert!(first_outcome.is_ok(), "first read must succeed");
    let first = first_outcome.unwrap_or_default();
    assert_eq!(remaining, 50 - first.len() as u64);
    let outcome = read_source_capped(&dir.0.join("b.ts"), 1024, Some(&mut remaining));
    let Err(err) = &outcome else {
        return Err(format!("budget-exhausting read must fail, got {outcome:?}"));
    };
    assert!(matches!(err, CappedReadError::OverWorkspaceBudget { .. }));
    assert!(err.reason().contains("workspace_read_budget_exhausted"));
    Ok(())
}

#[test]
fn capped_workspace_read_collects_limit_once_per_trigger() {
    let dir = TempDir::new("workspace");
    dir.write("small.ts", b"export const a = 1;\n");
    dir.write("big.ts", &[b'x'; 200]);
    dir.write("also_big.ts", &[b'y'; 200]);
    let files = vec![
        PathBuf::from("small.ts"),
        PathBuf::from("big.ts"),
        PathBuf::from("also_big.ts"),
    ];
    let outcome = read_workspace_sources_capped(&dir.0, &files, 100, 1024);
    assert_eq!(outcome.sources.len(), 1, "only the small file is cached");
    assert_eq!(outcome.limits.len(), 2, "one entry per over-limit file");
    assert!(
        outcome
            .limits
            .iter()
            .all(|(_, err)| matches!(err, CappedReadError::OverFileLimit { .. }))
    );
}

#[test]
fn capped_workspace_read_reports_every_budget_refusal() {
    let dir = TempDir::new("workspace-budget");
    dir.write("a.ts", &[b'a'; 60]);
    dir.write("b.ts", &[b'b'; 60]);
    dir.write("c.ts", &[b'c'; 60]);
    let files = vec![
        PathBuf::from("a.ts"),
        PathBuf::from("b.ts"),
        PathBuf::from("c.ts"),
    ];
    let outcome = read_workspace_sources_capped(&dir.0, &files, 1024, 100);
    assert_eq!(outcome.sources.len(), 1);
    assert_eq!(outcome.limits.len(), 2, "every refused file is retained");
    assert_eq!(outcome.limits[0].0, PathBuf::from("b.ts"));
    assert_eq!(outcome.limits[1].0, PathBuf::from("c.ts"));
    assert!(
        matches!(
            outcome.limits[0].1,
            CappedReadError::OverWorkspaceBudget { .. }
        ),
        "expected budget error, got {:?}",
        outcome.limits[0].1
    );
}

#[test]
fn workspace_budget_refusals_preserve_later_fitting_sources() {
    let dir = TempDir::new("workspace-late-fit");
    dir.write("a.ts", &[b'a'; 60]);
    dir.write("b.ts", &[b'b'; 60]);
    dir.write("c.ts", &[b'c'; 40]);
    dir.write("d.ts", b"d");
    dir.write("empty.ts", b"");
    dir.write("huge.ts", &[b'x'; 2048]);
    let files = [
        "a.ts",
        "b.ts",
        "c.ts",
        "d.ts",
        "empty.ts",
        "huge.ts",
        "missing.ts",
    ]
    .map(PathBuf::from);
    let outcome = read_workspace_sources_capped(&dir.0, &files, 1024, 100);
    assert_eq!(outcome.sources.len(), 3);
    assert_eq!(
        outcome.sources.get(&PathBuf::from("a.ts")).map(String::len),
        Some(60)
    );
    assert_eq!(
        outcome.sources.get(&PathBuf::from("c.ts")).map(String::len),
        Some(40)
    );
    assert_eq!(
        outcome
            .sources
            .get(&PathBuf::from("empty.ts"))
            .map(String::as_str),
        Some("")
    );
    assert_eq!(
        outcome.limits,
        vec![
            (
                PathBuf::from("b.ts"),
                CappedReadError::OverWorkspaceBudget { remaining: 40 }
            ),
            (
                PathBuf::from("d.ts"),
                CappedReadError::OverWorkspaceBudget { remaining: 0 }
            ),
            (
                PathBuf::from("huge.ts"),
                CappedReadError::OverFileLimit { limit: 1024 }
            ),
        ]
    );
    assert_eq!(outcome.io_failures.len(), 1);
    assert_eq!(outcome.io_failures[0].0, PathBuf::from("missing.ts"));
}

#[test]
fn byte_limit_env_parsing_matches_repo_conventions() {
    assert_eq!(
        ts_byte_limit_from_env("RIPR_TEST_X", 16, Err(std::env::VarError::NotPresent)),
        Ok(16)
    );
    assert_eq!(
        ts_byte_limit_from_env("RIPR_TEST_X", 16, Ok(" 64 ".to_string())),
        Ok(64)
    );
    assert!(
        ts_byte_limit_from_env("RIPR_TEST_X", 16, Ok("0".to_string())).is_err(),
        "zero limit must be rejected"
    );
    assert!(
        ts_byte_limit_from_env("RIPR_TEST_X", 16, Ok("nope".to_string())).is_err(),
        "non-numeric limit must be rejected"
    );
}

#[test]
fn committed_history_overlay_supplies_head_bytes_under_the_same_caps() {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    let dir = TempDir::new("committed-overlay");
    dir.write("dirty.ts", b"worktree bytes\n");
    dir.write("staged.ts", b"staged only\n");
    dir.write("clean.ts", b"clean bytes\n");
    dir.write("grown.ts", b"small\n");
    let overlay = CommittedSourceOverlay::from_entries(
        &dir.0,
        [
            ("dirty.ts", Some(&b"committed bytes\n"[..])),
            ("staged.ts", None),
            ("grown.ts", Some(&[b'g'; 200][..])),
        ],
    );
    let files = vec![
        PathBuf::from("dirty.ts"),
        PathBuf::from("staged.ts"),
        PathBuf::from("clean.ts"),
        PathBuf::from("grown.ts"),
    ];
    let outcome = with_overlay(Some(std::sync::Arc::new(overlay)), || {
        read_workspace_sources_capped(&dir.0, &files, 100, 1024)
    });
    assert_eq!(
        outcome
            .sources
            .get(&PathBuf::from("dirty.ts"))
            .map(String::as_str),
        Some("committed bytes\n"),
        "a dirty typescript file reads its committed bytes"
    );
    assert!(
        !outcome.sources.contains_key(&PathBuf::from("staged.ts")),
        "a path absent at HEAD is not committed source"
    );
    assert_eq!(
        outcome
            .sources
            .get(&PathBuf::from("clean.ts"))
            .map(String::as_str),
        Some("clean bytes\n")
    );
    assert!(
        outcome
            .limits
            .iter()
            .any(|(path, err)| path == &PathBuf::from("grown.ts")
                && matches!(err, CappedReadError::OverFileLimit { .. })),
        "committed bytes obey the per-file cap: {:?}",
        outcome.limits
    );
    assert!(outcome.io_failures.is_empty(), "{:?}", outcome.io_failures);
}

#[test]
fn read_config_uses_committed_bytes_when_overlay_is_active() -> Result<(), String> {
    let dir = TempDir::new("config-overlay");
    dir.write(
        "package.json",
        br#"{"jest":{"testMatch":["**/scripts/**/*.js"]}}"#,
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &dir.0,
        vec![(
            "package.json",
            Some(br#"{"jest":{"testMatch":["**/__tests__/**/*.js"]}}"#.as_slice()),
        )],
    );
    let without = read_config_capped(&dir.0, &dir.0.join("package.json"));
    let with =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            read_config_capped(&dir.0, &dir.0.join("package.json"))
        });
    let without_text = without.map_err(|err| err.reason())?;
    let with_text = with.map_err(|err| err.reason())?;
    if !without_text.contains("scripts") {
        return Err("worktree config should name scripts".to_string());
    }
    if !with_text.contains("__tests__") {
        return Err("overlay config should name __tests__".to_string());
    }
    Ok(())
}

#[test]
fn read_config_absent_at_head_fails_closed_without_worktree_fallback() -> Result<(), String> {
    let dir = TempDir::new("config-absent");
    dir.write(
        "jest.config.js",
        b"module.exports = {testMatch: ['**/__tests__/**/*.js']}",
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &dir.0,
        vec![("jest.config.js", None)],
    );
    let outcome =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            read_config_capped(&dir.0, &dir.0.join("jest.config.js"))
        });
    match outcome {
        Err(CappedReadError::Io(message)) if message.contains("absent at committed input") => {
            Ok(())
        }
        other => Err(format!("expected absent-at-head refusal, got {other:?}")),
    }
}

#[test]
fn config_regular_file_present_honors_head_when_worktree_deleted() -> Result<(), String> {
    let dir = TempDir::new("config-head-present");
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &dir.0,
        vec![(
            "tsconfig.json",
            Some(br#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#.as_slice()),
        )],
    );
    let path = dir.0.join("tsconfig.json");
    let present =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            config_regular_file_present(&dir.0, &path)
        });
    if !present {
        return Err(
            "HEAD config should count as present when worktree file is missing".to_string(),
        );
    }
    Ok(())
}
