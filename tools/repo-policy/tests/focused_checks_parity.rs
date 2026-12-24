//! The manual `Focused Tests` checks job claims to run the queue's Clippy
//! commands before a pull request is queued (#19956). Bind that claim to the
//! required gate's own command lines, so a lint the queue adds or changes
//! cannot silently leave the pre-queue check.
#[path = "../test_support.rs"]
mod test_support;

fn workflow(name: &str) -> Result<String, String> {
    std::fs::read_to_string(
        test_support::workspace_root()?
            .join(".github/workflows")
            .join(name),
    )
    .map_err(|error| format!("{name}: {error}"))
}

/// Every `run: cargo clippy ...` command line of a workflow, in order.
fn clippy_commands(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("run: "))
        .filter(|command| command.starts_with("cargo clippy "))
        .map(str::to_string)
        .collect()
}

fn job_block<'a>(text: &'a str, job: &str) -> Result<&'a str, String> {
    let marker = format!("\n  {job}:\n");
    let start = text
        .find(&marker)
        .ok_or_else(|| format!("missing job {job}"))?
        + marker.len();
    let tail = &text[start..];
    let end = tail
        .match_indices('\n')
        .map(|(index, _)| index + 1)
        .find(|&index| {
            let line = tail[index..].lines().next().unwrap_or_default();
            line.starts_with("  ") && !line.starts_with("   ") && line.trim_end().ends_with(':')
        })
        .unwrap_or(tail.len());
    Ok(&tail[..end])
}

#[test]
fn checks_job_runs_every_clippy_command_of_the_required_gate() -> Result<(), String> {
    let gate = clippy_commands(&workflow("rust-gates.yml")?);
    assert_eq!(
        gate.len(),
        3,
        "the required gate's Clippy commands changed; update the focused checks job with them: {gate:?}"
    );
    let focused = workflow("focused-tests.yml")?;
    let checks = clippy_commands(job_block(&focused, "focused-checks")?);
    assert_eq!(checks, gate);
    Ok(())
}

#[test]
fn checks_job_formats_before_any_build_and_keeps_reporting_after_a_failure() -> Result<(), String> {
    let focused = workflow("focused-tests.yml")?;
    let checks = job_block(&focused, "focused-checks")?;
    let format = checks
        .find("        run: cargo fmt --check\n")
        .ok_or("the checks job lost its formatting command")?;
    let cache = checks
        .find("Swatinem/rust-cache@")
        .ok_or("the checks job lost its read-only cache")?;
    assert!(
        format < cache,
        "formatting must not wait for a cache restore"
    );
    assert!(checks.contains("          save-if: false\n"));
    assert!(checks.contains("        run: cargo xtask goldens check-with-fixtures\n"));
    // Each lint step and the goldens step carry a condition that survives an
    // earlier failure; a bare step would hide every later class.
    let steps: Vec<&str> = checks.split("\n      - name: ").skip(1).collect();
    for step in steps
        .iter()
        .filter(|step| step.contains("cargo clippy ") || step.contains("goldens check"))
    {
        assert!(
            step.contains("        if: ${{ !cancelled()"),
            "step stops reporting after an earlier failure: {}",
            step.lines().next().unwrap_or_default()
        );
    }
    Ok(())
}

#[test]
fn result_job_requires_the_checks_job_and_touched_is_the_default() -> Result<(), String> {
    let focused = workflow("focused-tests.yml")?;
    let result = job_block(&focused, "focused-tests-result")?;
    assert!(result.contains("    needs: [focused-tests, focused-checks]\n"));
    assert!(result.contains(
        "[ \"$CHECKS_RESULT\" = success ] || [ \"$CHECKS_RESULT\" = skipped ] || { echo \"::error::"
    ));
    assert!(focused.contains("        default: touched\n"));
    assert!(focused.contains(
        "    if: inputs.checks == 'yes' || (inputs.checks == 'auto' && inputs.filter == 'touched')\n"
    ));
    // Both test legs and the checks job read the same selection command.
    assert_eq!(
        focused
            .matches("cargo run --locked --quiet -p repo-policy -- focused-selection")
            .count(),
        2
    );
    Ok(())
}
