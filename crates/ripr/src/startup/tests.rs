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

#[cfg(unix)]
#[test]
fn startup_refuses_a_non_utf8_argument_instead_of_panicking() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;
    let bad = std::ffi::OsString::from_vec(b"bad\xff.diff".to_vec());
    let error = match super::utf8_args(vec!["ripr".into(), "check".into(), bad]) {
        Ok(args) => return Err(format!("non-UTF-8 argv must be refused, got {args:?}")),
        Err(error) => error,
    };
    assert_eq!(error.exit_code(), 2);
    assert!(error.message().contains("bad\u{FFFD}.diff"));
    assert!(error.message().contains("not valid UTF-8"));
    Ok(())
}

#[cfg(windows)]
#[test]
fn startup_refuses_an_unpaired_surrogate_argument_instead_of_panicking() -> Result<(), String> {
    use std::os::windows::ffi::OsStringExt;
    // "bad" + unpaired high surrogate + ".diff" is valid WTF-16 but not UTF-8.
    let wide: Vec<u16> = "bad"
        .encode_utf16()
        .chain(std::iter::once(0xD800))
        .chain(".diff".encode_utf16())
        .collect();
    let bad = std::ffi::OsString::from_wide(&wide);
    let error = match super::utf8_args(vec!["ripr".into(), "check".into(), bad]) {
        Ok(args) => return Err(format!("non-UTF-8 argv must be refused, got {args:?}")),
        Err(error) => error,
    };
    assert_eq!(error.exit_code(), 2);
    assert!(error.message().contains("bad\u{FFFD}.diff"));
    assert!(error.message().contains("not valid UTF-8"));
    Ok(())
}
