use super::*;

fn rejection<T>(result: PlanResult<T>) -> PlanResult<String> {
    match result {
        Err(reason) => Ok(reason),
        Ok(_) => Err("expected a diagnostic refusal, but selection was accepted".to_string()),
    }
}

fn member(pr_number: u64, digit: char) -> Member {
    Member {
        pr_number,
        head: digit.to_string().repeat(40),
    }
}

fn claim(
    id: &str,
    criticality: Criticality,
    route: ProviderRoute,
    source: &str,
    authority: &str,
    owner: &str,
    subject: &str,
) -> ClaimIndexEntry {
    ClaimIndexEntry {
        claim_id: id.to_string(),
        claim_generation: 1,
        criticality,
        phase: Phase::AdmittedMergeGroup,
        provider: if route == ProviderRoute::Native {
            "kani".to_string()
        } else {
            "manual".to_string()
        },
        route,
        owners: vec![owner.to_string()],
        source_closure: vec![source.to_string()],
        authority_paths: vec![authority.to_string()],
        subjects: if route == ProviderRoute::Native {
            vec![subject.to_string()]
        } else {
            Vec::new()
        },
        limitations: Vec::new(),
    }
}

fn fixture() -> SelectionInput {
    SelectionInput {
        schema: "ripr.formal-claim-selection-input.v1".to_string(),
        repository: "EffortlessMetrics/ripr-swarm".to_string(),
        claim_index: ClaimIndex {
            generation: "registry-1".to_string(),
            global_authority_paths: vec!["xtask/src/kani_lane.rs".to_string()],
            claims: vec![
                claim(
                    "ripr.actionability",
                    Criticality::Critical,
                    ProviderRoute::Native,
                    "crates/ripr-contract/src/domain/evidence_state.rs",
                    "crates/ripr/src/kani_smoke.rs",
                    "ripr_contract::domain::EvidenceState::is_actionable",
                    "ripr::kani_smoke::evidence_state_actionable_only_for_actionable",
                ),
                claim(
                    "ripr.repair-finish",
                    Criticality::Critical,
                    ProviderRoute::Unsupported,
                    "crates/ripr/src/domain/repair.rs",
                    "formal/repair-attempt/RepairAttempt.tla",
                    "ripr::domain::repair::finish",
                    "unused",
                ),
                claim(
                    "ripr.advisory-helper",
                    Criticality::Advisory,
                    ProviderRoute::Manual,
                    "crates/ripr/src/advisory.rs",
                    "docs/advisory.md",
                    "ripr::advisory",
                    "unused",
                ),
            ],
        },
        change_set: ChangeSet {
            base: "1".repeat(40),
            group: "2".repeat(40),
            members: vec![member(10, '3'), member(11, '4')],
            expected_registry_generation: "registry-1".to_string(),
            controller_generation: "controller-1".to_string(),
            producer_generation: "producer-1".to_string(),
            proof_profile: "kani-critical-v1".to_string(),
            classification_complete: true,
            changes: vec![ChangedPath {
                path: "docs/README.md".to_string(),
                impact: ImpactClass::NonSemantic,
                semantic_subjects: Vec::new(),
            }],
            limitations: Vec::new(),
        },
    }
}

fn selected(plan: &Plan) -> Vec<&str> {
    plan.claims
        .iter()
        .filter(|claim| claim.disposition == Disposition::Selected)
        .map(|claim| claim.claim_id.as_str())
        .collect()
}

#[test]
fn direct_owner_and_source_closure_change_selects_exact_claim() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes = vec![ChangedPath {
        path: "crates/ripr-contract/src/domain/evidence_state.rs".to_string(),
        impact: ImpactClass::FormalRelevant,
        semantic_subjects: vec!["ripr_contract::domain::EvidenceState::is_actionable".to_string()],
    }];
    let result = plan(&input, "sha256:test".to_string())?;
    assert_eq!(selected(&result), ["ripr.actionability"]);
    assert!(!result.fallback_all_critical);
    assert_eq!(
        result.expected_native_subjects,
        ["ripr::kani_smoke::evidence_state_actionable_only_for_actionable".to_string()]
    );
    Ok(())
}

#[test]
fn harness_or_model_only_change_selects_its_claim() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes = vec![ChangedPath {
        path: "formal/repair-attempt/RepairAttempt.tla".to_string(),
        impact: ImpactClass::FormalRelevant,
        semantic_subjects: Vec::new(),
    }];
    let result = plan(&input, "sha256:test".to_string())?;
    assert_eq!(selected(&result), ["ripr.repair-finish"]);
    assert!(result.expected_native_subjects.is_empty());
    let repair = result
        .claims
        .iter()
        .find(|claim| claim.claim_id == "ripr.repair-finish")
        .ok_or("missing repair claim")?;
    assert_eq!(repair.route, ProviderRoute::Unsupported);
    Ok(())
}

#[test]
fn global_authority_change_falls_back_to_all_critical() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes = vec![ChangedPath {
        path: "xtask/src/kani_lane.rs".to_string(),
        impact: ImpactClass::FormalRelevant,
        semantic_subjects: Vec::new(),
    }];
    let result = plan(&input, "sha256:test".to_string())?;
    assert!(result.fallback_all_critical);
    assert_eq!(
        selected(&result),
        ["ripr.actionability", "ripr.repair-finish"]
    );
    assert_eq!(result.selected_claim_count, result.critical_claim_count);
    Ok(())
}

#[test]
fn unknown_or_incomplete_classification_falls_back_to_all_critical() -> PlanResult<()> {
    for (classification_complete, impact) in [
        (false, ImpactClass::FormalIrrelevant),
        (true, ImpactClass::Unknown),
    ] {
        let mut input = fixture();
        input.change_set.classification_complete = classification_complete;
        input.change_set.changes = vec![ChangedPath {
            path: "crates/ripr/src/unknown.rs".to_string(),
            impact,
            semantic_subjects: Vec::new(),
        }];
        let result = plan(&input, "sha256:test".to_string())?;
        assert!(result.fallback_all_critical);
        assert_eq!(result.selected_claim_count, 2);
    }
    Ok(())
}

#[test]
fn complete_nonsemantic_changes_can_select_none() -> PlanResult<()> {
    let input = fixture();
    let result = plan(&input, "sha256:test".to_string())?;
    assert!(!result.fallback_all_critical);
    assert!(selected(&result).is_empty());
    assert!(result.zero_selection_basis.is_some());
    Ok(())
}

#[test]
fn formal_relevant_unmapped_change_is_rejected_or_widened() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes = vec![ChangedPath {
        path: "crates/ripr/src/new_formal_owner.rs".to_string(),
        impact: ImpactClass::FormalRelevant,
        semantic_subjects: Vec::new(),
    }];
    let result = plan(&input, "sha256:test".to_string())?;
    assert!(result.fallback_all_critical);
    assert!(
        result
            .fallback_reasons
            .iter()
            .any(|reason| reason.contains("unmapped_formal_relevant_change"))
    );
    Ok(())
}

#[test]
fn manual_and_unsupported_routes_remain_visible_in_fallback() -> PlanResult<()> {
    let mut input = fixture();
    input
        .claim_index
        .claims
        .get_mut(1)
        .ok_or("missing repair claim")?
        .route = ProviderRoute::Manual;
    input.change_set.classification_complete = false;
    let result = plan(&input, "sha256:test".to_string())?;
    assert_eq!(selected(&result).len(), 2);
    let manual = result
        .claims
        .iter()
        .find(|claim| claim.claim_id == "ripr.repair-finish")
        .ok_or("missing manual claim")?;
    assert_eq!(manual.route, ProviderRoute::Manual);
    assert!(
        result
            .expected_native_subjects
            .iter()
            .all(|subject| !subject.contains("repair"))
    );
    Ok(())
}

#[test]
fn empty_change_facts_fall_back_to_all_critical() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes.clear();
    let result = plan(&input, "sha256:test".to_string())?;
    assert!(result.fallback_all_critical);
    assert!(
        result
            .fallback_reasons
            .iter()
            .any(|reason| reason == "no_change_facts_supplied")
    );
    assert_eq!(result.selected_claim_count, result.critical_claim_count);
    Ok(())
}

#[test]
fn historical_native_phase_stays_visible_without_native_subjects() -> PlanResult<()> {
    let mut input = fixture();
    input
        .claim_index
        .claims
        .first_mut()
        .ok_or("missing actionability claim")?
        .phase = Phase::MergeReady;
    input.change_set.classification_complete = false;
    let result = plan(&input, "sha256:test".to_string())?;
    let actionability = result
        .claims
        .iter()
        .find(|claim| claim.claim_id == "ripr.actionability")
        .ok_or("missing actionability claim")?;
    assert_eq!(actionability.disposition, Disposition::Selected);
    assert!(
        actionability
            .reasons
            .iter()
            .any(|reason| reason == "native_phase_not_admitted_for_merge_group")
    );
    assert!(result.expected_native_subjects.is_empty());
    Ok(())
}

#[test]
fn index_without_critical_claims_rejects() -> PlanResult<()> {
    let mut input = fixture();
    for claim in &mut input.claim_index.claims {
        claim.criticality = Criticality::Advisory;
    }
    assert!(
        rejection(plan(&input, "sha256:test".to_string()))?
            .contains("claim index has no critical claims")
    );
    Ok(())
}

#[test]
fn stale_registry_or_invalid_stack_identity_rejects() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.expected_registry_generation = "registry-2".to_string();
    assert!(
        rejection(plan(&input, "sha256:test".to_string()))?
            .contains("selected registry generation does not match")
    );
    let mut input = fixture();
    let first_head = input
        .change_set
        .members
        .first()
        .ok_or("missing first member")?
        .head
        .clone();
    input
        .change_set
        .members
        .get_mut(1)
        .ok_or("missing second member")?
        .head = first_head;
    assert!(rejection(plan(&input, "sha256:test".to_string()))?.contains("duplicate member head"));
    let mut input = fixture();
    input.change_set.group = input.change_set.base.clone();
    assert!(
        rejection(plan(&input, "sha256:test".to_string()))?
            .contains("base and group must be distinct")
    );
    Ok(())
}

#[test]
fn unregistered_path_resemblance_cannot_enter_critical_assurance() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.changes = vec![ChangedPath {
        path: "fixtures/lookalike/kani_smoke.rs".to_string(),
        impact: ImpactClass::FormalIrrelevant,
        semantic_subjects: Vec::new(),
    }];
    let result = plan(&input, "sha256:test".to_string())?;
    assert!(selected(&result).is_empty());
    Ok(())
}

#[test]
fn input_order_does_not_change_semantic_plan() -> PlanResult<()> {
    let mut left = fixture();
    left.change_set.classification_complete = false;
    let mut right = left.clone();
    right.claim_index.claims.reverse();
    let left_plan = plan(&left, "sha256:same".to_string())?;
    let right_plan = plan(&right, "sha256:same".to_string())?;
    assert_eq!(
        serde_json::to_value(left_plan).map_err(|error| error.to_string())?,
        serde_json::to_value(right_plan).map_err(|error| error.to_string())?
    );
    Ok(())
}

#[test]
fn json_and_markdown_project_the_same_plan() -> PlanResult<()> {
    let mut input = fixture();
    input.change_set.classification_complete = false;
    input
        .claim_index
        .claims
        .first_mut()
        .ok_or("missing actionability claim")?
        .limitations = vec!["bounded to one | two\nvariants".to_string()];
    let result = plan(&input, "sha256:test".to_string())?;
    let json = serde_json::to_string(&result).map_err(|error| error.to_string())?;
    let markdown = render_markdown(&result);
    assert!(json.contains("\"fallback_all_critical\":true"));
    assert!(markdown.contains("All-critical fallback: `true`"));
    assert!(markdown.contains("- Schema: `ripr.formal-claim-plan.v1`"));
    assert!(markdown.contains("- Proof profile: `kani-critical-v1`"));
    assert!(markdown.contains("- Selection input digest: `sha256:test`"));
    for claim in &result.claims {
        assert!(markdown.contains(&claim.claim_id));
    }
    let harness = "ripr::kani_smoke::evidence_state_actionable_only_for_actionable";
    assert!(markdown.contains(&format!(
        concat!(
            "| `ripr.actionability` | 1 | `critical` | `admitted_merge_group` | `kani` | ",
            "`native` | `selected` | all_critical_fallback | {} | ",
            "bounded to one \\| two variants |\n"
        ),
        harness
    )));
    assert!(markdown.contains(&format!("## Expected native subjects\n\n- {harness}\n")));
    Ok(())
}

#[test]
fn fallback_details_appear_once_for_many_claims_and_many_paths() -> PlanResult<()> {
    const COUNT: usize = 1_000;
    let mut input = fixture();
    input.claim_index.claims = (0..COUNT)
        .map(|index| {
            claim(
                &format!("ripr.claim-{index:04}"),
                Criticality::Critical,
                ProviderRoute::Manual,
                "src/claimed.rs",
                "docs/claimed.md",
                "ripr::claimed",
                "unused",
            )
        })
        .collect();
    input.change_set.changes = (0..COUNT)
        .map(|index| ChangedPath {
            path: format!("src/unknown_{index:04}.rs"),
            impact: ImpactClass::Unknown,
            semantic_subjects: Vec::new(),
        })
        .collect();
    let result = plan(&input, "sha256:test".to_string())?;
    assert_eq!(result.selected_claim_count, COUNT);
    assert_eq!(result.fallback_reasons.len(), COUNT);
    assert!(
        result
            .claims
            .iter()
            .all(|claim| claim.reasons == ["all_critical_fallback"])
    );
    let json = serde_json::to_string(&result).map_err(|error| error.to_string())?;
    let markdown = render_markdown(&result);
    for output in [json, markdown] {
        assert_eq!(output.matches("unknown_change_impact:").count(), COUNT);
        assert_eq!(output.matches("all_critical_fallback").count(), COUNT);
    }
    Ok(())
}

#[test]
fn duplicate_keys_unknown_fields_and_missing_values_reject() -> PlanResult<()> {
    let input = fixture();
    let encoded = serde_json::to_string(&input).map_err(|error| error.to_string())?;
    let duplicate = encoded.replacen("{", "{\"repository\":\"shadow\",", 1);
    assert!(
        rejection(parse_input(duplicate.as_bytes()))?.contains("duplicate JSON key: repository")
    );
    let unknown = encoded.replacen("{", "{\"execute\":true,", 1);
    assert!(rejection(parse_input(unknown.as_bytes()))?.contains("unknown field `execute`"));
    let mut value = serde_json::to_value(input).map_err(|error| error.to_string())?;
    value
        .get_mut("change_set")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("missing change_set")?
        .remove("classification_complete");
    assert!(
        rejection(parse_input(
            &serde_json::to_vec(&value).map_err(|error| error.to_string())?
        ))?
        .contains("missing field `classification_complete`")
    );
    Ok(())
}

#[test]
fn encodings_the_input_schema_rejects_are_refused() -> PlanResult<()> {
    let valid = serde_json::to_value(fixture()).map_err(|error| error.to_string())?;
    let encode =
        |value: &serde_json::Value| serde_json::to_vec(value).map_err(|error| error.to_string());
    parse_input(&encode(&valid)?)?;
    let member_head = "3".repeat(40);
    for (pointer, replacement, expected) in [
        (
            "/change_set/members/0",
            serde_json::json!([10, member_head]),
            "expected JSON object, found array",
        ),
        (
            "/claim_index/claims/0/criticality",
            serde_json::json!({"critical": null}),
            "expected JSON string, found object",
        ),
        (
            "/change_set/changes/0/impact",
            serde_json::json!({"non_semantic": null}),
            "expected JSON string, found object",
        ),
    ] {
        let mut value = valid.clone();
        *value.pointer_mut(pointer).ok_or("missing fixture value")? = replacement;
        assert_eq!(
            rejection(parse_input(&encode(&value)?))?,
            format!("{pointer}: {expected}")
        );
    }
    Ok(())
}

#[test]
fn omitted_schema_required_lists_are_refused() -> PlanResult<()> {
    let valid = serde_json::to_value(fixture()).map_err(|error| error.to_string())?;
    for (parent, field) in [
        ("/claim_index", "global_authority_paths"),
        ("/claim_index/claims/0", "limitations"),
        ("/change_set", "limitations"),
        ("/change_set/changes/0", "semantic_subjects"),
    ] {
        let mut value = valid.clone();
        value
            .pointer_mut(parent)
            .and_then(serde_json::Value::as_object_mut)
            .and_then(|object| object.remove(field))
            .ok_or("missing fixture field")?;
        let bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
        assert!(
            rejection(parse_input(&bytes))?.contains(&format!("missing field `{field}`")),
            "{parent}/{field}"
        );
    }
    Ok(())
}

#[test]
fn complete_ordered_stack_identity_is_preserved() -> PlanResult<()> {
    let input = fixture();
    let result = plan(&input, "sha256:test".to_string())?;
    assert_eq!(result.members, input.change_set.members);
    assert_eq!(result.base, input.change_set.base);
    assert_eq!(result.group, input.change_set.group);
    assert_eq!(result.execution_authority, "not_granted");
    assert_eq!(result.native_assurance, "not_assessed");
    Ok(())
}
