mod ingest;
#[path = "queue_live.rs"]
mod queue;

use crate::cli::help;
use crate::cli::suggest::unknown_value;

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_swarm_help();
        return Ok(());
    };
    match subcommand.as_str() {
        "--help" | "-h" => {
            help::print_swarm_help();
            Ok(())
        }
        "queue" => {
            if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
                help::print_swarm_queue_help();
                return Ok(());
            }
            queue::run_with_live_currentness(queue::parse_options(rest)?)
        }
        "ingest" => {
            if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
                help::print_swarm_ingest_help();
                return Ok(());
            }
            ingest::run(ingest::parse_options(rest)?)
        }
        other => Err(unknown_value(
            "swarm subcommand",
            other,
            &["queue", "ingest"],
        )),
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
