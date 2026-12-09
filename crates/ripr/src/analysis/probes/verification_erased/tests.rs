#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::*;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::facts::OwnedRustIndex;
use std::path::PathBuf;

fn changed_line(line: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: 1,
    }
}

fn lines(source: &str) -> Vec<usize> {
    verification_only_lines(source).into_iter().collect()
}

#[test]
fn contract_attributes_span_their_lines_and_only_theirs() {
    assert_eq!(lines("#[requires(x > 0)]\nfn f(x: i32) {}\n"), [1]);
    assert_eq!(
        lines("#[ensures(\n    result > 0\n)]\nfn f() -> i32 { 1 }\n"),
        [1, 2, 3]
    );
    assert_eq!(lines("#[kani::requires(x > 0)]\nfn f(x: i32) {}\n"), [1]);
    assert_eq!(
        lines("use creusot_std::prelude::*;\n#[variant(n - i)]\nfn f() {}\n"),
        [2]
    );
}

#[test]
fn runtime_items_that_carry_verifier_words_stay_ordinary() {
    for source in [
        "#[check(ghost)]\nfn f() -> i32 { 1 }\n",
        "#[trusted]\nfn f() -> i32 { 1 }\n",
        "#[pure]\nfn f() -> i32 { 1 }\n",
        "#[requires(x)] fn f() { g(); }\n",
        "#[other::requires(x)]\nfn f() {}\n",
        "#[contracts::requires(x)]\nfn f() {}\n",
        "use contracts::*;\n#[requires(x > 0)]\nfn f() {}\n",
        "#[logic]\nfn f() -> i32 { 1 }\n",
        "#[invariant(x)]\nfn f() {}\n",
        "#[spec]\nfn f() {}\n",
        "// use creusot_std::prelude::*;\n#[logic]\nfn f() -> i32 { 1 }\n",
        "#[variant(n)]\nfn f() {}\n",
        "#[test]\nfn t() { assert!(true); }\n",
    ] {
        assert!(lines(source).is_empty(), "{source}");
    }
}

#[test]
fn logic_items_are_erased_through_their_closing_brace() {
    let source = "use creusot_std::prelude::*;\nfn run() {}\n#[logic]\npub fn spec(x: i32) -> i32 {\n    if x > 3 { x } else { 0 }\n}\nfn after() {}\n";
    assert_eq!(lines(source), [3, 4, 5, 6]);
    assert_eq!(
        lines("#[creusot_contracts::logic(open)]\nfn p() -> bool { true }\n"),
        [1, 2]
    );
    assert_eq!(
        lines("use creusot_std::prelude::*;\n#[logic]\nfn decl() -> i32;\nfn run() {}\n"),
        [2, 3]
    );
}

#[test]
fn ghost_macros_are_erased_only_in_statement_position() {
    assert_eq!(
        lines("fn f(x: i32) {\n    proof_assert!(x > 0);\n    g(x);\n}\n"),
        [2]
    );
    assert_eq!(
        lines("fn f() {\n    prusti_assert!(\n        a == b\n    );\n}\n"),
        [2, 3, 4]
    );
    // A runtime token on the same line keeps it ordinary.
    assert!(lines("fn f() {\n    let n = proof_assert!(true) + g();\n}\n").is_empty());
    // Generic names need a Creusot import in the file.
    assert!(lines("fn f() {\n    snapshot!(x);\n}\n").is_empty());
    assert_eq!(
        lines("use creusot_std::prelude::*;\nfn f() {\n    snapshot!(x);\n    ghost!{ y };\n}\n"),
        [3, 4]
    );
}
#[test]
fn kani_harnesses_and_cfg_kani_modules_are_verification_source() {
    // Harness item with its attribute group, nested in a production fn.
    let nested = "fn f() {\n    #[cfg(kani)]\n    #[kani::proof]\n    fn proof() {\n        g();\n    }\n    h();\n}\n";
    assert_eq!(lines(nested), [2, 3, 4, 5, 6]);
    // A whole `#[cfg(kani)] mod`, including a harness helper fn inside.
    let module = "fn f() {}\n#[cfg(kani)]\nmod proofs {\n    use super::*;\n    #[kani::proof_for_contract(f)]\n    fn p() {\n        f();\n    }\n}\nfn after() {}\n";
    assert_eq!(lines(module), [2, 3, 4, 5, 6, 7, 8, 9]);
    // The same harness path introduced through cfg_attr gates only the
    // attribute; the body is compiled in an ordinary build and stays ordinary.
    assert!(lines("#[cfg_attr(kani, kani::proof)]\nfn p() {\n    g();\n}\n").is_empty());
}

#[test]
fn cfg_attr_kani_contracts_are_verification_only() {
    let source = "#[cfg_attr(\n    kani,\n    kani::requires(a > 0),\n    // note\n    kani::ensures(|&p| p < 2, ),\n)]\nfn f() {}\n";
    assert_eq!(lines(source), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn kani_lookalikes_stay_ordinary() {
    for source in [
        "#[cfg(not(kani))]\nmod m {\n    fn f() { g(); }\n}\n",
        "#[cfg(any(kani, test))]\nmod m {\n    fn f() { g(); }\n}\n",
        "#[cfg(kani)]\nfn f() { g(); }\n",
        "#[cfg_attr(feature = \"x\", kani::requires(a))]\nfn f() {}\n",
        "#[cfg_attr(kani, inline)]\nfn f() {}\n",
        "#[cfg_attr(kani, kani::requires(a), inline)]\nfn f() {}\n",
        "#[my::kani::proof]\nfn f() { g(); }\n",
        "#[proof]\nfn f() { g(); }\n",
        // Runtime tokens after the closing brace keep the item ordinary.
        "#[kani::proof]\nfn f() { g(); } fn after() { h(); }\n",
    ] {
        assert!(lines(source).is_empty(), "{source}");
    }
}

#[test]
fn whole_file_old_source_from_removed_lines_accepts_contiguous_deletion_only() {
    let changed = ChangedFile {
        path: PathBuf::from("src/proofs.rs"),
        added_lines: Vec::new(),
        removed_lines: vec![
            changed_line(1, "#[cfg(kani)]"),
            changed_line(2, "mod proofs {"),
            changed_line(3, "}"),
        ],
    };
    assert_eq!(
        whole_file_old_source_from_removed_lines(&changed),
        Some("#[cfg(kani)]\nmod proofs {\n}".to_string())
    );
}

#[test]
fn whole_file_old_source_from_removed_lines_rejects_non_contiguous_or_mixed() {
    let with_gap = ChangedFile {
        path: PathBuf::from("src/a.rs"),
        added_lines: Vec::new(),
        removed_lines: vec![changed_line(1, "a"), changed_line(3, "c")],
    };
    assert!(whole_file_old_source_from_removed_lines(&with_gap).is_none());

    let with_add = ChangedFile {
        path: PathBuf::from("src/a.rs"),
        added_lines: vec![changed_line(1, "new")],
        removed_lines: vec![changed_line(1, "old")],
    };
    assert!(whole_file_old_source_from_removed_lines(&with_add).is_none());
}

#[test]
fn changed_verification_only_lines_reconstructs_removed_side_without_index_entry() {
    let index = RustIndex::from_owned(OwnedRustIndex::default());
    let changed = ChangedFile {
        path: PathBuf::from("src/proofs.rs"),
        added_lines: Vec::new(),
        removed_lines: vec![
            changed_line(1, "#[cfg(kani)]"),
            changed_line(2, "mod proofs {"),
            changed_line(3, "    #[kani::proof]"),
            changed_line(4, "    fn p() { k(); }"),
            changed_line(5, "}"),
        ],
    };
    assert_eq!(changed_verification_only_lines(&index, &changed), 5);
}
