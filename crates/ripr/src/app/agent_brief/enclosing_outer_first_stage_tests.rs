#![cfg(not(ripr_lib_test_skip = "app"))]

use super::tests::{classified, weak_at};
use super::*;
use crate::analysis::ScopedEvidenceConsumer;
use crate::config::RiprConfig;

/// #21632: when ten changed-owner seams fill the review cap, an enclosing
/// outer function whose only edit is nested must still enter the first stage.
#[test]
fn ten_changed_owners_still_evaluate_an_enclosing_outer_gap_in_first_stage() -> Result<(), String> {
    let file = "src/lib.rs";
    let mut seams = (1..=10)
        .map(|index| weak_at(file, index, &format!("demo::fee{index:02}")))
        .collect::<Vec<_>>();
    // Weak gap on a line the diff does not touch, inside `outer`.
    seams.push(weak_at(file, 50, "demo::outer"));
    // Same file, but its span does not enclose the nested edit.
    seams.push(weak_at(file, 90, "demo::bystander"));

    let mut changed_lines = (1..=10)
        .map(|index| AgentBriefLine::new(file, index))
        .collect::<Vec<_>>();
    changed_lines.push(AgentBriefLine::new(file, 55));

    let owner = |line, name: &str| AgentBriefChangedOwner::new(file, line, name);
    let changed_owners = (1..=10)
        .map(|index| owner(index, &format!("demo::fee{index:02}")))
        .chain([owner(55, "demo::outer::inner")])
        .collect::<Vec<_>>();
    let enclosing_owners = changed_owners
        .iter()
        .cloned()
        .chain([
            owner(40, "demo::outer").with_owner_lines((40, 70)),
            owner(55, "demo::outer::inner").with_owner_lines((54, 58)),
        ])
        .collect::<Vec<_>>();

    let working_set = AgentBriefResolvedWorkingSet::base("main", changed_lines)
        .with_changed_owners(changed_owners)
        .with_enclosing_owners(enclosing_owners);
    let scope = AgentBriefChangedScope::new(&working_set);
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);

    assert!(
        scope.contains(&seams[10].seam),
        "outer gap must be first-stage so it is evaluated"
    );
    assert!(
        !scope.contains(&seams[11].seam),
        "untouched bystander must stay out of the changed scope"
    );
    assert!(
        scope.fills_selection(&seams, 10, policy),
        "ten changed-line seams still fill the cap"
    );

    let (first_stage, second_stage): (Vec<_>, Vec<_>) = seams
        .iter()
        .enumerate()
        .partition(|(_, entry)| scope.contains(&entry.seam));
    assert!(
        first_stage.iter().any(|(ordinal, _)| *ordinal == 10),
        "partition must match classify_scoped_seams_streamed: outer in first"
    );
    assert_eq!(second_stage.len(), 1, "only the bystander seam stays back");
    assert_eq!(second_stage[0].0, 11);

    let mut sink = BoundedAgentBrief::new(&working_set, 10, policy)?;
    for (ordinal, entry) in first_stage {
        sink.observe(ordinal, entry.clone())?;
    }
    assert!(sink.first_stage_sufficient());
    assert!(
        sink.observed_seams() >= 11,
        "the outer gap must be classified, not left unevaluated"
    );
    let selection = sink.selection()?;
    assert!(
        selection
            .top_seams
            .iter()
            .any(|item| item.seam.seam.owner() == "demo::outer")
            || selection.omitted_by_cap > 0,
        "outer must reach the brief or cap disclosure when eleven first-stage seams compete for ten slots"
    );
    Ok(())
}

/// A same-file function that does not enclose any changed line must not enter
/// the changed scope merely because it shares the file with a nested edit.
#[test]
fn same_file_function_outside_the_enclosing_chain_is_not_in_changed_scope() {
    let file = "src/lib.rs";
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new(file, 55)])
            .with_changed_owners(vec![AgentBriefChangedOwner::new(
                file,
                55,
                "demo::outer::inner",
            )])
            .with_enclosing_owners(vec![
                AgentBriefChangedOwner::new(file, 40, "demo::outer").with_owner_lines((40, 70)),
                AgentBriefChangedOwner::new(file, 55, "demo::outer::inner")
                    .with_owner_lines((54, 58)),
            ]);
    let scope = AgentBriefChangedScope::new(&working_set);
    let outer_gap = classified(
        file,
        50,
        "demo::outer",
        "total > 1000",
        crate::analysis::seams::SeamGripClass::WeaklyGripped,
    );
    let bystander_gap = classified(
        file,
        90,
        "demo::bystander",
        "n > 0",
        crate::analysis::seams::SeamGripClass::WeaklyGripped,
    );
    assert!(scope.contains(&outer_gap.seam));
    assert!(!scope.contains(&bystander_gap.seam));
}

/// Test-named production sources keep outer enclosing owners out of changed
/// scope because review placement cannot anchor them on a changed line.
#[test]
fn enclosing_outer_in_a_test_named_production_file_is_not_in_changed_scope() {
    let file = "src/pricing_tests.rs";
    let working_set =
        AgentBriefResolvedWorkingSet::base("main", vec![AgentBriefLine::new(file, 55)])
            .with_changed_owners(vec![AgentBriefChangedOwner::new(
                file,
                55,
                "pricing_tests::inner",
            )])
            .with_enclosing_owners(vec![
                AgentBriefChangedOwner::new(file, 40, "pricing_tests::outer")
                    .with_owner_lines((40, 70)),
                AgentBriefChangedOwner::new(file, 55, "pricing_tests::inner")
                    .with_owner_lines((54, 58)),
            ]);
    let scope = AgentBriefChangedScope::new(&working_set);
    let outer_gap = classified(
        file,
        50,
        "pricing_tests::outer",
        "total > 1000",
        crate::analysis::seams::SeamGripClass::WeaklyGripped,
    );
    assert!(!scope.contains(&outer_gap.seam));
}
