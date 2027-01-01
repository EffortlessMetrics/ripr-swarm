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
    let gate_text = workflow("rust-gates.yml")?;
    let gate = clippy_commands(&gate_text);
    // A Clippy command written any other way (a `run: |` block, a wrapper)
    // would escape the comparison below.
    assert_eq!(
        gate_text.matches("cargo clippy ").count(),
        gate.len(),
        "rust-gates.yml names a Clippy command outside a one-line `run:`"
    );
    assert_eq!(
        gate.len(),
        5,
        "the required gate's Clippy commands changed; update the focused checks job with them: {gate:?}"
    );
    let focused = workflow("focused-tests.yml")?;
    let checks = clippy_commands(job_block(&focused, "focused-checks")?);
    assert_eq!(checks, gate);
    Ok(())
}

/// Admission refuses a stale relocation owner list; the checks job must run the
/// same scanner before the first build, also after a formatting failure (#19956).
#[test]
fn checks_job_reads_the_relocation_owner_list_as_admission_does() -> Result<(), String> {
    const SCANNER: &str = ".github/actions/pr-candidate-admission/mechanical_relocation.py";
    let focused = workflow("focused-tests.yml")?;
    let checks = job_block(&focused, "focused-checks")?;
    let step = format!(
        "      - name: Relocation owner list\n        if: ${{{{ !cancelled() }}}}\n        run: python3 -I {SCANNER} indirect-owners --check\n"
    );
    let at = checks
        .find(&step)
        .ok_or("the checks job lost the relocation owner check")?;
    let cache = checks
        .find("Swatinem/rust-cache@")
        .ok_or("the checks job lost its read-only cache")?;
    assert!(at < cache, "the check must not wait for a cache restore");
    let routed = workflow("routed-rust.yml")?;
    assert!(routed.contains(&format!("scanner={SCANNER}\n")));
    assert!(routed.contains("indirect-owners --check --repo ."));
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
    // The lint steps still run after a formatting failure, so the cache must
    // too; and the key only matches the hosted gate's with its CARGO_* values.
    assert!(checks.contains(
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3\n        if: ${{ !cancelled() }}\n"
    ));
    assert!(
        checks
            .contains("    env:\n      CARGO_BUILD_JOBS: \"3\"\n      CARGO_TERM_COLOR: always\n")
    );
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

#[test]
fn touched_legs_read_only_their_own_selection_and_run_every_invocation() -> Result<(), String> {
    let focused = workflow("focused-tests.yml")?;
    let legs = job_block(&focused, "focused-tests")?;
    // An empty `lib` list must not fall through to the `other` list.
    assert!(legs.contains(
        "          RUNS: ${{ matrix.leg == 'lib' && steps.touched.outputs.lib || matrix.leg == 'other' && steps.touched.outputs.other || '' }}\n"
    ));
    // A feature-gated test file is empty under the default features; a branch
    // that edits only such a file must not get a red result.
    assert!(legs.contains("          NEXTEST_NO_TESTS: warn\n          LEG: ${{ matrix.leg }}\n"));
    assert!(legs.contains(
        "            cargo nextest run --locked --profile ci --no-fail-fast \"${args[@]}\" -E \"$HOST_FILTER\" || failed=1\n"
    ));
    assert!(legs.contains("          exit \"$failed\"\n"));
    // Both routes leave out the tests that need a real directory deny on a
    // Windows host, where Git for Windows bash bypasses it.
    assert_eq!(
        legs.matches("not test(/denies_creation|denying_subdirectories|real_unreadable_subtree/)")
            .count(),
        2
    );
    // The selection and its run are the `touched` route; the filterset step is
    // every other route. Exactly one of the two run steps applies.
    assert_eq!(
        legs.matches("        if: inputs.filter == 'touched'\n")
            .count(),
        2
    );
    assert_eq!(
        legs.matches("        if: inputs.filter != 'touched'\n")
            .count(),
        1
    );
    // Renames report both sides and non-ASCII names stay unquoted.
    assert_eq!(
        focused
            .matches("git -c core.quotePath=false diff --no-renames --name-only \"$base\" HEAD | cargo run")
            .count(),
        2
    );
    let checks = job_block(&focused, "focused-checks")?;
    assert!(
        checks.contains(
            "        if: ${{ !cancelled() && steps.touched.outputs.goldens == 'yes' }}\n"
        )
    );
    let result = job_block(&focused, "focused-tests-result")?;
    assert!(result.contains("[ -n \"$SELECTED\" ] || [ \"$FILTER\" = touched ] || {"));
    Ok(())
}
