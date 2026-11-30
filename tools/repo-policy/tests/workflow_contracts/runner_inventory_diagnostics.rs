//! #14200 replaces runner inventory with deterministic hosted qualification.
//! Historical retry controls remain accounted for by inventory_contract; these
//! controls reject restoring their retired authority to the required workflow.

use repo_policy::routed_rust_workflow_contract_violations_with_reusable;

const WORKFLOW: &str = include_str!("../../../../.github/workflows/routed-rust.yml");
const GATES: &str = include_str!("../../../../.github/workflows/rust-gates.yml");

fn findings(workflow: &str) -> Vec<String> {
    routed_rust_workflow_contract_violations_with_reusable(workflow, Some(GATES), None, None)
}

#[test]
fn required_route_uses_hosted_producers_without_inventory() {
    let violations = findings(WORKFLOW);
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn retired_inventory_authority_cannot_return() {
    for (marker, retired) in [
        ("  route:", "  route:\n    runs-on: ubuntu-latest"),
        (
            "EM_RUNNER_READ_TOKEN",
            "  inventory-read:\n    env:\n      GH_TOKEN: ${{ secrets.EM_RUNNER_READ_TOKEN }}",
        ),
        (
            "/actions/runners",
            "  inventory-read:\n    steps:\n      - run: gh api orgs/EffortlessMetrics/actions/runners",
        ),
        (
            "/actions/runners",
            "  inventory-read:\n    steps:\n      - run: gh api repos/$REPOSITORY/actions/runners",
        ),
        (
            "needs.route",
            "  inventory-read:\n    if: needs.route.outputs.router_target == 'github'",
        ),
        ("rust-cx43", "  rust-cx43:\n    runs-on: ubuntu-latest"),
        ("rust-cpx42", "  rust-cpx42:\n    runs-on: ubuntu-latest"),
        ("rust-cx53", "  rust-cx53:\n    runs-on: ubuntu-latest"),
        (
            "self-hosted",
            "  private-runner:\n    runs-on: [self-hosted, em-ci]",
        ),
    ] {
        let changed = WORKFLOW.replace("jobs:\n", &format!("jobs:\n{retired}\n"));
        assert_ne!(changed, WORKFLOW);
        let expected = format!(
            ".github/workflows/routed-rust.yml must retire runner inventory and private-host routing: `{marker}`"
        );
        let violations = findings(&changed);
        assert!(
            violations.contains(&expected),
            "retired authority `{marker}` was not rejected by its own diagnostic: {violations:#?}"
        );
    }
}

#[test]
fn hosted_execution_cannot_be_disabled_or_rebound() {
    for (old, new, expected) in [
        (
            "uses: ./.github/workflows/rust-gates.yml",
            "uses: EffortlessMetrics/ripr-swarm/.github/workflows/rust-gates.yml@main",
            "must delegate the hosted implementation job",
        ),
        (
            "uses: ./.github/workflows/rust-test-shards.yml",
            "uses: EffortlessMetrics/ripr-swarm/.github/workflows/rust-test-shards.yml@main",
            "hosted tests must use the local",
        ),
        (
            "runner-config: '\"ubuntu-latest\"'",
            "runner-config: '\"self-hosted\"'",
            "with.runner-config:",
        ),
        (
            "use-scratch: false",
            "use-scratch: true",
            "with.use-scratch: false",
        ),
        ("test-shards: 2", "test-shards: 0", "with.test-shards: 2"),
    ] {
        let changed = WORKFLOW.replace(old, new);
        assert_ne!(changed, WORKFLOW, "fixture did not mutate {old}");
        assert!(
            findings(&changed)
                .iter()
                .any(|finding| finding.contains(expected)),
            "hosted proof rebinding was accepted: {old} -> {new}"
        );
    }
}

#[test]
fn hosted_jobs_require_admission_docs_and_cancellation_guards() {
    for (old, new) in [
        ("!cancelled() &&", "always() &&"),
        ("!cancelled() &&", "!cancelled() ||"),
        (
            "needs.admission.result == 'success' &&",
            "needs.admission.result != 'failure' &&",
        ),
        (
            "needs.admission.outputs.proof_phase == 'qualification' &&",
            "needs.admission.outputs.proof_phase != 'admission' &&",
        ),
        (
            "needs.detect-docs-only.result == 'success' &&",
            "needs.detect-docs-only.result != 'failure' &&",
        ),
        (
            "needs.admission.outputs.docs_only != 'true'",
            "needs.admission.outputs.docs_only != 'true' || true",
        ),
        ("needs: [admission, detect-docs-only]", "needs: [admission]"),
    ] {
        let changed = WORKFLOW.replace(old, new);
        assert_ne!(changed, WORKFLOW, "fixture did not mutate {old}");
        let violations = findings(&changed);
        for job in ["rust-github", "rust-github-tests"] {
            assert!(
                violations
                    .iter()
                    .any(|finding| finding.contains(&format!("hosted job `{job}`"))),
                "{job} accepted guard drift {old} -> {new}: {violations:#?}"
            );
        }
    }
}
