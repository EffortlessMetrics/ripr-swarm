#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::app::causal_projection::{CanonicalDeltaLoad, CausalDeltaSubject};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn only_causal_change_classes_can_block() {
    for attribution in [
        DeltaAttribution::IntroducedByChange,
        DeltaAttribution::WeakenedByChange,
        DeltaAttribution::ReintroducedByChange,
    ] {
        assert!(CausalDeltaAuthority::allows_blocking(attribution));
    }
    for attribution in [
        DeltaAttribution::ResolvedByChange,
        DeltaAttribution::ChangedSurfaceExisting,
        DeltaAttribution::AdjacentPreexisting,
        DeltaAttribution::BaselineExisting,
        DeltaAttribution::ComparisonUnknown,
    ] {
        assert!(!CausalDeltaAuthority::allows_blocking(attribution));
    }
}

#[test]
fn incomplete_coverage_fails_closed_for_every_identity() {
    let authority = CausalDeltaAuthority {
        by_gap_id: BTreeMap::from([(
            "gap:introduced".to_string(),
            DeltaAttribution::IntroducedByChange,
        )]),
        complete: false,
        ambiguous_items: 1,
        unknown_items: 2,
    };
    assert_eq!(
        authority.attribution_for(Some("gap:introduced")),
        DeltaAttribution::ComparisonUnknown
    );
    assert!(authority.disclosure().contains("1 ambiguous"));
    assert!(authority.disclosure().contains("2 unknown"));
}

#[test]
fn unknown_or_missing_identity_is_not_causal() {
    let authority = CausalDeltaAuthority {
        by_gap_id: BTreeMap::from([(
            "gap:introduced".to_string(),
            DeltaAttribution::IntroducedByChange,
        )]),
        complete: true,
        ambiguous_items: 0,
        unknown_items: 0,
    };
    assert_eq!(
        authority.attribution_for(Some("gap:other")),
        DeltaAttribution::ComparisonUnknown
    );
    assert_eq!(
        authority.attribution_for(None),
        DeltaAttribution::ComparisonUnknown
    );
}

#[test]
fn loader_reads_versioned_delta_and_preserves_non_causal_classes() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-gate-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create fixture: {error}"))?;
    }
    fs::write(
        &path,
        r#"{
              "schema_version":"0.1",
              "base":{"commit":"1111111111111111111111111111111111111111"},
              "head":{"commit":"2222222222222222222222222222222222222222"},
              "coverage":{"ambiguous_items":0,"unknown_items":0},
              "deltas":[
                {"canonical_gap_id":"gap:introduced","delta_attribution":"introduced_by_change"},
                {"canonical_gap_id":"gap:resolved","delta_attribution":"resolved_by_change"}
              ]
            }"#,
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    let subject = CausalDeltaSubject::new(
        "2222222222222222222222222222222222222222",
        Some("1111111111111111111111111111111111111111".to_string()),
    );
    let stale_subject = CausalDeltaSubject::new(
        "3333333333333333333333333333333333333333",
        Some("1111111111111111111111111111111111111111".to_string()),
    );
    // #18061: the same file read for another head never becomes authority.
    match CausalDeltaAuthority::load(&root, Some(&stale_subject))? {
        CanonicalDeltaLoad::NotApplicable(reason) if reason.contains("3333333") => {}
        other => return Err(format!("stale delta must not load as authority: {other:?}")),
    }
    let authority = CausalDeltaAuthority::load(&root, Some(&subject))?
        .loaded()
        .ok_or("expected authority")?;
    if !CausalDeltaAuthority::allows_blocking(authority.attribution_for(Some("gap:introduced"))) {
        return Err("introduced class was not accepted by gate authority".to_string());
    }
    if CausalDeltaAuthority::allows_blocking(authority.attribution_for(Some("gap:resolved"))) {
        return Err("resolved class was accepted by gate authority".to_string());
    }
    // A versioned file that lacks the payload stays a configuration error,
    // even when it also names no matching subject: malformed input must not
    // pass as a stale artifact and turn a blocking gate into a warning.
    fs::write(&path, r#"{"schema_version":"0.1"}"#)
        .map_err(|error| format!("write fixture: {error}"))?;
    let malformed = CausalDeltaAuthority::load(&root, Some(&stale_subject));
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    match malformed {
        Err(error) if error.contains("canonical delta missing coverage") => Ok(()),
        other => Err(format!("malformed delta must be a load error: {other:?}")),
    }
}

/// A FIFO at the canonical delta path must be refused without blocking load.
#[cfg(unix)]
#[test]
fn load_refuses_fifo_and_device_link_without_blocking() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-causal-nonregular-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let path = root.join(DEFAULT_CANONICAL_DELTA);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create fixture: {error}"))?;
    }
    let fifo = root.join("fifo-delta.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|error| format!("mkfifo: {error}"))?;
    assert!(made.success(), "mkfifo failed");
    std::fs::rename(&fifo, &path).map_err(|error| format!("install fifo: {error}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let probe_root = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(CausalDeltaAuthority::load(&probe_root, None));
    });
    let loaded = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|error| format!("load blocked on FIFO canonical delta: {error}"))?;
    if loaded.is_ok() {
        return Err("fifo delta must be refused, not loaded".to_string());
    }

    fs::remove_file(&path).map_err(|error| format!("remove fifo: {error}"))?;
    std::os::unix::fs::symlink("/dev/zero", &path).map_err(|error| format!("symlink: {error}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let probe_root = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(CausalDeltaAuthority::load(&probe_root, None));
    });
    let loaded = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|error| format!("load blocked on device link: {error}"))?;
    if loaded.is_ok() {
        return Err("device link must be refused".to_string());
    }

    fs::remove_file(&path).map_err(|error| format!("remove device link: {error}"))?;
    let subject = CausalDeltaSubject::new(
        "2222222222222222222222222222222222222222",
        Some("1111111111111111111111111111111111111111".to_string()),
    );
    fs::write(
        &path,
        r#"{
              "schema_version":"0.1",
              "base":{"commit":"1111111111111111111111111111111111111111"},
              "head":{"commit":"2222222222222222222222222222222222222222"},
              "coverage":{"ambiguous_items":0,"unknown_items":0},
              "deltas":[]
            }"#,
    )
    .map_err(|error| format!("write control delta: {error}"))?;
    assert!(
        matches!(
            CausalDeltaAuthority::load(&root, Some(&subject))?,
            CanonicalDeltaLoad::Loaded(_)
        ),
        "regular file control must load"
    );
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}
