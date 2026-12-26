//! Early failure of the native Rust gate keeps its full checks and custody.
use yaml_rust2::{Yaml, YamlLoader};

const WORKFLOW: &str = include_str!("../../../../.github/workflows/rust-gates.yml");
const CURRENT: &str = "Check native queue group before goldens";
const CURRENT_BEFORE_CLIPPY: &str = "Check native queue group before Clippy";
const GOLDENS: &str = "Golden and fixture contracts";
const ALL_FEATURES: &str = "Strict all-features ripr Clippy";
const WORKSPACE: &str = "Strict workspace Clippy";
const LINT_REPORT_IF: &str = "${{ always() && !inputs.use-scratch && steps.lint_memory_baseline.outcome == 'success' && (steps.all_features_check.outcome == 'success' || steps.all_features_check.outcome == 'failure') }}";

fn marker(name: &str) -> String {
    format!("      - name: {name}\n")
}

fn gate_steps(source: &str) -> Option<Vec<Yaml>> {
    let documents = YamlLoader::load_from_str(source).ok()?;
    let [workflow] = documents.as_slice() else {
        return None;
    };
    workflow["jobs"]["rust-gates"]["steps"].as_vec().cloned()
}

fn one_step<'a>(steps: &'a [Yaml], name: &str) -> Option<(usize, &'a Yaml)> {
    let mut matches = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step["name"].as_str() == Some(name));
    let found = matches.next()?;
    matches.next().is_none().then_some(found)
}

fn ordered(steps: &[Yaml], names: &[&str]) -> bool {
    names
        .iter()
        .try_fold(0, |previous, name| {
            let (position, _) = one_step(steps, name)?;
            (position >= previous).then_some(position + 1)
        })
        .is_some()
}

fn golden_order_is_valid(source: &str) -> bool {
    gate_steps(source).is_some_and(|steps| {
        ordered(
            &steps,
            &[
                "Add swap headroom for the memory-heavy builds",
                "Repository policy preflight",
                CURRENT,
                "Prepare fresh base merge for goldens",
                GOLDENS,
                "Remove fresh goldens worktree",
                "Retain wildcard calibration producer outputs",
                "Record lint memory baseline",
                CURRENT_BEFORE_CLIPPY,
                ALL_FEATURES,
                WORKSPACE,
                "Report lint memory pressure",
            ],
        ) && one_step(&steps, CURRENT_BEFORE_CLIPPY)
            .zip(one_step(&steps, ALL_FEATURES))
            .is_some_and(|((guard, _), (lint, _))| guard + 1 == lint)
    })
}

// These steps are unconditional and fail-closed in this lane. Parse the step
// keys, so a space before the YAML colon or a quoted key cannot hide a guard.
fn is_required_step(step: &Yaml) -> bool {
    step.as_hash().is_some()
        && step["if"] == Yaml::BadValue
        && step["continue-on-error"] == Yaml::BadValue
}

fn required_proof_is_retained(source: &str) -> bool {
    let Some(steps) = gate_steps(source) else {
        return false;
    };
    [
        (GOLDENS, "cargo xtask goldens check-with-fixtures"),
        (ALL_FEATURES, "cargo clippy -p ripr --all-targets --all-features -- -D warnings"),
        (WORKSPACE, "cargo clippy --workspace --all-targets -- -D warnings"),
    ]
    .into_iter()
    .all(|(name, command)| {
        one_step(&steps, name).is_some_and(|(_, step)| {
            is_required_step(step)
                && step["run"].as_str().is_some_and(|script| {
                    script.lines().any(|line| line.trim() == command)
                })
        })
    })
        && [CURRENT, CURRENT_BEFORE_CLIPPY].into_iter().all(|name| {
            one_step(&steps, name).is_some_and(|(_, step)| {
                is_required_step(step)
                    && step["uses"].as_str() == Some("./.github/actions/queue-group-current")
            })
        })
        && [
            ("Report lint memory pressure", LINT_REPORT_IF),
            ("Remove fresh goldens worktree", "always() && steps.goldens_fresh_merge.outputs.worktree != ''"),
            ("Retain wildcard calibration producer outputs", "always() && (steps.goldens_fixtures.outcome == 'success' || steps.goldens_fixtures.outcome == 'failure')"),
        ]
        .into_iter()
        .all(|(name, condition)| {
            one_step(&steps, name).is_some_and(|(_, step)| step["if"].as_str() == Some(condition))
        })
}

#[test]
fn golden_gate_precedes_the_two_unweakened_lint_modes() {
    assert!(golden_order_is_valid(WORKFLOW));
    assert!(required_proof_is_retained(WORKFLOW));
}

#[test]
fn swapped_or_unguarded_steps_do_not_satisfy_the_contract() {
    lint_report_requires_an_executed_lint_and_guard_is_adjacent();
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
        "      - name: Strict workspace Clippy\n        run: 'true'\n",
        "  peer:\n    name: 'run: cargo clippy --workspace --all-targets -- -D warnings'\n",
        "    steps:\n      - name: Report lint memory pressure\n        run: true\n",
    );
    let steps = gate_steps(adjacent).unwrap_or_default();
    assert_eq!(
        one_step(&steps, WORKSPACE).and_then(|(_, step)| step["run"].as_str()),
        Some("true")
    );
    assert!(!ordered(
        &steps,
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
    let lint_env = "          CARGO_BUILD_JOBS:";
    let changed = WORKFLOW.replace(&original, "        run: true").replace(
        lint_env,
        &format!("          EVIDENCE_TEXT: |\n            run: {lint}\n{lint_env}"),
    );
    assert!(golden_order_is_valid(&changed));
    assert!(
        !required_proof_is_retained(&changed),
        "nested env value satisfied lint"
    );

    let goldens = "cargo xtask goldens check-with-fixtures";
    let goldens_env = "          FRESH_TREE:";
    let changed = WORKFLOW
        .replace(&format!("          {goldens}"), "          true")
        .replace(
            goldens_env,
            &format!("          EVIDENCE_TEXT: |\n            {goldens}\n{goldens_env}"),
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
    for weakening in [
        "if: ${{ false }}",
        "if : ${{ false }}",
        "'if': ${{ false }}",
        "continue-on-error: true",
        "continue-on-error : true",
        "'continue-on-error': true",
    ] {
        let disabled = WORKFLOW.replace(&exact, &format!("{exact}\n        {weakening}"));
        assert!(golden_order_is_valid(&disabled));
        assert!(!required_proof_is_retained(&disabled));
    }
}

fn lint_report_requires_an_executed_lint_and_guard_is_adjacent() {
    let gap = WORKFLOW.replace(
        &marker(ALL_FEATURES),
        &format!(
            "      - name: Intervening step\n        run: true\n{}",
            marker(ALL_FEATURES)
        ),
    );
    assert_ne!(gap, WORKFLOW);
    assert!(!golden_order_is_valid(&gap));

    for outcome_predicate in [
        " && (steps.all_features_check.outcome == 'success' || steps.all_features_check.outcome == 'failure')",
        " || steps.all_features_check.outcome == 'failure'",
    ] {
        let weakened = WORKFLOW.replace(outcome_predicate, "");
        assert_ne!(weakened, WORKFLOW);
        assert!(!required_proof_is_retained(&weakened));
    }
}
