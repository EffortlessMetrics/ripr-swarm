#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::*;
use crate::analysis::process_text_memo::with_memos_enabled;

/// #13754: the two parse-based file flags a long-lived server keeps
/// equal a fresh reading, for both answers and after an edit.
#[test]
fn kept_file_flags_equal_a_fresh_reading() {
    let alternatives = "#[cfg(unix)]\n#[path = \"unix.rs\"]\nmod imp;\n#[cfg(not(unix))]\n#[path = \"other.rs\"]\nmod imp;\n";
    let remap = "#[path = \"elsewhere.rs\"]\nmod moved;\n";
    assert!(path_attributes_only_select_cfg_alternatives_uncached(
        alternatives
    ));
    assert!(!path_attributes_only_select_cfg_alternatives_uncached(
        remap
    ));
    let includes = "include!(\"generated.rs\");\n";
    let spelled = "// include!(\"generated.rs\");\nfn f() {}\n";
    assert!(parsed_source_includes_a_file(includes));
    assert!(!parsed_source_includes_a_file(spelled));
    // Edits that flip each answer, and one text asked through both
    // readers: each keeps its own answers.
    let no_longer_alternatives = alternatives.replace("#[cfg(not(unix))]\n", "");
    let now_included = spelled.replace("// ", "");
    assert!(!path_attributes_only_select_cfg_alternatives_uncached(
        &no_longer_alternatives
    ));
    assert!(parsed_source_includes_a_file(&now_included));
    with_memos_enabled(|| {
        for _ in 0..2 {
            for source in [no_longer_alternatives.as_str(), now_included.as_str()] {
                assert_eq!(
                    path_attributes_only_select_cfg_alternatives(source),
                    path_attributes_only_select_cfg_alternatives_uncached(source),
                    "{source}"
                );
                assert_eq!(
                    source_includes_a_file(source),
                    parsed_source_includes_a_file(source),
                    "{source}"
                );
            }
            assert!(!path_attributes_only_select_cfg_alternatives(includes));
            assert!(source_includes_a_file(includes));
            for source in [alternatives, remap] {
                assert_eq!(
                    path_attributes_only_select_cfg_alternatives(source),
                    path_attributes_only_select_cfg_alternatives_uncached(source),
                    "{source}"
                );
            }
            for source in [includes, spelled] {
                assert_eq!(
                    source_includes_a_file(source),
                    parsed_source_includes_a_file(source),
                    "{source}"
                );
            }
        }
    });
}
