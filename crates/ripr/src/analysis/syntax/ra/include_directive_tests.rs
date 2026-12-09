#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::rust_include_directives;
use std::path::{Path, PathBuf};

#[test]
fn parser_extracts_only_real_include_macros_and_decodes_literals() -> Result<(), String> {
    let source = r###"
// include!("comment.rs");
const SAMPLE: &str = "include!(\"string.rs\")";
include!("plain.rs");
r#include!("raw_name.rs");
include /* ! nested /* block */ */ !("commented_name.rs");
include!(/* path */ "commented_argument.rs" /* tail */);
include!(r#"raw.rs"#);
include!("escaped\\path.rs");
include!("quoted\"file.rs");
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!(env!("X"), "frag.rs");
include_str!("sidecar.rs");
preinclude!("not_include.rs");
mod nested { include!("nested.rs"); }
"###;

    let directives = rust_include_directives(Path::new("src/lib.rs"), source, 16)?;
    let literals = directives
        .iter()
        .filter_map(|directive| directive.literal_path.clone())
        .collect::<Vec<_>>();

    assert_eq!(
        literals,
        vec![
            PathBuf::from("plain.rs"),
            PathBuf::from("raw_name.rs"),
            PathBuf::from("commented_name.rs"),
            PathBuf::from("commented_argument.rs"),
            PathBuf::from("raw.rs"),
            PathBuf::from("escaped\\path.rs"),
            PathBuf::from("quoted\"file.rs"),
            PathBuf::from("nested.rs")
        ]
    );
    assert_eq!(directives.len(), 10);
    assert!(
        directives
            .iter()
            .filter(|directive| directive.literal_path.is_none())
            .count()
            == 2,
        "concat! and non-leading-literal arguments should lack a literal path"
    );
    let nested = directives
        .iter()
        .find(|directive| directive.literal_path.as_deref() == Some(Path::new("nested.rs")))
        .ok_or_else(|| "nested include directive missing".to_string())?;
    assert!(!nested.is_file_level);
    Ok(())
}
