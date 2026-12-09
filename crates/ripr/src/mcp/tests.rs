#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "mcp"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn help_tool_list_has_a_single_conjunction() {
    // The tool sentence joins its last two names with one "and"; a second
    // "and" before the final tool reads as a doubled conjunction.
    assert!(
        MCP_HELP.contains("`ripr_get_repair_card`, and `ripr_list_repair_attempts`"),
        "{MCP_HELP}"
    );
    assert!(
        !MCP_HELP.contains("`ripr_get_receipt_status`, and"),
        "{MCP_HELP}"
    );
}

#[test]
fn terminal_hint_is_written_only_for_terminal_stdin() {
    let mut shown = Vec::new();
    write_terminal_hint(true, &mut shown);
    let text = String::from_utf8_lossy(&shown);
    assert!(text.contains("ripr init --mcp"), "{text}");

    let mut piped = Vec::new();
    write_terminal_hint(false, &mut piped);
    assert!(piped.is_empty());
}

#[test]
fn extended_help_pair_is_rejected_on_the_direct_route() -> Result<(), String> {
    // #9867: startup dispatches `ripr mcp` straight here, bypassing
    // `CliCommand::from_parts`; the pair must be a usage error naming
    // the supported routes, not ordinary help discarding `--all`.
    for argv in [
        ["--help", "--all"].as_slice(),
        ["--all", "--help"].as_slice(),
        ["-h", "--all"].as_slice(),
    ] {
        let err = run(&args(argv))
            .err()
            .ok_or_else(|| format!("{argv:?} must be rejected on the direct MCP route"))?;
        assert!(err.contains("not supported"), "{err}");
        assert!(err.contains("ripr help --all"), "{err}");
    }
    Ok(())
}

#[test]
fn terminal_hint_survives_an_unwritable_stderr() {
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }
    write_terminal_hint(true, &mut Closed);
}

#[test]
fn parser_rejects_unknown_and_ambiguous_root_arguments() {
    assert_eq!(
        run(&args(&["--bad"])),
        Err("unknown mcp argument \"--bad\". Run `ripr mcp --help`.".to_string())
    );
    // Near-miss flags get the shared suggestion; a distant flag does not.
    assert_eq!(
        run(&args(&["--stido"])),
        Err(
            "unknown mcp argument \"--stido\". Did you mean `--stdio`? Run `ripr mcp --help`."
                .to_string()
        )
    );
    assert_eq!(
        run(&args(&["--root"])),
        Err("missing value for --root; pass the workspace directory after --root (`ripr mcp --help` shows usage)".to_string())
    );
    // A following option token is a missing value, not a path:
    // `--root --help` must surface help, not a directory named `--help`.
    assert!(
        run(&args(&["--root", "--help"]))
            .err()
            .is_some_and(|err| err.contains("missing value for --root"))
    );
    assert!(
        run(&args(&["--root", "--stdio"]))
            .err()
            .is_some_and(|err| err.contains("missing value for --root"))
    );
    assert_eq!(
        run(&args(&["--root", ".", "--root", "."])),
        Err("--root may be passed only once; remove the extra --root".to_string())
    );
}
