#![forbid(unsafe_code)]

use ripr::cli::CommandError;

pub(crate) fn run() -> Result<(), CommandError> {
    dispatch(collect_args()?)
}

fn dispatch(args: Vec<String>) -> Result<(), CommandError> {
    if let Some(mcp_args) = routed_mcp_args(&args) {
        return ripr::mcp::run(&mcp_args).map_err(CommandError::from);
    }
    ripr::cli::run_with_interrupt_handling(args)
}

fn routed_mcp_args(args: &[String]) -> Option<Vec<String>> {
    // #2610: the global --verbose/-v spelling works in any position, so the
    // route check skips those tokens; `ripr --verbose mcp` and
    // `ripr mcp --verbose` route identically. #5009: on the MCP route the
    // flag is removed by the same single owner the CLI dispatch uses
    // (`ripr::cli::extract_global_verbose`), so the stripping rule cannot
    // diverge between command families. The verbose diagnostic goes to
    // stderr and MCP protocol frames occupy stdout, so the protocol stream
    // stays clean.
    let body: Vec<&String> = args
        .iter()
        .skip(1)
        .filter(|arg| !matches!(arg.as_str(), "--verbose" | "-v"))
        .collect();
    let is_direct = body.first().is_some_and(|first| *first == "mcp");
    let is_help_route = body.first().is_some_and(|first| *first == "help")
        && body.get(1).is_some_and(|second| *second == "mcp");
    if !is_direct && !is_help_route {
        return None;
    }
    // #14292: the MCP route accepts `--name=value` like every CLI command.
    let mut owned = ripr::cli::split_long_flag_values(args.to_vec());
    if ripr::cli::extract_global_verbose(&mut owned) {
        ripr::set_verbose(true);
        eprintln!("ripr: verbose mode enabled");
    } else if ripr::cli::verbose_requested_by_env() {
        // Stderr diagnostics only and no notice: MCP frames own stdout.
        ripr::set_stderr_diagnostics(true);
    }
    if is_help_route {
        let mut routed = vec!["--help".to_string()];
        // `owned` still carries argv[0]; drop it plus the `help mcp` pair.
        routed.extend(owned.into_iter().skip(3));
        return Some(routed);
    }
    // `owned` still carries argv[0]; drop it plus the `mcp` command itself.
    Some(owned.into_iter().skip(2).collect())
}

/// #17735: `std::env::args()` panics on a non-Unicode argument, so collect the
/// raw OS strings and refuse one that is not valid UTF-8 as ordinary usage
/// (exit 2). On Windows the OS form is WTF-16, so only unpaired surrogates hit
/// this; the lossy rendering names the argument either way.
fn collect_args() -> Result<Vec<String>, CommandError> {
    utf8_args(std::env::args_os())
}

fn utf8_args(
    raw: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Vec<String>, CommandError> {
    raw.into_iter()
        .map(|arg| {
            arg.into_string().map_err(|bad| {
                CommandError::Failure(format!(
                    "argument {:?} is not valid UTF-8; pass UTF-8 arguments (rename the file or use a UTF-8 path)",
                    bad.to_string_lossy()
                ))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
