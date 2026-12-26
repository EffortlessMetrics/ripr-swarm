#![cfg(not(ripr_lib_test_skip = "analysis::submodule_worktree_note"))]
use super::*;

fn listing(entries: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in entries {
        bytes.extend_from_slice(entry.as_bytes());
        bytes.push(0);
    }
    bytes
}

#[test]
fn only_gitlink_entries_are_read_as_submodules() {
    let stage = listing(&[
        "100644 1111111111111111111111111111111111111111 0\tCargo.toml",
        "160000 2222222222222222222222222222222222222222 0\tvendor/child",
        "100755 3333333333333333333333333333333333333333 0\tscripts/160000 run.sh",
        "120000 4444444444444444444444444444444444444444 0\tlink",
        "160000 5555555555555555555555555555555555555555 0\tthird party/dep",
    ]);
    assert_eq!(
        gitlink_paths(&stage),
        vec!["vendor/child".to_string(), "third party/dep".to_string()],
        "mode 160000 alone marks a submodule; a file whose name holds the digits does not"
    );
    assert_eq!(gitlink_paths(b""), Vec::<String>::new());
}

#[test]
fn an_unmerged_gitlink_is_listed_once() {
    let stage = listing(&[
        "160000 1111111111111111111111111111111111111111 1\tvendor/child",
        "160000 2222222222222222222222222222222222222222 2\tvendor/child",
        "160000 3333333333333333333333333333333333333333 3\tvendor/child",
    ]);
    assert_eq!(gitlink_paths(&stage), vec!["vendor/child".to_string()]);
}

#[test]
fn malformed_entries_name_nothing() {
    let stage = listing(&["160000 no-tab-here", "160000 1111 0\t", "garbage"]);
    assert_eq!(gitlink_paths(&stage), Vec::<String>::new());
}

#[test]
fn the_note_names_the_submodules_and_the_route() {
    assert_eq!(unread_submodule_message(&[]), None);
    assert_eq!(
        unread_submodule_message(&["vendor/child".to_string()]).as_deref(),
        Some(
            "ripr: this repository has 1 checked-out submodule(s) (`vendor/child`), and ripr \
             does not look inside a submodule, so edits made there are not part of this result. \
             To check a submodule's own changes, run `ripr check` from inside it."
        )
    );
}

#[test]
fn a_long_list_is_bounded_and_counted() {
    let paths = ["a", "b", "c", "d", "e"].map(str::to_string);
    let message = unread_submodule_message(&paths).unwrap_or_default();
    assert!(
        message.contains("5 checked-out submodule(s) (`a`, `b`, `c` and 2 more)"),
        "got: {message}"
    );
}

#[test]
fn a_path_that_cannot_be_quoted_is_counted_but_not_named() {
    let paths = ["ok/dep".to_string(), "bad`rm -rf`".to_string()];
    let message = unread_submodule_message(&paths).unwrap_or_default();
    assert!(
        message.contains("2 checked-out submodule(s) (`ok/dep` and 1 more)")
            && !message.contains("rm -rf"),
        "got: {message}"
    );
    let message = unread_submodule_message(&["bad\u{1b}[31m".to_string()]).unwrap_or_default();
    assert!(
        message.contains("1 checked-out submodule(s), and ripr") && !message.contains('\u{1b}'),
        "got: {message}"
    );
}
