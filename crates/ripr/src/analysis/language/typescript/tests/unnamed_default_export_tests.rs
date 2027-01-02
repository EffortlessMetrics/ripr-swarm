//! #20570: an unnamed default export has no name a test could call, so the
//! advice names the export and its file, not `` `default(` ``.

use super::*;

#[test]
fn an_unnamed_default_export_is_named_by_its_file() {
    let unnamed = test_owner("default", "src/index.ts");
    for text in [
        no_static_path_missing(&unnamed),
        no_static_path_recommendation(&unnamed, None),
    ] {
        assert!(
            text.contains("the default export of `src/index.ts`"),
            "{text}"
        );
        assert!(!text.contains("default("), "{text}");
    }
    let named = test_owner("title", "src/index.ts");
    for text in [
        no_static_path_missing(&named),
        no_static_path_recommendation(&named, None),
    ] {
        assert!(text.contains("`title(`"), "{text}");
    }
}
