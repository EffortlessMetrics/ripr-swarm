#![cfg(not(ripr_lib_test_skip = "analysis::classifier"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::FunctionFact;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation, SymbolId};
use std::path::PathBuf;

fn include_owner_fixture() -> (RustIndex, Probe) {
    let owner = FunctionFact {
        id: SymbolId(r"src\lib.rs::impl Parser::clamp".to_string()),
        name: "clamp".to_string(),
        file: PathBuf::from("src/parser_fragment.rs"),
        start_line: 1,
        end_line: 4,
        body: "fn clamp() -> i32 { 1 }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:include-owner".to_string()),
        location: SourceLocation::new("workspace/src/parser_fragment.rs", 2, 1),
        owner: Some(SymbolId("src/lib.rs::impl Parser::clamp".to_string())),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some("value > self.limit".to_string()),
        expression: "value > self.limit".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };

    (index, probe)
}

#[test]
fn normalized_include_owner_resolves_native_index_identity() {
    let (index, probe) = include_owner_fixture();
    assert_eq!(
        resolve_owner_function(&probe, &index).map(|function| function.name.as_str()),
        Some("clamp")
    );
}

#[test]
fn symbol_identity_matches_allocating_reference_exhaustively() {
    // 341 strings, 116,281 ordered pairs. This oracle intentionally keeps
    // the previous allocation-based implementation, independently of the
    // new comparator. Include multi-byte UTF-8 and both separators.
    let mut values = vec![String::new()];
    let mut frontier = vec![String::new()];
    for _ in 0..4 {
        let mut next = Vec::new();
        for prefix in &frontier {
            for suffix in ["a", "/", "\\", "é"] {
                next.push(format!("{prefix}{suffix}"));
            }
        }
        values.extend(next.iter().cloned());
        frontier = next;
    }
    assert_eq!(values.len(), 341);
    for left in &values {
        for right in &values {
            assert_eq!(
                same_symbol_id(left, right),
                left.replace('\\', "/") == right.replace('\\', "/"),
                "identity comparison drift: {left:?} vs {right:?}"
            );
        }
    }
}

#[test]
fn symbol_identity_preserves_full_paths_suffixes_and_unicode() {
    for (left, right, expected) in [
        (r"src\lib.rs::clamp", "src/lib.rs::clamp", true),
        (r"src\café.rs::値", "src/café.rs::値", true),
        ("src/lib.rs::clamp", "src/lib.rs::clamp_more", false),
        (
            "crates/a/src/lib.rs::clamp",
            "crates/b/src/lib.rs::clamp",
            false,
        ),
        (
            "src/lib.rs::first::clamp",
            "src/lib.rs::other::clamp",
            false,
        ),
        ("src/lib.rs::Clamp", "src/lib.rs::clamp", false),
        ("src//lib.rs::clamp", "src/lib.rs::clamp", false),
        ("src/./lib.rs::clamp", "src/lib.rs::clamp", false),
        ("src/café.rs::値", "src/cafe\u{301}.rs::値", false),
        ("", "", true),
        ("", "/", false),
    ] {
        assert_eq!(
            same_symbol_id(left, right),
            expected,
            "{left:?} vs {right:?}"
        );
        assert_eq!(same_symbol_id(right, left), expected, "reverse comparison");
    }
}

#[test]
fn same_source_file_compares_normalized_paths_without_parent_file_collisions() {
    use std::path::Path;
    for (left, right, expected) in [
        ("crates/a/src/lib.rs", "crates/b/src/lib.rs", false),
        ("lib.rs", "main.rs", false),
        ("./src/lib.rs", "src/lib.rs", true),
        ("/tmp/repo/src/lib.rs", "src/lib.rs", true),
        (
            "workspace/src/parser_fragment.rs",
            "src/parser_fragment.rs",
            true,
        ),
    ] {
        assert_eq!(
            same_source_file(Path::new(left), Path::new(right)),
            expected,
            "{left:?} vs {right:?}"
        );
        assert_eq!(
            same_source_file(Path::new(right), Path::new(left)),
            expected,
            "reverse: {right:?} vs {left:?}"
        );
    }
}

#[test]
fn normalized_lookup_preserves_first_match_before_later_exact_match() {
    let (mut index, probe) = include_owner_fixture();
    let mut later = index.functions().iter().cloned().collect::<Vec<_>>();
    for function in &mut later {
        function.id.0 = "src/lib.rs::impl Parser::clamp".to_string();
        function.name = "later_exact_match".to_string();
    }
    index.extend_functions(later);
    assert_eq!(index.functions().len(), 2);
    // An exact-spelling lookup before a normalized lookup would choose
    // the wrong row. Keep the original first canonical-match contract.
    assert_eq!(
        resolve_owner_function(&probe, &index).map(|function| function.name.as_str()),
        Some("clamp")
    );
}

#[test]
fn resolves_owner_by_line_when_probe_path_is_absolute() {
    let owner = FunctionFact {
        id: SymbolId("src/lib.rs::plus".to_string()),
        name: "plus".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 5,
        end_line: 7,
        body: "pub fn plus() -> i32 {\n    1\n}".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        ..Default::default()
    });
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:plus".to_string()),
        location: SourceLocation::new("/tmp/work/src/lib.rs", 6, 1),
        owner: None,
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("1".to_string()),
        after: Some("2".to_string()),
        expression: "2".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    assert_eq!(
        resolve_owner_function_by_enclosing_line(&probe, &index)
            .map(|function| function.name.as_str()),
        Some("plus")
    );
    assert!(resolve_owner_function(&probe, &index).is_none());
}

#[test]
fn absent_and_missing_owner_remain_unresolved() {
    let (index, mut probe) = include_owner_fixture();
    probe.owner = None;
    probe.location = SourceLocation::new("workspace/src/parser_fragment.rs", 99, 1);
    assert!(resolve_owner_function(&probe, &index).is_none());
    probe.owner = Some(SymbolId("src/lib.rs::impl Parser::missing".to_string()));
    assert!(resolve_owner_function(&probe, &index).is_none());
    assert!(resolve_owner_function(&probe, &RustIndex::default()).is_none());
}

#[test]
fn large_uncached_index_keeps_exact_owner_among_same_named_functions() {
    let (mut index, probe) = include_owner_fixture();
    let mut unrelated = Vec::new();
    for ordinal in 0..4096 {
        for mut function in index.functions().iter().cloned() {
            function.id.0 = format!("crates/unrelated_{ordinal}/src/lib.rs::impl Parser::clamp");
            unrelated.push(function);
        }
    }
    unrelated.extend(index.functions().iter().cloned());
    index.replace_functions(unrelated);
    assert_eq!(index.functions().len(), 4097);
    // A fresh in-memory index has no persistent cache or base proof.
    // The source-location file is the include fragment, not the owner
    // compilation unit, so location-based narrowing is also invalid.
    assert_eq!(
        resolve_owner_function(&probe, &index).map(|function| function.id.0.as_str()),
        Some(r"src\lib.rs::impl Parser::clamp")
    );
}

fn spans(source: &str) -> Vec<(usize, usize)> {
    parse_bodied_function_line_spans(source)
        .into_iter()
        .map(|span| (*span.start(), *span.end()))
        .collect()
}

#[test]
fn a_function_span_runs_from_its_first_attribute_or_keyword_to_its_brace() {
    // The parser hands the comments before a function to its node, and the
    // trailing comment of the row above is one of them.
    let source = "const ROW: u32 = 250; // ms\n/// Keeps.\n#[inline]\npub fn keep() -> u32 {\n    1\n}\nconst AFTER: u32 = 2;\n";
    assert_eq!(spans(source), vec![(3, 6)]);
}

#[test]
fn a_bodiless_declaration_is_not_a_function_span() {
    let source = "trait Lookup {\n    fn required(&self) -> u32;\n    fn provided(&self) -> u32 {\n        0\n    }\n}\n";
    assert_eq!(spans(source), vec![(3, 5)]);
}

#[test]
fn a_function_inside_a_one_line_impl_spans_that_line() {
    let source = "struct V;\nimpl V { fn visit(&self) -> u32 { 1 } }\n";
    assert_eq!(spans(source), vec![(2, 2)]);
}

fn removed_probe(line: usize, text: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:removed".to_string()),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: None,
        family: ProbeFamily::CallDeletion,
        delta: DeltaKind::Unknown,
        before: Some(text.to_string()),
        after: None,
        expression: text.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn removed_file(lines: &[(usize, &str)]) -> crate::analysis::diff::ChangedFile {
    crate::analysis::diff::ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: Vec::new(),
        removed_lines: lines
            .iter()
            .map(|(line, text)| crate::analysis::diff::ChangedLine {
                line: *line,
                text: (*text).to_string(),
                new_side_line: 1,
            })
            .collect(),
    }
}

#[test]
fn without_an_old_file_the_removed_run_is_read_alone() {
    // No old source: the run of consecutive removed lines stands in for it.
    let changed = removed_file(&[
        (4, "const ROW: u32 = 250;"),
        (5, "fn visit(text: &str) -> Result<u32, ()> {"),
        (6, "    text.parse().map_err(drop)"),
        (7, "}"),
        (9, "const LATER: u32 = 7;"),
    ]);
    let inside = removed_probe(1, "text.parse().map_err(drop)");
    assert!(removed_function_body_line(&inside, Some(&changed), None));
    for row in ["const ROW: u32 = 250;", "const LATER: u32 = 7;"] {
        let probe = removed_probe(1, row);
        assert!(
            !removed_function_body_line(&probe, Some(&changed), None),
            "{row}"
        );
    }
}

#[test]
fn the_old_file_decides_when_it_is_available() {
    // A kept line splits the function's removed lines into two runs; only
    // the old file shows the second run is still inside the function.
    let old = "fn visit(text: &str) -> Result<u32, ()> {\n    let _n = 1;\n\n    text.parse().map_err(drop)\n}\nconst ROW: u32 = 250;\n";
    let changed = removed_file(&[
        (1, "fn visit(text: &str) -> Result<u32, ()> {"),
        (2, "    let _n = 1;"),
        (4, "    text.parse().map_err(drop)"),
        (5, "}"),
        (6, "const ROW: u32 = 250;"),
    ]);
    let inside = removed_probe(1, "text.parse().map_err(drop)");
    assert!(removed_function_body_line(
        &inside,
        Some(&changed),
        Some(old)
    ));
    let row = removed_probe(1, "const ROW: u32 = 250;");
    assert!(!removed_function_body_line(&row, Some(&changed), Some(old)));
    // An added or edited line, or a line with an owner, is never asked.
    let mut owned = inside.clone();
    owned.owner = Some(SymbolId("src/lib.rs::visit".to_string()));
    assert!(!removed_function_body_line(
        &owned,
        Some(&changed),
        Some(old)
    ));
    let mut edited = inside;
    edited.after = Some("text.trim().parse().map_err(drop)".to_string());
    assert!(!removed_function_body_line(
        &edited,
        Some(&changed),
        Some(old)
    ));
}
