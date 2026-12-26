use super::root_matches_report;
use std::path::Path;

/// A Windows-produced report root spelled with `\` fails closed on Unix
/// instead of aliasing `<root>/sub/proj`.
#[test]
fn backslash_report_root_does_not_alias_slash_root_on_unix() {
    let root = Path::new("/w/sub/proj");
    assert!(root_matches_report(root, Some("/w/sub/proj")));
    assert!(!root_matches_report(root, Some("/w\\sub\\proj")));
}
