#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

#[test]
fn missing_gap_ledger_names_path_and_recovery_route() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-agent-packet-missing-ledger-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    let missing = root.join("missing-gap-ledger.json");
    let err = render_agent_packet_from_gap_ledger(&root, &missing, "gap:demo")
        .err()
        .ok_or("missing gap ledger must fail")?;
    let expected_path = output::outcome::display_path(&missing);
    assert!(
        err.contains(&format!(
            "agent packet --gap-ledger {expected_path} is invalid:"
        )),
        "{err}"
    );
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("ripr reports gap-ledger --root . --repo-exposure"),
        "error should name the gap-ledger recovery route, got: {err}"
    );
    assert!(!err.contains("os error"), "{err}");
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}
