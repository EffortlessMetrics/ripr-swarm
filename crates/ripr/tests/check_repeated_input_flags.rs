//! `ripr check` refuses a repeated input flag with a different value instead
//! of silently keeping the last one (#17579), the rule `--root` already
//! follows (#9008). An identical repeat is absorbed. Tuning flags such as
//! `--mode` keep the last-wins override; that is pinned in `cli_smoke.rs`.

use std::process::Command;
use std::process::Output;

fn check(args: &[&str]) -> Result<Output, String> {
    let dir = std::env::temp_dir();
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&dir)
        .arg("check")
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))
}

#[test]
fn a_conflicting_repeat_of_an_input_flag_is_refused() -> Result<(), String> {
    let mut failures = Vec::new();
    for flag in [
        "--base",
        "--diff",
        "--candidate-tree",
        "--candidate-base",
        "--gap-ledger",
        "--perl-facts",
        "--suppression-policy",
        "--write-artifact",
    ] {
        let output = check(&[flag, "first.value", flag, "second.value"])?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = format!(
            "ripr: check takes {flag} once (got 'first.value' and 'second.value'); pass one of them"
        );
        if output.status.code() != Some(2) || stderr.trim_end() != expected {
            failures.push(format!(
                "{flag}: expected exit 2 and `{expected}`, got {:?}:\n{stderr}",
                output.status.code()
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n---\n"))
    }
}

#[test]
fn an_identical_repeat_is_absorbed() -> Result<(), String> {
    // The later conflicting `--diff` stops the run at argv parsing, so
    // reaching its refusal shows the identical `--base` repeat passed.
    let output = check(&[
        "--base", "main", "--base", "main", "--diff", "a.diff", "--diff", "b.diff",
    ])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(2) || !stderr.contains("takes --diff once") {
        return Err(format!(
            "identical --base repeat must be absorbed, got {:?}:\n{stderr}",
            output.status.code()
        ));
    }
    Ok(())
}
