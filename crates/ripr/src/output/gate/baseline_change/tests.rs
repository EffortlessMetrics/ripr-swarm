#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn entry(gap: Option<&str>, seam: Option<&str>) -> BaselineEntry {
    BaselineEntry {
        canonical_gap_id: gap.map(str::to_string),
        selectors: seam.map(str::to_string).into_iter().collect(),
        fallback: seam.map(|seam| format!("src/lib.rs:{seam}:weakly_exposed")),
    }
}

fn carried(entries: &[BaselineEntry]) -> Carried {
    Carried::of(&BaselineIndex {
        entries: entries.to_vec(),
    })
}

#[test]
fn a_second_entry_for_a_reviewed_gap_is_not_kept() {
    // One entry covers one gap, so another entry of the same id would waive a
    // second gap. The one that stands where the base has it is the old one.
    let old = entry(Some("gap:a"), Some("seam-1"));
    let added = entry(Some("gap:a"), Some("seam-2"));
    let base = carried(std::slice::from_ref(&old));
    assert_eq!(
        base.keep(&[added.clone(), old.clone()]),
        [BaselineEntry::default(), old.clone()]
    );
    // Control: both are kept when the base has both.
    let both = [added, old];
    assert_eq!(carried(&both).keep(&both), both);
}

#[test]
fn an_entry_stripped_of_its_gap_id_does_not_become_an_open_position() {
    let base = carried(&[entry(Some("gap:a"), Some("seam-1"))]);
    let stripped = entry(None, Some("seam-1"));
    assert_eq!(
        base.keep(std::slice::from_ref(&stripped)),
        [BaselineEntry::default()]
    );
    // Nor does another gap id at that position.
    let renamed = entry(Some("gap:b"), Some("seam-1"));
    assert_eq!(
        base.keep(std::slice::from_ref(&renamed)),
        [BaselineEntry::default()]
    );

    // A position the base left open stays open, without the added id.
    let open = carried(std::slice::from_ref(&stripped));
    assert_eq!(open.keep(&[renamed]), [stripped]);
}

#[test]
fn a_moved_entry_keeps_its_gap_and_a_gap_in_both_copies_counts_once() {
    let old = entry(Some("gap:a"), Some("seam-1"));
    let moved = entry(Some("gap:a"), Some("seam-9"));
    let mut base = carried(std::slice::from_ref(&old));
    base.extend(carried(std::slice::from_ref(&old)));
    let kept = base.keep(&[moved.clone(), moved.clone()]);
    assert_eq!(kept, [entry(Some("gap:a"), None), BaselineEntry::default()]);
    assert_eq!(lost_name(&moved, &kept[0]), None);
    assert_eq!(lost_name(&moved, &kept[1]).as_deref(), Some("gap:a"));
}
