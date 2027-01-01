use super::*;
use crate::qualification_scope::{Change, Entry};

fn portfolio(
    paths: &[&str],
    reason: &str,
    event: &str,
    labels: &[&str],
) -> Result<Portfolio, String> {
    let scope = Scope {
        protected_main: String::new(),
        accepted_base: String::new(),
        event_base: String::new(),
        head: String::new(),
        entries: vec![Entry {
            base: String::new(),
            head: String::new(),
            changes: paths
                .iter()
                .map(|path| Change {
                    status: "M".into(),
                    path: (*path).into(),
                })
                .collect(),
        }],
    };
    ProductGatePlan::qualification(Request {
        event,
        reason,
        labels: &labels.iter().map(|s| (*s).to_owned()).collect(),
        scope: &scope,
        pr_delta: None,
        docs_eligible: true,
        transaction: "o/r/head/17/1",
    })
}

fn queue(paths: &[&str]) -> Result<Portfolio, String> {
    portfolio(
        paths,
        "candidate_current_unique_bounded",
        "merge_group",
        &[],
    )
}

fn executed(plan: &Portfolio) -> BTreeSet<&'static str> {
    plan.obligations
        .iter()
        .filter(|row| row.disposition == "execute")
        .map(|row| row.id)
        .collect()
}

#[test]
fn full_portfolio_covers_each_independent_required_proposition() -> Result<(), String> {
    let plan = queue(&["crates/ripr/src/lib.rs"])?;
    let expected = [
        "product.rust.formatting",
        "product.rust.all_features_check",
        "product.rust.clippy",
        "product.rust.workspace_tests",
        "product.rust.workspace_doc_tests",
        "product.repository.precommit",
        "product.evidence.promotion_honesty",
        "product.repository.agent_skills",
        "product.repository.dependencies",
        "product.repository.process_policy",
        "product.repository.network_policy",
        "product.evidence.goldens",
        "product.evidence.fixtures",
        "product.policy.base_preparation",
        "product.policy.base_compiler_recovery",
        "product.policy.base_format_recovery",
        "product.policy.base_user_text",
        "product.contract.capability_producers",
        "product.contract.capability_docs",
        "product.evidence.verdict_corpora",
        "product.evidence.pr",
        "product.contract.schema_sweep",
        "product.evidence.wildcard_retention",
        "product.rust.workspace_preparation",
        "product.rust.rust_only_clippy",
        "product.rust.partition_1",
        "product.rust.partition_2",
        "product.repository.covered_by",
        "product.rust.lang_perl",
    ];
    assert_eq!(executed(&plan), BTreeSet::from(expected));
    assert_eq!(plan.obligations.len(), 41);
    let rows = plan
        .obligations
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    let prep = rows["product.rust.workspace_preparation"];
    assert_eq!(prep.domain, "workspace.test.default.nextest-ci");
    for id in [
        "product.rust.partition_1",
        "product.rust.partition_2",
        "product.repository.covered_by",
    ] {
        assert_eq!(rows[id].producer, "rust-github-tests");
        assert_eq!(
            rows[id].dependencies,
            ["product.rust.workspace_preparation"]
        );
        assert_eq!(rows[id].domain, prep.domain);
    }
    assert_eq!(
        rows["product.rust.workspace_tests"].dependencies,
        ["product.rust.partition_1", "product.rust.partition_2"]
    );
    for id in [
        "product.rust.lang_perl",
        "product.rust.rust_only_clippy",
        "product.rust.workspace_doc_tests",
        "product.rust.clippy",
        "product.rust.all_features_check",
    ] {
        assert_ne!(rows[id].domain, prep.domain);
    }
    let doctests = rows["product.rust.workspace_doc_tests"];
    assert_eq!(doctests.producer, "rust-github-tests");
    assert_eq!(
        doctests.dependencies,
        ["product.rust.workspace_preparation"]
    );
    let mut missing = plan.obligations;
    missing.retain(|r| r.id != "product.rust.partition_2");
    assert_eq!(
        Portfolio::from_rows(missing).err().as_deref(),
        Some("missing dependency for product.rust.workspace_tests")
    );
    Ok(())
}

/// The Result reader refuses a plan whose producer differs from its own table,
/// and its Python tests build their plan from that table. Compare the two here.
#[test]
fn every_producer_matches_the_result_reader() -> Result<(), String> {
    let reader = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.github/actions/pr-candidate-admission/qualification_result.py"
    ));
    let (_, owners) = reader
        .split_once("OWNERS = {")
        .ok_or("reader has no OWNERS table")?;
    let (owners, _) = owners.split_once('}').ok_or("unterminated OWNERS table")?;
    let owners = owners
        .split(',')
        .filter_map(|entry| entry.split_once(':'))
        .map(|(job, owner)| (job.trim(), owner.trim().trim_matches('"')))
        .collect::<BTreeMap<_, _>>();
    let (_, steps) = reader
        .split_once("STEPS = {\n")
        .ok_or("reader has no STEPS table")?;
    let (steps, _) = steps.split_once("\n}").ok_or("unterminated STEPS table")?;
    let mut read = BTreeMap::new();
    for line in steps.lines() {
        let (id, rest) = line.split_once(": (").ok_or("unreadable STEPS row")?;
        let (job, _) = rest.split_once(',').ok_or("STEPS row without a job")?;
        let owner = owners.get(job).ok_or("STEPS row with an unknown job")?;
        read.insert(format!("product.{}", id.trim().trim_matches('"')), *owner);
    }
    let issued = queue(&["crates/ripr/src/lib.rs"])?
        .obligations
        .iter()
        .map(|row| (row.id.to_owned(), row.producer))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(issued, read);
    Ok(())
}

#[test]
fn selectors_and_opaque_resources_cannot_waive_their_own_proof() -> Result<(), String> {
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "docs/specs/Cargo.toml",
        ".agents/skills/build-candidate/SKILL.md",
        ".claude/skills/build-candidate/SKILL.md",
        "docs/agent-context/review-invariants.md",
        "docs/ci/PRODUCT_GATE_PLAN.md",
        "docs/OUTPUT_SCHEMA.md",
        "CHANGELOG.md",
        "tools/repo-policy/src/product_gate_plan.rs",
        "tools/repo-policy/src/qualification_scope.rs",
        ".github/workflows/rust-test-shards.yml",
        ".config/nextest.toml",
        "crates/ripr/tests/fixtures/absent.md",
        "fixtures/rust-verdict-corpus/expected/changed.md",
        "build.rs",
        "generated/report.json",
        "scripts/run-subprocess",
        "docs/handoffs/opaque.rs",
        "docs/unusual\npath.md",
        "not/known.md",
    ] {
        let plan = queue(&["docs/guide.md", path])?;
        assert!(plan.selection.rust && !plan.selection.docs_only, "{path}");
        assert_eq!(plan.expected_results["rust-github-tests"], "success");
    }
    for path in [
        "editors/vscode/src/extension.ts",
        ".github/workflows/ci.yml",
        ".github/workflows/routed-rust.yml",
        ".github/workflows/vscode-e2e.yml",
    ] {
        assert!(queue(&[path])?.selection.vscode, "{path}");
    }
    let empty = queue(&[])?;
    assert!(empty.selection.rust && empty.selection.vscode);
    Ok(())
}

#[test]
fn docs_requirements_follow_the_changed_owners() -> Result<(), String> {
    for (path, guides, registry) in [
        ("changelog.d/123-doc.md", false, false),
        ("docs/specs/guide.md", false, true),
        ("docs/status/SUPPORT_TIERS.md", true, true),
        ("docs/LANGUAGE_ADAPTER_PREVIEW.md", true, true),
        ("docs/how-to/first-rust-test.md", true, false),
        ("docs/ci/coverage.md", true, false),
        ("docs/interop/example.md", true, false),
        ("README.md", true, false),
        ("docs/CLI_REFERENCE.md", true, false),
        ("policy/doc-artifacts.d/123.toml", false, false),
        (".ripr/traceability.d/123.toml", false, false),
        (
            "fixtures/rust-verdict-corpus/spec-scopes/123.toml",
            false,
            false,
        ),
    ] {
        let plan = queue(&[path])?;
        assert!(plan.selection.docs_only && !plan.selection.rust, "{path}");
        assert_eq!(plan.selection.docs_markdown, guides, "{path}");
        assert_eq!(plan.selection.docs_capability, registry, "{path}");
        let mut expected = BTreeSet::from([
            "product.docs.preflight",
            "product.docs.inventory",
            "product.docs.markdown_contracts",
            "product.docs.precommit",
        ]);
        if guides {
            expected.insert("product.docs.guide_contracts");
        }
        if registry {
            expected.insert("product.docs.capabilities");
        }
        assert_eq!(executed(&plan), expected, "{path}");
    }
    Ok(())
}

#[test]
fn history_sync_manual_and_relocation_do_not_borrow_the_ordinary_plan() -> Result<(), String> {
    for (reason, event) in [
        ("history_sync_admitted", "pull_request"),
        ("mechanical_relocation_admitted", "merge_group"),
        ("non_pull_request_invocation", "workflow_dispatch"),
    ] {
        let plan = portfolio(&["README.md"], reason, event, &["full-ci"])?;
        let selected = executed(&plan);
        assert!(plan.selection.rust);
        assert!(!selected.contains("product.evidence.pr"));
        assert!(selected.contains("product.contract.schema_sweep"));
        assert_eq!(
            selected.contains("product.evidence.pr_exception"),
            event != "workflow_dispatch"
        );
        assert_eq!(
            selected.contains("product.repository.base_merge"),
            event == "pull_request"
        );
        assert_eq!(
            selected.contains("product.policy.base_user_text"),
            event != "workflow_dispatch"
        );
        assert_eq!(plan.selection.vscode, event != "workflow_dispatch");
    }
    let labeled = portfolio(
        &["README.md"],
        "candidate_current_unique_bounded",
        "merge_group",
        &["vscode"],
    )?;
    assert!(labeled.selection.docs_only && labeled.selection.vscode);
    Ok(())
}
