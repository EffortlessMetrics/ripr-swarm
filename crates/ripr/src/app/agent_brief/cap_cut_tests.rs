//! #21204: the brief cap bounds what is shown; every seam on a changed line
//! or in a changed function that it cuts is still returned for the gate.
#![cfg(not(ripr_lib_test_skip = "app"))]

use super::tests::classified;
use super::*;
use crate::analysis::ScopedEvidenceConsumer;

const FILE: &str = "src/changed.rs";

fn changed_seam(index: usize) -> ClassifiedSeam {
    classified(
        FILE,
        10 + index,
        &format!("changed::f{index:02}"),
        "n > 0",
        SeamGripClass::WeaklyGripped,
    )
}

fn context_seam(index: usize) -> ClassifiedSeam {
    classified(
        FILE,
        500 + index,
        &format!("changed::context{index:02}"),
        "n > 0",
        SeamGripClass::WeaklyGripped,
    )
}

fn changed_working_set(seams: usize) -> AgentBriefResolvedWorkingSet {
    AgentBriefResolvedWorkingSet::base(
        "main",
        (0..seams)
            .map(|index| AgentBriefLine::new(FILE, 10 + index))
            .collect(),
    )
}

fn ids(selected: &[AgentBriefSelectedSeam<'_>]) -> Vec<String> {
    selected
        .iter()
        .map(|item| item.seam.seam.id().as_str().to_string())
        .collect()
}

#[test]
fn changed_seams_past_the_cap_are_returned_in_rank_order_by_both_selectors() -> Result<(), String> {
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let working_set = changed_working_set(14);
    let entries = (0..14).map(changed_seam).collect::<Vec<_>>();
    let complete = select_agent_brief_seams(&entries, &working_set, 10, policy);
    assert_eq!(complete.returned, 10);
    assert_eq!(complete.omitted_by_cap, 4);
    let expected = entries
        .iter()
        .map(|entry| entry.seam.id().as_str().to_string())
        .collect::<Vec<_>>();
    let ranked = [ids(&complete.top_seams), ids(&complete.cut_scoped_seams)].concat();
    // Equal reason, class and file: the line decides the rank.
    assert_eq!(ranked, expected);

    let mut streamed = BoundedAgentBrief::new(&working_set, 10, policy)?;
    for (ordinal, entry) in entries.iter().enumerate().rev() {
        streamed.observe(ordinal, entry.clone())?;
    }
    assert_eq!(streamed.retained_payloads(), 14);
    let selection = streamed.selection()?;
    assert_eq!(ids(&selection.top_seams), ids(&complete.top_seams));
    assert_eq!(
        ids(&selection.cut_scoped_seams),
        ids(&complete.cut_scoped_seams)
    );
    assert_eq!(selection.omitted_by_cap, 4);
    assert_eq!(selection.warnings, complete.warnings);
    Ok(())
}

#[test]
fn seams_outside_the_changed_code_stay_bounded() -> Result<(), String> {
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    // Same-file matches and repository fallbacks, neither on changed code.
    for working_set in [
        AgentBriefResolvedWorkingSet::files(vec![PathBuf::from(FILE)]),
        AgentBriefResolvedWorkingSet::files(vec![PathBuf::from("src/other.rs")]),
    ] {
        let entries = (0..30).map(context_seam).collect::<Vec<_>>();
        let complete = select_agent_brief_seams(&entries, &working_set, 10, policy);
        assert_eq!(complete.omitted_by_cap, 20);
        assert!(complete.cut_scoped_seams.is_empty());
        let mut streamed = BoundedAgentBrief::new(&working_set, 10, policy)?;
        for (ordinal, entry) in entries.iter().enumerate() {
            streamed.observe(ordinal, entry.clone())?;
            assert!(streamed.retained_payloads() <= 10);
        }
        let selection = streamed.selection()?;
        assert_eq!(ids(&selection.top_seams), ids(&complete.top_seams));
        assert!(selection.cut_scoped_seams.is_empty());
        assert_eq!(selection.omitted_by_cap, 20);
    }
    Ok(())
}

#[test]
fn a_stopped_second_stage_keeps_the_cut_first_stage_seams() -> Result<(), String> {
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let working_set = changed_working_set(3);
    let mut sink = BoundedAgentBrief::new(&working_set, 1, policy)?;
    for index in 0..3 {
        sink.observe(index, changed_seam(index))?;
    }
    ScopedEvidenceConsumer::begin_second_stage(&mut sink);
    sink.observe(3, context_seam(0))?;
    ScopedEvidenceConsumer::second_stage_stopped(&mut sink, 5);
    assert_eq!(sink.retained_payloads(), 3);
    let selection = sink.selection()?;
    let all = [ids(&selection.top_seams), ids(&selection.cut_scoped_seams)].concat();
    let expected = (0..3)
        .map(|index| changed_seam(index).seam.id().as_str().to_string())
        .collect::<Vec<_>>();
    assert_eq!(all, expected);
    assert_eq!(selection.omitted_by_cap, 2);
    Ok(())
}
