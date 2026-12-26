#![cfg(not(ripr_lib_test_skip = "lsp"))]
// These tests make a FIFO with `mkfifo`, so they run on Unix only.
#![cfg(unix)]
use super::diagnostic_policy_tests::policy_finding;
use super::saved_line_for_finding;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

/// #19029: the published-diagnostic range re-reads the finding's file from
/// the worktree. A FIFO there must read as unavailable (the diagnostic falls
/// back to the analyzer line), not block the sidecar on `open`. A regular
/// file at the same path still yields the saved editor line.
#[test]
fn saved_line_read_refuses_a_fifo_and_reads_a_regular_file() -> Result<(), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-saved-line-fifo-{}-{nanos}",
        std::process::id()
    ));
    let finding = policy_finding();
    let source = root.join(&finding.probe.location.file);
    let parent = source
        .parent()
        .ok_or_else(|| "finding file has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;

    let made = std::process::Command::new("mkfifo")
        .arg(&source)
        .status()
        .map_err(|e| format!("mkfifo: {e}"))?;
    assert!(made.success(), "mkfifo failed");
    // Run on a thread so a regression fails instead of hanging the suite.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe_root = root.clone();
    let probe_finding = finding.clone();
    std::thread::spawn(move || {
        let _ = tx.send(saved_line_for_finding(&probe_root, &probe_finding));
    });
    let from_fifo = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|e| format!("the saved-line read blocked on a FIFO: {e}"))?;
    assert_eq!(from_fifo, None);

    fs::remove_file(&source).map_err(|e| e.to_string())?;
    let mut text = "\n".repeat(41);
    text.push_str("    if amount >= threshold {\n");
    fs::write(&source, text).map_err(|e| e.to_string())?;
    let from_file = saved_line_for_finding(&root, &finding);
    let _ = fs::remove_dir_all(&root);
    let (line, saved) = from_file.ok_or_else(|| "a regular file must read".to_string())?;
    assert_eq!(line, 41);
    assert_eq!(saved, "    if amount >= threshold {");
    Ok(())
}
