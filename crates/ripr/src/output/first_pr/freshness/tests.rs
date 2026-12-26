#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use serde_json::json;

#[test]
fn current_version_is_fresh() {
    let packet = json!({ START_HERE_RIPR_VERSION_FIELD: producing_ripr_version() });
    assert_eq!(
        start_here_packet_version_freshness(&packet),
        StartHereVersionFreshness::Current
    );
    assert_eq!(
        start_here_version_stale_detail(&StartHereVersionFreshness::Current),
        None
    );
}

#[test]
fn missing_version_is_stale_evidence() -> Result<(), String> {
    let packet = json!({ "schema_version": "0.1", "tool": "ripr" });
    let freshness = start_here_packet_version_freshness(&packet);
    assert_eq!(freshness, StartHereVersionFreshness::Missing);
    let detail = start_here_version_stale_detail(&freshness)
        .ok_or_else(|| "missing version should be stale".to_string())?;
    assert!(detail.contains(START_HERE_STALE_EVIDENCE), "{detail}");
    assert!(detail.contains("missing ripr_version"), "{detail}");
    Ok(())
}

#[test]
fn other_version_is_stale_evidence() -> Result<(), String> {
    let recorded = if producing_ripr_version() == "0.10.0" {
        "0.9.0"
    } else {
        "0.10.0"
    };
    let packet = json!({ START_HERE_RIPR_VERSION_FIELD: recorded });
    let freshness = start_here_packet_version_freshness(&packet);
    assert_eq!(
        freshness,
        StartHereVersionFreshness::Mismatch {
            recorded: recorded.to_string()
        }
    );
    let detail = start_here_version_stale_detail(&freshness)
        .ok_or_else(|| "mismatched version should be stale".to_string())?;
    assert!(detail.contains(START_HERE_STALE_EVIDENCE), "{detail}");
    assert!(detail.contains(recorded), "{detail}");
    assert!(detail.contains(producing_ripr_version()), "{detail}");
    Ok(())
}

#[test]
fn missing_file_is_unreadable_stale_evidence() -> Result<(), String> {
    let freshness =
        start_here_json_version_freshness(Path::new("/nonexistent-ripr-start-here-packet.json"));
    assert_eq!(freshness, StartHereVersionFreshness::Unreadable);
    let detail = start_here_version_stale_detail(&freshness)
        .ok_or_else(|| "unreadable packet should be stale".to_string())?;
    assert!(detail.contains(START_HERE_STALE_EVIDENCE), "{detail}");
    Ok(())
}

/// A FIFO at `start-here.json` must read as unreadable, not block (#19218).
#[cfg(unix)]
#[test]
fn fifo_start_here_json_is_unreadable_without_blocking() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!(
        "ripr-start-here-fifo-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let json = dir.join("start-here.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&json)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = mpsc::channel();
    let probe = json.clone();
    std::thread::spawn(move || {
        let _ = tx.send(start_here_json_version_freshness(&probe));
    });
    let freshness = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|err| format!("freshness blocked on fifo: {err}"))?;
    assert_eq!(freshness, StartHereVersionFreshness::Unreadable);
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(())
}
