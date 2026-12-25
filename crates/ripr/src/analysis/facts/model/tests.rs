#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;
use std::io::ErrorKind;
use std::mem::size_of;

#[test]
fn rust_index_default_has_empty_fact_sets() {
    let index = RustIndex::default();
    assert!(index.files().is_empty());
    assert!(index.tests().is_empty());
    assert!(index.functions().is_empty());
}

#[test]
fn module_path_target_encodes_literal_and_decodes_pre_4171_unit_entries()
-> Result<(), serde_json::Error> {
    let literal = ModulePathTarget::Literal("other.rs".to_string());
    let encoded = serde_json::to_value(&literal)?;
    assert_eq!(
        encoded,
        serde_json::json!({"kind": "literal", "path": "other.rs"})
    );
    assert_eq!(
        serde_json::from_value::<ModulePathTarget>(encoded)?,
        literal
    );
    // Cache entries written before #4171 hold only unit variants in the
    // internally tagged shape; they must keep decoding.
    for (legacy, expected) in [
        (r#"{"kind":"default"}"#, ModulePathTarget::Default),
        (r#"{"kind":"unknown"}"#, ModulePathTarget::Unknown),
    ] {
        assert_eq!(serde_json::from_str::<ModulePathTarget>(legacy)?, expected);
        assert_eq!(serde_json::to_string(&expected)?, legacy);
    }
    Ok(())
}

#[test]
fn file_facts_default_has_empty_collections() {
    let facts = FileFacts::default();
    assert!(facts.path.as_os_str().is_empty());
    assert!(facts.functions.is_empty());
    assert!(facts.tests.is_empty());
    assert!(facts.file_calls().is_empty());
    assert!(facts.returns.is_empty());
    assert!(facts.literals.is_empty());
    assert!(facts.probe_shapes.is_empty());
    assert!(!facts.used_lexical_fallback);
    // #3533: parser-produced module declarations start empty and the
    // composer-owned provenance starts unresolved-free standalone.
    assert!(facts.module_declarations.is_empty());
    assert!(facts.role_provenance.edges.is_empty());
    assert_eq!(facts.role_provenance.earliest_unresolved_reason, None);
}

#[test]
fn fact_types_clone_and_compare_equal_for_simple_samples() {
    let call = CallFact {
        line: 1,
        name: "test_fn".to_string(),
        text: "test_fn()".to_string().into(),
    };
    let call_cloned = call.clone();
    assert_eq!(call, call_cloned);

    let ret = ReturnFact {
        line: 2,
        text: "return Ok(())".to_string(),
    };
    let ret_cloned = ret.clone();
    assert_eq!(ret, ret_cloned);

    let lit = LiteralFact {
        line: 3,
        value: "42".to_string(),
    };
    let lit_cloned = lit.clone();
    assert_eq!(lit, lit_cloned);
}

#[test]
fn probe_shape_fact_preserves_span_kind_text_and_start_byte() {
    let shape = ProbeShapeFact {
        start_line: 10,
        end_line: 12,
        start_byte: 256,
        end_byte: 261,
        kind: ProbeShapeKind::Predicate,
        text: "x > 0".into(),
        value_consumed: false,
        source_lines: None,
    };
    assert_eq!(shape.start_line, 10);
    assert_eq!(shape.end_line, 12);
    assert_eq!(shape.start_byte, 256);
    assert_eq!(shape.end_byte, 261);
    assert_eq!(shape.kind, ProbeShapeKind::Predicate);
    assert_eq!(shape.text, "x > 0");
}

#[test]
fn probe_shape_kind_serde_keeps_the_historical_wire_strings() -> Result<(), serde_json::Error> {
    // #5415 step 1: the in-memory type changed, the bytes did not. Every
    // variant must round-trip through exactly its historical string, or
    // cache payloads and goldens drift.
    let cases = [
        (ProbeShapeKind::Predicate, "predicate"),
        (ProbeShapeKind::ReturnValue, "return_value"),
        (ProbeShapeKind::ErrorPath, "error_path"),
        (ProbeShapeKind::CallDeletion, "call_deletion"),
        (ProbeShapeKind::FieldConstruction, "field_construction"),
        (ProbeShapeKind::SideEffect, "side_effect"),
        (ProbeShapeKind::MatchArm, "match_arm"),
        (ProbeShapeKind::UnsafeBoundary, "unsafe_boundary"),
    ];
    for (kind, wire) in cases {
        assert_eq!(kind.as_str(), wire);
        let encoded = serde_json::to_value(kind)?;
        assert_eq!(encoded, serde_json::json!(wire));
        let decoded: ProbeShapeKind = serde_json::from_value(encoded)?;
        assert_eq!(decoded, kind);
    }
    Ok(())
}

#[test]
fn source_text_is_string_sized() {
    // #5415 step 2: the sharing wrapper must not bloat the ~0.5M shapes
    // and facts that carry it; Arc + u32 span + tag fits in 24 bytes.
    assert_eq!(size_of::<SourceText>(), size_of::<String>());
}

#[test]
fn source_text_shares_exact_spans_and_owns_the_rest() {
    let source: Arc<str> = Arc::from("fn a() {}\nfn b(x: i32) {}\n");
    // Exact substring at the sliced offset shares the allocation.
    let shared = SourceText::shared_or_owned(&source, 10, "fn b(x: i32) {}");
    assert_eq!(shared.as_str(), "fn b(x: i32) {}");
    assert_eq!(shared.range_in(&source), Some(10..25));
    let equal_but_unmatched: Arc<str> = Arc::from(source.as_ref());
    assert_eq!(shared.range_in(&equal_but_unmatched), None);
    assert_eq!(SourceText::owned("fn b(x: i32) {}").range_in(&source), None);
    assert!(
        shared
            .shared_source()
            .is_some_and(|arc| Arc::ptr_eq(arc, &source))
    );
    // A wrong offset degrades to an owned copy with identical text,
    // never to a corrupt slice.
    let owned = SourceText::shared_or_owned(&source, 11, "fn b(x: i32) {}");
    assert_eq!(owned.as_str(), "fn b(x: i32) {}");
    assert_eq!(owned.shared_source(), None);
    // Text that is not a substring at all stays owned.
    let synthetic = SourceText::shared_or_owned(&source, 0, "fn c() {}");
    assert_eq!(synthetic.as_str(), "fn c() {}");
    assert_eq!(synthetic.shared_source(), None);
    // Past-the-end spans stay owned instead of panicking.
    let past_end = SourceText::shared_or_owned(&source, usize::MAX, "fn b(x: i32) {}");
    assert_eq!(past_end.as_str(), "fn b(x: i32) {}");
    assert_eq!(past_end.shared_source(), None);
}

#[test]
fn source_text_matches_string_observation() {
    let text = SourceText::from("x > 0".to_string());
    let plain = "x > 0".to_string();
    assert_eq!(format!("{text:?}"), format!("{plain:?}"));
    assert_eq!(text.to_string(), plain);
    assert_eq!(text, plain);
    assert_eq!(plain, text);
    assert_eq!(text, "x > 0");
    assert_eq!("x > 0", text);
    assert!(text.contains(">"));
    assert_eq!(text.len(), plain.len());
    assert_eq!(text.cmp(&SourceText::from("y")), std::cmp::Ordering::Less);
    let stub: &str = &text;
    assert_eq!(stub, "x > 0");
}

#[test]
fn file_facts_wire_roundtrip_links_spans_to_one_allocation() -> Result<(), serde_json::Error> {
    let source: Arc<str> = Arc::from("fn a() {}\n#[test] fn b() { assert!(true); }\n");
    let facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        functions: vec![FunctionFact {
            id: SymbolId("src/lib.rs::a".to_string()),
            name: "a".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 1,
            body: SourceText::shared_or_owned(&source, 0, "fn a() {}"),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: FunctionItemFact::default(),
            impl_context: FunctionImplContext::Unknown,
        }],
        tests: Vec::new(),
        returns: Vec::new(),
        literals: Vec::new(),
        probe_shapes: vec![ProbeShapeFact {
            start_line: 2,
            end_line: 2,
            start_byte: 27,
            end_byte: 40,
            kind: ProbeShapeKind::Predicate,
            text: SourceText::shared_or_owned(&source, 27, "assert!(true)"),
            value_consumed: false,
            source_lines: None,
        }],
        used_lexical_fallback: false,
        module_declarations: Vec::new(),
        unresolved_property_macros: Vec::new(),
        verus_guard_facts: Vec::new(),
        role_provenance: SourceRoleProvenance::default(),
        source: Arc::clone(&source),
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    };
    // The wire carries spans, not copied bodies.
    let wire = serde_json::to_value(&facts)?;
    assert_eq!(
        wire["functions"][0]["body"],
        serde_json::json!({"start": 0, "len": 9})
    );
    assert_eq!(
        wire["probe_shapes"][0]["text"],
        serde_json::json!({"start": 27, "len": 13})
    );
    // Decode links every child to the single source allocation.
    let decoded: FileFacts = serde_json::from_value(wire)?;
    assert_eq!(decoded.functions[0].body.as_str(), "fn a() {}");
    assert_eq!(
        decoded.functions[0].body.range_in(&decoded.source),
        Some(0..9)
    );
    assert_eq!(
        decoded.functions[0].body.range_in(&source),
        None,
        "cached spans belong to the newly linked parent allocation"
    );
    assert_eq!(decoded.probe_shapes[0].text.as_str(), "assert!(true)");
    assert_eq!(decoded.probe_shapes[0].end_byte, 40);
    for child in [
        decoded.functions[0].body.shared_source(),
        decoded.probe_shapes[0].text.shared_source(),
    ] {
        assert!(child.is_some_and(|arc| Arc::ptr_eq(arc, &decoded.source)));
    }
    assert_eq!(decoded, facts);
    // An unconsumed shape omits the flag; a consumed one carries it
    // through the wire (#6677).
    assert!(wire_probe_flag_absent(&facts)?);
    let mut consumed = facts.clone();
    consumed.probe_shapes[0].value_consumed = true;
    let decoded: FileFacts = serde_json::from_value(serde_json::to_value(&consumed)?)?;
    assert!(decoded.probe_shapes[0].value_consumed);
    Ok(())
}

#[test]
fn decoded_call_facts_share_one_allocation_per_line_text() -> Result<(), String> {
    let call = |line: usize, name: &str, text: &str| CallFact {
        line,
        name: name.to_string(),
        // A fresh allocation per call, as a cache payload decodes them.
        text: CallText::from(text.to_string()),
    };
    let function = |name: &str, calls: Vec<CallFact>| FunctionFact {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 2,
        body: SourceText::owned(String::new()),
        calls: calls.into(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: FunctionItemFact::default(),
        impl_context: FunctionImplContext::Unknown,
    };
    let line = "    a(); b();";
    let facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        functions: vec![
            function("f", vec![call(2, "a", line), call(2, "b", line)]),
            function("g", vec![call(2, "a", line), call(3, "c", "    c();")]),
        ],
        tests: vec![TestFact {
            name: "t".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 5,
            end_line: 6,
            body: SourceText::owned(String::new()),
            calls: vec![call(6, "a", line)].into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }],
        source: Arc::from(""),
        ..FileFacts::default()
    };
    let wire = serde_json::to_value(&facts).map_err(|e| e.to_string())?;
    let decoded: FileFacts = serde_json::from_value(wire).map_err(|e| e.to_string())?;
    assert_eq!(decoded, facts);
    let f = &decoded.functions[0].calls;
    let g = &decoded.functions[1].calls;
    assert!(f[0].text.shares_allocation(&f[1].text));
    assert!(f[0].text.shares_allocation(&g[0].text));
    // Tests share with functions in the same file.
    assert!(f[0].text.shares_allocation(&decoded.tests[0].calls[0].text));
    assert!(!f[0].text.shares_allocation(&g[1].text));
    assert_eq!(g[1].text, "    c();");
    Ok(())
}

fn wire_probe_flag_absent(facts: &FileFacts) -> Result<bool, serde_json::Error> {
    Ok(serde_json::to_value(facts)?["probe_shapes"][0]
        .get("value_consumed")
        .is_none())
}

/// #5415 step 3: file-level calls are derived from per-function calls,
/// never stored — a stored copy would duplicate every per-function
/// call in memory and in cache JSON. Per-function calls stay.
#[test]
fn file_level_calls_are_not_stored_in_cache_json() -> Result<(), serde_json::Error> {
    let source: Arc<str> = Arc::from("fn a() {\n    helper();\n}\n");
    let call = CallFact {
        line: 2,
        name: "helper".to_string(),
        text: "helper()".to_string().into(),
    };
    let facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        functions: vec![FunctionFact {
            id: SymbolId("src/lib.rs::a".to_string()),
            name: "a".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 3,
            body: SourceText::shared_or_owned(&source, 0, "fn a() {\n    helper();\n}"),
            calls: vec![call].into(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: FunctionItemFact::default(),
            impl_context: FunctionImplContext::Unknown,
        }],
        tests: Vec::new(),
        returns: Vec::new(),
        literals: Vec::new(),
        probe_shapes: Vec::new(),
        used_lexical_fallback: false,
        module_declarations: Vec::new(),
        unresolved_property_macros: Vec::new(),
        verus_guard_facts: Vec::new(),
        role_provenance: SourceRoleProvenance::default(),
        source: Arc::clone(&source),
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    };
    let wire = serde_json::to_value(&facts)?;
    assert!(
        wire.get("calls").is_none(),
        "file-level calls must be derived, not stored"
    );
    assert_eq!(
        wire["functions"][0]["calls"].as_array().map(Vec::len),
        Some(1),
        "per-function calls are the retained authority"
    );
    Ok(())
}

/// #5415 step 3: the derived file-level set is pinned explicitly per
/// producer — an independent oracle, not a re-implementation of the
/// derivation. Each entry below was verified by hand against the
/// fixture source: declaration calls, nested-fn overlap collapsing
/// under the parser (the lexical scanner skips nested fn lines, so it
/// never overlaps), whole-trimmed-line text collapsing same-line
/// repeats, and test fns (also present in `functions`) adding no
/// second copy.
#[test]
fn derived_file_calls_match_pinned_producer_sets() -> Result<(), String> {
    use crate::analysis::syntax::{
        LexicalRustSyntaxAdapter, RaRustSyntaxAdapter, RustSyntaxAdapter,
    };
    const FIXTURE: &str = "\
fn outer() {
    helper(1);
    fn inner() {
        helper(2);
    }
    inner();
}
fn helper(n: u32) {
    helper(n);
}
#[test]
fn checks_helper() {
    helper(3); helper(4);
}
";
    // (line, name, text) in derived order. Both producers agree on this
    // fixture; they differ only in per-function totals below.
    const EXPECTED: [(usize, &str, &str); 9] = [
        (1, "outer", "fn outer() {"),
        (2, "helper", "helper(1);"),
        (3, "inner", "fn inner() {"),
        (4, "helper", "helper(2);"),
        (6, "inner", "inner();"),
        (8, "helper", "fn helper(n: u32) {"),
        (9, "helper", "helper(n);"),
        (12, "checks_helper", "fn checks_helper() {"),
        (13, "helper", "helper(3); helper(4);"),
    ];
    let path = PathBuf::from("src/lib.rs");
    let parser = RaRustSyntaxAdapter.summarize_file(&path, FIXTURE)?;
    let lexical = LexicalRustSyntaxAdapter.summarize_file(&path, FIXTURE)?;
    // The parser records the nested fn separately, so two of its 11
    // per-function calls collapse; the lexical scanner holds 9
    // disjoint per-function calls.
    for (producer, facts, per_function_total) in [("parser", &parser, 11), ("lexical", &lexical, 9)]
    {
        let per_function: usize = facts.functions.iter().map(|f| f.calls.len()).sum();
        assert_eq!(
            per_function, per_function_total,
            "{producer} per-function shape changed; re-verify the pin"
        );
        let derived = facts.file_calls();
        let simplified: Vec<(usize, &str, &str)> = derived
            .iter()
            .map(|call| (call.line, call.name.as_str(), call.text.as_str()))
            .collect();
        assert_eq!(simplified, EXPECTED, "{producer} derived set");
    }
    Ok(())
}

#[test]
fn file_facts_wire_rejects_spans_outside_the_source() {
    let wire = serde_json::json!({
        "path": "src/lib.rs",
        "functions": [{
            "id": "src/lib.rs::a",
            "name": "a",
            "file": "src/lib.rs",
            "start_line": 1,
            "end_line": 1,
            "body": {"start": 4, "len": 99},
            "calls": [],
            "returns": [],
            "literals": [],
            "source_role": "production",
            "attrs": [],
        }],
        "tests": [],
        "calls": [],
        "returns": [],
        "literals": [],
        "probe_shapes": [],
        "used_lexical_fallback": false,
        "module_declarations": [],
        "unresolved_property_macros": [],
        "source": "fn a() {}",
    });
    let decoded: Result<FileFacts, _> = serde_json::from_value(wire);
    assert!(decoded.is_err(), "out-of-range span must reject the entry");
}

#[test]
fn file_facts_wire_rejects_spans_splitting_a_char() {
    // "🦀" is 4 bytes; a span ending inside it is not a valid slice.
    let wire = serde_json::json!({
        "path": "src/lib.rs",
        "functions": [],
        "tests": [],
        "calls": [],
        "returns": [],
        "literals": [],
        "probe_shapes": [{
            "start_line": 1,
            "end_line": 1,
            "start_byte": 0,
            "kind": "predicate",
            "text": {"start": 0, "len": 2},
        }],
        "used_lexical_fallback": false,
        "module_declarations": [],
        "unresolved_property_macros": [],
        "source": "🦀();",
    });
    let decoded: Result<FileFacts, _> = serde_json::from_value(wire);
    assert!(decoded.is_err(), "split char must reject the entry");
}

#[test]
fn file_facts_wire_rejects_legacy_bare_string_bodies() {
    // 1.20 payloads carry bodies as bare strings; the span wire must
    // fail the decode (cache miss + recompute), never misread them.
    let wire = serde_json::json!({
        "path": "src/lib.rs",
        "functions": [{
            "id": "src/lib.rs::a",
            "name": "a",
            "file": "src/lib.rs",
            "start_line": 1,
            "end_line": 1,
            "body": "fn a() {}",
            "calls": [],
            "returns": [],
            "literals": [],
            "source_role": "production",
            "attrs": [],
        }],
        "tests": [],
        "calls": [],
        "returns": [],
        "literals": [],
        "probe_shapes": [],
        "used_lexical_fallback": false,
        "module_declarations": [],
        "unresolved_property_macros": [],
        "source": "fn a() {}",
    });
    let decoded: Result<FileFacts, _> = serde_json::from_value(wire);
    assert!(decoded.is_err(), "legacy string body must not decode");
}

#[test]
fn attached_wire_inlines_children_from_a_foreign_allocation() -> Result<(), serde_json::Error> {
    // A child built against another allocation must never encode a
    // span: the span would resolve against the wrong `source` at
    // decode. It inlines its text instead, and the round trip
    // preserves every byte.
    let home: Arc<str> = Arc::from("fn a() {}\n");
    let away: Arc<str> = Arc::from("fn b() {}\n");
    let mut facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        functions: vec![FunctionFact {
            id: SymbolId("src/lib.rs::a".to_string()),
            name: "a".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 1,
            body: SourceText::shared_or_owned(&home, 0, "fn a() {}"),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: FunctionItemFact::default(),
            impl_context: FunctionImplContext::Unknown,
        }],
        tests: Vec::new(),
        returns: Vec::new(),
        literals: Vec::new(),
        probe_shapes: Vec::new(),
        used_lexical_fallback: false,
        module_declarations: Vec::new(),
        unresolved_property_macros: Vec::new(),
        verus_guard_facts: Vec::new(),
        role_provenance: SourceRoleProvenance::default(),
        source: Arc::clone(&home),
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    };
    // Paired children span.
    let wire = serde_json::to_value(&facts)?;
    assert_eq!(
        wire["functions"][0]["body"],
        serde_json::json!({"start": 0, "len": 9})
    );
    // Reassigned source: the foreign child inlines, and the text
    // survives the round trip instead of resolving to "fn b() {}".
    facts.source = Arc::clone(&away);
    let wire = serde_json::to_value(&facts)?;
    assert_eq!(
        wire["functions"][0]["body"],
        serde_json::json!({"text": "fn a() {}"})
    );
    let decoded: FileFacts = serde_json::from_value(wire)?;
    assert_eq!(decoded.functions[0].body.as_str(), "fn a() {}");
    assert_eq!(decoded.source.as_ref(), "fn b() {}\n");
    Ok(())
}

#[test]
fn the_borrowed_encoding_writes_the_bytes_the_owned_wire_writes() -> Result<(), serde_json::Error> {
    let sources = [
        ("src/mask.rs", include_str!("../../extract/mask.rs")),
        ("src/literals.rs", include_str!("../../extract/literals.rs")),
        (
            "tests/probe.rs",
            "#[test]\nfn t() { assert_eq!(f(\"é\"), 1); }\n",
        ),
    ];
    let mut with_probe_shapes = 0;
    let mut with_foreign_shared = 0;
    for (path, text) in sources {
        let mut facts =
            crate::analysis::rust_index::summarize_file(PathBuf::from(path), text.to_string());
        assert!(!facts.functions.is_empty(), "{path} parsed no functions");
        // Reach the branches the parser may leave unset: an owned
        // (foreign allocation) body encodes inline, and the two
        // probe-shape fields are skipped on the wire only when false or
        // absent.
        facts.functions[0].body = SourceText::owned("fn foreign() {}");
        // A `Shared` body over a different allocation must inline too:
        // the `Arc::ptr_eq` guard is what keeps a span from resolving
        // against the wrong `source` at decode.
        let away: Arc<str> = Arc::from("fn away() {}");
        let has_second = facts.functions.len() > 1;
        if let Some(fact) = facts.functions.get_mut(1) {
            fact.body = SourceText::shared_or_owned(&away, 0, "fn away() {}");
        }
        if let Some(shape) = facts.probe_shapes.first_mut() {
            shape.value_consumed = true;
            shape.source_lines = Some((1, 2));
        }
        let borrowed = serde_json::to_string(&facts)?;
        assert!(borrowed.contains("\"fn foreign() {}\""), "{path}");
        if has_second {
            with_foreign_shared += 1;
            assert!(borrowed.contains("\"fn away() {}\""), "{path}");
        }
        let owned = serde_json::to_string(&FileFactsWire::from(&facts))?;
        assert_eq!(borrowed, owned, "{path}");
        // Compare the twin itself, not only the `FileFacts` entry point
        // that routes through it.
        assert_eq!(
            serde_json::to_string(&FileFactsWireRef::from(&facts))?,
            owned,
            "{path}"
        );
        if !facts.probe_shapes.is_empty() {
            with_probe_shapes += 1;
            assert!(borrowed.contains("\"value_consumed\":true"), "{path}");
            assert!(borrowed.contains("\"source_lines\":[1,2]"), "{path}");
        }
    }
    assert!(with_foreign_shared > 0, "no source had a second function");
    assert!(
        with_probe_shapes > 0,
        "no source reached the probe-shape branches"
    );
    Ok(())
}

#[test]
fn file_facts_wire_ref_roundtrips_verus_guard_facts() -> Result<(), serde_json::Error> {
    let source = "verus! {\nfn inc(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\n}\n";
    let mut facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        source.to_string(),
    );
    facts.verus_guard_facts = crate::analysis::verus::verus_guard_facts(source);
    assert_eq!(facts.verus_guard_facts.len(), 1);
    let wire = serde_json::to_string(&FileFactsWireRef::from(&facts))?;
    assert!(
        wire.contains("\"verus_guard_facts\""),
        "borrowed wire must serialize guard facts"
    );
    let decoded: FileFacts = serde_json::from_str(&wire)?;
    assert_eq!(decoded.verus_guard_facts, facts.verus_guard_facts);
    Ok(())
}

#[test]
fn detached_fact_decode_accepts_inline_and_rejects_spans() -> Result<(), serde_json::Error> {
    let inline = serde_json::json!({
        "name": "b",
        "file": "src/lib.rs",
        "start_line": 2,
        "end_line": 2,
        "body": {"text": "fn b() {}"},
        "calls": [],
        "assertions": [],
        "literals": [],
        "attrs": [],
    });
    let decoded: TestFact = serde_json::from_value(inline)?;
    assert_eq!(decoded.body.as_str(), "fn b() {}");
    let span = serde_json::json!({
        "name": "b",
        "file": "src/lib.rs",
        "start_line": 2,
        "end_line": 2,
        "body": {"start": 11, "len": 9},
        "calls": [],
        "assertions": [],
        "literals": [],
        "attrs": [],
    });
    let detached: Result<TestFact, _> = serde_json::from_value(span);
    assert!(detached.is_err(), "detached span must not resolve");
    Ok(())
}

#[test]
fn probe_shape_kind_rejects_unknown_wire_strings_at_decode() {
    // Unknown kinds used to decode into a String and map to None in
    // family_for_probe_shape. Now they fail at the decode boundary and
    // the cache entry takes the corrupt-entry quarantine path. Cases
    // carried over from the retired is_known_probe_shape exactness test.
    for unknown in [
        "",
        "opaque_shape",
        "not_return_value",
        "return_value_extra",
        "predicate ",
        "side-effect",
        "MATCH_ARM",
    ] {
        let decoded: Result<ProbeShapeKind, _> =
            serde_json::from_value(serde_json::Value::String(unknown.to_string()));
        assert!(decoded.is_err(), "expected `{unknown}` to stay unknown");
    }
}

#[test]
fn probe_shape_fact_retains_no_per_shape_kind_allocation() {
    // #5415 step 1 pin: kind is one discriminant byte, not a String
    // plus heap. #5604 adds one optional line range (24 bytes on
    // 64-bit) to preserve match coverage without moving token identity.
    // Retain the old layout budget plus precisely that metadata allowance.
    assert_eq!(size_of::<ProbeShapeKind>(), 1);
    assert!(
        size_of::<ProbeShapeFact>()
            < size_of::<usize>() * 3
                + size_of::<String>() * 2
                + size_of::<Option<(usize, usize)>>()
    );
}

#[test]
fn permission_denied_manifest_is_not_treated_as_absent() {
    let root = Path::new("workspace");
    let relative = Path::new("pkg/src/lib.rs");
    let identity = resolve_package_identity_with_reader(root, relative, |manifest| {
        if manifest.ends_with(Path::new("pkg/Cargo.toml")) {
            Err(std::io::Error::from(ErrorKind::PermissionDenied))
        } else {
            Err(std::io::Error::from(ErrorKind::NotFound))
        }
    });

    assert!(matches!(
        identity,
        PackageIdentity::UnreadableManifest { manifest }
            if manifest.ends_with(Path::new("pkg/Cargo.toml"))
    ));
}

#[test]
fn unreadable_manifest_invalidates_authority_entries() -> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!(
        "ripr-authority-unreadable-manifest-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let _cleanup = FixtureCleanup(root.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    // Reading a directory as Cargo.toml is a deterministic non-NotFound
    // manifest error on every supported platform.
    std::fs::create_dir(root.join("pkg/Cargo.toml"))?;

    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (
            PathBuf::from("pkg/tests/lib.rs"),
            "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
        ),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let source = Path::new("pkg/src/lib.rs");
    let test = Path::new("pkg/tests/lib.rs");
    let source_authority = authority.files.get(source).ok_or("missing source")?;
    let test_authority = authority.files.get(test).ok_or("missing test")?;

    assert!(!source_authority.valid);
    assert!(!test_authority.valid);
    assert_ne!(
        source_authority.package_identity,
        test_authority.package_identity
    );
    assert!(!authority.validates_target(source, test, "pub fn source() -> i32 { 1 }\n"));
    Ok(())
}
#[test]
fn manifest_added_after_index_invalidates_target() -> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!(
        "ripr-authority-manifest-race-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let _cleanup = FixtureCleanup(root.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;

    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (
            PathBuf::from("pkg/tests/lib.rs"),
            "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
        ),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    std::fs::write(
        root.join("pkg/tests/Cargo.toml"),
        "[package]\nname = \"nested-tests\"\n",
    )?;

    assert!(!authority.validates_target(
        Path::new("pkg/tests/lib.rs"),
        Path::new("pkg/src/lib.rs"),
        "#[test]\nfn source_test() { assert_eq!(1, 1); }\n"
    ));
    Ok(())
}

#[test]
fn pass_terminal_generation_rejects_mid_pass_manifest_insert()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!(
        "ripr-authority-pass-terminal-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let _cleanup = FixtureCleanup(root.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (
            PathBuf::from("pkg/tests/lib.rs"),
            "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
        ),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let pass = EvidencePassFilesystemCurrentness::new();
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    let digest = source_digest(sources[1].1.as_bytes());
    assert!(authority.validates_target_digest_with_pass(test, source, &digest, Some(&pass)));
    std::fs::write(
        root.join("pkg/tests/Cargo.toml"),
        "[package]\nname = \"nested-tests\"\n",
    )?;
    assert!(!pass.terminal_generation_matches(&authority));
    Ok(())
}

/// A workspace whose package sits under a manifest-less directory, admitted
/// into a pass once, so a test can change the tree and ask the publication
/// recapture what it saw.
#[cfg(unix)]
struct AdmittedPass {
    base: PathBuf,
    root: PathBuf,
    authority: WorkspaceRootAuthority,
    pass: EvidencePassFilesystemCurrentness,
}

#[cfg(unix)]
impl Drop for AdmittedPass {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[cfg(unix)]
impl AdmittedPass {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "ripr-authority-pass-{label}-{}-{stamp}",
            std::process::id()
        ));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("crates/pkg/src"))?;
        std::fs::create_dir_all(root.join("crates/pkg/tests"))?;
        std::fs::create_dir_all(root.join("target"))?;
        std::fs::write(
            root.join("crates/pkg/Cargo.toml"),
            "[package]\nname = \"pkg\"\n",
        )?;
        let sources = [
            (
                PathBuf::from("crates/pkg/src/lib.rs"),
                "pub fn source() -> i32 { 1 }\n",
            ),
            (
                PathBuf::from("crates/pkg/tests/lib.rs"),
                "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
            ),
        ];
        for (path, source) in &sources {
            std::fs::write(root.join(path), source)?;
        }
        let root = root.canonicalize()?;
        let authority = WorkspaceRootAuthority::from_sources(
            &root,
            sources.iter().map(|(path, source)| (path, *source)),
        );
        let pass = EvidencePassFilesystemCurrentness::new();
        assert!(authority.validates_target_digest_with_pass(
            &sources[1].0,
            &sources[0].0,
            &source_digest(sources[1].1.as_bytes()),
            Some(&pass),
        ));
        assert!(pass.terminal_generation_matches(&authority));
        // ctime has nanosecond resolution but may advance per tick; wait one.
        std::thread::sleep(std::time::Duration::from_millis(20));
        Ok(Self {
            base,
            root,
            authority,
            pass,
        })
    }

    fn still_current(&self) -> bool {
        self.pass.terminal_generation_matches(&self.authority)
    }
}

/// Overwrite `path` with other bytes of the same length and put its mtime back.
#[cfg(unix)]
fn rewrite_keeping_size_and_mtime(path: &Path, from: &str, to: &str) -> std::io::Result<()> {
    let modified = std::fs::metadata(path)?.modified()?;
    let text = std::fs::read_to_string(path)?.replace(from, to);
    std::fs::write(path, text)?;
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(modified)
}

/// An entry created or removed beside anything the pass read (a scratch file in
/// the root, deleting `target/`) moves that directory's ctime and changes
/// nothing the pass read.
#[cfg(unix)]
#[test]
fn pass_terminal_generation_ignores_sibling_churn_inside_the_root()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = AdmittedPass::new("sibling-churn")?;
    let root = &fixture.root;

    std::fs::remove_dir(root.join("target"))?;
    assert!(
        fixture.still_current(),
        "removed an unrelated root directory"
    );
    for directory in [
        "",
        "crates",
        "crates/pkg",
        "crates/pkg/src",
        "crates/pkg/tests",
    ] {
        let scratch = root.join(directory).join("notes.tmp");
        std::fs::write(&scratch, "x")?;
        assert!(fixture.still_current(), "created a file in {directory:?}");
        std::fs::remove_file(&scratch)?;
        std::fs::create_dir(&scratch)?;
        assert!(
            fixture.still_current(),
            "created a directory in {directory:?}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn pass_terminal_generation_rejects_a_rewrite_in_place() -> Result<(), Box<dyn std::error::Error>> {
    for (label, path, from, to) in [
        ("source", "crates/pkg/src/lib.rs", "{ 1 }", "{ 2 }"),
        ("manifest", "crates/pkg/Cargo.toml", "\"pkg\"", "\"gkp\""),
    ] {
        let fixture = AdmittedPass::new(&format!("rewrite-{label}"))?;
        rewrite_keeping_size_and_mtime(&fixture.root.join(path), from, to)?;
        assert!(!fixture.still_current(), "{label}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn pass_terminal_generation_rejects_a_rename_over() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = AdmittedPass::new("rename-over")?;
    let source = fixture.root.join("crates/pkg/src/lib.rs");
    let replacement = fixture.root.join("crates/pkg/src/lib.rs.new");
    std::fs::copy(&source, &replacement)?;
    std::fs::File::options()
        .write(true)
        .open(&replacement)?
        .set_modified(std::fs::metadata(&source)?.modified()?)?;

    std::fs::rename(&replacement, &source)?;

    assert!(!fixture.still_current());
    Ok(())
}

/// The change lands after indexing but before the pass first looks, so both
/// captures see the new file and compare equal.
#[cfg(unix)]
#[test]
fn pass_terminal_generation_rejects_a_change_made_before_the_first_admission()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = AdmittedPass::new("changed-before-admission")?;
    let test = Path::new("crates/pkg/tests/lib.rs");
    let source = Path::new("crates/pkg/src/lib.rs");
    let indexed = std::fs::read_to_string(fixture.root.join(test))?;
    std::fs::write(fixture.root.join(test), format!("{indexed}// edited\n"))?;
    let pass = EvidencePassFilesystemCurrentness::new();

    assert!(!fixture.authority.validates_target_digest_with_pass(
        test,
        source,
        &source_digest(indexed.as_bytes()),
        Some(&pass),
    ));

    assert!(!pass.terminal_generation_matches(&fixture.authority));
    Ok(())
}

/// Every file and manifest keeps its own inode and ctime here; only the
/// directory holding them is another one.
#[cfg(unix)]
#[test]
fn pass_terminal_generation_rejects_a_swapped_parent_directory()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = AdmittedPass::new("swapped-parent")?;
    let crates = fixture.root.join("crates");
    let away = fixture.base.join("away");

    std::fs::rename(&crates, &away)?;
    std::fs::create_dir(&crates)?;
    std::fs::rename(away.join("pkg"), crates.join("pkg"))?;

    assert!(!fixture.still_current());
    Ok(())
}

#[cfg(unix)]
#[test]
fn pass_terminal_generation_rejects_a_parent_replaced_by_a_symlink()
-> Result<(), Box<dyn std::error::Error>> {
    for (label, inside_root) in [("outside", false), ("inside", true)] {
        let fixture = AdmittedPass::new(&format!("symlinked-parent-{label}"))?;
        let source_directory = fixture.root.join("crates/pkg/src");
        let away = if inside_root {
            fixture.root.join("moved-src")
        } else {
            fixture.base.join("moved-src")
        };

        std::fs::rename(&source_directory, &away)?;
        std::os::unix::fs::symlink(&away, &source_directory)?;

        assert!(!fixture.still_current(), "{label}");
    }
    Ok(())
}

#[test]
fn source_change_invalidates_cached_currentness() -> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let root = std::env::temp_dir().join(format!(
        "ripr-authority-cache-invalidation-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let _cleanup = FixtureCleanup(root.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (
            PathBuf::from("pkg/tests/lib.rs"),
            "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
        ),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, sources[1].1));
    std::fs::write(root.join("pkg/tests/lib.rs"), "changed\n")?;
    assert!(!authority.validates_target(test, source, sources[1].1));
    Ok(())
}

/// A file symlink for the swap fixtures below.
#[cfg(any(unix, windows))]
fn link_file(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_file(target, link);
    result
}

/// `link_file` for a fixture's first link: `Ok(false)` when this host may
/// not create symlinks. Unprivileged Windows hosts report
/// ERROR_PRIVILEGE_NOT_HELD (os error 1314) rather than PermissionDenied.
#[cfg(any(unix, windows))]
fn try_link_file(target: &Path, link: &Path) -> std::io::Result<bool> {
    match link_file(target, link) {
        Ok(()) => Ok(true),
        Err(error)
            if cfg!(windows)
                && (error.kind() == std::io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(1314)) =>
        {
            eprintln!("skipping symlink swap fixture: symlinks not permitted ({error})");
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// #6755: rewrite the test file in place with different bytes of the same
/// length and restore its mtime. On Unix the entry's ctime moves (a user
/// cannot set it), so the cached "current" answer is dropped. Windows has
/// no stable change time in std; there this rewrite is a documented limit.
#[cfg(unix)]
#[test]
fn in_place_rewrite_with_same_size_and_mtime_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-authority-in-place-rewrite-{}-{stamp}",
        std::process::id()
    ));
    let _cleanup = FixtureCleanup(root.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let test_source = "#[test]\nfn source_test() { assert_eq!(1, 1); }\n";
    let rewritten = "#[test]\nfn source_test() { assert_eq!(2, 2); }\n";
    assert_eq!(test_source.len(), rewritten.len());
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (PathBuf::from("pkg/tests/lib.rs"), test_source),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, test_source));

    use std::os::unix::fs::MetadataExt;
    let file = root.join(test);
    let before = std::fs::metadata(&file)?;
    let modified = before.modified()?;
    let ctime = |metadata: &std::fs::Metadata| (metadata.ctime(), metadata.ctime_nsec());
    // Kernels before Linux 6.13 advance ctime once per jiffy (1-10 ms) and
    // HFS+ once per second, so a rewrite in the same tick keeps it; repeat
    // until the tick has moved, for up to three seconds.
    let mut after = before.clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        std::fs::write(&file, rewritten)?;
        std::fs::File::options()
            .write(true)
            .open(&file)?
            .set_modified(modified)?;
        after = std::fs::metadata(&file)?;
        if ctime(&after) != ctime(&before) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_ne!(ctime(&after), ctime(&before), "fixture must move ctime");
    assert_eq!(after.modified()?, modified, "fixture must keep the mtime");
    assert_eq!(after.len(), test_source.len() as u64);

    assert!(!authority.validates_target(test, source, test_source));
    Ok(())
}

/// #5478: swap the test file for a symlink to identical bytes outside the
/// root, with the same size and mtime, after the cache saw it current.
/// Under load the original write and the copy land in one mtime tick; the
/// test pins that case by copying the mtime instead of racing for it.
#[cfg(any(unix, windows))]
#[test]
fn symlink_swap_with_same_size_and_mtime_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(Vec<PathBuf>);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-symlink-swap-{}-{stamp}",
        std::process::id()
    ));
    let root = base.join("root");
    let outside = base.join("outside");
    let _cleanup = FixtureCleanup(vec![base.clone()]);
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::create_dir_all(&outside)?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (
            PathBuf::from("pkg/tests/lib.rs"),
            "#[test]\nfn source_test() { assert_eq!(1, 1); }\n",
        ),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, sources[1].1));

    let original = root.join(test);
    let modified = std::fs::metadata(&original)?.modified()?;
    let escaped = outside.join("lib.rs");
    std::fs::write(&escaped, sources[1].1)?;
    std::fs::File::options()
        .write(true)
        .open(&escaped)?
        .set_modified(modified)?;
    std::fs::remove_file(&original)?;
    if !try_link_file(&escaped, &original)? {
        return Ok(());
    }
    let followed = std::fs::metadata(&original)?;
    assert_eq!(
        followed.modified()?,
        modified,
        "fixture must keep the mtime"
    );
    assert_eq!(followed.len(), sources[1].1.len() as u64);

    assert!(!authority.validates_target(test, source, sources[1].1));
    Ok(())
}

/// #5478 review: a test file that is already a symlink inside the root,
/// retargeted to an outside copy with the same size and mtime. Its
/// `link` flag never changes, so the link target and identity must.
#[cfg(any(unix, windows))]
#[test]
fn symlink_retarget_with_same_size_and_mtime_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-symlink-retarget-{}-{stamp}",
        std::process::id()
    ));
    let root = base.join("root");
    let outside = base.join("outside");
    let _cleanup = FixtureCleanup(base.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::create_dir_all(&outside)?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let test_source = "#[test]\nfn source_test() { assert_eq!(1, 1); }\n";
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (PathBuf::from("pkg/tests/lib.rs"), test_source),
    ];
    std::fs::write(root.join(&sources[0].0), sources[0].1)?;
    let inside = root.join("pkg/tests/real.rs");
    std::fs::write(&inside, test_source)?;
    let link = root.join(&sources[1].0);
    if !try_link_file(Path::new("real.rs"), &link)? {
        return Ok(());
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, test_source));

    let modified = std::fs::metadata(&inside)?.modified()?;
    let escaped = outside.join("lib.rs");
    std::fs::write(&escaped, test_source)?;
    std::fs::File::options()
        .write(true)
        .open(&escaped)?
        .set_modified(modified)?;
    std::fs::remove_file(&link)?;
    link_file(&escaped, &link)?;
    let followed = std::fs::metadata(&link)?;
    assert_eq!(
        followed.modified()?,
        modified,
        "fixture must keep the mtime"
    );
    assert_eq!(followed.len(), test_source.len() as u64);

    assert!(!authority.validates_target(test, source, test_source));
    Ok(())
}

/// #5478 review: the test file links to an intermediate link that points
/// at an in-root file. Moving that file outside (same inode, size, mtime)
/// and retargeting the intermediate link changes neither the test file's
/// entry nor the followed file, only where the chain resolves.
#[cfg(any(unix, windows))]
#[test]
fn chained_symlink_retarget_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-symlink-chain-{}-{stamp}",
        std::process::id()
    ));
    let root = base.join("root");
    let outside = base.join("outside");
    let _cleanup = FixtureCleanup(base.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::create_dir_all(&outside)?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let test_source = "#[test]\nfn source_test() { assert_eq!(1, 1); }\n";
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (PathBuf::from("pkg/tests/lib.rs"), test_source),
    ];
    std::fs::write(root.join(&sources[0].0), sources[0].1)?;
    let real = root.join("pkg/src/real.rs");
    std::fs::write(&real, test_source)?;
    let intermediate = root.join("pkg/src/intermediate.rs");
    if !try_link_file(&real, &intermediate)? {
        return Ok(());
    }
    link_file(&intermediate, &root.join(&sources[1].0))?;
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, test_source));

    let moved = outside.join("real.rs");
    std::fs::rename(&real, &moved)?;
    std::fs::remove_file(&intermediate)?;
    link_file(&moved, &intermediate)?;
    // Compare canonical forms: Windows canonicalizes to a `\\?\` path.
    assert!(
        std::fs::canonicalize(root.join(test))?.starts_with(std::fs::canonicalize(&outside)?),
        "fixture must resolve outside the root"
    );

    assert!(!authority.validates_target(test, source, test_source));
    Ok(())
}

/// #5363: the fingerprint skips `canonicalize` when no entry from the file
/// up through every ancestor of the root is a symlink. Swapping a
/// directory above the root for a symlink to its moved original changes
/// no entry inside the root (same inodes, same ctimes), only where every
/// path resolves, so the skip must also observe the root's ancestors.
#[cfg(unix)]
#[test]
fn root_ancestor_swapped_for_symlink_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-root-ancestor-{}-{stamp}",
        std::process::id()
    ));
    let _cleanup = FixtureCleanup(base.clone());
    let outer = base.join("outer");
    let root = outer.join("root");
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let test_source = "#[test]\nfn source_test() { assert_eq!(1, 1); }\n";
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (PathBuf::from("pkg/tests/lib.rs"), test_source),
    ];
    for (path, source) in &sources {
        std::fs::write(root.join(path), source)?;
    }
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, test_source));

    let moved = base.join("moved");
    std::fs::rename(&outer, &moved)?;
    std::os::unix::fs::symlink(&moved, &outer)?;
    assert!(
        !std::fs::canonicalize(root.join(test))?.starts_with(&authority.root),
        "fixture must resolve outside the indexed root"
    );

    assert!(!authority.validates_target(test, source, test_source));
    Ok(())
}

/// #5361 review: on a case-insensitive filesystem a case-only rename above
/// the root changes where every path canonicalizes but no entry inside the
/// root. Renaming a root ancestor away and back stands in for it here: the
/// path resolves the same, so only the ancestor's own entry (its ctime)
/// can tell the fingerprint something moved.
#[cfg(unix)]
#[test]
fn root_ancestor_rename_changes_the_fingerprint() -> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-root-ancestor-rename-{}-{stamp}",
        std::process::id()
    ));
    let _cleanup = FixtureCleanup(base.clone());
    let outer = base.join("outer");
    let root = outer.join("root");
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    std::fs::write(
        root.join("pkg/src/lib.rs"),
        "pub fn source() -> i32 { 1 }\n",
    )?;
    let root = root.canonicalize()?;
    let relative = Path::new("pkg/src/lib.rs");
    let before = filesystem_fingerprint(&root, relative, &mut ObservedEntries::default(), true);
    assert!(
        before.contains("=>itself;"),
        "fixture must take the no-symlink path"
    );

    // ctime has nanosecond resolution but may advance per tick; wait one.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let away = base.join("away");
    std::fs::rename(&outer, &away)?;
    std::fs::rename(&away, &outer)?;
    let after = filesystem_fingerprint(&root, relative, &mut ObservedEntries::default(), true);

    assert_ne!(before, after);
    Ok(())
}

/// #4292: the pass-scoped capture must not read ctime of entries above the
/// workspace root. A sibling created and removed beside an ancestor (parallel
/// fixture workspaces) left the terminal recapture unequal and withdrew repair
/// targets from unchanged workspaces. A change inside the root still differs.
#[cfg(unix)]
#[test]
fn pass_scoped_fingerprint_ignores_sibling_churn_above_the_root()
-> Result<(), Box<dyn std::error::Error>> {
    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-pass-sibling-churn-{}-{stamp}",
        std::process::id()
    ));
    let _cleanup = FixtureCleanup(base.clone());
    let root = base.join("outer").join("root");
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    std::fs::write(
        root.join("pkg/src/lib.rs"),
        "pub fn source() -> i32 { 1 }\n",
    )?;
    let root = root.canonicalize()?;
    let relative = Path::new("pkg/src/lib.rs");
    let capture = |root: &Path| {
        filesystem_fingerprint(root, relative, &mut ObservedEntries::default(), false)
    };
    let before = capture(&root);
    assert!(
        !before.contains("=>itself;"),
        "the pass capture records the resolved path, not ancestor entry ctimes"
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    let outer = base.join("outer");
    std::fs::create_dir(outer.join("sibling"))?;
    std::fs::create_dir(base.join("sibling"))?;
    std::fs::remove_dir(outer.join("sibling"))?;
    std::fs::remove_dir(base.join("sibling"))?;
    assert_eq!(before, capture(&root), "sibling churn above the root");

    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        root.join("pkg/src/lib.rs"),
        "pub fn source() -> i32 { 2 }\n",
    )?;
    assert_ne!(before, capture(&root), "a source edit inside the root");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_lookalike_resolution_invalidates_cached_currentness()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::ffi::OsStrExt;

    struct FixtureCleanup(PathBuf);
    impl Drop for FixtureCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "ripr-authority-non-utf8-{}-{stamp}",
        std::process::id()
    ));
    // Two names that `display()` renders identically ("r\u{FFFD}").
    let root = base.join(std::ffi::OsStr::from_bytes(b"r\xff"));
    let outside = base.join(std::ffi::OsStr::from_bytes(b"r\xfe"));
    let _cleanup = FixtureCleanup(base.clone());
    std::fs::create_dir_all(root.join("pkg/src"))?;
    std::fs::create_dir_all(root.join("pkg/tests"))?;
    std::fs::create_dir_all(outside.join("pkg/src"))?;
    std::fs::write(root.join("pkg/Cargo.toml"), "[package]\nname = \"pkg\"\n")?;
    let test_source = "#[test]\nfn source_test() { assert_eq!(1, 1); }\n";
    let sources = [
        (
            PathBuf::from("pkg/src/lib.rs"),
            "pub fn source() -> i32 { 1 }\n",
        ),
        (PathBuf::from("pkg/tests/lib.rs"), test_source),
    ];
    std::fs::write(root.join(&sources[0].0), sources[0].1)?;
    let real = root.join("pkg/src/real.rs");
    std::fs::write(&real, test_source)?;
    let intermediate = root.join("pkg/src/intermediate.rs");
    std::os::unix::fs::symlink(&real, &intermediate)?;
    std::os::unix::fs::symlink(&intermediate, root.join(&sources[1].0))?;
    let files = sources
        .iter()
        .map(|(path, source)| {
            (
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: (*source).into(),
                    ..FileFacts::default()
                },
            )
        })
        .collect();
    let authority = WorkspaceRootAuthority::from_index(&root, &files);
    let test = Path::new("pkg/tests/lib.rs");
    let source = Path::new("pkg/src/lib.rs");
    assert!(authority.validates_target(test, source, test_source));

    // Same inode, size and mtime; the resolved path differs only in a
    // byte that `display()` hides.
    let moved = outside.join("pkg/src/real.rs");
    std::fs::rename(&real, &moved)?;
    std::fs::remove_file(&intermediate)?;
    std::os::unix::fs::symlink(&moved, &intermediate)?;
    let resolved = std::fs::canonicalize(root.join(test))?;
    assert!(
        resolved.starts_with(&outside),
        "fixture must resolve outside the root"
    );
    assert_eq!(
        resolved.display().to_string(),
        std::fs::canonicalize(&root)?
            .join("pkg/src/real.rs")
            .display()
            .to_string(),
        "fixture must render like the in-root path"
    );

    assert!(!authority.validates_target(test, source, test_source));
    Ok(())
}
