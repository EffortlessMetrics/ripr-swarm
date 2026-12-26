#![cfg(not(ripr_lib_test_skip = "startup"))]
use super::routed_mcp_args;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn startup_routes_direct_and_help_mcp_invocations_before_general_cli() {
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "mcp", "--stdio", "--root", "."])),
        Some(args(&["--stdio", "--root", "."]))
    );
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "help", "mcp"])),
        Some(args(&["--help"]))
    );
    assert_eq!(routed_mcp_args(&args(&["ripr", "check"])), None);
}

#[test]
fn startup_splits_flag_equals_value_on_the_mcp_route() {
    // #14292: the MCP route accepts `--name=value` like every command.
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "mcp", "--stdio", "--root=."])),
        Some(args(&["--stdio", "--root", "."]))
    );
}

#[test]
fn startup_extracts_the_global_verbose_flag_in_any_position() {
    // #2610 contract: --verbose works appended or prepended. Startup
    // strips it before routing so the MCP parser never sees it and the
    // route is identical in both spellings.
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "--verbose", "mcp", "--stdio"])),
        Some(args(&["--stdio"]))
    );
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "mcp", "--verbose", "--stdio"])),
        Some(args(&["--stdio"]))
    );
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "-v", "help", "mcp"])),
        Some(args(&["--help"]))
    );
    assert_eq!(routed_mcp_args(&args(&["ripr", "check"])), None);
}

#[test]
fn startup_treats_a_repeated_global_verbose_as_one_enable() {
    // #5009 regression guard for the MCP startup path: the shared
    // extraction removes every occurrence, so a repeat routes to the
    // same MCP argv as a single flag — the same rule the CLI dispatch
    // path pins in `cli::mod.rs`.
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "-v", "-v", "mcp", "--stdio"])),
        Some(args(&["--stdio"]))
    );
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "mcp", "--stdio", "--verbose", "-v"])),
        Some(args(&["--stdio"]))
    );
    assert_eq!(
        routed_mcp_args(&args(&["ripr", "-v", "-v", "help", "mcp"])),
        Some(args(&["--help"]))
    );
}

/// #17735: a non-UTF-8 argument is refused as usage (exit 2), naming its
/// position and lossy spelling, instead of panicking in `std::env::args()`.
#[cfg(unix)]
#[test]
fn startup_refuses_a_non_utf8_argument_instead_of_panicking() -> Result<(), String> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::collect_args;
    let bad = OsString::from_vec(b"bad\xff.diff".to_vec());
    let os_args = vec![
        OsString::from("ripr"),
        OsString::from("check"),
        OsString::from("--diff"),
        bad,
    ];
    let error = collect_args(os_args)
        .err()
        .ok_or("a non-UTF-8 argument must be refused")?;
    assert_eq!(error.exit_code(), 2);
    let message = error.message();
    assert!(
        message.starts_with("argument 3 `bad\u{FFFD}.diff` is not valid UTF-8"),
        "{message}"
    );
    assert!(
        message.contains("Pass a UTF-8 spelling instead"),
        "{message}"
    );

    // A non-UTF-8 program name is never parsed, so it is kept lossily.
    let program = OsString::from_vec(b"ri\xffpr".to_vec());
    assert_eq!(
        collect_args(vec![program, OsString::from("--version")]).ok(),
        Some(args(&["ri\u{FFFD}pr", "--version"]))
    );
    // UTF-8 arguments pass through unchanged.
    assert_eq!(
        collect_args(vec![OsString::from("ripr"), OsString::from("caf\u{e9}")]).ok(),
        Some(args(&["ripr", "caf\u{e9}"]))
    );
    Ok(())
}
