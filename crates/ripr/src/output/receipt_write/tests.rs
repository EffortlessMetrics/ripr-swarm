#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::receipt_write_command;

#[test]
fn receipt_write_command_emits_canonical_form_with_out_path() {
    // RIPR-SPEC-0079: receipt_command must start with `ripr receipt write --gap`.
    // Host-aware quoting (#7729).
    assert_eq!(
        receipt_write_command(
            "gap:rust:pricing:discount:threshold-boundary",
            "cargo xtask fixtures boundary_gap",
            Some("target/ripr/receipts/gap-rust-pricing.json"),
        ),
        format!(
            "ripr receipt write --gap gap:rust:pricing:discount:threshold-boundary --verify-command {} --status not_run --out target/ripr/receipts/gap-rust-pricing.json",
            "'cargo xtask fixtures boundary_gap'"
        )
    );
}

#[test]
fn receipt_write_command_emits_canonical_form_without_out_path() {
    assert_eq!(
        receipt_write_command(
            "gap:rust:pricing:discount:threshold-boundary",
            "cargo xtask fixtures boundary_gap",
            None,
        ),
        format!(
            "ripr receipt write --gap gap:rust:pricing:discount:threshold-boundary --verify-command {} --status not_run",
            "'cargo xtask fixtures boundary_gap'"
        )
    );
}

#[test]
fn receipt_write_command_quotes_gap_id_with_special_chars() {
    // Gap IDs with `>` / `=` / spaces need shell quoting.
    let cmd = receipt_write_command(
        "gap:python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
        "pytest tests/test_pricing.py::test_smoke",
        Some("target/ripr/receipts/gap.json"),
    );
    assert!(
        cmd.starts_with("ripr receipt write --gap "),
        "command must start with ripr receipt write --gap, got: {cmd}"
    );
    assert!(
        !cmd.contains("ripr outcome"),
        "receipt_write_command must never emit ripr outcome, got: {cmd}"
    );
}

#[test]
fn receipt_write_command_quoting_is_host_independent() {
    // #8437: the canonical string is stored in versioned records, so
    // its quoting must not depend on the host shell.
    assert_eq!(
        receipt_write_command(
            "gap:rust:pricing:discount",
            "npx --no-install jest tests/pricing.test.ts",
            Some("target/ripr/receipts/gap.json"),
        ),
        "ripr receipt write --gap gap:rust:pricing:discount --verify-command 'npx --no-install jest tests/pricing.test.ts' --status not_run --out target/ripr/receipts/gap.json"
    );
}

#[test]
fn receipt_write_command_status_is_always_not_run() {
    let cmd = receipt_write_command("gap:rust:some:gap", "cargo test -p ripr", None);
    assert!(
        cmd.contains("--status not_run"),
        "synthesized receipt command must use --status not_run, got: {cmd}"
    );
}
