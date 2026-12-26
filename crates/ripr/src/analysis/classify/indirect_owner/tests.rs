#![cfg(not(ripr_lib_test_skip = "analysis::classify::indirect_owner"))]
thread_local! {
    pub(super) static JUDGED_BODY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn admission_fixture(is_async: bool) -> Result<(RustIndex, Finding), String> {
    use crate::analysis::rust_index::summarize_file;
    let owner = if is_async {
        "async fn inc(x: u32) -> u32 { x + 1 }"
    } else {
        "fn inc(x: u32) -> u32 { x + 1 }"
    };
    let call = if is_async {
        "block_on(inc(1))"
    } else {
        "inc(1)"
    };
    let mut source = format!(
        "{owner}\n#[test] fn direct() {{ assert_eq!({call}, 2); }}\n#[test] fn via_value() {{ assert_eq!([1].map(inc), [2]); }}\n"
    );
    for n in 0..200 {
        source.push_str(&format!(
            "#[test] fn unrelated_{n}() {{ assert_eq!(2, 2); }}\n"
        ));
    }
    let mut index = RustIndex::default();
    index.package_names.insert("demo".to_string());
    for (path, text) in [
        ("src/lib.rs", source.as_str()),
        (
            "src/other.rs",
            "#[test] fn other_unit() { assert_eq!([1].map(inc), [2]); }",
        ),
        (
            "tests/foreign.rs",
            "#[test] fn foreign_value() { assert_eq!([1].map(other::inc), [2]); }",
        ),
    ] {
        let path = std::path::PathBuf::from(path);
        let facts = summarize_file(path.clone(), text.to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(path, facts);
    }
    let owner = index
        .functions()
        .iter()
        .find(|f| f.name == "inc")
        .ok_or_else(|| "fixture owner missing".to_string())?;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("body-admission".to_string()),
        location: SourceLocation::new(owner.file.clone(), owner.start_line, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::CallDeletion,
        delta: DeltaKind::Effect,
        before: None,
        after: None,
        expression: "x + 1".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let mut finding = crate::analysis::classifier::classification_incomplete_finding(&probe);
    finding.class = ExposureClass::WeaklyExposed;
    finding.static_limit_kind = None;
    finding.related_tests.push(admission_related(
        &index,
        "direct",
        RelationReason::DirectOwnerCall,
    )?);
    Ok((index, finding))
}

fn admission_related(
    index: &RustIndex,
    name: &str,
    reason: RelationReason,
) -> Result<RelatedTest, String> {
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == name)
        .ok_or_else(|| format!("fixture test missing: {name}"))?;
    Ok(RelatedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        line: test.start_line,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::Weak,
        relation_reason: Some(reason),
        relation_confidence: None,
        miss: None,
        role: RelatedTestRole::Contributing,
        miss_support: None,
    })
}

fn admitted_reads(
    index: &RustIndex,
    finding: &Finding,
) -> Result<(Vec<(String, Form)>, usize), String> {
    let owner = index
        .functions()
        .iter()
        .find(|f| f.name == "inc")
        .ok_or_else(|| "fixture owner missing".to_string())?;
    JUDGED_BODY_READS.with(|reads| reads.set(0));
    let judged = judged_for_owner(finding, owner, index, true);
    let reads = JUDGED_BODY_READS.with(std::cell::Cell::get);
    Ok((judged, reads))
}

#[test]
fn indirect_owner_body_admission_skips_unrelated_work_and_preserves_values() -> Result<(), String> {
    let (index, mut finding) = admission_fixture(false)?;
    assert_eq!(index.tests().len(), 204);
    let (judged, reads) = admitted_reads(&index, &finding)?;
    assert!(
        judged.is_empty(),
        "an unrelated value test cannot hide a direct-call gap"
    );
    assert_eq!(reads, 1, "only the related direct test needs a body read");
    finding.related_tests.push(admission_related(
        &index,
        "via_value",
        RelationReason::SameTestFile,
    )?);
    let (judged, reads) = admitted_reads(&index, &finding)?;
    assert_eq!(reads, 2);
    assert_eq!(judged.len(), 1);
    assert!(judged[0].0.contains("via_value"));
    assert!(judged[0].1 == Form::FunctionValue);
    finding.related_tests.clear();
    let (judged, reads) = admitted_reads(&index, &finding)?;
    assert_eq!(
        reads, 3,
        "proximity searches still inspect the foreign integration candidate"
    );
    assert_eq!(judged.len(), 1);
    assert!(judged[0].0.contains("via_value"));
    assert!(judged[0].1 == Form::FunctionValue);
    Ok(())
}

#[test]
fn indirect_owner_body_admission_preserves_related_async_executor() -> Result<(), String> {
    let (index, finding) = admission_fixture(true)?;
    let (judged, reads) = admitted_reads(&index, &finding)?;
    assert_eq!(reads, 1);
    assert_eq!(judged.len(), 1);
    assert!(judged[0].1 == Form::ExecutorWrapped);
    Ok(())
}
#[test]
fn item_syntax_is_shared_per_run_while_each_caller_resolves_imports() {
    let source = "fn t() {\n    use other::inc;\n    let y = inc(1);\n    {\n        fn inc() {}\n        inc();\n    }\n}\n";
    let import_at = source.find("inc(1)").unwrap_or(0);
    let fn_scope_at = source.find("inc();").unwrap_or(0);
    // Fixture construction: both mentions exist and are distinct.
    assert!(import_at > 0 && fn_scope_at > import_at, "{source}");

    let scope = crate::analysis::syntax::run_memo::enter();
    let first = ItemSyntax::memoized(source, "inc");
    let second = ItemSyntax::memoized(source, "inc");
    assert!(
        std::rc::Rc::ptr_eq(&first, &second),
        "one walk per (source, name)"
    );
    assert!(!std::rc::Rc::ptr_eq(
        &first,
        &ItemSyntax::memoized(source, "dec")
    ));
    assert!(!first.unreadable);

    // The same memoized walk answers differently per resolver: the import
    // shadows only where the caller reads `other::inc` as another item.
    let other = ItemBindings::read(source, "inc", |_| true);
    let owner = ItemBindings::read(source, "inc", |_| false);
    assert!(other.shadows_at(import_at));
    assert!(!owner.shadows_at(import_at));
    // A same-name, attribute-free fn shadows in its own block either way.
    assert!(other.shadows_at(fn_scope_at));
    assert!(owner.shadows_at(fn_scope_at));
    // Declarations are tree facts and do not depend on the resolver.
    assert_eq!(other.declarations, owner.declarations);
    assert_eq!(other.declarations.len(), 2);

    // Outside a scope the walk still gives the same answer.
    drop(scope);
    let unscoped = ItemBindings::read(source, "inc", |_| true);
    assert!(unscoped.shadows_at(import_at));
    assert_eq!(unscoped.declarations, other.declarations);
}

#[test]
fn owner_item_syntax_is_detected_conservatively() {
    assert!(body_has_no_owner_item_syntax(
        "let x = inc(1); assert_eq!(x, 2);",
        "inc"
    ));
    // A same-name fn item, a raw-identifier fn and any use item all read the tree.
    assert!(!body_has_no_owner_item_syntax("fn inc() {} inc();", "inc"));
    assert!(!body_has_no_owner_item_syntax(
        "fn r#inc() {} inc();",
        "inc"
    ));
    assert!(!body_has_no_owner_item_syntax(
        "use other::inc; inc();",
        "inc"
    ));
    // `fn` inside a longer identifier is not a declaration.
    assert!(body_has_no_owner_item_syntax(
        "let gfn = 1; gfn_inc(inc());",
        "inc"
    ));
    // A comment between `fn` and the name still declares the item.
    for spelled in [
        "fn /* c */ inc() {} inc();",
        "fn // c\n inc() {} inc();",
        "fn/**/inc() {} inc();",
        "fn /** d */ inc() {} inc();",
        "fn\u{200E}inc() {} inc();",
    ] {
        assert!(!body_has_no_owner_item_syntax(spelled, "inc"), "{spelled}");
    }
    // A different fn name does not shadow the owner.
    assert!(body_has_no_owner_item_syntax(
        "fn helper() {} inc();",
        "inc"
    ));
}

use super::*;

fn owner_names() -> Vec<String> {
    ["self", "super", "crate", "Self", "src", "lib"]
        .into_iter()
        .map(String::from)
        .collect()
}

fn value(code: &str, name: &str) -> bool {
    let source = format!("fn test_body() {{ {code} }}");
    names_value(
        &source,
        &mask_comments_and_strings(&source),
        name,
        &owner_names(),
        |_| false,
    )
}

fn value_raw(source: &str, name: &str) -> bool {
    names_value(
        source,
        &mask_comments_and_strings(source),
        name,
        &owner_names(),
        |_| false,
    )
}

/// A body the shared parser refuses cannot prove a declaration range, so
/// a mention on a `use` line keeps the lexical exclusion instead of
/// counting the import as the owner passed as a value, while a real value
/// mention in the same refused body still counts (RIPR-SPEC-0240).
#[test]
fn a_use_line_keeps_its_exclusion_in_an_unparseable_body() {
    let broken = "fn test_body() {\n    use super::inc;\n    let x = ;\n}\n";
    assert!(
        crate::analysis::syntax::parse_clean_source_file(broken).is_none(),
        "premise: the body is parse-refused"
    );
    assert!(!value_raw(broken, "inc"));
    // The lexical fallback excludes only import lines: a real value
    // mention in the same refused body still counts.
    let broken_value =
        "fn test_body() {\n    let w: Vec<_> = rows.map(inc).collect();\n    let x = ;\n}\n";
    assert!(
        crate::analysis::syntax::parse_clean_source_file(broken_value).is_none(),
        "premise: the value body is parse-refused"
    );
    assert!(value_raw(broken_value, "inc"));
    // A readable body keeps the parse-backed path: the import does not
    // shadow, so the bare value mention beside it still counts.
    let readable =
        "fn test_body() {\n    use super::inc;\n    let w: Vec<_> = rows.map(inc).collect();\n}\n";
    assert!(value_raw(readable, "inc"));
}

/// The pre-#12947 order: read the item bindings, then scan the mentions.
fn value_eager(source: &str, name: &str) -> bool {
    let code = mask_comments_and_strings(source);
    !is_bound_locally(&code, name) && {
        let items = ItemBindings::read(source, name, |_| false);
        identifier_offsets(&code, name)
            .any(|at| mention_is_value(&code, name, &owner_names(), &items, at))
    }
}

/// #12947: `names_value` tests for a masked mention before it reads the
/// item bindings. Every body gets the answer the eager order gives, and a
/// body with no mention of the name never parses.
#[test]
fn mention_first_order_matches_eager_bindings_and_skips_unmentioned_parses() {
    let bodies = [
        "fn t() { assert_eq!([1].map(inc).len(), 1); }",
        "fn t() { assert_eq!(inc(1), 2); }",
        "fn t() { let inc = 3; use_it(inc); }",
        "fn t() { fn inc(x: u8) -> u8 { x } assert_eq!([1].map(inc).len(), 1); }",
        "fn t() { use other::inc; f(inc); }",
        "fn t() { use super::inc; f(inc); }",
        "fn t() {\n    let w: Vec<_> = rows.map(inc).collect();\n    let x = ;\n}\n",
        "fn t() {\n    use super::inc;\n    let x = ;\n}\n",
        "fn t() { assert_eq!(dec(1), 0); /* inc */ let s = \"inc\"; }",
        "fn t() { assert_eq!(increment(1), 2); }",
        "fn t() { let x = ; }",
    ];
    let answers: Vec<bool> = bodies.iter().map(|body| value_eager(body, "inc")).collect();
    assert!(
        answers.contains(&true) && answers.contains(&false),
        "premise: the eager reading tells these bodies apart: {answers:?}"
    );
    for (body, eager) in bodies.iter().zip(&answers) {
        assert_eq!(value_raw(body, "inc"), *eager, "{body}");
        // The name is part of the answer, not only the body.
        assert_eq!(value_raw(body, "dec"), value_eager(body, "dec"), "{body}");
    }

    let reads = || BINDINGS_READ_CALLS.with(std::cell::Cell::get);
    for body in [
        "fn t() { assert_eq!(dec(1), 0); /* inc */ let s = \"inc\"; }",
        "fn t() { assert_eq!(increment(1), 2); }",
        "fn t() { let x = ; }",
    ] {
        let before = reads();
        assert!(!value_raw(body, "inc"), "{body}");
        assert_eq!(reads(), before, "no mention, no binding read: {body}");
        let before = reads();
        assert!(!value_eager(body, "inc"), "{body}");
        assert_eq!(
            reads(),
            before + 1,
            "premise: the eager order reads it: {body}"
        );
    }
    let before = reads();
    assert!(value_raw(bodies[0], "inc"));
    assert_eq!(reads(), before + 1, "a mention still reads the bindings");
}

#[test]
fn a_path_value_is_named_and_a_call_is_not() {
    let code = "assert_eq!(v.into_iter().map(inc).collect::<Vec<_>>(), w);";
    assert!(value(code, "inc"));
    assert!(!value("assert_eq!(inc(1), 2);", "inc"));
    assert!(!value("assert_eq!(inc (1), 2);", "inc"));
    assert!(!value("inc!(1);", "inc"));
    assert!(!value("x.inc;", "inc"));
    assert!(!value("let inc = 3; use_it(inc);", "inc"));
    assert!(!value("use super::inc;\n", "inc"));
    assert!(!value("S { inc: 1 };", "inc"));
    assert!(!value("let increment = 3;", "inc"));
}

/// #10604: a path qualifier spelled like the owner is not the owner passed
/// as a value. In `thr::internal::thr(50)` the first `thr` names the crate
/// and the second is the call; only a mention that ends the path can be a
/// value.
#[test]
fn a_path_qualifier_spelled_like_the_owner_is_not_a_value() {
    assert!(!value("assert!(!thr::internal::thr(50));", "thr"));
    assert!(!value("f(thr::internal::thr(500));", "thr"));
    // A single-segment qualifier is the same shape: a module or crate
    // spelled like the owner, then a path into it.
    assert!(!value("assert_eq!(thr::LIMIT, 1);", "thr"));
    assert!(!value("f(thr::helper());", "thr"));
    // Control 1: a genuine value keeps the limit.
    assert!(value("let g = thr; g(50);", "thr"));
    assert!(value(
        "assert_eq!(rows.into_iter().map(thr).count(), 1);",
        "thr"
    ));
    // Control 2: real calls and the turbofish are unchanged.
    assert!(!value("assert!(thr(50));", "thr"));
    assert!(!value("assert!(thr::<u8>(50));", "thr"));
}

/// #14941: a turbofish is `::` then `<`, and Rust allows whitespace (and
/// comments, masked to whitespace) between them. Every spelling is the
/// call, never the owner passed as a value.
#[test]
fn a_whitespace_spelled_turbofish_is_a_call_not_a_value() {
    assert!(!value("assert!(thr::<u8>(50));", "thr"));
    assert!(!value("assert!(thr ::<u8>(50));", "thr"));
    assert!(!value("assert!(thr:: <u8>(50));", "thr"));
    assert!(!value("assert!(thr :: <u8>(50));", "thr"));
    assert!(!value("assert!(thr :: \n <u8>(50));", "thr"));
    assert!(!value("assert!(thr::/* c */<u8>(50));", "thr"));
    assert!(!value("assert!(thr /* c */ :: <u8>(50));", "thr"));
    // Fail closed: a spaced `::` is a qualifier, and a lone `<` or `::`
    // not followed by `<` or a segment is still a value or comparison.
    assert!(!value("assert!(thr :: helper());", "thr"));
    assert!(value("let g = thr; g(50);", "thr"));
    assert!(value("let g = thr ;", "thr"));
    assert!(value("rows.map(thr).count();", "thr"));
    assert!(value("let b = thr < 5;", "thr"));
    assert!(value("let b = thr :: ;", "thr"));
    // Devin review: a turbofish that does not open a call is the owner
    // specialised as a value, whatever its spelling.
    assert!(value("let g = thr::<u8>; assert!(g(50));", "thr"));
    assert!(value("let g = thr:: <u8>; assert!(g(50));", "thr"));
    assert!(value("let g = thr::/* c */<u8>;", "thr"));
    assert!(value("rows.map(thr:: <u8>).count();", "thr"));
    assert!(value("rows.map(thr::<u8>).count();", "thr"));
    // A function type inside the arguments does not close the list early.
    assert!(!value("assert!(thr::<fn() -> u8>(f));", "thr"));
    assert!(value("let g = thr::<fn() -> u8>;", "thr"));
    assert!(!value("assert!(thr::<Vec<u8>>(v));", "thr"));
    // Graphite review: an array type or a const block inside the
    // arguments is skipped whole, so these stay calls.
    assert!(!value("assert!(thr::<[u8; 4]>(x));", "thr"));
    assert!(!value("assert!(thr::<{ N + 1 }>(x));", "thr"));
    assert!(!value("assert!(thr::<{ N > 1 }>(x));", "thr"));
    assert!(value("let g = thr::<[u8; 4]>;", "thr"));
}

/// Review round 1 (Devin): excluding the qualifier must not eat the value
/// behind it. In `let f = thr::thr;` the first `thr` is a module or crate
/// whose segment is spelled like the owner, and the terminal `thr` is the
/// re-exported owner itself, so the pair is a function value and keeps the
/// indirect-owner limit. Only the mention that ends the path can be the
/// value, and a qualifier spelled like the owner can still name the owner.
#[test]
fn a_function_value_behind_a_same_name_qualifier_still_keeps_the_limit() {
    assert!(value("let f = thr::thr; assert!(!f(50));", "thr"));
    assert!(value("let f = thr::internal::thr; f(50);", "thr"));
    // A qualifier that names neither the owner nor the owner's own spelling
    // stays a different entity, as before.
    assert!(!value("let f = other::thr; f(50);", "thr"));
}

#[test]
fn a_qualified_path_names_the_owner_only_when_it_locates_the_owner() {
    // A same-leaf function in another module is a different entity.
    assert!(!value("assert_eq!([1, 2].map(other::inc), w);", "inc"));
    assert!(!value("f(a::b::inc);", "inc"));
    assert!(!value("f(<T as Tr>::inc);", "inc"));
    assert!(!value("f(::inc);", "inc"));
    // The owner's own module, `super`, `self`, `crate` and the owner's file stem.
    assert!(value("assert_eq!([1, 2].map(super::inc), w);", "inc"));
    assert!(value("assert_eq!([1, 2].map(self::inc), w);", "inc"));
    assert!(value("assert_eq!([1, 2].map(crate::lib::inc), w);", "inc"));
    assert!(value("assert_eq!([1, 2].map(lib::inc), w);", "inc"));
    // One qualified other-module mention does not hide a bare value mention.
    assert!(value("f(other::inc); g(inc);", "inc"));
}

#[test]
fn an_untyped_function_pointer_binding_is_a_value() {
    let code = "let f = call_through_pointer; assert_eq!(f(2), 6);";
    assert!(value(code, "call_through_pointer"));
}

#[test]
fn a_typed_function_pointer_binding_is_left_to_the_typed_reading() {
    for code in [
        "let f: fn(u32) -> u32 = call_through_pointer; assert_eq!(f(2), 6);",
        "let f: fn(u32) -> u32 = crate::call_through_pointer; assert_eq!(f(2), 6);",
    ] {
        assert!(!value(code, "call_through_pointer"), "{code}");
    }
}

#[test]
fn a_local_with_the_owner_name_is_not_the_owner() {
    assert!(!value("let mut inc = 1; inc += 1; keep(inc);", "inc"));
    assert!(!value("let go = |inc: u32| inc + 1; go(1);", "inc"));
}

#[test]
fn pattern_bindings_of_the_owner_name_are_locals() {
    for code in [
        "if let Some(total) = r { keep(total); }",
        "for (total, _) in rows { keep(total); }",
        "let (total, n) = pair; keep(total);",
        "let go = |total| total + 1; go(1);",
        "match r { Ok(total) => keep(total), Err(_) => {} }",
    ] {
        assert!(!value(code, "total"), "{code}");
    }
    assert!(value("rows.map(total).count();", "total"));
}

#[test]
fn call_end_matches_nested_delimiters() {
    let code = "add(f(1, 2), [3]) + 1";
    assert_eq!(call_end(code, 3), Some(17));
    assert_eq!(call_end("add(1", 3), None);
}

fn row(name: &str, reason: Option<RelationReason>) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: std::path::PathBuf::from("tests/lib.rs"),
        line: 1,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::Unknown,
        relation_reason: reason,
        relation_confidence: reason.map(RelationReason::confidence),
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// #17523 review: a diff-touched row linked only by a name token can lead
/// the related list, but the generated-owner withholding must not name it
/// as reaching the macro-generated owner while a non-name row exists.
#[test]
fn generated_owner_row_skips_a_leading_name_only_row() {
    let rows = [
        row("test_foo_parse", Some(RelationReason::OwnerNamedTest)),
        row("token_hit", Some(RelationReason::WeakTokenSubstring)),
        row("same_file_doctest", Some(RelationReason::SameTestFile)),
    ];
    assert_eq!(
        generated_owner_row(&rows).map(|row| row.name.as_str()),
        Some("same_file_doctest")
    );
    // A direct owner call still wins wherever it sits.
    let with_call = [
        row("test_foo_parse", Some(RelationReason::OwnerNamedTest)),
        row("same_file_doctest", Some(RelationReason::SameTestFile)),
        row("calls_owner", Some(RelationReason::DirectOwnerCall)),
    ];
    assert_eq!(
        generated_owner_row(&with_call).map(|row| row.name.as_str()),
        Some("calls_owner")
    );
    // Control: when every row is name-only the first row stays the fallback.
    let only_names = [
        row("test_foo_parse", Some(RelationReason::OwnerNamedTest)),
        row("token_hit", Some(RelationReason::WeakTokenSubstring)),
    ];
    assert_eq!(
        generated_owner_row(&only_names).map(|row| row.name.as_str()),
        Some("test_foo_parse")
    );
    assert!(generated_owner_row(&[]).is_none());
}

#[test]
fn item_macros_need_a_path_and_a_delimiter() {
    assert!(is_path("def_add"));
    assert!(is_path("crate::def_add"));
    assert!(!is_path("2 + 3"));
    assert!(!is_path(""));
}

/// #14089: a char-predicate scan found a multibyte char and the next
/// slice started one byte later, inside it.
#[test]
fn a_qualifier_ending_in_a_multibyte_non_identifier_char_is_not_read() {
    // `क्` ends in U+094D, a virama: it continues an identifier but is not
    // alphanumeric, and is three bytes wide.
    assert!(!super::qualifier_may_name_owner(
        "क्::",
        "inc",
        &["Owner".to_string()]
    ));
    // A non-ASCII identifier char continues the qualifier, so `क्Owner`
    // is not read as `Owner`.
    assert!(!super::qualifier_may_name_owner(
        "क्Owner::",
        "Owner",
        &["Owner".to_string()]
    ));
    // `क्::` is a path prefix like `helpers::`.
    let code = "let f: fn(u32) -> u32 = क्::";
    assert!(super::typed_fn_pointer_initializer(code, code.len()));
    // The ASCII spelling still reads as before.
    let code = "let f: fn(u32) -> u32 = helpers::";
    assert!(super::typed_fn_pointer_initializer(code, code.len()));
    assert!(super::qualifier_may_name_owner(
        "Owner::",
        "inc",
        &["Owner".to_string()]
    ));
}

#[test]
fn the_tests_spelling_an_owner_are_read_once_per_index() {
    let source = "fn total(x: u32) -> u32 { x + 1 }
#[test]
fn calls() { assert_eq!(total(1), 2); }
#[test]
#[ignore]
fn ignored() { assert_eq!(total(1), 2); }
#[test]
fn asserts_nothing() { let _ = total(1); }
#[test]
fn names_another() { assert_eq!(other(1), 2); }
#[test]
fn passes_it() { assert_eq!([1].map(total), [2]); }
";
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.clone(), source.to_string());
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.extend_tests(facts.tests.iter().cloned());
    index.insert_file_only(path, facts);
    assert_eq!(index.tests().len(), 5, "premise: every test is indexed");

    let read = asserting_tests_spelling("total", &index);
    let names: Vec<_> = read
        .iter()
        .filter_map(|position| index.tests().get(*position))
        .map(|test| test.name.clone())
        .collect();
    assert_eq!(names, ["calls", "passes_it"]);
    assert!(std::sync::Arc::ptr_eq(
        &read,
        &asserting_tests_spelling("total", &index)
    ));
    assert_eq!(*asserting_tests_spelling("other", &index), [3]);
}
