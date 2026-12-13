use super::*;

pub(super) fn plan() -> Plan {
    Plan {
        version: 2,
        members: serde_json::json!([{"pr":7,"head":"H","queue_entry":"entry-1"}]),
        subject: serde_json::json!({"request_id":"123-1","merge":"exact-G","parents":["B","H"]}),
        inventory: "full-inventory".into(),
        configuration: "toolchain-features-config".into(),
        producer: "producer-blob".into(),
        rows: rows(),
    }
}

fn results(plan: &Plan) -> Vec<BranchResult> {
    Branch::ALL
        .into_iter()
        .map(|branch| BranchResult {
            plan: plan.clone(),
            branch,
            elapsed_seconds: 1,
            rows: plan
                .rows
                .iter()
                .filter(|row| row.branch == branch)
                .map(|row| ResultRow {
                    id: row.id.clone(),
                    step: row.step.clone(),
                    outcome: "success".into(),
                })
                .collect(),
        })
        .collect()
}

#[test]
fn full_rust_portfolio_is_exact_once_with_real_producer_dependencies() {
    let plan = plan();
    assert_eq!(plan.rows.len(), 25);
    assert_eq!(
        plan.rows
            .iter()
            .map(|r| &r.id)
            .collect::<BTreeSet<_>>()
            .len(),
        25
    );
    assert_eq!(
        plan.rows.iter().map(|r| r.branch).collect::<BTreeSet<_>>(),
        Branch::ALL.into_iter().collect()
    );
    for row in &plan.rows {
        for predecessor in &row.predecessors {
            assert!(plan.rows.iter().any(|other| &other.id == predecessor
                && (other.branch == row.branch || other.branch == Branch::Preflight)));
        }
    }
    assert_eq!(
        ProductGateId::SchemaSweep.predecessors(),
        &[ProductGateId::PrEvidence]
    );
    assert_eq!(
        ProductGateId::WildcardRetention.predecessors(),
        &[ProductGateId::Goldens]
    );
    assert_eq!(reconcile(&plan, &results(&plan), Execution::Direct), Ok(()));
}

#[test]
fn every_branch_and_every_row_must_finish_successfully() {
    let plan = plan();
    for branch_index in 0..Branch::ALL.len() {
        let mut actual = results(&plan);
        actual.remove(branch_index);
        assert!(reconcile(&plan, &actual, Execution::Direct).is_err());
        let mut actual = results(&plan);
        actual.push(actual[branch_index].clone());
        assert!(reconcile(&plan, &actual, Execution::Direct).is_err());
        for index in 0..results(&plan)[branch_index].rows.len() {
            for outcome in ["failure", "cancelled", "skipped", "missing", "pending", ""] {
                let mut actual = results(&plan);
                actual[branch_index].rows[index].outcome = outcome.into();
                assert!(reconcile(&plan, &actual, Execution::Direct).is_err());
            }
            let mut actual = results(&plan);
            actual[branch_index].rows.remove(index);
            assert!(reconcile(&plan, &actual, Execution::Direct).is_err());
            let mut actual = results(&plan);
            let duplicate = actual[branch_index].rows[index].clone();
            actual[branch_index].rows.push(duplicate);
            assert!(reconcile(&plan, &actual, Execution::Direct).is_err());
        }
    }
}

#[test]
fn stale_subject_configuration_denominator_or_producer_never_reconciles() {
    let expected = plan();
    let mutations: Vec<fn(&mut Plan)> = vec![
        |p| p.version += 1,
        |p| p.subject["request_id"] = "123-2".into(),
        |p| p.subject["parents"] = serde_json::json!(["H", "B"]),
        |p| p.inventory.clear(),
        |p| p.configuration.push('x'),
        |p| p.producer.push('x'),
        |p| p.rows.clear(),
        |p| p.rows[0].command = "true".into(),
        |p| p.rows[0].branch = Branch::BaseMatcher,
    ];
    for mutate in mutations {
        let mut actual = results(&expected);
        mutate(&mut actual[0].plan);
        assert!(reconcile(&expected, &actual, Execution::Direct).is_err());
    }
    let mut malformed = expected;
    malformed.rows.pop();
    assert!(reconcile(&malformed, &results(&malformed), Execution::Direct).is_err());
}

#[test]
fn native_inventory_follows_workspace_preparation_in_the_same_job() {
    use ProductGateId::*;
    assert_eq!(
        WorkspacePreparation.predecessors(),
        &[Formatting, AgentSkills]
    );
    assert_eq!(
        Precommit.predecessors(),
        &[AgentSkills, WorkspacePreparation]
    );
    assert_eq!(WorkspaceTests.predecessors(), &[Precommit]);
    for id in [Formatting, AgentSkills] {
        assert_eq!(id.branch(), Branch::Preflight);
    }
    for id in [WorkspacePreparation, Precommit, WorkspaceTests] {
        assert_eq!(id.branch(), Branch::Tests);
    }
}

#[test]
fn packed_verifier_is_bound_to_this_generation_attempt_subject_and_two_native_artifacts()
-> Result<(), String> {
    let mut expected = plan();
    expected.subject = serde_json::json!({"repository":"EffortlessMetrics/ripr-swarm","workflow_generation":"a".repeat(40),"merge":"b".repeat(40),"tree":"c".repeat(40),"run_id":"123","run_attempt":"2"});
    let identity = "e".repeat(64);
    let original = serde_json::json!({
        "schema":"ripr-packed-qualification-v2","repository":expected.subject["repository"],
        "generation":expected.subject["workflow_generation"],"group":expected.subject["merge"],
        "tree":expected.subject["tree"],"run_id":"123","run_attempt":"2",
        "subject_identity":identity,"artifact_ids":[17,19],"job_id":23,"producer_sha256":"d".repeat(64),
        "workspace_preparation":"success","ci_policy":"success","workspace_nextest":"success","rust_only_clippy":"success","perl_library_tests":"success","covered_by":"success"
    });
    let verify = |raw: &serde_json::Value| {
        serde_json::from_value::<PackedReceipt>(raw.clone())
            .map_err(|e| e.to_string())?
            .verify(&expected, &identity)
    };
    verify(&original)?;
    for (key, substitute) in [
        ("schema", "ripr-packed-qualification-v1".into()),
        ("repository", "other".into()),
        ("generation", "f".repeat(40).into()),
        ("group", "f".repeat(40).into()),
        ("tree", "f".repeat(40).into()),
        ("run_id", "122".into()),
        ("run_attempt", "1".into()),
        ("subject_identity", "f".repeat(64).into()),
        ("producer_sha256", "bad".into()),
        ("artifact_ids", serde_json::json!([17, 17])),
        ("artifact_ids", serde_json::json!([0, 19])),
        ("artifact_ids", serde_json::json!([17])),
        ("job_id", 0.into()),
        ("unexpected", true.into()),
    ] {
        let mut changed = original.clone();
        changed[key] = substitute;
        assert!(verify(&changed).is_err(), "{key}");
    }
    for key in [
        "workspace_preparation",
        "ci_policy",
        "workspace_nextest",
        "rust_only_clippy",
        "perl_library_tests",
        "covered_by",
    ] {
        for outcome in ["failure", "cancelled", "skipped", "pending"] {
            let mut changed = original.clone();
            changed[key] = outcome.into();
            assert!(verify(&changed).is_err(), "{key}={outcome}");
        }
        let mut missing = original.clone();
        missing.as_object_mut().ok_or("object")?.remove(key);
        assert!(verify(&missing).is_err(), "missing {key}");
    }
    Ok(())
}

#[test]
fn packed_execution_preserves_the_other_eighteen_rows() {
    let plan = plan();
    let full = results(&plan);
    let mut local = full.clone();
    local.retain(|branch| !matches!(branch.branch, Branch::RustOnly | Branch::Tests));
    assert_eq!(local.iter().map(|b| b.rows.len()).sum::<usize>(), 18);
    assert_eq!(full.iter().map(|b| b.rows.len()).sum::<usize>(), 25);
    assert_eq!(reconcile(&plan, &local, Execution::Packed), Ok(()));
    assert!(reconcile(&plan, &local, Execution::Direct).is_err());
    assert!(reconcile(&plan, &full, Execution::Packed).is_err());
    for (i, branch) in local.iter().enumerate() {
        for j in 0..branch.rows.len() {
            let mut missing = local.clone();
            missing[i].rows.remove(j);
            assert!(reconcile(&plan, &missing, Execution::Packed).is_err());
            let mut failed = local.clone();
            failed[i].rows[j].outcome = "failure".into();
            assert!(reconcile(&plan, &failed, Execution::Packed).is_err());
        }
    }
}
