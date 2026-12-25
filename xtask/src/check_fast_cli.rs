//! Run selected local contract tests and verify the named case actually passed.

pub(super) const CLI_GATE: &str = "cli-help-parity";
const TEST: &str = "cli::help::tests::every_parsed_flag_agrees_with_its_help_documentation";

pub(super) fn cli_help(diagnostics: &mut Vec<crate::run::CommandDiagnostic>) -> Result<(), String> {
    run_exact(CLI_GATE, &["-p", "ripr", "--lib"], TEST, diagnostics)
}

pub(super) const DOCS_GATE: &str = "docs-history-workflow";
pub(super) fn selects_docs_history(changed: &[String]) -> bool {
    cfg!(unix)
        && changed.iter().any(|path| {
            matches!(
                path.as_str(),
                ".github/workflows/routed-rust.yml" | "xtask/tests/docs_history_fetch.rs"
            )
        })
}

pub(super) fn docs_history(
    diagnostics: &mut Vec<crate::run::CommandDiagnostic>,
) -> Result<(), String> {
    run_exact(
        DOCS_GATE,
        &[
            "-p",
            "xtask",
            "--no-default-features",
            "--test",
            "docs_history_fetch",
        ],
        "fallback_and_event_scope_are_wired_in_the_actual_job",
        diagnostics,
    )
}

fn run_exact(
    gate: &str,
    target: &[&str],
    test: &str,
    diagnostics: &mut Vec<crate::run::CommandDiagnostic>,
) -> Result<(), String> {
    let args: Vec<String> = ["test", "--locked"]
        .into_iter()
        .chain(target.iter().copied())
        .chain([
            test, "--", "--exact", "--format", "pretty", "--color", "never",
        ])
        .map(str::to_owned)
        .collect();
    eprintln!("$ cargo {}", args.join(" "));
    let captured = crate::run::capture_output_without_timeout("cargo", &args, &[], gate);
    diagnostics.push(crate::run::CommandDiagnostic::captured(
        "cargo", &args, &captured,
    ));
    let output = captured?;
    print!("{}", output.stdout);
    eprint!("{}", output.stderr);
    let status = output
        .status
        .ok_or_else(|| format!("{gate} produced no native status"))?;
    if output.timed_out || !status.success() {
        return Err(format!("{gate} failed with {status}"));
    }
    validate_execution(test, &output.stdout)
}

fn validate_execution(test: &str, stdout: &str) -> Result<(), String> {
    // Cargo succeeds for an exact filter matching zero tests. Require the
    // named nonignored case and the one-case libtest result, not merely exit 0.
    let expected = format!("test {test} ... ok");
    if stdout
        .lines()
        .filter(|line| line.trim() == expected)
        .count()
        == 1
        && stdout
            .lines()
            .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
    {
        Ok(())
    } else {
        Err(format!(
            "execution not established: expected exactly one passing `{test}`; update the focused selector if the test moved"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_passing_case_establishes_execution() -> Result<(), String> {
        validate_execution(
            TEST,
            &format!(
                "\nrunning 1 test\ntest {TEST} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 11474 filtered out; finished in 0.35s\n"
            ),
        )
    }

    #[test]
    fn zero_ignored_or_wrong_case_cannot_establish_execution() {
        for output in [
            "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored;",
            &format!("test {TEST} ... ok\n"),
            &format!(
                "test {TEST}_renamed ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;"
            ),
            &format!("test {TEST} ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored;"),
            &format!("test {TEST} ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored;"),
            &format!(
                "test {TEST} ... ok\ntest {TEST} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;"
            ),
        ] {
            assert!(
                validate_execution(TEST, output).is_err(),
                "accepted {output:?}"
            );
        }
    }
}
