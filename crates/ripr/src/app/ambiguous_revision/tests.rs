#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;

#[test]
fn a_ref_name_is_read_off_the_front_of_a_revision() {
    for (revision, name) in [
        ("release", Some("release")),
        ("release/1.2~3", Some("release/1.2")),
        ("release^{commit}", Some("release")),
        ("release@{1}", Some("release")),
        ("me@home", Some("me@home")),
        ("HEAD", None),
        ("HEAD~1", None),
        ("@{upstream}", None),
        ("refs/heads/release", None),
        (":/fix", None),
        ("--all", None),
        ("rel*", None),
    ] {
        assert_eq!(ref_name(revision), name, "{revision}");
    }
}

#[test]
fn an_annotated_tag_is_compared_by_the_commit_it_points_at() {
    let listing = "refs/heads/v1 aaaa \nrefs/tags/v1 bbbb aaaa\nrefs/tags/v1/x cccc \n";
    assert_eq!(commit_of(listing, "refs/heads/v1"), Some("aaaa"));
    assert_eq!(commit_of(listing, "refs/tags/v1"), Some("aaaa"));
    assert_eq!(commit_of(listing, "refs/tags/v2"), None);
}
