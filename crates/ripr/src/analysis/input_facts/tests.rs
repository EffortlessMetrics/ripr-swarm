#![cfg(not(ripr_lib_test_skip = "analysis::input_facts"))]
use super::*;

fn loaded(
    base: Option<&str>,
    commit: Option<&str>,
    merge_base: Option<&str>,
) -> crate::analysis::diff::LoadedDiff {
    crate::analysis::diff::LoadedDiff {
        text: String::new(),
        effective_base: base.map(str::to_string),
        resolved_base_commit: commit.map(str::to_string),
        merge_base_origin: merge_base.map(str::to_string),
        resolved_head_commit: None,
    }
}

#[test]
fn publish_without_capture_is_a_no_op() {
    // Library/LSP runs register no slot: producers stay silent and the
    // refusal renderer simply sees nothing.
    publish_loaded_diff(InputSource::Committed, &loaded(Some("main"), None, None));
    publish_scoped_intake(3, 1);
}

#[test]
fn captured_facts_round_trip_and_merge_across_producers() -> Result<(), String> {
    let slot: InputFactsSlot = Arc::new(Mutex::new(None));
    with_input_facts_capture(slot.clone(), None, || {
        publish_loaded_diff(
            InputSource::WorkingTree,
            &loaded(Some("main"), Some("abc123"), Some("def456")),
        );
        publish_scoped_intake(5, 2);
        publish_scoped_intake(6, 2); // The later publication wins.
    });
    let captured = published(&slot).ok_or("published facts must be retained")?;
    let facts = &captured.facts;
    assert_eq!(facts.source, Some(InputSource::WorkingTree));
    assert_eq!(facts.effective_base.as_deref(), Some("main"));
    assert_eq!(facts.resolved_base_commit.as_deref(), Some("abc123"));
    assert_eq!(facts.merge_base_origin.as_deref(), Some("def456"));
    assert_eq!(facts.scoped_changed_file_count, Some(6));
    assert_eq!(facts.out_of_scope_file_count, Some(2));
    assert!(captured.loader_published, "the load stage published");
    assert!(captured.intake_published, "the intake stage published");
    assert_eq!(
        captured.post_deadline,
        PublishedInputFacts::default(),
        "no deadline was registered, so nothing may be masked post-deadline"
    );
    Ok(())
}

#[test]
fn interrupted_intake_keeps_its_deadline_reason_distinct() -> Result<(), String> {
    // The loader completing must not speak for the intake: an absent
    // count is an unfinished producer, never `not_computed_for_source`.
    let slot: InputFactsSlot = Arc::new(Mutex::new(None));
    with_input_facts_capture(slot.clone(), None, || {
        publish_loaded_diff(
            InputSource::WorkingTree,
            &loaded(Some("main"), Some("abc123"), None),
        );
        // The intake never runs: the budget fires inside it.
    });
    let captured = published(&slot).ok_or("loader facts must be retained")?;
    assert!(captured.loader_published);
    assert!(
        !captured.intake_published,
        "the intake must not be marked published when it never ran"
    );
    assert_eq!(captured.facts.scoped_changed_file_count, None);
    // And the inverse stage split: an intake-only completion must not
    // speak for the loader either.
    let counts_slot: InputFactsSlot = Arc::new(Mutex::new(None));
    with_input_facts_capture(counts_slot.clone(), None, || {
        publish_scoped_intake(4, 1);
    });
    let counts = published(&counts_slot).ok_or("intake facts must be retained")?;
    assert!(
        !counts.loader_published,
        "the load stage must not be marked published when it never ran"
    );
    assert!(counts.intake_published);
    assert_eq!(counts.facts.effective_base, None);
    Ok(())
}

#[test]
fn facts_published_at_or_after_the_deadline_stamp_are_masked() -> Result<(), String> {
    // A producer finishing inside the cancel grace publishes after the
    // budget fired: those facts read `published_after_deadline`, never
    // `available: true`.
    let grace_slot: InputFactsSlot = Arc::new(Mutex::new(None));
    with_input_facts_capture(
        grace_slot.clone(),
        Some(Instant::now() - std::time::Duration::from_mins(1)),
        || {
            publish_loaded_diff(
                InputSource::WorkingTree,
                &loaded(Some("main"), Some("abc123"), None),
            );
        },
    );
    let grace = published(&grace_slot).ok_or("grace-window facts must be captured")?;
    assert_eq!(grace.facts.effective_base.as_deref(), Some("main"));
    assert!(
        !grace.loader_published,
        "a post-deadline completion must not read as a before-deadline stage publication"
    );
    assert_eq!(
        grace.post_deadline.effective_base.as_deref(),
        Some("main"),
        "a publish after the deadline stamp must be masked, not available"
    );
    assert_eq!(
        grace.post_deadline.resolved_base_commit.as_deref(),
        Some("abc123")
    );
    // Before-deadline control: the same publish under a future deadline
    // lands unmasked and reads available.
    let live_slot: InputFactsSlot = Arc::new(Mutex::new(None));
    with_input_facts_capture(
        live_slot.clone(),
        Some(Instant::now() + std::time::Duration::from_mins(1)),
        || {
            publish_loaded_diff(
                InputSource::WorkingTree,
                &loaded(Some("main"), Some("abc123"), None),
            );
        },
    );
    let live = published(&live_slot).ok_or("live facts must be captured")?;
    assert_eq!(
        live.post_deadline,
        PublishedInputFacts::default(),
        "a publish before the deadline stamp must stay available"
    );
    Ok(())
}

#[test]
fn early_deadline_leaves_the_slot_empty() {
    // A producer that never completes publishes nothing, not zero facts.
    let slot: InputFactsSlot = Arc::new(Mutex::new(None));
    let seen = with_input_facts_capture(slot.clone(), None, || published(&slot));
    assert_eq!(seen, None);
}

#[test]
fn source_labels_stay_distinct_from_analysis_mode() {
    for (source, label) in [
        (InputSource::Committed, "committed"),
        (InputSource::WorkingTree, "working-tree"),
        (InputSource::SuppliedDiff, "supplied-diff"),
        (InputSource::GitCandidate, "git-candidate"),
    ] {
        assert_eq!(source.as_str(), label);
    }
}
