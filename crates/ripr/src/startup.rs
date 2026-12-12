#![forbid(unsafe_code)]

use ripr::cli::CommandError;

pub(crate) fn run() -> Result<(), CommandError> {
    dispatch(collect_args(std::env::args_os())?)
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

/// #17735: `std::env::args()` panics on an argument that is not valid
/// Unicode, which printed an internal-error report with a backtrace for an
/// ordinary legacy-encoded file name. Read the OS arguments and refuse such
/// an argument as usage (exit 2) instead. The program name is never parsed,
/// so it is rendered lossily rather than refused.
fn collect_args(
    os_args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Vec<String>, CommandError> {
    let mut args = Vec::new();
    for (position, arg) in os_args.into_iter().enumerate() {
        match arg.into_string() {
            Ok(arg) => args.push(arg),
            Err(arg) if position == 0 => args.push(arg.to_string_lossy().into_owned()),
            Err(arg) => {
                // `CommandError`'s `Display` applies the terminal escape.
                let shown = arg.to_string_lossy();
                return Err(CommandError::Failure(format!(
                    "argument {position} `{shown}` is not valid UTF-8, and ripr reads only UTF-8 arguments. Pass a UTF-8 spelling instead (for example rename the file, or link it under a UTF-8 name and pass that path)."
                )));
            }
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests;
