//! Early failure of the native Rust gate keeps its full checks and custody.
const WORKFLOW: &str = include_str!("../../../../.github/workflows/rust-gates.yml");
const CURRENT: &str = "Check native queue group before goldens";
const CURRENT_BEFORE_CLIPPY: &str = "Check native queue group before Clippy";
const GOLDENS: &str = "Golden and fixture contracts";
const ALL_FEATURES: &str = "Strict all-features ripr Clippy";
const WORKSPACE: &str = "Strict workspace Clippy";

fn marker(name: &str) -> String {
    format!("      - name: {name}\n")
}

/// Read only one indented mapping/list body. A later peer job cannot
/// contribute text to the selected step, even when it is the last step.
fn contents_at<'a>(source: &'a str, header: &str, body_indent: usize) -> Option<&'a str> {
    let mut offset = 0;
    let start = source.split_inclusive('\n').find_map(|line| {
        offset += line.len();
        (line.trim_end_matches(['\n', '\r']) == header).then_some(offset)
    })?;
    let rest = &source[start..];
    let mut length = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && line.bytes().take_while(|byte| *byte == b' ').count() < body_indent
        {
            break;
        }
        length += line.len();
    }
    Some(&rest[..length])
}

fn gate_steps(source: &str) -> &str {
    contents_at(source, "jobs:", 2)
        .and_then(|jobs| contents_at(jobs, "  rust-gates:", 4))
        .and_then(|gate| contents_at(gate, "    steps:", 6))
        .unwrap_or_default()
}

fn step_contents<'a>(steps: &'a str, name: &str) -> &'a str {
    contents_at(steps, marker(name).trim_end(), 8).unwrap_or_default()
}

fn ordered(source: &str, names: &[&str]) -> bool {
    names
        .iter()
        .try_fold(0, |previous, name| {
            let header = marker(name);
            let mut positions = source
                .lines()
                .enumerate()
                .filter_map(|(position, line)| (line == header.trim_end()).then_some(position));
            let position = positions.next()?;
            (position >= previous && positions.next().is_none()).then_some(position + 1)
        })
        .is_some()
}

fn golden_order_is_valid(source: &str) -> bool {
    ordered(
        gate_steps(source),
        &[
            "Repository policy preflight",
            "Add swap headroom for the lint builds",
            CURRENT,
            "Prepare fresh base merge for goldens",
            GOLDENS,
            "Remove fresh goldens worktree",
            "Retain wildcard calibration producer outputs",
            CURRENT_BEFORE_CLIPPY,
            "Record lint memory baseline",
            ALL_FEATURES,
            WORKSPACE,
            "Report lint memory pressure",
        ],
    )
}

fn has_step_property(step: &str, expected: &str) -> bool {
    step.lines()
        .any(|line| line.strip_prefix("        ") == Some(expected))
}

fn runs_command(step: &str, expected: &str) -> bool {
    let mut lines = step.lines();
    let run = lines.find_map(|line| line.strip_prefix("        run: "));
    match run {
        Some("|") => lines
            .take_while(|line| line.trim().is_empty() || line.starts_with("          "))
            .any(|line| line.strip_prefix("          ") == Some(expected)),
        inline => inline == Some(expected),
    }
}

// These five steps are unconditional and fail-closed in the supported lane.
// Do not let a required command survive merely as a disabled step.
fn is_required_step(step: &str) -> bool {
    step.lines()
        .filter_map(|line| line.strip_prefix("        "))
        .all(|line| !line.starts_with("if:") && !line.starts_with("continue-on-error:"))
}

fn required_proof_is_retained(source: &str) -> bool {
    let steps = gate_steps(source);
    [
        (GOLDENS, "cargo xtask goldens check-with-fixtures"),
        (ALL_FEATURES, "cargo clippy -p ripr --all-targets --all-features -- -D warnings"),
        (WORKSPACE, "cargo clippy --workspace --all-targets -- -D warnings"),
    ]
    .into_iter()
    .all(|(name, command)| {
        let step = step_contents(steps, name);
        is_required_step(step) && runs_command(step, command)
    })
        && [CURRENT, CURRENT_BEFORE_CLIPPY].into_iter().all(|name| {
            let step = step_contents(steps, name);
            is_required_step(step)
                && has_step_property(step, "uses: ./.github/actions/queue-group-current")
        })
        && [
            ("Remove fresh goldens worktree", "if: always() && steps.goldens_fresh_merge.outputs.worktree != ''"),
            ("Retain wildcard calibration producer outputs", "if: always() && (steps.goldens_fixtures.outcome == 'success' || steps.goldens_fixtures.outcome == 'failure')"),
        ]
        .into_iter()
        .all(|(name, property)| has_step_property(step_contents(steps, name), property))
}

#[test]
fn golden_gate_precedes_the_two_unweakened_lint_modes() {
    assert!(golden_order_is_valid(WORKFLOW));
    assert!(required_proof_is_retained(WORKFLOW));
}

#[test]
fn swapped_or_unguarded_steps_do_not_satisfy_the_contract() {
    let late = WORKFLOW
        .replace(&marker(GOLDENS), &marker("temp-goldens"))
        .replace(&marker(WORKSPACE), &marker(GOLDENS))
        .replace(&marker("temp-goldens"), &marker(WORKSPACE));
    assert!(!golden_order_is_valid(&late));
    let before = format!(
        "{}        uses: ./.github/actions/queue-group-current",
        marker(CURRENT)
    );
    let unguarded = WORKFLOW.replace(&before, &format!("{}        run: true", marker(CURRENT)));
    assert!(golden_order_is_valid(&unguarded));
    assert!(!required_proof_is_retained(&unguarded));
    let weakened = WORKFLOW.replace(
        "clippy -p ripr --all-targets --all-features",
        "clippy -p ripr --all-targets",
    );
    assert!(!required_proof_is_retained(&weakened));

    // The last step in a job cannot satisfy its contract from a later
    // job's name, command, or identically named step.
    let adjacent = concat!(
        "jobs:\n  rust-gates:\n    steps:\n",
        "      - name: Strict workspace Clippy\n        run: true\n",
        "  peer:\n    name: run: cargo clippy --workspace --all-targets -- -D warnings\n",
        "    steps:\n      - name: Report lint memory pressure\n        run: true\n",
    );
    let step = step_contents(gate_steps(adjacent), WORKSPACE);
    assert_eq!(step.trim(), "run: true");
    assert!(!ordered(
        gate_steps(adjacent),
        &[WORKSPACE, "Report lint memory pressure"]
    ));
    assert!(!required_proof_is_retained(adjacent));

    let only_comment = WORKFLOW.replace(
        "        run: cargo clippy --workspace --all-targets -- -D warnings",
        "        # run: cargo clippy --workspace --all-targets -- -D warnings\n        run: true",
    );
    assert!(!required_proof_is_retained(&only_comment));

    let lint = "cargo clippy --workspace --all-targets -- -D warnings";
    let original = format!("        run: {lint}");
    let changed = WORKFLOW.replace(
        &original,
        &format!(
            "        env:\n          EVIDENCE_TEXT: |\n            run: {lint}\n        run: true"
        ),
    );
    assert!(golden_order_is_valid(&changed));
    assert!(
        !required_proof_is_retained(&changed),
        "nested env value satisfied lint"
    );

    let goldens = "cargo xtask goldens check-with-fixtures";
    let changed = WORKFLOW.replace(
        &format!("          {goldens}"),
        &format!("          true\n        env:\n          EVIDENCE_TEXT: |\n            {goldens}"),
    );
    assert!(golden_order_is_valid(&changed));
    assert!(
        !required_proof_is_retained(&changed),
        "nested env value satisfied goldens"
    );

    let current = format!(
        "{}        uses: ./.github/actions/queue-group-current",
        marker(CURRENT),
    );
    let changed = WORKFLOW.replace(
        &current,
        &format!(
            "{}        env:\n          EVIDENCE_TEXT: |\n            uses: ./.github/actions/queue-group-current\n        run: true",
            marker(CURRENT),
        ),
    );
    assert!(golden_order_is_valid(&changed));
    assert!(
        !required_proof_is_retained(&changed),
        "nested env value satisfied queue guard"
    );

    let block = WORKFLOW.replace(
        &original,
        &format!("        run: |\n          # lint unchanged\n          {lint}"),
    );
    assert!(required_proof_is_retained(&block));

    // Matching the ordering by substrings let a commented post-goldens
    // currentness guard count as an executing step.

    let exact = format!(
        "{}        uses: ./.github/actions/queue-group-current",
        marker(CURRENT_BEFORE_CLIPPY)
    );
    assert_eq!(WORKFLOW.matches(&exact).count(), 1);
    let commented = WORKFLOW.replace(
        &exact,
        "      #      - name: Check native queue group before Clippy\n        # uses: ./.github/actions/queue-group-current",
    );
    assert!(!golden_order_is_valid(&commented));
    assert!(!required_proof_is_retained(&commented));
    let no_action = WORKFLOW.replace(
        &exact,
        &format!("{}        run: true", marker(CURRENT_BEFORE_CLIPPY)),
    );
    assert!(golden_order_is_valid(&no_action));
    assert!(!required_proof_is_retained(&no_action));
    for weakening in ["if: ${{ false }}", "continue-on-error: true"] {
        let disabled = WORKFLOW.replace(&exact, &format!("{exact}\n        {weakening}"));
        assert!(golden_order_is_valid(&disabled));
        assert!(!required_proof_is_retained(&disabled));
    }
}
