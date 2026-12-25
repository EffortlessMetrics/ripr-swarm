#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
use super::*;
use crate::analysis::rust_index::summarize_file;
use std::path::{Path, PathBuf};

fn index_of(files: &[(&str, &str)]) -> RustIndex {
    let mut index = RustIndex::default();
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    crate::analysis::facts::compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

const EVAL: &str = "pub(crate) fn matches_req(r: &u64, v: u64) -> bool {\n    v >= *r\n}\n";

fn hop_names(files: &[(&str, &str)]) -> Option<Vec<String>> {
    let index = index_of(files);
    let caller = index
        .functions()
        .iter()
        .find(|function| function.name == "matches")?;
    let hop = qualified_free_hop(caller, "matches_req", &index)?;
    Some(hop.arguments)
}

fn lib(call: &str, prelude: &str) -> String {
    format!(
        "mod eval;\n{prelude}pub struct Req(u64);\nimpl Req {{\n    pub fn matches(&self, v: u64) -> bool {{\n        {call}\n    }}\n}}\n"
    )
}

#[test]
fn a_child_module_path_to_the_unique_callee_binds_the_hop() {
    let source = lib("eval::matches_req(&self.0, v)", "");
    assert_eq!(
        hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
        Some(vec!["&self.0".to_string(), "v".to_string()])
    );
    let source = lib("crate::eval::matches_req(&self.0, v)", "");
    assert!(hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]).is_some());
    let source = lib("self::eval::matches_req(&self.0, v)", "");
    assert!(hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]).is_some());
}

#[test]
fn a_path_naming_another_module_declines() {
    let source = lib("other::matches_req(&self.0, v)", "mod other;\n");
    assert_eq!(
        hop_names(&[
            ("src/lib.rs", &source),
            ("src/eval.rs", EVAL),
            ("src/other.rs", "pub fn unrelated() {}\n"),
        ]),
        None
    );
    // `super::` from the crate root has no parent.
    let source = lib("super::eval::matches_req(&self.0, v)", "");
    assert_eq!(
        hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
        None
    );
}

#[test]
fn an_import_of_the_first_segment_declines() {
    let source = lib("eval::matches_req(&self.0, v)", "use other::eval;\n");
    assert_eq!(
        hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
        None
    );
}

#[test]
fn a_bare_method_generic_or_repeated_mention_declines() {
    for call in [
        "matches_req(&self.0, v)",
        "self.0.matches_req(v)",
        "<Req>::matches_req(&self.0, v)",
        "eval::matches_req(&self.0, v) && eval::matches_req(&self.0, v)",
        "std::eval::matches_req(&self.0, v)",
    ] {
        let source = lib(call, "");
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
            None,
            "{call}"
        );
    }
}

#[test]
fn a_same_named_callee_in_a_second_module_declines() {
    let source = lib("eval::matches_req(&self.0, v)", "mod twin;\n");
    assert_eq!(
        hop_names(&[
            ("src/lib.rs", &source),
            ("src/eval.rs", EVAL),
            ("src/twin.rs", EVAL),
        ]),
        None
    );
}

#[test]
fn a_grouped_multi_line_or_restricted_import_of_the_first_segment_declines() {
    for prelude in [
        "use other::{\n    eval,\n};\n",
        "pub(crate) use other::eval;\n",
        "use other::{self as x, eval as y};\n",
    ] {
        let source = lib("eval::matches_req(&self.0, v)", prelude);
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
            None,
            "{prelude}"
        );
    }
    // An unrelated import does not block the hop.
    let source = lib(
        "eval::matches_req(&self.0, v)",
        "use std::fmt::{\n    Debug,\n};\n",
    );
    assert!(hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]).is_some());
}

#[test]
fn a_function_body_import_of_the_first_segment_declines() {
    let source = lib(
        "use other::eval;\n        eval::matches_req(&self.0, v)",
        "",
    );
    assert_eq!(
        hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
        None
    );
}

#[test]
fn generic_and_glob_bound_qualifiers_decline() {
    let generic =
        lib("eval::matches_req(&self.0, v)", "").replace("fn matches(", "fn matches<eval>(");
    let glob = lib("use other::*;\n        eval::matches_req(&self.0, v)", "");
    for source in [generic, glob] {
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
            None
        );
    }
}

#[test]
fn an_explicit_crate_path_ignores_a_local_alias() {
    let source = lib(
        "extern crate other as eval;\n        crate::eval::matches_req(&self.0, v)",
        "",
    );
    assert!(hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]).is_some());
}

#[test]
fn super_and_nested_qualifiers_resolve_and_odd_segments_decline() {
    let child = "pub struct Req(u64);\nimpl Req {\n    pub fn matches(&self, v: u64) -> bool {\n        super::eval::matches_req(&self.0, v)\n    }\n}\n";
    assert!(
        hop_names(&[
            ("src/lib.rs", "mod eval;\nmod a;\n"),
            ("src/a.rs", child),
            ("src/eval.rs", EVAL),
        ])
        .is_some()
    );
    let source = lib("a::b::matches_req(&self.0, v)", "mod a;\n");
    assert!(
        hop_names(&[
            ("src/lib.rs", &source),
            ("src/a.rs", "pub mod b;\n"),
            ("src/a/b.rs", EVAL),
        ])
        .is_some()
    );
    for call in [
        "r#eval::matches_req(&self.0, v)",
        "eval::self::matches_req(&self.0, v)",
        "eval::super::eval::matches_req(&self.0, v)",
        "eval::crate::matches_req(&self.0, v)",
    ] {
        let source = lib(call, "");
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
            None,
            "{call}"
        );
    }
}

#[test]
fn items_outside_the_root_library_never_bind() {
    let source = lib("eval::matches_req(&self.0, v)", "");
    // A workspace member's own library binds on the same terms (#20001).
    assert!(
        hop_names(&[
            ("crates/m/src/lib.rs", &source),
            ("crates/m/src/eval.rs", EVAL),
        ])
        .is_some()
    );
    // A callee in a different member's library never binds.
    assert_eq!(
        hop_names(&[
            ("crates/m/src/lib.rs", &source),
            ("crates/n/src/lib.rs", "mod eval;\n"),
            ("crates/n/src/eval.rs", EVAL),
        ]),
        None
    );
    // An integration test crate calling its own module.
    assert_eq!(
        hop_names(&[("tests/api.rs", &source), ("tests/eval.rs", EVAL)]),
        None
    );
    // A binary root: the callee is not composed under it.
    assert_eq!(
        hop_names(&[
            ("src/lib.rs", "pub mod eval;\n"),
            ("src/bin/tool.rs", &source),
            ("src/eval.rs", EVAL),
        ]),
        None
    );
}

/// `lib.rs` with an inline module after (and, for `before`, ahead of) the
/// caller's items.
fn lib_with_module(module: &str, before: bool) -> String {
    let source = lib("eval::matches_req(&self.0, v)", "");
    if before {
        format!("{module}{source}")
    } else {
        format!("{source}{module}")
    }
}

#[test]
fn an_import_or_name_of_another_inline_module_keeps_the_hop() {
    for body in [
        "    use super::*;\n",
        "    use other::eval;\n",
        "    use super::eval;\n",
        "    fn t() {\n        let eval = 1;\n        let _ = eval;\n    }\n",
        "    mod inner {\n        use super::super::*;\n    }\n",
    ] {
        for before in [false, true] {
            let source = lib_with_module(&format!("mod tests {{\n{body}}}\n"), before);
            assert_eq!(
                hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
                Some(vec!["&self.0".to_string(), "v".to_string()]),
                "{source}"
            );
        }
    }
}

#[test]
fn a_glob_or_import_in_the_callers_own_module_still_declines() {
    let tests = "mod tests {\n    use super::*;\n}\n";
    for prelude in [
        "use other::*;\n",
        "use tests::*;\n",
        "use tests::eval;\n",
        "extern crate other as eval;\n",
    ] {
        let source = format!("{}{tests}", lib("eval::matches_req(&self.0, v)", prelude));
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/eval.rs", EVAL)]),
            None,
            "{prelude}"
        );
    }
}

#[test]
fn an_import_in_an_inline_module_around_the_caller_declines() {
    let module = |import: &str| {
        format!(
            "pub mod a {{\n    pub mod eval;\n{import}    pub struct Req(u64);\n    impl Req {{\n        pub fn matches(&self, v: u64) -> bool {{\n            eval::matches_req(&self.0, v)\n        }}\n    }}\n}}\n"
        )
    };
    for (import, binds) in [("", true), ("    use other::*;\n", false)] {
        let source = module(import);
        assert_eq!(
            hop_names(&[("src/lib.rs", &source), ("src/a/eval.rs", EVAL)]).is_some(),
            binds,
            "{source}"
        );
    }
}
