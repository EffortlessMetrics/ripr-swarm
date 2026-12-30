#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

/// #14265: only a committed-history run whose merge base is `HEAD`
/// while the base tip is another commit establishes "HEAD is already
/// contained in the base".
#[test]
fn head_is_contained_only_when_the_merge_base_is_head_and_the_base_is_ahead() {
    let contained = AnalyzedRevisions {
        base_ref: "origin/main".to_string(),
        base_commit: Some("b".repeat(40)),
        merge_base_commit: Some("a".repeat(40)),
        loaded_diff_origin: None,
        head_commit: Some("a".repeat(40)),
        working_tree: false,
        ..Default::default()
    };
    assert!(head_is_contained_in_base(&contained));

    // The same commits read through the working tree end at the tree.
    let mut working_tree = contained.clone();
    working_tree.working_tree = true;
    assert!(!head_is_contained_in_base(&working_tree));

    // An ordinary feature branch: the merge base is behind HEAD.
    let mut diverged = contained.clone();
    diverged.head_commit = Some("c".repeat(40));
    assert!(!head_is_contained_in_base(&diverged));

    // Base tip equal to HEAD is the #13036 state (no separate merge
    // base is recorded), not this one.
    let mut same = contained.clone();
    same.base_commit = Some("a".repeat(40));
    same.merge_base_commit = None;
    assert!(!head_is_contained_in_base(&same));
    let mut same_with_origin = contained.clone();
    same_with_origin.base_commit = Some("a".repeat(40));
    assert!(!head_is_contained_in_base(&same_with_origin));

    // Unresolved commits never establish it, including two unknowns
    // that would otherwise compare equal.
    let mut no_merge_base = contained.clone();
    no_merge_base.merge_base_commit = None;
    assert!(!head_is_contained_in_base(&no_merge_base));
    // The base tip probe failed while HEAD and the merge base resolved:
    // `None != Some(HEAD)` must not read as "the base is ahead".
    let mut no_base = contained.clone();
    no_base.base_commit = None;
    assert!(!head_is_contained_in_base(&no_base));
    let mut no_head = contained.clone();
    no_head.head_commit = None;
    assert!(!head_is_contained_in_base(&no_head));
    let mut neither = contained;
    neither.merge_base_commit = None;
    neither.head_commit = None;
    assert!(!head_is_contained_in_base(&neither));
}

fn revisions(working_tree: bool) -> AnalyzedRevisions {
    AnalyzedRevisions {
        base_ref: "origin/main".to_string(),
        base_commit: Some("1a2b3c4d5e6f".to_string()),
        merge_base_commit: None,
        loaded_diff_origin: None,
        head_commit: Some("5d6e7f8a9b0c".to_string()),
        working_tree,
        ..Default::default()
    }
}

#[test]
fn labels_name_ref_short_commits_and_the_head_source() {
    assert_eq!(base_label(&revisions(false)), "origin/main 1a2b3c4");
    assert_eq!(head_label(&revisions(false)), "HEAD 5d6e7f8");
    assert_eq!(
        head_label(&revisions(true)),
        "working tree (HEAD 5d6e7f8 plus any uncommitted changes)"
    );
    assert_eq!(head_source(&revisions(false)), "commit");
    assert_eq!(head_source(&revisions(true)), "working_tree");
}

#[test]
fn labels_disclose_a_distinct_merge_base_and_unresolved_commits() {
    let mut moved = revisions(false);
    moved.merge_base_commit = Some("9f8e7d6c5b4a".to_string());
    assert_eq!(
        base_label(&moved),
        "origin/main 1a2b3c4 (diff from merge base 9f8e7d6)"
    );
    let unresolved = AnalyzedRevisions {
        base_ref: "main".to_string(),
        working_tree: true,
        ..AnalyzedRevisions::default()
    };
    assert_eq!(base_label(&unresolved), "main (commit unresolved)");
    assert_eq!(
        head_label(&unresolved),
        "working tree (HEAD commit unresolved, plus any uncommitted changes)"
    );
}
