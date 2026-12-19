//! Trusted runner entry point for the canonical RIPR shard adjudicator.
use std::process::ExitCode;

#[path = "../../../xtask/src/verify_test_shards.rs"]
mod verify_test_shards;

mod run {
    use std::path::Path;
    use std::process::Command;

    // The adjudicator needs exactly two read-only Git object queries.
    pub(crate) fn run_output_owned_in(
        program: &str,
        args: &[String],
        directory: &Path,
    ) -> Result<String, String> {
        if program != "git"
            || args.first().map(String::as_str) != Some("--no-replace-objects")
            || !matches!(
                args.get(1).map(String::as_str),
                Some("rev-parse" | "ls-tree")
            )
        {
            return Err("unsupported subject object query".into());
        }
        let output = Command::new("git")
            .args(args)
            .current_dir(directory)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!("subject object query failed: {}", output.status));
        }
        String::from_utf8(output.stdout).map_err(|error| error.to_string())
    }
}

fn main() -> ExitCode {
    match verify_test_shards::run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
