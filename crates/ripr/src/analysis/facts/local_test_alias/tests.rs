#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

fn shown(target: Option<AliasTarget>) -> Option<(String, String, bool)> {
    target.map(|target| (target.first, target.name, target.binary_direct))
}

/// The kept alias target is the fresh one, for an aliasing file, a file
/// that only spells the words, and the same file after an edit.
#[test]
fn a_kept_alias_target_equals_a_fresh_reading() {
    let memo = AliasTargetMemo::default();
    let aliasing = "use app_macros::wrapped_test as test;\n";
    let edited = "use app_macros::other_test as test;\n";
    let spelled = "// use app_macros::wrapped_test as test;\nfn f() {}\n";
    let fresh = shown(read_test_alias_target(aliasing));
    assert_eq!(
        fresh
            .as_ref()
            .map(|(first, name, _)| (first.as_str(), name.as_str())),
        Some(("app_macros", "wrapped_test")),
        "fixture premise: the file aliases `test`"
    );
    assert_eq!(shown(read_test_alias_target(spelled)), None);
    for _ in 0..2 {
        for source in [aliasing, edited, spelled] {
            assert_eq!(
                shown(test_alias_target_through(Some(&memo), source)),
                shown(read_test_alias_target(source)),
                "{source}"
            );
            assert_eq!(
                shown(test_alias_target_through(None, source)),
                shown(read_test_alias_target(source))
            );
        }
    }
    assert_eq!(memo.held().0, 3, "each text is remembered once");
    assert_ne!(
        shown(test_alias_target_through(Some(&memo), edited)),
        fresh,
        "an edited file is read again"
    );
}
