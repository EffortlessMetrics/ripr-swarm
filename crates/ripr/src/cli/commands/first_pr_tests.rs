#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::super::tests::args;
use super::first_pr;
use crate::output::first_pr::FirstPrOptions;

fn parse_options(args: &[String]) -> Result<FirstPrOptions, String> {
    super::parse_options(args, "first-pr")
}

#[test]
fn first_pr_dispatch_wiring_help_exits_cleanly() {
    assert_eq!(first_pr(&args(&["--help"])), Ok(()));
}

#[test]
fn parse_accepts_artifact_paths_and_check() -> Result<(), String> {
    let parsed = parse_options(&[
        "--root".to_string(),
        "repo".to_string(),
        "--base".to_string(),
        "origin/main".to_string(),
        "--head".to_string(),
        "HEAD".to_string(),
        "--check-output".to_string(),
        "check.json".to_string(),
        "--gap-ledger".to_string(),
        "gap.json".to_string(),
        "--out-dir".to_string(),
        "out".to_string(),
        "--check".to_string(),
    ])?;
    assert_eq!(parsed.root, "repo");
    assert_eq!(parsed.base, "origin/main");
    assert!(parsed.base_explicit);
    assert!(!FirstPrOptions::default().base_explicit);
    assert_eq!(parsed.head, "HEAD");
    assert_eq!(parsed.check_output.as_deref(), Some("check.json"));
    assert_eq!(parsed.gap_ledger, "gap.json");
    assert_eq!(parsed.out_dir, "out");
    assert!(parsed.check);
    assert!(parsed.preflight);
    assert!(!FirstPrOptions::default().preflight);
    assert_eq!(
        parse_options(&["--gap-ledger".to_string(), "".to_string()]),
        Err("first-pr --gap-ledger requires a non-empty value; pass a value right after --gap-ledger".to_string())
    );
    match parse_options(&["--gap-ledgr".to_string()]) {
        Err(unknown)
            if unknown.contains("Did you mean `--gap-ledger`?")
                && unknown.contains("Run `ripr first-pr --help`.") => {}
        other => {
            return Err(format!(
                "first-pr typo must suggest --gap-ledger from its help body, got {other:?}"
            ));
        }
    }
    Ok(())
}

/// #10543 item 4: `--output-dir` is the documented spelling and
/// `--out-dir` the hidden alias; both set the same directory.
#[test]
fn output_dir_and_its_out_dir_alias_set_the_same_directory() -> Result<(), String> {
    for flag in ["--output-dir", "--out-dir"] {
        let parsed = parse_options(&[flag.to_string(), "reports-here".to_string()])?;
        assert_eq!(parsed.out_dir, "reports-here", "{flag}");
    }
    Ok(())
}
