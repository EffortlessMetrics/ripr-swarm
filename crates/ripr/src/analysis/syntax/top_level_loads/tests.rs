use super::*;

fn loads(text: &str) -> Option<Vec<UnconditionalLoad>> {
    rust_unconditional_top_level_loads(text).map(|found| found.loads)
}

#[test]
fn plain_and_path_loads_are_reported_and_an_include_is_not() {
    let found = loads("mod a;\n#[path = \"sub/b.rs\"] mod b;\ninclude!(\"sub/c.rs\");\n");
    assert_eq!(
        found,
        Some(vec![
            UnconditionalLoad {
                name: "a".to_string(),
                path: None
            },
            UnconditionalLoad {
                name: "b".to_string(),
                path: Some(PathBuf::from("sub/b.rs"))
            },
        ])
    );
}

#[test]
fn a_conditional_nested_or_spelled_in_text_load_is_not_reported() {
    let source = r##"
//! mod doc_comment; include!("doc.rs");
// #[path = "comment.rs"] mod comment;
const TEXT: &str = "#[path = \"text.rs\"] mod text;";
macro_rules! make { () => { #[path = "m.rs"] mod m; include!("m2.rs"); }; }
#[cfg(feature = "x")] #[path = "gated.rs"] mod gated;
#[cfg_attr(unix, path = "unix.rs")] mod platform;
#[cfg(feature = "y")] include!("gated_include.rs");
mod inline { #[path = "n.rs"] mod n; mod o; include!("o.rs"); }
fn body() { #[path = "b.rs"] mod body_mod; include!("body.rs"); }
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
#[path = concat!("x", ".rs")] mod dynamic;
"##;
    assert_eq!(loads(source), Some(Vec::new()));
}

#[test]
fn an_inner_cfg_gates_the_whole_file() {
    let gated = rust_unconditional_top_level_loads("#![cfg(feature = \"x\")]\nmod a;\n");
    assert!(gated.is_some_and(|found| found.file_gated));
    let ungated = rust_unconditional_top_level_loads("#![warn(unused)]\nmod a;\n");
    assert!(ungated.is_some_and(|found| !found.file_gated));
}

#[test]
fn a_parse_error_answers_none() {
    assert_eq!(loads("mod a; fn {"), None);
}

#[test]
fn a_comment_inside_an_attribute_reads_as_conditional() {
    // Rust reads a comment as whitespace, so `#[/* .. */ cfg(..)]` is a cfg.
    assert_eq!(
        loads("#[/* gate */ cfg(feature = \"x\")]\n#[path = \"g.rs\"]\nmod g;\n"),
        Some(Vec::new())
    );
    assert_eq!(
        loads("#[ // gate\n cfg_attr(unix, path = \"u.rs\")]\nmod u;\n"),
        Some(Vec::new())
    );
    let gated = rust_unconditional_top_level_loads("#![/* gate */ cfg(feature = \"x\")]\nmod a;\n");
    assert!(gated.is_some_and(|found| found.file_gated));
    let raw = rust_unconditional_top_level_loads("#![r#cfg(feature = \"x\")]\nmod a;\n");
    assert!(raw.is_some_and(|found| found.file_gated));
}
