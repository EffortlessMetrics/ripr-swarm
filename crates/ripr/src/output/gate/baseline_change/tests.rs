#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

/// One entry of a baseline ledger, read as the gate reads it.
fn entry(gap: Option<&str>, seam: Option<&str>) -> BaselineEntry {
    let mut identity = serde_json::Map::new();
    if let Some(seam) = seam {
        identity.insert("seam_id".into(), seam.into());
        let fallback = format!("src/lib.rs:{seam}:weakly_exposed");
        identity.insert("fallback".into(), fallback.into());
    }
    let mut entry = serde_json::json!({ "identity": identity });
    if let Some(gap) = gap {
        entry["canonical_gap_id"] = gap.into();
    }
    let index = baseline_index_from_value(&serde_json::json!({ "entries": [entry] }));
    index.entries.into_iter().next().unwrap_or_default()
}

/// What the entries join by, and nothing else they record.
fn joins(entries: &[BaselineEntry]) -> Vec<(Option<&str>, &[String], Option<&str>)> {
    entries
        .iter()
        .map(|entry| {
            (
                entry.canonical_gap_id.as_deref(),
                entry.selectors.as_slice(),
                entry.fallback.as_deref(),
            )
        })
        .collect()
}

fn carried(entries: &[BaselineEntry]) -> Carried {
    let mut index = BaselineIndex::default();
    index.entries.extend_from_slice(entries);
    Carried::of(&index)
}

#[test]
fn a_second_entry_for_a_reviewed_gap_is_not_kept() {
    // One entry covers one gap, so another entry of the same id would waive a
    // second gap. The one that stands where the base has it is the old one.
    let old = entry(Some("gap:a"), Some("seam-1"));
    let added = entry(Some("gap:a"), Some("seam-2"));
    let base = carried(std::slice::from_ref(&old));
    assert_eq!(
        joins(&base.keep(&[added.clone(), old.clone()])),
        joins(&[BaselineEntry::default(), old.clone()])
    );
    // Control: both are kept when the base has both.
    let both = [added, old];
    assert_eq!(joins(&carried(&both).keep(&both)), joins(&both));
}

#[test]
fn an_entry_stripped_of_its_gap_id_does_not_become_an_open_position() {
    let base = carried(&[entry(Some("gap:a"), Some("seam-1"))]);
    let stripped = entry(None, Some("seam-1"));
    assert_eq!(
        joins(&base.keep(std::slice::from_ref(&stripped))),
        joins(&[BaselineEntry::default()])
    );
    // Nor does another gap id at that position.
    let renamed = entry(Some("gap:b"), Some("seam-1"));
    assert_eq!(
        joins(&base.keep(std::slice::from_ref(&renamed))),
        joins(&[BaselineEntry::default()])
    );

    // A position the base left open stays open, without the added id.
    let open = carried(std::slice::from_ref(&stripped));
    assert_eq!(joins(&open.keep(&[renamed])), joins(&[stripped]));
}

#[test]
fn a_moved_entry_keeps_its_gap_and_a_gap_in_both_copies_counts_once() {
    let old = entry(Some("gap:a"), Some("seam-1"));
    let moved = entry(Some("gap:a"), Some("seam-9"));
    let mut base = carried(std::slice::from_ref(&old));
    base.extend(carried(std::slice::from_ref(&old)));
    let kept = base.keep(&[moved.clone(), moved.clone()]);
    assert_eq!(
        joins(&kept),
        joins(&[entry(Some("gap:a"), None), BaselineEntry::default()])
    );
    assert_eq!(lost_name(&moved, &kept[0]), None);
    assert_eq!(lost_name(&moved, &kept[1]).as_deref(), Some("gap:a"));
}
