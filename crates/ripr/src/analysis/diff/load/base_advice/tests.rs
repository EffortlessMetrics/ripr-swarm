#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::diff"))]
use super::{FetchRemote, NonBranchRef, fetch_remote, non_branch_advice, non_branch_kind};

#[test]
fn commit_ids_and_version_tags_are_told_apart_from_branch_names() {
    let full = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        non_branch_kind(full),
        Some(NonBranchRef::CommitId { full: true })
    );
    assert_eq!(
        non_branch_kind(&"a".repeat(64)),
        Some(NonBranchRef::CommitId { full: true })
    );
    assert_eq!(
        non_branch_kind("deadbee"),
        Some(NonBranchRef::CommitId { full: false })
    );
    for tag in ["v1", "v1.2.3", "v0.11.0-rc.1", "v2_beta+build"] {
        assert_eq!(
            non_branch_kind(tag),
            Some(NonBranchRef::VersionTag),
            "{tag}"
        );
    }
    // Branch names, short hex, offsets, ranges and hostile spellings keep
    // the branch advice.
    for name in [
        "main",
        "feature/v1",
        "dead",
        "abcdef",
        "vnext",
        "v",
        "v1..v2",
        "v1~1",
        "v1/x",
        "v1;rm",
        "v1.",
        "HEAD",
    ] {
        assert_eq!(non_branch_kind(name), None, "{name}");
    }
}

#[test]
fn the_fetch_names_one_plain_remote_or_origin_and_never_invents_one() {
    let one = vec!["fork".to_string()];
    assert!(matches!(
        fetch_remote(Some(&one)),
        FetchRemote::Named("fork")
    ));
    let two = vec!["upstream".to_string(), "origin".to_string()];
    assert!(matches!(
        fetch_remote(Some(&two)),
        FetchRemote::Named("origin")
    ));
    let other = vec!["a".to_string(), "b".to_string()];
    assert!(matches!(fetch_remote(Some(&other)), FetchRemote::Unnamed));
    let hostile = vec!["-x".to_string()];
    assert!(matches!(fetch_remote(Some(&hostile)), FetchRemote::Unnamed));
    assert!(matches!(
        fetch_remote(Some(&[])),
        FetchRemote::NoneConfigured
    ));
    assert!(matches!(fetch_remote(None), FetchRemote::Unnamed));
}

#[test]
fn a_commit_id_is_fetched_by_id_and_a_tag_with_tags() {
    let full = "0123456789abcdef0123456789abcdef01234567";
    let advice = non_branch_advice(
        full,
        NonBranchRef::CommitId { full: true },
        FetchRemote::Named("origin"),
        false,
    );
    assert!(
        advice.contains(&format!("`git fetch origin {full}`")),
        "{advice}"
    );
    assert!(!advice.contains("unshallow"), "{advice}");

    let shallow = non_branch_advice(
        full,
        NonBranchRef::CommitId { full: true },
        FetchRemote::Named("origin"),
        true,
    );
    assert!(
        shallow.contains("`git fetch --unshallow origin`"),
        "{shallow}"
    );
    assert!(
        shallow.contains(&format!("`git fetch origin {full}`")),
        "{shallow}"
    );

    // An abbreviated id cannot be fetched as typed: name the full id.
    let short = non_branch_advice(
        "deadbee",
        NonBranchRef::CommitId { full: false },
        FetchRemote::Named("origin"),
        false,
    );
    assert!(
        short.contains("`git fetch origin <full commit id>`"),
        "{short}"
    );
    assert!(!short.contains("git fetch origin deadbee"), "{short}");

    let tag = non_branch_advice(
        "v1.2.3",
        NonBranchRef::VersionTag,
        FetchRemote::Unnamed,
        false,
    );
    assert!(tag.contains("`git fetch --tags <remote>`"), "{tag}");

    let none = non_branch_advice(
        "v1.2.3",
        NonBranchRef::VersionTag,
        FetchRemote::NoneConfigured,
        false,
    );
    assert!(none.contains("no git remote is configured"), "{none}");
    assert!(!none.contains("git fetch"), "{none}");
}
