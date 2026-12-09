#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::super::super::rust_index::{
    FileFacts, FunctionFact, ProbeShapeFact, ProbeShapeKind, RustIndex,
};
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::domain::{DeltaKind, ProbeFamily, SymbolId};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn function_fact(
    path: &Path,
    id: &str,
    name: &str,
    start_line: usize,
    end_line: usize,
    source_role: FunctionSourceRole,
) -> FunctionFact {
    FunctionFact {
        id: SymbolId(id.to_string()),
        name: name.to_string(),
        file: path.to_path_buf(),
        start_line,
        end_line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn predicate_shape(line: usize, text: &str) -> ProbeShapeFact {
    ProbeShapeFact {
        start_line: crate::analysis::facts::probe_shape_position(line),
        end_line: crate::analysis::facts::probe_shape_position(line),
        start_byte: 0,
        end_byte: crate::analysis::facts::probe_shape_position(text.len()),
        kind: ProbeShapeKind::Predicate,
        text: text.into(),
        value_consumed: false,
        source_lines: None,
    }
}

fn index_with_functions_and_shapes(
    path: PathBuf,
    functions: Vec<FunctionFact>,
    probe_shapes: Vec<ProbeShapeFact>,
) -> RustIndex {
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                functions,
                probe_shapes,
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    })
}

#[test]
fn probes_for_repo_file_emits_known_shape_with_owner() {
    let path = PathBuf::from("src/lib.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("auth::authenticate".to_string()),
                    name: "authenticate".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 6,
                    body: "fn authenticate() -> Result<(), AuthError> { Err(AuthError::Revoked) }"
                        .into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                // Unrecognized wire strings can no longer reach this
                // function: they fail at the decode boundary (see
                // probe_shape_kind_rejects_unknown_wire_strings_at_decode).
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 4,
                    end_line: 4,
                    start_byte: 48,
                    end_byte: 71,
                    kind: ProbeShapeKind::ErrorPath,
                    text: "Err(AuthError::Revoked)".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_repo_file(Path::new("workspace"), &path, &index);

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.id.0, "repo-probe:src_lib.rs:error_path:3bf8c64c");
    assert_eq!(probe.family, ProbeFamily::ErrorPath);
    assert_eq!(probe.delta, DeltaKind::Unknown);
    assert_eq!(
        probe.owner,
        Some(SymbolId("auth::authenticate".to_string()))
    );
    assert_eq!(probe.before, None);
    assert_eq!(probe.after, Some("Err(AuthError::Revoked)".to_string()));
    assert!(
        probe
            .required_oracles
            .iter()
            .any(|oracle| oracle == "exact error variant assertion")
    );
}

#[test]
fn probes_for_repo_file_returns_empty_for_unknown_path() {
    let probes = probes_for_repo_file(
        Path::new("workspace"),
        Path::new("src/missing.rs"),
        &RustIndex::default(),
    );
    assert!(probes.is_empty());
}

#[test]
fn probes_for_included_file_keep_fragment_location_and_parent_owner() {
    let fragment = PathBuf::from("src/parser_fragment.rs");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            fragment.clone(),
            FileFacts {
                path: fragment.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId(r"src\lib.rs::impl Parser::clamp".to_string()),
                    name: "clamp".to_string(),
                    file: fragment.clone(),
                    start_line: 1,
                    end_line: 4,
                    body: "fn clamp(&self, value: i32) -> i32 { value }".into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 2,
                    end_line: 2,
                    start_byte: 36,
                    end_byte: 54,
                    kind: ProbeShapeKind::ErrorPath,
                    text: "value > self.limit".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_repo_file(Path::new("workspace"), &fragment, &index);

    assert_eq!(probes.len(), 1);
    assert_eq!(
        probes[0].location.file,
        PathBuf::from("workspace/src/parser_fragment.rs")
    );
    assert_eq!(probes[0].location.line, 2);
    assert_eq!(
        probes[0].owner,
        Some(SymbolId("src/lib.rs::impl Parser::clamp".to_string()))
    );
}

/// #9119: a production fn and a `#[test]` fn opening on one physical
/// line must keep the production probe in repo mode. The last-listed
/// owner is the test, so a raw evidence-role skip drops it.
#[test]
fn repo_mode_keeps_production_probe_sharing_opening_line_with_test() {
    let path = PathBuf::from("src/lib.rs");
    let index = index_with_functions_and_shapes(
        path.clone(),
        vec![
            function_fact(&path, "g", "g", 1, 1, FunctionSourceRole::Production),
            function_fact(&path, "t", "t", 1, 1, FunctionSourceRole::TestAttribute),
            function_fact(
                &path,
                "only_test",
                "only_test",
                3,
                4,
                FunctionSourceRole::TestAttribute,
            ),
        ],
        vec![
            predicate_shape(1, "x > 2"),
            predicate_shape(4, "assert!(true)"),
        ],
    );

    let probes = probes_for_repo_file(Path::new("workspace"), &path, &index);
    assert!(
        probes.iter().any(|probe| probe.expression == "x > 2"),
        "production predicate sharing its opening line with a #[test] fn must seed a repo probe: {probes:?}"
    );
    assert!(
        probes
            .iter()
            .all(|probe| probe.expression != "assert!(true)"),
        "a line owned only by a #[test] fn must stay out of the repo inventory: {probes:?}"
    );
}

/// #9119 nested-test control: later lines of a nested test body stay
/// test evidence even when the opening line is shared with production.
#[test]
fn repo_mode_skips_later_lines_of_nested_test_sharing_opening_line() {
    let path = PathBuf::from("src/lib.rs");
    let index = index_with_functions_and_shapes(
        path.clone(),
        vec![
            function_fact(
                &path,
                "outer",
                "outer",
                1,
                3,
                FunctionSourceRole::Production,
            ),
            function_fact(
                &path,
                "helper",
                "helper",
                1,
                3,
                FunctionSourceRole::TestAttribute,
            ),
        ],
        vec![predicate_shape(1, "x > 0"), predicate_shape(2, "n > 1")],
    );

    let probes = probes_for_repo_file(Path::new("workspace"), &path, &index);
    assert!(
        probes.iter().any(|probe| probe.expression == "x > 0"),
        "shared opening line stays production-eligible: {probes:?}"
    );
    assert!(
        probes.iter().all(|probe| probe.expression != "n > 1"),
        "later nested-test body lines stay test evidence: {probes:?}"
    );
}

/// #9119: a production fn that ends on the line where a test starts
/// still owns that boundary line; last-listed start-line ownership
/// must not drop the production probe.
#[test]
fn repo_mode_keeps_production_probe_ending_where_test_starts() {
    let path = PathBuf::from("src/lib.rs");
    let index = index_with_functions_and_shapes(
        path.clone(),
        vec![
            function_fact(&path, "g", "g", 1, 2, FunctionSourceRole::Production),
            function_fact(&path, "t", "t", 2, 4, FunctionSourceRole::TestAttribute),
        ],
        vec![
            predicate_shape(2, "x > 2"),
            predicate_shape(3, "assert!(true)"),
        ],
    );

    let probes = probes_for_repo_file(Path::new("workspace"), &path, &index);
    assert!(
        probes.iter().any(|probe| probe.expression == "x > 2"),
        "production predicate on the line where a test starts must seed a repo probe: {probes:?}"
    );
    assert!(
        probes
            .iter()
            .all(|probe| probe.expression != "assert!(true)"),
        "later test-only lines must stay out of the repo inventory: {probes:?}"
    );
}
