//! Early failure of the native Rust gate keeps its full checks and custody.
const WORKFLOW: &str = include_str!("../../../../.github/workflows/rust-gates.yml");
const CURRENT: &str = "Check native queue group before goldens";
const GOLDENS: &str = "Golden and fixture contracts";
const ALL_FEATURES: &str = "Strict all-features ripr Clippy";
const WORKSPACE: &str = "Strict workspace Clippy";

fn marker(name: &str) -> String {
    format!("      - name: {name}\n")
}

fn step_contents<'a>(source: &'a str, name: &str) -> &'a str {
    source
        .split_once(&marker(name))
        .and_then(|(_, rest)| rest.split("\n      - ").next())
        .unwrap_or_default()
}

fn ordered(source: &str, names: &[&str]) -> bool {
    names
        .iter()
        .try_fold(0, |previous, name| {
            let needle = marker(name);
            let position = source.find(&needle)?;
            (position >= previous && source.matches(&needle).count() == 1)
                .then_some(position + needle.len())
        })
        .is_some()
}

fn golden_order_is_valid(source: &str) -> bool {
    ordered(
        source,
        &[
            "Repository policy preflight",
            "Add swap headroom for the lint builds",
            CURRENT,
            "Prepare fresh base merge for goldens",
            GOLDENS,
            "Remove fresh goldens worktree",
            "Retain wildcard calibration producer outputs",
            "Check native queue group before Clippy",
            "Record lint memory baseline",
            ALL_FEATURES,
            WORKSPACE,
            "Report lint memory pressure",
        ],
    )
}

fn required_proof_is_retained(source: &str) -> bool {
    [
        (CURRENT, "uses: ./.github/actions/queue-group-current"),
        (GOLDENS, "cargo xtask goldens check-with-fixtures"),
        (ALL_FEATURES, "cargo clippy -p ripr --all-targets --all-features -- -D warnings"),
        (WORKSPACE, "cargo clippy --workspace --all-targets -- -D warnings"),
        ("Remove fresh goldens worktree", "if: always() && steps.goldens_fresh_merge.outputs.worktree != ''"),
        ("Retain wildcard calibration producer outputs", "always() && (steps.goldens_fixtures.outcome == 'success' || steps.goldens_fixtures.outcome == 'failure')"),
    ]
    .into_iter()
    .all(|(name, contract)| step_contents(source, name).contains(contract))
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
}
