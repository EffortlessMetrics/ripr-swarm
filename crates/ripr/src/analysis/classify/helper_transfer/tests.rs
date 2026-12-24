#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::{CallFact, FileFacts, FunctionImplContext, FunctionSummary};
use crate::domain::{RelationReason, SymbolId};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn test_summary_calling(name: &str, text: &str) -> crate::analysis::facts::TestSummary {
    crate::analysis::facts::TestSummary {
        name: "calls".to_string(),
        file: PathBuf::from("tests/chain.rs"),
        start_line: 1,
        end_line: 3,
        body: text.into(),
        calls: vec![CallFact {
            name: name.to_string(),
            line: 2,
            text: text.to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn function(file: &str, name: &str, calls: &[(&str, &str)]) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("{file}::{name}")),
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 3,
        body: format!("pub fn {name}(input: &str) -> bool {{ true }}").into(),
        calls: calls
            .iter()
            .map(|(callee, text)| CallFact {
                line: 2,
                name: callee.to_string(),
                text: text.to_string().into(),
            })
            .collect(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn index(functions: Vec<FunctionSummary>) -> RustIndex {
    index_with_tests(functions, Vec::new())
}

fn index_with_tests(
    functions: Vec<FunctionSummary>,
    tests: Vec<crate::analysis::facts::TestSummary>,
) -> RustIndex {
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests,
        ..Default::default()
    })
}

#[test]
fn one_hop_chain_resolves_with_arguments() -> Result<(), String> {
    let owner = function("src/lib.rs", "is_word_start", &[]);
    let caller = function(
        "src/lib.rs",
        "classify",
        &[("is_word_start", "is_word_start(input, 0)")],
    );
    let idx = index(vec![owner, caller]);
    let chain = resolve_chain("is_word_start", &idx, true, &[]);
    if chain.hops.is_empty() {
        return Err(format!(
            "expected a resolved hop, stopped: {:?}",
            chain.stop_above
        ));
    }
    assert_eq!(chain.hops[0].caller.name, "classify");
    assert_eq!(
        chain.hops[0].arguments,
        vec!["input".to_string(), "0".to_string()]
    );
    assert_eq!(chain.entry_name(), Some("classify"));
    Ok(())
}

#[test]
fn non_unique_callee_stops_by_name() -> Result<(), String> {
    let a = function("src/a.rs", "helper", &[]);
    let b = function("src/b.rs", "helper", &[]);
    let idx = index(vec![a, b]);
    let chain = resolve_chain("helper", &idx, true, &[]);
    assert!(chain.hops.is_empty());
    assert_eq!(uniqueness_refusal_callee(&chain), Some("helper"));
    assert!(
        chain
            .stop_above
            .as_ref()
            .is_some_and(|edge| edge.contains("not a unique function"))
    );
    Ok(())
}

// #9086: the memoized import answer is keyed by the name and the package
// names as well as the source, so one source asked under two names or two
// package sets inside a run scope gets each its own answer.
#[test]
fn scoped_import_answers_are_keyed_by_name_and_package_names() {
    let source = "use serde::parse;\nfn t() { parse(); other(); }\n";
    let mut foreign = index_with_tests(vec![], vec![]);
    foreign.package_names = std::collections::BTreeSet::new();
    let mut own = index_with_tests(vec![], vec![]);
    own.package_names = ["serde".to_string()].into_iter().collect();
    let ask = |index: &RustIndex, name: &str| source_imports_foreign_entry(index, source, name);
    let unscoped = [
        ask(&foreign, "parse"),
        ask(&foreign, "other"),
        ask(&own, "parse"),
        ask(&own, "other"),
    ];
    assert_eq!(unscoped, [true, false, false, false]);
    let _scope = crate::analysis::syntax::run_memo::enter();
    // Two passes: the second is served from the scope.
    for _ in 0..2 {
        let scoped = [
            ask(&foreign, "parse"),
            ask(&foreign, "other"),
            ask(&own, "parse"),
            ask(&own, "other"),
        ];
        assert_eq!(scoped, unscoped);
    }
}

// #9086: inside a scope the same (source, name, package names) query scans
// the source once. #11738: so does every other name or package set, since
// one scan of a source's macro sites answers all of them; a diff that
// changes many functions of one file asks about a new name per function.
#[test]
fn scoped_import_answer_scans_once_per_source() {
    // #9217: `macro_may_define_item_named` skips `MacroSites::scan` when
    // the source has no `!`. Keep a bang so this pin still measures
    // scan-once-per-distinct-query, not the skip. The unused
    // `macro_rules!` does not rebind `parse` or `other`.
    let source = concat!(
        "macro_rules! unused { () => {}; }\n",
        "fn parse(x: u8) -> u8 { x }\n",
        "fn t() { parse(1); other(2); }\n",
    );
    let plain = index_with_tests(vec![], vec![]);
    let mut with_package = index_with_tests(vec![], vec![]);
    with_package.package_names = ["serde".to_string()].into_iter().collect();
    let scans = || super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
    let scope = crate::analysis::syntax::run_memo::enter();
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    let first = source_imports_foreign_entry(&plain, source, "parse");
    assert_eq!(scans(), 1, "the first ask scans the source");
    let second = source_imports_foreign_entry(&plain, source, "parse");
    assert_eq!(first, second);
    assert_eq!(scans(), 1, "the repeated ask is served from the scope");
    let other = source_imports_foreign_entry(&plain, source, "other");
    assert_eq!(scans(), 1, "another name reads the same scan");
    let packaged = source_imports_foreign_entry(&with_package, source, "parse");
    assert_eq!(scans(), 1, "another package set reads the same scan");
    let edited = format!("{source}fn later() {{}}\n");
    source_imports_foreign_entry(&plain, &edited, "parse");
    assert_eq!(scans(), 2, "another source is a new scan");
    drop(scope);
    // The memoized answers are the unscoped ones, and nothing is kept
    // once the scope ends.
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    assert_eq!(source_imports_foreign_entry(&plain, source, "parse"), first);
    assert_eq!(source_imports_foreign_entry(&plain, source, "other"), other);
    assert_eq!(
        source_imports_foreign_entry(&with_package, source, "parse"),
        packaged
    );
    assert_eq!(scans(), 3, "outside a scope every ask scans");
}

// #7080: tests that call the ambiguous name enter the refused chain;
// tests that only call a unique wrapper of it do not.
#[test]
fn uniqueness_stop_names_the_ambiguous_entry_tests_call() {
    let owner = function("src/op.rs", "op", &[]);
    let parse = function("src/parse.rs", "parse", &[("op", "op(bytes)")]);
    let twin = function("src/other.rs", "parse", &[]);
    let with_test = |call: &str, text: &str| {
        let mut test = test_summary_calling(call, text);
        test.name = format!("calls_{call}");
        test
    };
    let calling_parse = index_with_tests(
        vec![owner.clone(), parse.clone(), twin.clone()],
        vec![with_test("parse", "parse(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_parse, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_parse),
        Some("parse")
    );

    let from_str = function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    let calling_from_str = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            from_str,
            from_str_twin,
        ],
        vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_from_str, true, &[]);
    assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_from_str),
        Some("from_str")
    );

    let outer = function("src/lib.rs", "outer", &[("inner", "internal::inner(a, b)")]);
    let inner = function("src/internal.rs", "inner", &[]);
    let inner_twin = function("src/lib.rs", "inner", &[]);
    let calling_outer = index_with_tests(
        vec![inner, inner_twin, outer],
        vec![with_test("outer", "outer(10, 3)")],
    );
    let chain = resolve_chain("inner", &calling_outer, true, &[]);
    assert_eq!(uniqueness_refusal_callee(&chain), Some("inner"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_outer),
        None,
        "a unique wrapper of a non-unique helper is not an ambiguous entry"
    );

    let calling_receiver = index_with_tests(
        vec![owner.clone(), parse.clone(), twin.clone()],
        vec![with_test("parse", "req.parse()")],
    );
    let chain = resolve_chain("op", &calling_receiver, true, &[]);
    assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_receiver),
        None,
        "a receiver call of the same name is not the ambiguous entry"
    );
    let calling_raw_receiver = index_with_tests(
        vec![owner.clone(), parse.clone(), twin.clone()],
        vec![with_test("parse", r#"req.r#parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_raw_receiver, true, &[]);
    assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_raw_receiver),
        None,
        "a raw-identifier receiver of the same name is not the ambiguous entry"
    );
    let mut raw_foreign_parse = parse.clone();
    raw_foreign_parse.impl_context = FunctionImplContext::Free;
    let mut raw_foreign_twin = twin.clone();
    raw_foreign_twin.impl_context = FunctionImplContext::Free;
    let calling_raw_foreign = index_with_tests(
        vec![owner.clone(), raw_foreign_parse, raw_foreign_twin],
        vec![with_test("parse", r#"foreign::r#parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_raw_foreign, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_raw_foreign),
        None,
        "a raw-identifier foreign path is not a free-function entry"
    );
    let calling_bare_raw = index_with_tests(
        vec![owner.clone(), parse.clone(), twin.clone()],
        vec![with_test("parse", r#"r#parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_bare_raw, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_bare_raw),
        Some("parse"),
        "bare r#parse is still the ambiguous entry"
    );
    assert!(test_call_invokes_named_entry(
        "Version::parse(\">=1.0\")",
        "parse"
    ));
    assert!(test_call_invokes_named_entry(r#"parse (">=1.0")"#, "parse"));
    assert!(test_call_invokes_named_entry(
        r#"parse::<&str>(">=1.0")"#,
        "parse"
    ));
    assert!(test_call_invokes_named_entry(
        "Version::parse::<&str>(v)",
        "parse"
    ));
    assert!(!test_call_invokes_named_entry("req.parse()", "parse"));
    assert!(test_call_invokes_named_entry(
        r#"match parse(">=1.0") { _ => {} }"#,
        "parse"
    ));
    assert!(
        !test_call_invokes_named_entry("fn parse() {}", "parse"),
        "a fn item is not a free-function entry"
    );
    assert!(
        !test_call_invokes_named_entry("pub(crate) async fn parse() {}", "parse"),
        "a qualified fn item is not a free-function entry"
    );
    assert!(test_call_invokes_named_entry("return parse(x)", "parse"));
    assert!(test_call_invokes_named_entry(
        "if parse(x).is_err()",
        "parse"
    ));
    assert!(test_call_invokes_named_entry("::parse(\">=1.0\")", "parse"));
    assert!(test_call_invokes_named_entry(
        "foreign::Parser::<u8>::parse(value)",
        "parse"
    ));
    assert!(
        !test_call_invokes_named_entry("req. parse()", "parse"),
        "whitespace after a receiver dot is still a receiver call"
    );
    assert!(
        !test_call_invokes_named_entry(r#"req.r#parse(">=1.0")"#, "parse"),
        "a raw-identifier receiver is still a receiver call (#7270)"
    );
    assert!(
        test_call_invokes_named_entry(r#"r#parse(">=1.0")"#, "parse"),
        "bare r#parse is the same identifier as parse (#7270 / #7080)"
    );
    assert!(
        !test_call_invokes_named_entry("fn r#parse() {}", "parse"),
        "fn r#parse is still an item, not a free-function entry"
    );
    assert!(
        !test_call_invokes_named_entry(r#"req.parse(); assert_eq!(message, "parse(")"#, "parse"),
        "a string occurrence of parse( is not the free-function entry"
    );
    assert!(
        !test_call_invokes_named_entry("req.parse(); // parse(", "parse"),
        "a comment occurrence of parse( is not the free-function entry"
    );

    let receiver_from_str = function("src/from_str.rs", "from_str", &[("parse", "req.parse()")]);
    let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    let calling_from_str_receiver = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            receiver_from_str,
            from_str_twin,
        ],
        vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_from_str_receiver, true, &[]);
    assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_from_str_receiver),
        None,
        "a non-unique wrapper that only receiver-calls the helper is not an entry"
    );

    let mut workspace_from_str =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    workspace_from_str.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let calling_foreign = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            workspace_from_str,
            workspace_from_str_twin,
        ],
        vec![with_test("from_str", "serde_json::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_foreign, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_foreign),
        None,
        "an unrelated qualified from_str is not the workspace entry"
    );

    let foreign_wrapper = function(
        "src/from_str.rs",
        "from_str",
        &[("parse", "serde_json::parse(text)")],
    );
    let mut parse_free = parse.clone();
    parse_free.impl_context = FunctionImplContext::Free;
    let mut twin_free = twin.clone();
    twin_free.impl_context = FunctionImplContext::Free;
    let from_str_twin_foreign = function("src/other_from_str.rs", "from_str", &[]);
    let calling_foreign_wrapper = index_with_tests(
        vec![
            owner.clone(),
            parse_free,
            twin_free,
            foreign_wrapper,
            from_str_twin_foreign,
        ],
        vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_foreign_wrapper, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_foreign_wrapper),
        None,
        "a wrapper that only foreign-qualifies parse is not an entry"
    );

    let mut local_wrapper = function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    local_wrapper.nested_fn_names = vec!["parse".to_string()].into();
    let from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    let calling_local_wrapper = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            local_wrapper,
            from_str_twin,
        ],
        vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_local_wrapper, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_local_wrapper),
        None,
        "a wrapper-local parse binding is not the refused helper"
    );

    let mut fallback = with_test("parse", "parse(\">=1.0\")");
    fallback.file = PathBuf::from("tests/fallback.rs");
    fallback.body = "fn parse() {}\nparse(\">=1.0\")".into();
    fallback.calls[0].line = 2;
    let calling_fallback = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), parse.clone(), twin.clone()],
        tests: vec![fallback],
        files: BTreeMap::from([(
            PathBuf::from("tests/fallback.rs"),
            FileFacts {
                path: PathBuf::from("tests/fallback.rs"),
                source: "fn parse() {}\nparse(\">=1.0\")".into(),
                used_lexical_fallback: true,
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    let chain = resolve_chain("op", &calling_fallback, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_fallback),
        None,
        "a lexical-fallback local fn parse is not the workspace entry"
    );

    let mut imported = with_test("from_str", "from_str(\">=1.0\")");
    imported.body = "use serde_json::from_str;\nfrom_str(\">=1.0\")".into();
    let calling_imported = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]),
            function("src/other_from_str.rs", "from_str", &[]),
        ],
        vec![imported],
    );
    let chain = resolve_chain("op", &calling_imported, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_imported),
        None,
        "a foreign import of from_str is not the workspace entry"
    );

    let mut imported_qualified = with_test("from_str", "VersionReq::from_str(\">=1.0\")");
    imported_qualified.body = "use serde_json::from_str;\nVersionReq::from_str(\">=1.0\")".into();
    let mut workspace_from_str =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    workspace_from_str.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let calling_imported_qualified = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            workspace_from_str,
            workspace_from_str_twin,
        ],
        vec![imported_qualified],
    );
    let chain = resolve_chain("op", &calling_imported_qualified, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_imported_qualified),
        Some("from_str"),
        "a foreign import does not shadow VersionReq::from_str"
    );

    let mut local_and_qualified = with_test("from_str", "VersionReq::from_str(\">=1.0\")");
    local_and_qualified.nested_fn_names = vec!["from_str".to_string()].into();
    let mut workspace_from_str =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    workspace_from_str.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let calling_local_and_qualified = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            workspace_from_str,
            workspace_from_str_twin,
        ],
        vec![local_and_qualified],
    );
    let chain = resolve_chain("op", &calling_local_and_qualified, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_local_and_qualified),
        Some("from_str"),
        "a local from_str binding does not shadow VersionReq::from_str"
    );

    let mut wrapping_imported_parse =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    wrapping_imported_parse.body = "use serde_json::parse;\nparse(text)".into();
    wrapping_imported_parse.impl_context = FunctionImplContext::Free;
    let calling_wrapping_imported = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            wrapping_imported_parse,
            function("src/other_from_str.rs", "from_str", &[]),
        ],
        vec![with_test("from_str", "from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_wrapping_imported, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_wrapping_imported),
        None,
        "a wrapper that imports foreign parse is not an extras entry"
    );

    let mut parse_free = parse.clone();
    parse_free.impl_context = FunctionImplContext::Free;
    let mut twin_free = twin.clone();
    twin_free.impl_context = FunctionImplContext::Free;
    let calling_generic = index_with_tests(
        vec![owner.clone(), parse_free, twin_free],
        vec![with_test("parse", "foreign::Parser::<u8>::parse(value)")],
    );
    let chain = resolve_chain("op", &calling_generic, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_generic),
        None,
        "a generic-qualified foreign parse is not a free-function entry"
    );

    let mut wrapping_from_str =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    wrapping_from_str.impl_context = FunctionImplContext::Free;
    let mut associated_from_str = function("src/version_req.rs", "from_str", &[]);
    associated_from_str.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let calling_associated_sibling = index_with_tests(
        vec![
            owner.clone(),
            parse.clone(),
            twin.clone(),
            wrapping_from_str,
            associated_from_str,
        ],
        vec![with_test("from_str", "VersionReq::from_str(\">=1.0\")")],
    );
    let chain = resolve_chain("op", &calling_associated_sibling, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_associated_sibling),
        None,
        "VersionReq::from_str must not credit a free from_str wrapper"
    );

    let mut workspace_from_str =
        function("src/from_str.rs", "from_str", &[("parse", "parse(text)")]);
    workspace_from_str.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    let mut workspace_from_str_twin = function("src/other_from_str.rs", "from_str", &[]);
    workspace_from_str_twin.impl_context = FunctionImplContext::Impl {
        self_type: "VersionReq".to_string(),
    };
    for text in [
        r#"serde_json::from_str(a); VersionReq::from_str(b)"#,
        r#"VersionReq::from_str(b); serde_json::from_str(a)"#,
    ] {
        let calling_same_line = index_with_tests(
            vec![
                owner.clone(),
                parse.clone(),
                twin.clone(),
                workspace_from_str.clone(),
                workspace_from_str_twin.clone(),
            ],
            vec![with_test("from_str", text)],
        );
        let chain = resolve_chain("op", &calling_same_line, true, &[]);
        assert_eq!(
            ambiguous_helper_entry_called_by_tests(&chain, &calling_same_line),
            Some("from_str"),
            "a later workspace from_str on the same line still enters: {text}"
        );
    }

    let mut free_parse = parse.clone();
    free_parse.impl_context = FunctionImplContext::Free;
    let mut free_twin = twin.clone();
    free_twin.impl_context = FunctionImplContext::Free;
    let calling_fn_item = index_with_tests(
        vec![owner.clone(), free_parse, free_twin],
        vec![with_test(
            "parse",
            "fn parse() { prop_assert_eq!(super::parse(1), 1); }",
        )],
    );
    let chain = resolve_chain("op", &calling_fn_item, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_fn_item),
        None,
        "a fn item on CallFact.text is not a free-function entry"
    );

    let mut local_parse = with_test("parse", "parse(\">=1.0\")");
    local_parse.nested_fn_names = vec!["parse".to_string()].into();
    let calling_local = index_with_tests(vec![owner, parse, twin], vec![local_parse]);
    let chain = resolve_chain("op", &calling_local, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_local),
        None,
        "a test-local fn parse is not the workspace entry"
    );
}

// #18921: the changed owner itself carries the non-unique name (a free `kb`
// beside `ByteSize::kb`), so the chain stops with no hop. A test that calls
// only `ByteSize::kb(` does not enter the free owner; a bare `kb(` still
// does, and so does `ByteSize::kb(` when the owner is that associated fn.
#[test]
fn uniqueness_stop_on_the_owner_does_not_credit_a_qualified_sibling() {
    let mut free_kb = function("src/lib.rs", "kb", &[]);
    free_kb.impl_context = FunctionImplContext::Free;
    let mut assoc_kb = function("src/size.rs", "kb", &[]);
    assoc_kb.impl_context = FunctionImplContext::Impl {
        self_type: "ByteSize".to_string(),
    };
    let mut unknown_kb = function("src/lib.rs", "kb", &[]);
    unknown_kb.impl_context = FunctionImplContext::Unknown;
    let with_test = |text: &str| {
        let mut test = test_summary_calling("kb", text);
        test.name = "calls_kb".to_string();
        test
    };
    let entry = |owner: &FunctionSummary, functions: Vec<FunctionSummary>, text: &str| {
        let index = index_with_tests(functions, vec![with_test(text)]);
        let chain = resolve_chain("kb", &index, true, &[]);
        assert!(chain.hops.is_empty(), "a non-unique owner resolves no hop");
        assert_eq!(uniqueness_refusal_callee(&chain), Some("kb"));
        (
            ambiguous_helper_entry_called_by_tests_of(&chain, &index, Some(owner))
                .map(str::to_string),
            ambiguous_helper_entry_called_by_tests(&chain, &index).map(str::to_string),
        )
    };
    let both = || vec![free_kb.clone(), assoc_kb.clone()];

    let (bound, unbound) = entry(&free_kb, both(), "ByteSize::kb(2)");
    assert_eq!(bound, None, "ByteSize::kb( is never the free fn kb");
    assert_eq!(
        unbound.as_deref(),
        Some("kb"),
        "with no owner in hand the name alone still abstains"
    );

    let (bound, _) = entry(&free_kb, both(), "kb(2)");
    assert_eq!(
        bound.as_deref(),
        Some("kb"),
        "a bare kb( may be the free owner"
    );

    let (bound, _) = entry(&assoc_kb, both(), "ByteSize::kb(2)");
    assert_eq!(
        bound.as_deref(),
        Some("kb"),
        "ByteSize::kb( targets the associated owner"
    );

    let (bound, _) = entry(&assoc_kb, both(), "kb(2)");
    assert_eq!(
        bound.as_deref(),
        Some("kb"),
        "a bare kb( stays an unresolved entry for either owner (fail closed)"
    );

    let mut other_kb = function("src/other.rs", "kb", &[]);
    other_kb.impl_context = FunctionImplContext::Impl {
        self_type: "Other".to_string(),
    };
    let (bound, _) = entry(
        &assoc_kb,
        vec![assoc_kb.clone(), other_kb.clone()],
        "Other::kb(2)",
    );
    assert_eq!(bound, None, "Other::kb( is not ByteSize::kb");

    let (bound, _) = entry(
        &unknown_kb,
        vec![unknown_kb.clone(), assoc_kb.clone()],
        "ByteSize::kb(2)",
    );
    assert_eq!(
        bound.as_deref(),
        Some("kb"),
        "an owner with unknown impl context competes for every type path"
    );

    // A receiver call shares only the bare name, for any owner.
    let (bound, _) = entry(&free_kb, both(), "size.kb()");
    assert_eq!(bound, None);

    // Only a qualifier that is a sibling's own self type removes an entry.
    // A module path or a type alias is no impl's self type, so it keeps
    // whatever the name-only rule decided (here a trait default method
    // makes every type path a possible entry).
    let with_default = || vec![free_kb.clone(), assoc_kb.clone(), unknown_kb.clone()];
    let (bound, unbound) = entry(&free_kb, with_default(), "units::kb(2)");
    assert_eq!(unbound.as_deref(), Some("kb"));
    assert_eq!(
        bound, unbound,
        "a module-qualified call may be the free owner"
    );
    let (bound, unbound) = entry(&assoc_kb, with_default(), "Alias::kb(2)");
    assert_eq!(unbound.as_deref(), Some("kb"));
    assert_eq!(
        bound, unbound,
        "an alias of the owner's type is not a sibling type"
    );
    let (bound, _) = entry(&free_kb, with_default(), "ByteSize::kb(2)");
    assert_eq!(
        bound, None,
        "the sibling's own self type still does not enter the free owner"
    );
}

// #7268: the uniqueness-stop name is `parse`, but the hop is `A::parse`.
// `B::parse` must not credit that hop; bare `parse(` and `A::parse(` still
// enter. Distinct Impl contexts establish the specific functions.
#[test]
fn uniqueness_stop_does_not_credit_qualified_sibling_of_the_hop() {
    let owner = function("src/op.rs", "op", &[]);
    let mut hop = function("src/a.rs", "parse", &[("op", "op(bytes)")]);
    hop.impl_context = FunctionImplContext::Impl {
        self_type: "A".to_string(),
    };
    let mut sibling = function("src/b.rs", "parse", &[]);
    sibling.impl_context = FunctionImplContext::Impl {
        self_type: "B".to_string(),
    };
    let with_test = |call: &str, text: &str| {
        let mut test = test_summary_calling(call, text);
        test.name = format!("calls_{call}");
        test
    };

    let calling_sibling = index_with_tests(
        vec![owner.clone(), hop.clone(), sibling.clone()],
        vec![with_test("parse", r#"B::parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_sibling, true, &[]);
    assert_eq!(
        chain.hops.len(),
        1,
        "A::parse remains the unique caller of op"
    );
    assert_eq!(chain.hops[0].caller.name, "parse");
    assert_eq!(uniqueness_refusal_callee(&chain), Some("parse"));
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_sibling),
        None,
        "B::parse must not credit the A::parse hop"
    );

    let calling_bare = index_with_tests(
        vec![owner.clone(), hop.clone(), sibling.clone()],
        vec![with_test("parse", r#"parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_bare, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_bare),
        Some("parse"),
        "bare parse( still enters the uniqueness-stop (#7080)"
    );

    let calling_hop = index_with_tests(
        vec![owner, hop, sibling],
        vec![with_test("parse", r#"A::parse(">=1.0")"#)],
    );
    let chain = resolve_chain("op", &calling_hop, true, &[]);
    assert_eq!(
        ambiguous_helper_entry_called_by_tests(&chain, &calling_hop),
        Some("parse"),
        "A::parse still enters the uniqueness-stop hop"
    );
}

/// #19605: a same-named forwarder is a direct caller, not recursion.
#[test]
fn a_same_named_forwarder_stays_a_direct_caller_of_the_owner() {
    let mut owner = function("src/a.rs", "weight", &[("weight", "weight(x)")]);
    owner.impl_context = FunctionImplContext::Free;
    let mut forwarder = function("src/b.rs", "weight", &[("weight", "crate::a::weight(x)")]);
    forwarder.impl_context = FunctionImplContext::Free;
    let index = index(vec![owner.clone(), forwarder.clone()]);
    let callers = super::direct_callers("weight", Some(&owner.id), &index);
    assert!(
        callers.iter().any(|caller| caller.id == forwarder.id),
        "the forwarder must call the owner without being dropped as recursion"
    );
    assert!(
        !callers.iter().any(|caller| caller.id == owner.id),
        "the owner must not count as its own caller"
    );
}

#[test]
fn incomplete_workspace_stops_by_name() -> Result<(), String> {
    let owner = function("src/lib.rs", "helper", &[]);
    let idx = index(vec![owner]);
    let chain = resolve_chain("helper", &idx, false, &[]);
    assert!(chain.hops.is_empty());
    assert!(
        chain
            .stop_above
            .as_ref()
            .is_some_and(|edge| edge.contains("workspace-complete"))
    );
    Ok(())
}

#[test]
fn recursion_stops_at_the_bound() -> Result<(), String> {
    let a = function("src/a.rs", "a", &[("b", "b()")]);
    let b = function("src/b.rs", "b", &[("a", "a()")]);
    let idx = index(vec![a, b]);
    let chain = resolve_chain("a", &idx, true, &[]);
    assert!(
        chain
            .stop_above
            .as_ref()
            .is_some_and(|edge| edge.contains("recursion"))
    );
    Ok(())
}

#[test]
fn multiple_callers_stop_the_binding() -> Result<(), String> {
    let owner = function("src/lib.rs", "helper", &[]);
    let first = function("src/lib.rs", "first", &[("helper", "helper()")]);
    let second = function("src/lib.rs", "second", &[("helper", "helper()")]);
    let idx = index(vec![owner, first, second]);
    let chain = resolve_chain("helper", &idx, true, &[]);
    assert!(chain.hops.is_empty());
    assert!(
        chain
            .stop_above
            .as_ref()
            .is_some_and(|edge| edge.contains("2 callers"))
    );
    Ok(())
}

// #3296 review B1: a method call site (`word.validate()`) shares
// the callee's bare name but is not callee identity — it must
// never bind a hop.
#[test]
fn method_call_sites_never_bind() -> Result<(), String> {
    assert!(!is_direct_call_site("word.validate()", "validate"));
    assert!(!is_direct_call_site("internal::inner(a, b)", "inner"));
    // #3713 review (splitter-occurrence thread): the shared
    // occurrence rule looks past the shadowed `outer_inner(` prefix to
    // the direct `inner(2)` site.
    assert!(is_direct_call_site("outer_inner(inner(2))", "inner"));
    assert!(is_direct_call_site(
        "is_word_start(input, 0)",
        "is_word_start"
    ));
    assert!(is_direct_call_site("let x = helper();", "helper"));
    Ok(())
}

// #8633 Graphite review: the backward bracket scan in
// `method_call_site` must fail closed, never panic or bind a
// variable receiver to an earlier constructed argument.
#[test]
fn method_call_site_unmatched_opener_does_not_panic_or_bind() {
    // Reverse scan reaches the unmatched `(` of `(y` at depth 0.
    assert_eq!(method_call_site("Foo::new(1) + (y.total()", "total"), None);
    assert_eq!(method_call_site("Foo::new(1) + (y.secs()", "secs"), None);
}

#[test]
fn method_call_site_variable_receiver_after_constructed_argument_does_not_bind() {
    // The actual receiver is the variable `p`; the earlier
    // `Parser::new(1)` argument must not earn Constructed credit.
    assert_eq!(
        method_call_site("check(Parser::new(1), p.total())", "total"),
        None
    );
    assert_eq!(
        method_call_site("check(Parser { n: 1 }, p.total())", "total"),
        None
    );
}

#[test]
fn method_call_site_genuine_constructed_receiver_still_binds() {
    for (text, callee, ty) in [
        ("Parser::new(1).total()", "total", "Parser"),
        ("Parser { n: 1 }.total()", "total", "Parser"),
        ("Parser::new(1).secs()", "secs", "Parser"),
    ] {
        assert!(
            matches!(
                method_call_site(text, callee),
                Some((_, MethodReceiver::Constructed(ref found))) if found == ty
            ),
            "{text}"
        );
    }
}

fn one_hop_chain(caller_body: &str) -> HelperChain {
    let mut caller = function("src/lib.rs", "wrapper", &[]);
    caller.body = caller_body.to_string().into();
    HelperChain {
        hops: vec![HelperHop {
            caller,
            call_text: String::new(),
            arguments: Vec::new(),
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified: false,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        }],
        stop_above: None,
    }
}

/// #18017: a method name another type shares is not identity; the receiver's
/// declared type decides whether the test enters the entry.
#[test]
fn method_entry_with_a_shared_name_is_entered_only_through_its_own_receiver_type()
-> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = |receiver_type: &str| {
        format!(
            "pub struct Marks(pub i32);\npub struct Other(pub i32);\nimpl Marks {{\n    pub fn update(&mut self) {{ self.0 += 1; }}\n}}\nimpl Other {{\n    pub fn update(&mut self) {{ self.0 += 2; }}\n}}\n#[test]\nfn enters() {{\n    let mut m: {receiver_type} = {receiver_type}(3);\n    m.update();\n}}\n"
        )
    };
    let entered = |receiver_type: &str| -> Result<bool, String> {
        let facts =
            crate::analysis::syntax::ra::summarize_file_with_parser(&path, &source(receiver_type))?;
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path.clone(), facts)].into_iter().collect(),
            ..Default::default()
        });
        let caller = index
            .functions()
            .iter()
            .find(|item| item.name == "update" && impl_self_type(item).as_deref() == Some("Marks"))
            .ok_or("missing Marks::update")?
            .clone();
        let chain = HelperChain {
            hops: vec![HelperHop {
                caller,
                call_text: String::new(),
                arguments: Vec::new(),
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            }],
            stop_above: None,
        };
        let test = index.tests().iter().next().ok_or("missing test")?;
        Ok(test_calls_method_entry(&index, test, &chain))
    };
    assert!(entered("Marks")?);
    assert!(!entered("Other")?);
    Ok(())
}

#[test]
fn method_entry_checks_only_the_prefix_the_test_enters() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub struct Pool {}\nimpl Pool {\n    pub fn grow(&mut self) -> usize { 1 }\n}\npub fn above() {}\n#[test]\nfn enters_lower() {\n    let mut pool = Pool {};\n    assert_eq!(pool.grow(), 1);\n}\n";
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    let hop = |name, module_qualified| -> Result<HelperHop, String> {
        Ok(HelperHop {
            caller: index
                .functions()
                .iter()
                .find(|item| item.name == name)
                .ok_or_else(|| format!("missing caller {name}"))?
                .clone(),
            call_text: String::new(),
            arguments: Vec::new(),
            receiver: None,
            through_macro: false,
            multi_site: false,
            module_qualified,
            crate_qualifier: None,
            transparent_macros_rebound: false,
            verified_macro_roots: Vec::new(),
            diverging_handlers: Vec::new(),
        })
    };
    // Exercise the entry consumer directly: production chain selection may
    // prune an unused upper caller before this boundary is reached.
    let mut chain = HelperChain {
        hops: vec![hop("grow", false)?, hop("above", true)?],
        stop_above: None,
    };
    let test = index.tests().iter().next().ok_or("missing test")?;
    assert!(test_calls_method_entry(&index, test, &chain));
    chain.hops[0].module_qualified = true;
    assert!(!test_calls_method_entry(&index, test, &chain));
    Ok(())
}

// #10284 review: keyword-prefixed negation is not a macro, while a
// user macro stays opaque with or without space before its `!`.
#[test]
fn opaque_macro_detection_separates_keywords_from_macro_paths() {
    for body in [
        "if !(a && b) { 1 } else { 0 }",
        "return !(flag);",
        "while !(done) {}",
        "let same = a != b;",
        "assert_eq!(a, b); write!(out, \"x\"); vec![1]",
        "let s = \"bail!(x)\"; // bail!(x)",
    ] {
        assert!(!caller_invokes_opaque_macro(body, false), "{body}");
    }
    for body in [
        "bail!(x);",
        "bail ! (x);",
        "bail !\n{ x };",
        "crate::m::bail![x];",
        // #10351 review: a bare logging name may be a crate's own
        // early-returning macro, and a path root may be a crate alias
        // (`use crate as tracing;`), so no path-qualified macro is
        // trusted.
        "info!(qty);",
        "helpers::info!(qty);",
        "tracing::info!(qty);",
        "log::warn!(qty);",
        "std::println!(\"x\");",
        // #10351 review: spacing, comments and raw identifiers do not
        // turn a qualified path into a bare trusted name.
        "dep :: println!(qty);",
        "dep::r#println!(qty);",
        "dep /* c */ :: r#println ! (qty);",
        "::println!(qty);",
        // #10351 review: a non-ASCII identifier is one token, not its
        // ASCII tail.
        "éprintln!(qty);",
        "r#éprintln!(qty);",
        "dep::éprintln!(qty);",
        // #10351 review: U+200E/U+200F are Rust whitespace, so they
        // neither cut a qualified path nor hide an invocation.
        "dep::\u{200E} println!(qty);",
        "dep\u{200F}::println!(qty);",
        "bail_at_ten!\u{200E}(qty);",
        "bail_at_ten\u{200F}!(qty);",
    ] {
        assert!(caller_invokes_opaque_macro(body, false), "{body}");
    }
    // Once any file rebinds a standard name, no bare macro is trusted.
    assert!(caller_invokes_opaque_macro("println!(\"x\");", true));
    assert!(!caller_invokes_opaque_macro("let same = a != b;", true));
    assert!(!caller_invokes_opaque_macro("r#println!(\"x\");", false));
    assert_eq!(macro_path_before("x; éprintln"), (vec!["éprintln"], false));
    assert_eq!(
        macro_path_before("x; dep    :: r#m "),
        (vec!["dep", "r#m"], false)
    );
    assert!(caller_invokes_opaque_macro("r#if!(x);", false));
    assert_eq!(macro_path_before("x; :: m"), (vec!["m"], true));
    assert_eq!(macro_path_before("let s = a"), (vec!["a"], false));
    assert_eq!(macro_path_before("(a) "), (Vec::<&str>::new(), false));
}

#[test]
fn transparent_macro_scan_reuses_index_authority_and_invalidates() {
    let mut index = RustIndex::default();
    let path = PathBuf::from("src/lib.rs");
    let insert = |index: &mut RustIndex, source: &str| {
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                ..Default::default()
            },
        );
    };
    insert(&mut index, "pub fn safe() {}\n");
    assert!(!transparent_macro_name_rebound("safe();", &index));
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    for _ in 0..8 {
        assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    }
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    let cloned = index.clone();
    assert!(!transparent_macro_name_rebound(
        "println!(\"ok\");",
        &cloned
    ));
    assert_eq!(
        cloned
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    insert(&mut index, "macro_rules! println { ($($t:tt)*) => {} }\n");
    assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    let file = index.file_data_mut(&path);
    assert!(file.is_some());
    if let Some(file) = file {
        file.source = "pub fn safe() {}\n".into();
    }
    assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        2
    );
    insert(&mut index, "use foreign::*;\n");
    assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
    assert_eq!(
        transparent_macro_name_rebound_uncached(&index),
        transparent_macro_name_rebound("println!(\"ok\");", &index)
    );
    let before_scope = index
        .call_identity_memos
        .transparent_macro_scans
        .load(std::sync::atomic::Ordering::Relaxed);
    index.macro_owned_crates.insert("foreign".to_string());
    assert_eq!(
        transparent_macro_name_rebound_uncached(&index),
        transparent_macro_name_rebound("println!(\"ok\");", &index)
    );
    assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        before_scope + 1
    );
    let before_manifest = index
        .call_identity_memos
        .transparent_macro_scans
        .load(std::sync::atomic::Ordering::Relaxed);
    index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::default();
    assert_eq!(
        transparent_macro_name_rebound_uncached(&index),
        transparent_macro_name_rebound("println!(\"ok\");", &index)
    );
    assert_eq!(
        index
            .call_identity_memos
            .transparent_macro_scans
            .load(std::sync::atomic::Ordering::Relaxed),
        before_manifest + 1
    );
}

#[test]
fn transparent_macro_scan_concurrent_calls_preserve_uncached_answer() -> Result<(), String> {
    let mut index = RustIndex::default();
    let path = PathBuf::from("src/lib.rs");
    index.insert_file_only(
        path.clone(),
        FileFacts {
            path,
            source: "macro_rules! println { ($($t:tt)*) => {} }\n".into(),
            ..Default::default()
        },
    );
    std::thread::scope(|scope| -> Result<(), String> {
        let mut handles = Vec::new();
        for _ in 0..8 {
            let index = &index;
            handles.push(scope.spawn(move || {
                assert!(transparent_macro_name_rebound("println!(\"ok\");", index));
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|error| format!("macro scan worker panicked: {error:?}"))?;
        }
        Ok(())
    })?;
    assert!(transparent_macro_name_rebound_uncached(&index));
    let scans = index
        .call_identity_memos
        .transparent_macro_scans
        .load(std::sync::atomic::Ordering::Relaxed);
    assert!((1..=8).contains(&scans));
    Ok(())
}

#[test]
fn transparent_macro_scan_respects_replaced_and_poisoned_manifest_authority() -> Result<(), String>
{
    let root = std::env::temp_dir().join(format!(
        "ripr-transparent-macro-manifest-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let manifest = root.join("Cargo.toml");
    let plain = "[package]\nname='demo'\nversion='0.0.0'\n";
    let shadow = "[package]\nname='demo'\nversion='0.0.0'\n[dependencies]\nstd='1'\n";
    std::fs::write(&manifest, plain).map_err(|error| error.to_string())?;
    let mut index = RustIndex::default();
    let path = PathBuf::from("src/lib.rs");
    index.insert_file_only(
        path.clone(),
        FileFacts {
            path,
            source: "use std::prelude::v1::*;\n".into(),
            ..Default::default()
        },
    );
    assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
    index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
    assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    index.drop_in_manifests.poison_verdict_cache_for_test();
    std::fs::write(&manifest, shadow).map_err(|error| error.to_string())?;
    assert!(transparent_macro_name_rebound("println!(\"ok\");", &index));
    assert_eq!(
        transparent_macro_name_rebound_uncached(&index),
        transparent_macro_name_rebound("println!(\"ok\");", &index)
    );
    std::fs::write(&manifest, plain).map_err(|error| error.to_string())?;
    assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn transparent_macro_scan_waits_for_concurrent_verifier_poison() -> Result<(), String> {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;
    let root = std::env::temp_dir().join(format!(
        "ripr-transparent-concurrent-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let manifest = root.join("Cargo.toml");
    std::fs::write(&manifest, "[package]\nname='demo'\nversion='0.0.0'\n")
        .map_err(|error| error.to_string())?;
    let mut index = RustIndex::default();
    let path = PathBuf::from("src/lib.rs");
    index.insert_file_only(
        path.clone(),
        FileFacts {
            path,
            source: "use std::prelude::v1::*;\n".into(),
            ..Default::default()
        },
    );
    index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
    assert!(!transparent_macro_name_rebound("println!(\"ok\");", &index));
    std::thread::scope(|scope| -> Result<(), String> {
        let (locked_tx, locked_rx) = mpsc::sync_channel(0);
        let (release_tx, release_rx) = mpsc::sync_channel(0);
        let authority = index.drop_in_manifests.clone();
        let poisoner = scope.spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                authority.hold_and_poison_standard_root_for_test(locked_tx, release_rx);
            }));
        });
        locked_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        let (attempt_tx, attempt_rx) = mpsc::sync_channel(0);
        if !index
            .drop_in_manifests
            .notify_before_standard_lock_for_test(attempt_tx)
        {
            let _ = release_tx.send(());
            return Err("could not arm verifier lock hook".to_string());
        }
        let (result_tx, result_rx) = mpsc::sync_channel(1);
        let reader_index = &index;
        let reader = scope.spawn(move || {
            let _ = result_tx.send(transparent_macro_name_rebound(
                "println!(\"ok\");",
                reader_index,
            ));
        });
        if let Err(error) = attempt_rx.recv_timeout(Duration::from_secs(5)) {
            let _ = release_tx.send(());
            return Err(error.to_string());
        }
        let early = result_rx.recv_timeout(Duration::from_millis(100));
        let blocked = matches!(early, Err(RecvTimeoutError::Timeout));
        let write_result = std::fs::write(
            &manifest,
            "[package]\nname='demo'\nversion='0.0.0'\n[dependencies]\nstd='1'\n",
        );
        let release_result = release_tx.send(());
        write_result.map_err(|error| error.to_string())?;
        release_result.map_err(|error| error.to_string())?;
        let result = match early {
            Ok(value) => value,
            Err(RecvTimeoutError::Timeout) => result_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|error| error.to_string())?,
            Err(error) => return Err(error.to_string()),
        };
        poisoner
            .join()
            .map_err(|error| format!("manifest poisoner panicked: {error:?}"))?;
        reader
            .join()
            .map_err(|error| format!("manifest reader panicked: {error:?}"))?;
        assert!(
            blocked,
            "cached lookup returned while verifier lock was held"
        );
        assert!(
            result,
            "poisoned verifier must recompute the changed manifest verdict"
        );
        Ok(())
    })?;
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

// #10357 item 3: literal/bool std macros (`cfg!`, `line!`, …) expand with
// no `return`, but were missing from the transparent allowlist.
#[test]
fn transparent_std_macros_include_cfg_and_line_literals() -> Result<(), String> {
    use crate::analysis::facts::OwnedRustIndex;
    for body in [
        "let _d = cfg!(debug_assertions); if is_bulk(qty) { 5 } else { 0 }",
        "let _here = line!(); if is_bulk(qty) { 5 } else { 0 }",
        "file!(); column!(); module_path!(); if is_bulk(qty) { 5 } else { 0 }",
        "let _n = env!(\"CARGO_PKG_NAME\"); if is_bulk(qty) { 5 } else { 0 }",
        "let _x = option_env!(\"X\"); if is_bulk(qty) { 5 } else { 0 }",
        "let _t = include_str!(\"t.txt\"); if is_bulk(qty) { 5 } else { 0 }",
        "let _b = include_bytes!(\"b.bin\"); if is_bulk(qty) { 5 } else { 0 }",
    ] {
        assert!(
            !caller_invokes_opaque_macro(body, false),
            "expected transparent: {body}"
        );
    }
    for body in [
        "std::env!(\"X\"); if is_bulk(qty) { 5 } else { 0 }",
        "core::cfg!(debug_assertions); if is_bulk(qty) { 5 } else { 0 }",
        "std::line!(); if is_bulk(qty) { 5 } else { 0 }",
        "std::include_str!(\"t.txt\"); if is_bulk(qty) { 5 } else { 0 }",
    ] {
        assert!(
            caller_invokes_opaque_macro(body, false),
            "expected opaque: {body}"
        );
    }
    let path = PathBuf::from("src/lib.rs");
    let source = "macro_rules! cfg { () => { true }; }\npub fn w(qty: u32) -> u32 { cfg!(); if qty > 1 { 5 } else { 0 } }\n";
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    if !transparent_macro_name_rebound("cfg!();", &index) {
        return Err(
            "stop condition: rebinding scan must detect local macro_rules! cfg (#10357)"
                .to_string(),
        );
    }
    assert!(
        caller_invokes_opaque_macro("cfg!(); if is_bulk(qty) { 5 } else { 0 }", true),
        "rebound cfg must stay opaque"
    );
    Ok(())
}

/// #16388 item 2: a body-scoped name joins the rebinding scan only when
/// the caller invokes it bare, in any spelling. The word in a string, a
/// comment or a longer name leaves a local `anyhow` definition unread.
#[test]
fn a_body_scoped_name_joins_the_scan_only_when_invoked_bare() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "macro_rules! anyhow { ($($t:tt)*) => { 0 }; }\npub fn w(qty: u32) -> u32 { if qty > 1 { 5 } else { 0 } }\n";
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(path, facts)].into_iter().collect(),
        ..Default::default()
    });
    for body in [
        "let _ = anyhow!(\"qty {qty}\");",
        "let _ = anyhow ! (qty);",
        "let _ = r#anyhow!(qty);",
        "println!(\"{}\", anyhow!(qty));",
    ] {
        assert!(transparent_macro_name_rebound(body, &index), "{body}");
    }
    for body in [
        "println!(\"anyhow error {qty}\");",
        "// anyhow!(qty)\nprintln!(\"{qty}\");",
        "let anyhow_count = 1; println!(\"{anyhow_count}\");",
        "let _ = my_anyhow!(qty);",
    ] {
        assert!(!transparent_macro_name_rebound(body, &index), "{body}");
    }
    Ok(())
}

// #6694 / #6672: an exact oracle on the wrapper's result stands for the
// helper's result only when the wrapper hands that result to its return.
#[test]
fn chain_forwards_owner_result_accepts_tail_call_and_if_condition() {
    for body in [
        "pub fn capped_score(value: u32) -> u32 {\n    capped(value, 10)\n}",
        "pub fn order_discount(qty: u32) -> u32 {\n    if is_bulk(qty) {\n        5\n    } else {\n        0\n    }\n}",
        "pub fn order_discount(qty: u32) -> u32 {\n    // a comment; with a semicolon\n    if !is_bulk(qty) { 0 } else { 5 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    let _unused = 3;\n    capped(qty, 10)\n}",
        // #10284 controls: unshadowed bare standard macros expand to no
        // `return` of their own, and a `!=` is not a macro.
        "pub fn w(qty: u32) -> u32 {\n    println!(\"{qty}\");\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    debug_assert!(qty != 0);\n    if !is_bulk(qty) { 0 } else { 5 }\n}",
        // Controls for the value comparison: distinct values forward.
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 05 } else { 6 }\n}",
        "pub fn w(qty: u32) -> &str {\n    if is_bulk(qty) { \"b\" } else { \"a\" }\n}",
    ] {
        let callee = if body.contains("is_bulk") {
            "is_bulk"
        } else {
            "capped"
        };
        assert!(
            chain_forwards_owner_result(callee, &one_hop_chain(body)),
            "{body}"
        );
    }
}

#[test]
fn chain_forwards_owner_result_refuses_shapes_that_drop_or_transform_the_result() {
    for body in [
        // discarded result
        "pub fn w(qty: u32) -> u32 {\n    let _ = is_bulk(qty);\n    5\n}",
        "pub fn w(qty: u32) -> u32 {\n    is_bulk(qty);\n    5\n}",
        // let-bound result (not followed in V1)
        "pub fn w(qty: u32) -> u32 {\n    let bulk = is_bulk(qty);\n    if bulk { 5 } else { 0 }\n}",
        // the call sits in one branch, behind another condition
        "pub fn w(qty: u32) -> bool {\n    if qty == 10 { true } else { is_bulk(qty) }\n}",
        // equal branches never reveal the helper's result
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 5 }\n}",
        // #6780 review round 2: equal by value, distinct by text
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 05 } else { 5 }\n}",
        "pub fn w(qty: u32) -> &str {\n    if is_bulk(qty) { \"\\x61\" } else { \"a\" }\n}",
        // compound condition
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) && qty > 99 { 5 } else { 0 }\n}",
        // else-if chain
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else if qty > 3 { 1 } else { 0 }\n}",
        // arithmetic on the result
        "pub fn w(qty: u32) -> bool {\n    is_bulk(qty) || true\n}",
        // early exit before the tail
        "pub fn w(qty: u32) -> bool {\n    if qty == 10 { return true; }\n    is_bulk(qty)\n}",
        "pub fn w(qty: u32) -> Option<bool> {\n    let q = Some(qty)?;\n    Some(is_bulk(q))\n}",
        // method call with the same name is not the hop
        "pub fn w(qty: u32) -> bool {\n    self.is_bulk(qty)\n}",
        // #10284: a local binding shadows the callee
        "pub fn w(qty: u32) -> u32 {\n    let is_bulk = |_q: u32| true;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        // #10284: a user macro may hide an early `return`
        "pub fn w(qty: u32) -> u32 {\n    bail_at_ten!(qty);\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    crate::bail![qty];\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    bail_at_ten ! (qty);\n    if is_bulk(qty) { 5 } else { 0 }\n}",
    ] {
        assert!(
            !chain_forwards_owner_result("is_bulk", &one_hop_chain(body)),
            "{body}"
        );
    }
    assert!(!chain_forwards_owner_result(
        "is_bulk",
        &HelperChain {
            hops: Vec::new(),
            stop_above: None,
        }
    ));
}

// #6780 review B1 / B3: rebinding the forwarded parameter or a computed
// branch value refuses forwarding.
#[test]
fn chain_forwards_owner_result_refuses_rebinding_and_computed_branches() {
    let chain_with_args = |body: &str| {
        let mut chain = one_hop_chain(body);
        if let Some(hop) = chain.hops.first_mut() {
            hop.arguments = vec!["qty".to_string()];
        }
        chain
    };
    assert!(chain_forwards_owner_result(
        "is_bulk",
        &chain_with_args("pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { 5 } else { 0 }\n}")
    ));
    assert!(chain_forwards_owner_result(
        "is_bulk",
        &chain_with_args(
            "pub fn w(qty: u32) -> u32 {\n    use std::collections::HashMap;\n    if is_bulk(qty) { 5 } else { 0 }\n}"
        )
    ));
    for body in [
        "pub fn w(qty: u32) -> u32 {\n    let qty = qty * 2;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(mut qty: u32) -> u32 {\n    qty = qty + 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(mut qty: u32) -> u32 {\n    qty <<= 1;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { qty / 2 } else { 5 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    if is_bulk(qty) { FIVE } else { 0 }\n}",
        // #10357 item 2: non-`let` callee shadowing inside the wrapper.
        "pub fn w(qty: u32) -> u32 {\n    fn is_bulk(_: u32) -> bool { true }\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    static is_bulk: fn(u32) -> bool = |_| true;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
        "pub fn w(qty: u32) -> u32 {\n    use other::is_bulk;\n    if is_bulk(qty) { 5 } else { 0 }\n}",
    ] {
        assert!(
            !chain_forwards_owner_result("is_bulk", &chain_with_args(body)),
            "{body}"
        );
    }
}

// #16420: a bare logging macro is transparent only on the hop path,
// with no rebinding, and with the callee outside its arguments.
#[test]
fn a_bare_logging_macro_needs_the_hop_check_and_clean_arguments() {
    let opaque = |body: &str, rebound: bool| {
        macro_invocation_is_unestablished(
            body,
            rebound,
            TRANSPARENT_STD_MACROS,
            Some((&[], "is_bulk")),
        )
    };
    assert!(!opaque("info!(\"order {qty}\"); is_bulk(qty)", false));
    assert!(!opaque("r#warn!(qty, \"order\"); is_bulk(qty)", false));
    assert!(opaque("info!(\"bulk {}\", is_bulk(qty));", false));
    assert!(opaque("error!(\"order\"); is_bulk(qty)", true));
    assert!(caller_invokes_opaque_macro("info!(\"order\");", false));
    assert!(invokes_bare_macro("info ! (\"order\")", "info"));
    assert!(invokes_bare_macro("r#info!(\"order\")", "info"));
    assert!(!invokes_bare_macro("tracing::info!(\"order\")", "info"));
    assert!(!invokes_bare_macro("let e = \"info!(x)\";", "info"));
    assert!(!invokes_bare_macro(
        "information!(x); let info = 1;",
        "info"
    ));
}

#[test]
fn caller_rebinds_parameter_finds_patterns_and_assignments() {
    for body in [
        "fn w(qty: u32) -> u32 { let qty = 2; qty }",
        "fn w(qty: u32) -> u32 { let (a, qty) = (1, 2); qty }",
        "fn w(mut qty: u32) -> u32 { qty -= 1; qty }",
        "fn w(qty: u32) -> u32 { for qty in 0..3 {} 1 }",
        "fn w(qty: Option<u32>) -> u32 { match qty { Some(qty) => qty, None => 0 } }",
        "fn w(qty: u32) -> u32 { [1].iter().map(|qty| qty + 1).sum() }",
        "fn w(qty: u32) -> u32 { match qty { n @ 1..=3 => n, qty @ _ => qty } }",
        // A guarded arm whose pattern binds the parameter still rebinds.
        "fn w(qty: Option<u32>) -> u32 { match qty { Some(qty) if qty > 3 => qty, _ => 0 } }",
        "fn w(qty: Line) -> u32 { match qty { Line { qty } => qty } }",
        "fn w(qty: u32, n: Line) -> u32 { match n { Line { qty, .. } if qty > 1 => qty, _ => 0 } }",
        // #6780 review round 2: a comma-less block arm before the
        // binding arm must not hide `Some(qty)`.
        "fn w(qty: Option<u32>, f: bool) -> bool { match qty { None => if f { 1 } else { 2 } Some(qty) => is_bulk(qty) } }",
        // #16406 review: a pattern macro may bind the parameter, and a
        // macro whose tokens hold an arm stays on the lexical scan.
        "fn w(qty: u32) -> bool { match Some(qty + 1) { bind!(qty) => is_bulk(qty), None => false } }",
        "fn w(qty: u32) -> u32 { let _t = arms! { 0 => {\n qty + 1\n }\n Some(qty) => 0 }; 1 }",
    ] {
        assert!(caller_rebinds_parameter(body, "qty"), "{body}");
    }
    // #16406 review: a raw-identifier parameter spelled `r#qty` in the
    // signature is rebound by an arm pattern spelled `r#qty`.
    let raw = "fn w(r#qty: u32) -> bool { match Some(r#qty + 1) { Some(r#qty) => is_bulk(r#qty), None => false } }";
    assert!(caller_rebinds_parameter(raw, "r#qty"), "{raw}");
    assert!(match_arm_patterns_bind(raw, "r#qty") == Some(true), "{raw}");
    for body in [
        "fn w(qty: u32) -> u32 { if is_bulk(qty) { 5 } else { 0 } }",
        "fn w(qty: u32) -> bool { qty <= 3 || qty == 9 || qty >= 7 }",
        "fn w(qty: u32) -> u32 { let other = qty + 1; other }",
        // CodeRabbit (#6780): a match guard only reads the parameter.
        "fn w(qty: u32, n: u32) -> u32 { match n { n if n > qty => 1, _ => 0 } }",
        "fn w(qty: u32, n: u32) -> u32 { match n { 0 => 0, m if is_bulk(qty) => m, _ => 1 } }",
        // A guard-like word inside the pattern is not a guard.
        "fn w(qty: u32, n: Diff) -> u32 { match n { Diff { iff } if iff > qty => 1, _ => 0 } }",
        // #6780 review round 3: a comma-less block arm (rustfmt's
        // layout) that never names the parameter is not a rebinding.
        "fn w(qty: u32, n: Option<u32>, f: bool) -> u32 { let k = is_bulk(qty); match n { None => {\n if f { 1 } else { 2 }\n }\n Some(m) => m, } }",
        // #10357 item 4: a comma-less block arm that only reads the
        // parameter does not rebind it for the arms after it.
        "fn w(qty: u32, n: u32) -> u32 { let _t = match n { 0 => {\n qty + 1\n }\n _ => 0, }; if is_bulk(qty) { 5 } else { 0 } }",
        // #16406 review: an arrow inside a log string is not an arm.
        "fn w(qty: u32, n: u32) -> u32 { println!(\"qty => {qty}\"); let _t = match n { 0 => {\n qty + 1\n }\n _ => 0, }; if is_bulk(qty) { 5 } else { 0 } }",
    ] {
        assert!(!caller_rebinds_parameter(body, "qty"), "{body}");
    }
}

// #6780 round 5: the lexical fallback path of `test_call_is_shadowed`
// (the test's file is absent from the index, so no parser facts exist).
#[test]
fn test_call_is_shadowed_on_the_lexical_fallback_path() {
    let wrapper = function("src/lib.rs", "order_discount", &[]);
    let idx = index(vec![wrapper.clone()]);
    let mut test = test_summary_calling("order_discount", "order_discount(10)");
    test.start_line = 10;
    test.end_line = 14;
    assert!(test.nested_fn_names.is_empty() && test.let_bindings.is_empty());
    test.body = "{\n    assert_eq!(order_discount(9), 0);\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
    assert!(idx.files().get(&test.file).is_none(), "fallback path only");
    // The binding on body line 2 shadows the call on line 3, not line 1.
    assert!(test_call_is_shadowed(&idx, &test, "order_discount", 13));
    assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
    // A hoisted nested fn shadows every line.
    test.body =
        "{\n    assert_eq!(order_discount(10), 5);\n    fn order_discount(_: u32) -> u32 { 5 }\n}"
            .into();
    assert!(test_call_is_shadowed(&idx, &test, "order_discount", 11));
    // A renamed import shadows; a plain body does not.
    test.body = "{\n    use crate::other::fake as order_discount;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
    assert!(test_call_is_shadowed(&idx, &test, "order_discount", 12));
    test.body = "{\n    assert_eq!(order_discount(10), 5);\n}".into();
    assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
    // A second workspace function of the same name: not unique.
    let mut twin = wrapper;
    twin.file = PathBuf::from("src/tests.rs");
    let twins = index(vec![function("src/lib.rs", "order_discount", &[]), twin]);
    assert!(test_call_is_shadowed(&twins, &test, "order_discount", 11));
}

// #7985: the shared import gate also treats a macro that may define the
// callee's name as a shadow, on the helper-hop path too.
#[test]
fn test_call_is_shadowed_by_a_macro_defined_same_named_fn() {
    let wrapper = function("src/lib.rs", "order_discount", &[]);
    let idx = index(vec![wrapper]);
    let mut test = test_summary_calling("order_discount", "order_discount(10)");
    test.start_line = 10;
    test.end_line = 14;
    // The macro names the fn through its `$n:ident` binder, so neither
    // `fn order_discount` nor a `let` appears in the body: only the
    // macro rule can shadow the call, not the lexical body scan.
    let shadow = "macro_rules! make {\n    ($n:ident) => { fn $n(_: u32) -> u32 { 5 } };\n}\nmake!(order_discount);\n";
    let tail = "fn t() {\n    assert_eq!(order_discount(10), 5);\n}";
    test.body = format!("{shadow}{tail}").into();
    assert!(idx.files().get(&test.file).is_none(), "fallback path only");
    assert!(test_call_is_shadowed(&idx, &test, "order_discount", 11));
    // Control: the same macro defining another name leaves the call
    // unshadowed through the same entry point.
    test.body = format!(
        "{}{tail}",
        shadow.replace("make!(order_discount)", "make!(other_name)")
    )
    .into();
    assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 11));
}

// #7088: memoized uniqueness and import defeat must match the direct
// checks and stay stable across call lines on the same test/callee.
#[test]
fn test_call_is_shadowed_memo_matches_uncached_uniqueness_and_import() {
    let wrapper = function("src/lib.rs", "order_discount", &[]);
    let idx = index(vec![wrapper.clone()]);
    let mut test = test_summary_calling("order_discount", "order_discount(10)");
    test.start_line = 10;
    test.body = "{\n    assert_eq!(order_discount(9), 0);\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(10), 5);\n}"
            .into();
    let uncached = |line: usize| {
        let source = test.body.as_str();
        let import_defeat = {
            let renamed_import = crate::analysis::classify::reveal::flattened_use_paths(source)
                .iter()
                .any(|import| {
                    import.alias.as_deref() == Some("order_discount")
                        && import.path.rsplit("::").next() != Some("order_discount")
                });
            renamed_import
                || crate::analysis::classify::reveal::file_imports_foreign_callee_name(
                    source,
                    "order_discount",
                    &idx.package_names,
                )
        };
        !callee_is_unique("order_discount", &idx)
            || import_defeat
            || test_body_shadows_name(&idx, &test, "order_discount", line)
    };
    let _scope = crate::analysis::syntax::run_memo::enter();
    for line in [11_usize, 13] {
        assert_eq!(
            test_call_is_shadowed(&idx, &test, "order_discount", line),
            uncached(line)
        );
    }
    let mut twin = wrapper;
    twin.file = PathBuf::from("src/tests.rs");
    let twins = index(vec![function("src/lib.rs", "order_discount", &[]), twin]);
    assert!(test_call_is_shadowed(&twins, &test, "order_discount", 11));
    assert!(!callee_is_unique("order_discount", &twins));
    let raw = function("src/other.rs", "r#order_discount", &[]);
    let raw_only = index(vec![raw.clone()]);
    assert!(callee_is_unique("r#order_discount", &raw_only));
    assert!(!callee_is_unique("order_discount", &raw_only));
    let twins = index(vec![function("src/lib.rs", "order_discount", &[]), raw]);
    assert!(!callee_is_unique("order_discount", &twins));
    assert!(!callee_is_unique("r#order_discount", &twins));
}

// #7088 review: a memo scope must not outlive a membership change of the
// index it answered for.
#[test]
fn callee_is_unique_cached_tracks_membership_changes_within_a_scope() {
    let mut idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
    let _scope = crate::analysis::syntax::run_memo::enter();
    assert!(callee_is_unique_cached("order_discount", &idx));
    idx.push_function(function("src/tests.rs", "order_discount", &[]));
    assert!(!callee_is_unique("order_discount", &idx));
    assert!(
        !callee_is_unique_cached("order_discount", &idx),
        "a same-named function pushed after the first answer makes the callee ambiguous"
    );
}

// #7088 review: an imported (renamed) callee must stay defeated through
// the memo, not only the no-import case.
#[test]
fn test_call_is_shadowed_memo_keeps_a_renamed_import_defeated() {
    let idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
    let mut test = test_summary_calling("order_discount", "order_discount(10)");
    test.body =
        "use other::compute as order_discount;\nfn t() {\n    order_discount(10);\n}\n".into();
    let _scope = crate::analysis::syntax::run_memo::enter();
    for line in [2_usize, 3] {
        assert!(
            test_call_is_shadowed(&idx, &test, "order_discount", line),
            "renamed import defeats the call on line {line}"
        );
    }
}

// #7088: import defeat and uniqueness are call-line-independent; only the
// body shadow check varies by line.
#[test]
fn test_call_is_shadowed_reuses_import_and_uniqueness_across_call_lines() {
    let source = concat!(
        "macro_rules! unused { () => {}; }\n",
        "fn t() {\n    order_discount(1);\n    order_discount(2);\n}\n",
    );
    let idx = index(vec![function("src/lib.rs", "order_discount", &[])]);
    let mut test = test_summary_calling("order_discount", "order_discount(1)");
    test.body = source.into();
    assert!(idx.files().get(&test.file).is_none(), "fallback path only");
    let scans = || super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
    let _scope = crate::analysis::syntax::run_memo::enter();
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    // The import answer is call-line independent: the first ask pays the
    // scan, every later ask (here through the shadow check, per call
    // line) reads the memo.
    let imported = source_imports_foreign_entry(&idx, source, "order_discount");
    assert!(!imported);
    assert!(scans() >= 1, "the first import ask scans the source");
    assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 4));
    assert!(!test_call_is_shadowed(&idx, &test, "order_discount", 5));
    let after_calls = scans();
    assert!(!source_imports_foreign_entry(
        &idx,
        source,
        "order_discount"
    ));
    assert_eq!(
        scans(),
        after_calls,
        "a repeated import ask reuses the memoized answer"
    );
    for _ in 0..3 {
        assert!(callee_is_unique_cached("order_discount", &idx));
    }
}

// #6780 review round 3: the abstention applies only when every
// owner-reaching relation is the chain; one direct owner call lifts it.
#[test]
fn helper_only_reach_requires_chain_relations_without_a_direct_call() {
    let helper = test_summary_calling("entry", "entry(10)");
    let direct = test_summary_calling("is_bulk", "is_bulk(10)");
    let near = test_summary_calling("other", "other(1)");
    assert!(helper_only_reach(&[(
        &helper,
        RelationReason::HelperOwnerCall
    )]));
    assert!(helper_only_reach(&[
        (&helper, RelationReason::HelperOwnerCall),
        (&near, RelationReason::SameTestFile),
    ]));
    assert!(!helper_only_reach(&[
        (&helper, RelationReason::HelperOwnerCall),
        (&direct, RelationReason::DirectOwnerCall),
    ]));
    assert!(!helper_only_reach(&[
        (&direct, RelationReason::DirectOwnerCall),
        (&helper, RelationReason::HelperOwnerCall),
    ]));
    assert!(!helper_only_reach(&[(
        &direct,
        RelationReason::DirectOwnerCall
    )]));
    assert!(!helper_only_reach(&[(&near, RelationReason::SameTestFile)]));
    assert!(!helper_only_reach(&[]));
}

/// #11248: the carried value must reach the result unmerged.
#[test]
fn carried_value_must_stay_injective() {
    let ok = |body: &str| carried_value_stays_injective(body, "base");
    assert!(ok("fn f() -> String {\n    format!(\"{}\", base())\n}"));
    assert!(ok("fn f() -> String {\n    base().to_string()\n}"));
    assert!(ok(
        "fn f(x: &str) -> String {\n    format!(\"{}{}\", &x, base())\n}"
    ));
    // A bitwise and collapses the value; so does nesting the callee.
    assert!(!ok(
        "fn f() -> String {\n    format!(\"{}\", base() & 1)\n}"
    ));
    assert!(!ok(
        "fn f(mask: u32) -> String {\n    format!(\"{}\", base() & mask)\n}"
    ));
    assert!(!ok("fn f() -> String {\n    base(base(1)).to_string()\n}"));
    // A parameter named like a method is not that method.
    assert!(!ok(
        "fn f(len: usize) -> String {\n    format!(\"{}{}\", len, base().len())\n}"
    ));
}

/// #11248: only a plain `{}` placeholder keeps the whole interpolated value.
#[test]
fn format_data_forwarding_needs_plain_placeholders() {
    let body =
        |literal: &str| format!("fn banner() -> String {{\n    format!({literal}, title())\n}}");
    assert!(format_placeholders_are_plain(&body("\"[{}]\"")));
    assert!(format_placeholders_are_plain(&body("\"{{}} {}\"")));
    for spec in [
        "\"{:.1}\"",
        "\"{:?}\"",
        "\"{:>5}\"",
        "\"{:x}\"",
        "\"{0}\"",
        "\"{name}\"",
    ] {
        assert!(!format_placeholders_are_plain(&body(spec)), "{spec}");
    }
}

#[test]
fn chain_forwards_owner_result_checks_every_hop() {
    let mut lower = function("src/lib.rs", "middle", &[]);
    lower.body = "fn middle(qty: u32) -> bool {\n    is_bulk(qty)\n}"
        .to_string()
        .into();
    let mut upper = function("src/lib.rs", "entry", &[]);
    upper.body = "pub fn entry(qty: u32) -> u32 {\n    if middle(qty) { 5 } else { 0 }\n}"
        .to_string()
        .into();
    let hop = |caller: FunctionSummary| HelperHop {
        caller,
        call_text: String::new(),
        arguments: Vec::new(),
        receiver: None,
        through_macro: false,
        multi_site: false,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: false,
        verified_macro_roots: Vec::new(),
        diverging_handlers: Vec::new(),
    };
    let chain = HelperChain {
        hops: vec![hop(lower.clone()), hop(upper)],
        stop_above: None,
    };
    assert!(chain_forwards_owner_result("is_bulk", &chain));
    let mut dropping = function("src/lib.rs", "entry", &[]);
    dropping.body = "pub fn entry(qty: u32) -> u32 {\n    let _ = middle(qty);\n    5\n}"
        .to_string()
        .into();
    let chain = HelperChain {
        hops: vec![hop(lower), hop(dropping)],
        stop_above: None,
    };
    assert!(!chain_forwards_owner_result("is_bulk", &chain));
    // #6780 review: a test calling only `middle` observes `middle`'s
    // forwarded result, so the dropping `entry` above it does not
    // matter; a test calling `entry` (alone or beside one calling
    // `middle`) still bounds the check at `entry`.
    fn related<'a>(
        tests: &[&'a crate::analysis::facts::TestSummary],
    ) -> Vec<(&'a crate::analysis::facts::TestSummary, RelationReason)> {
        tests
            .iter()
            .map(|test| (*test, RelationReason::HelperOwnerCall))
            .collect()
    }
    let calling = |name: &str, text: &str| {
        let mut test = test_summary_calling(name, text);
        test.name = format!("calls_{name}");
        test
    };
    let middle_test = calling("middle", "assert!(middle(10));");
    let entry_test = calling("entry", "assert_eq!(entry(10), 5);");
    let empty = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex::default());
    assert!(chain_forwards_to_observed_hops(
        "is_bulk",
        &chain,
        &related(&[&middle_test]),
        &empty
    ));
    assert!(!chain_forwards_to_observed_hops(
        "is_bulk",
        &chain,
        &related(&[&entry_test]),
        &empty
    ));
    assert!(!chain_forwards_to_observed_hops(
        "is_bulk",
        &chain,
        &related(&[&middle_test, &entry_test]),
        &empty
    ));
    // A helper-owner-call test whose hop cannot be found checks the
    // whole chain.
    let unknown = calling("other", "assert!(other(10));");
    assert!(!chain_forwards_to_observed_hops(
        "is_bulk",
        &chain,
        &related(&[&middle_test, &unknown]),
        &empty
    ));
}

// #8633 review: a method hop's tail forwards only on the receiver
// the site binding admits. A tail call on a different owner must
// not inherit the bound `self.` hop's credit.
#[test]
fn method_tail_forwarding_binds_to_the_recorded_receiver() {
    let method_chain = |body: &str, call_text: &str| {
        let mut caller = function("src/lib.rs", "total", &[("secs", call_text)]);
        caller.impl_context = FunctionImplContext::Impl {
            self_type: "Parser".to_string(),
        };
        caller.body = body.to_string().into();
        HelperChain {
            hops: vec![HelperHop {
                caller,
                call_text: call_text.to_string(),
                arguments: Vec::new(),
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            }],
            stop_above: None,
        }
    };
    // Same owner through `self`, and through a constructed value of
    // the same type, forwards.
    for body in [
        "fn total(&self) -> u64 {\n    self.secs()\n}",
        "fn total(&self) -> u64 {\n    Parser { n: 1 }.secs()\n}",
    ] {
        assert!(
            chain_forwards_owner_result("secs", &method_chain(body, "self.secs()")),
            "{body}"
        );
    }
    // A different constructed owner in the tail does not forward.
    assert!(!chain_forwards_owner_result(
        "secs",
        &method_chain(
            "fn total(&self) -> u64 {\n    let _bound = self.secs();\n    Other { n: 1 }.secs()\n}",
            "self.secs()"
        )
    ));
}

// #3296 review B2: only whole-token literals bind; an identifier
// like `a2` is never the literal `2`.
#[test]
fn strict_literals_reject_identifiers() -> Result<(), String> {
    assert_eq!(strict_literal("\"ab\"").as_deref(), Some("\"ab\""));
    assert_eq!(strict_literal("'x'").as_deref(), Some("'x'"));
    assert_eq!(strict_literal("42").as_deref(), Some("42"));
    assert_eq!(strict_literal("true").as_deref(), Some("true"));
    assert_eq!(strict_literal("a2"), None);
    assert_eq!(strict_literal("input"), None);
    assert_eq!(strict_literal("input.trim()"), None);
    Ok(())
}

#[test]
fn test_reaches_through_the_entry_hop() -> Result<(), String> {
    let owner = function("src/lib.rs", "is_word_start", &[]);
    let caller = function(
        "src/lib.rs",
        "classify",
        &[("is_word_start", "is_word_start(input, 0)")],
    );
    let idx = index(vec![owner.clone(), caller]);
    let test_calls = vec![CallFact {
        line: 1,
        name: "classify".to_string(),
        text: "classify(\" x\")".to_string().into(),
    }];
    assert!(test_reaches_through_chain(&test_calls, "is_word_start", &idx, true).is_some());
    let unrelated = vec![CallFact {
        line: 1,
        name: "other".to_string(),
        text: "other()".to_string().into(),
    }];
    assert!(test_reaches_through_chain(&unrelated, "is_word_start", &idx, true).is_none());
    Ok(())
}

#[test]
fn helper_return_value_evaluates_identity_tails_and_fails_closed_otherwise() -> Result<(), String> {
    let mut inputs = super::super::value_transfer::ExactInputs::new();
    inputs.insert("input".to_string(), "\" x\"".to_string());
    // An identity closure evaluates through the #3295 families.
    let evaluated = FunctionSummary {
        body: "pub fn first_char(input: &str) -> char {
        let prev = input.chars().next().map_or('?', |c| c);
        prev
    }
    "
        .into(),
        start_line: 1,
        ..function("src/lib.rs", "first_char", &[])
    };
    let empty = RustIndex::default();
    let eval = HelperEval::root(&empty, true);
    match helper_return_value(&evaluated, &inputs, &eval) {
        Some(value) => assert_eq!(value.render(), "' '"),
        None => return Err("expected the identity tail to evaluate".to_string()),
    }
    // A non-identity closure is an unsupported edge: the return
    // fails closed instead of guessing a boolean.
    let closed = FunctionSummary {
        body: "pub fn is_word_start(input: &str) -> bool {
        let prev = input.chars().next().map_or(true, |c| c == ' ');
        prev
    }
    "
        .into(),
        start_line: 1,
        ..function("src/lib.rs", "is_word_start", &[])
    };
    assert!(helper_return_value(&closed, &inputs, &eval).is_none());
    Ok(())
}

#[test]
fn shadowed_first_occurrence_still_resolves_direct_site() -> Result<(), String> {
    // #3713 review: the matcher and the splitter share one
    // occurrence-resolution rule, so a shadowed first occurrence no
    // longer hides a direct call later on the same line.
    if !is_direct_call_site("my_inner(2); inner(1)", "inner") {
        return Err("expected the second occurrence to qualify".to_string());
    }
    match split_call_arguments_text("my_inner(2); inner(1)", "inner") {
        Some(arguments) if arguments == vec!["1".to_string()] => Ok(()),
        other => Err(format!("expected [\"1\"], got {other:?}")),
    }
}

#[test]
fn non_ascii_callee_after_shadowed_occurrence_does_not_panic() -> Result<(), String> {
    // A shadowed first occurrence of a callee whose name starts with a
    // multibyte char must advance by that char's width, not one byte.
    if is_direct_call_site("my_заказ(2);", "заказ") {
        return Err("a prefixed occurrence must not qualify".to_string());
    }
    match split_call_arguments_text("my_заказ(2); заказ(1)", "заказ") {
        Some(arguments) if arguments == vec!["1".to_string()] => Ok(()),
        other => Err(format!("expected [\"1\"], got {other:?}")),
    }
}

/// #9086: a file with many tests that call the queried name was
/// re-parsed once per test (quadratic on a generic-heavy file). The
/// import answer is per file, so the scan count tracks files, not tests.
#[test]
fn tests_call_name_scans_each_file_once_not_once_per_test() -> Result<(), String> {
    use crate::analysis::facts::OwnedRustIndex;
    let mut source = String::from("fn parse(x: u8) -> u8 { x }\n");
    for n in 0..60 {
        source.push_str(&format!(
            "#[test]\nfn t{n}() {{ assert_eq!(parse({n}), {n}); }}\n"
        ));
    }
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        std::path::Path::new("tests/many.rs"),
        &source,
    )?;
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(PathBuf::from("tests/many.rs"), facts)]
            .into_iter()
            .collect(),
        ..Default::default()
    });
    if index.tests().len() < 60 {
        return Err(format!("fixture built {} tests", index.tests().len()));
    }
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    // No test matches, so `any` cannot short-circuit: all 60 tests are
    // evaluated and a per-test (uncached) import scan would count 60.
    if tests_call_matching(&index, "parse", |_| false) {
        return Err("matcher rejects every kind".to_string());
    }
    let scans = super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
    if scans != 1 {
        return Err(format!("expected one scan for one file, saw {scans}"));
    }
    Ok(())
}

/// #9086: a test that never calls the queried name as a free call must
/// not trigger the import scan at all.
#[test]
fn tests_that_do_not_call_the_name_never_scan_imports() -> Result<(), String> {
    use crate::analysis::facts::OwnedRustIndex;
    let mut source = String::from("fn parse(x: u8) -> u8 { x }\nfn other(x: u8) -> u8 { x }\n");
    for n in 0..20 {
        source.push_str(&format!(
            "#[test]\nfn t{n}() {{ assert_eq!(other({n}), {n}); }}\n"
        ));
    }
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        std::path::Path::new("tests/few.rs"),
        &source,
    )?;
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(PathBuf::from("tests/few.rs"), facts)]
            .into_iter()
            .collect(),
        ..Default::default()
    });
    super::super::macro_item_names::SCAN_COUNT.with(|count| count.set(0));
    if tests_call_name(&index, "parse") {
        return Err("no test calls `parse`".to_string());
    }
    let scans = super::super::macro_item_names::SCAN_COUNT.with(|count| count.get());
    if scans != 0 {
        return Err(format!("expected no scan, saw {scans}"));
    }
    Ok(())
}

#[test]
fn nested_call_splits_inner_arguments() -> Result<(), String> {
    match split_call_arguments_text("foo(inner(2))", "inner") {
        Some(arguments) if arguments == vec!["2".to_string()] => Ok(()),
        other => Err(format!("expected [\"2\"], got {other:?}")),
    }
}

#[test]
fn receiver_path_and_spaced_calls_stay_rejected() -> Result<(), String> {
    for (text, callee) in [
        ("word.validate()", "validate"),
        ("internal::inner(..)", "inner"),
        ("inner (2)", "inner"),
        ("my_inner(2)", "inner"),
    ] {
        if is_direct_call_site(text, callee) {
            return Err(format!("expected no direct site in {text:?}"));
        }
        if split_call_arguments_text(text, callee).is_some() {
            return Err(format!("expected no split in {text:?}"));
        }
    }
    Ok(())
}
fn scopes(source: &str, line: usize, name: &str) -> Option<Vec<BlockScope>> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(source);
    scopes_enclosing_fn(&masked, line, name)
}

#[test]
fn a_bare_call_binds_only_within_one_plain_module_scope() {
    let module = || BlockScope::Module("m".to_string());
    assert!(scopes_allow_a_bare_call(&[], &[]));
    assert!(scopes_allow_a_bare_call(&[module()], &[module()]));
    assert!(!scopes_allow_a_bare_call(&[module()], &[]));
    let imp = || BlockScope::Impl("impl Unit".to_string());
    assert!(!scopes_allow_a_bare_call(&[imp()], &[imp()]));
    assert!(!scopes_allow_a_bare_call(
        &[BlockScope::Opaque(3)],
        &[BlockScope::Opaque(3)]
    ));
}

/// A `RustIndex` over the given `(path, source)` files.
fn index_of(files: &[(&str, &str)]) -> Result<RustIndex, String> {
    use crate::analysis::facts::OwnedRustIndex;
    let mut owned = OwnedRustIndex::default();
    for (path, source) in files {
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new(path),
            source,
        )?;
        owned.functions.extend(facts.functions.clone());
        owned.files.insert(PathBuf::from(path), facts);
    }
    Ok(RustIndex::from_owned(owned))
}

#[test]
fn a_use_binding_a_builtin_integer_name_or_a_glob_is_found() -> Result<(), String> {
    let empty = index_of(&[])?;
    for source in [
        "use ext::Wide as i64;\n",
        "use ext::i64;\n",
        "use ext::{a, i64};\n",
        "use ext::*;\n",
        "pub use ext::prelude::*;\n",
        "use std::fmt::Result as i64;\n",
        "use std::collections::Foo as i64;\n",
        "use crate::m as std;\nuse std::io::i64;\n",
    ] {
        assert!(file_use_binds_name(source, "i64", &empty), "{source}");
    }
    for source in [
        "use ext::Wide as Other;\n",
        "use ext::{a, b};\n",
        "use ext::i32;\n",
        "fn f() {}\n",
        // The real std item and std globs cannot bind a user type (#7666).
        "use std::io::*;\n",
        "use std::collections::*;\n",
        "use ::core::fmt::*;\n",
        "use alloc::string::*;\n",
        "use std::primitive::i64;\n",
        // A parent glob binds nothing when the workspace never names `i64`.
        "use super::*;\nfn f() {}\n",
        "use self::*;\nfn f() {}\n",
        "use crate::m::*;\nfn f() {}\n",
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n",
    ] {
        assert!(!file_use_binds_name(source, "i64", &empty), "{source}");
    }
    // A local glob does bind where the workspace defines, aliases or imports
    // the name (or generates item names from a macro), and an external glob
    // elsewhere may export it.
    for other in [
        "pub struct i64;\n",
        "use ext::Wide as i64;\n",
        "use ext::*;\n",
        "macro_rules! m { ($n:ident) => { type $n = u8; }; }\n",
    ] {
        let index = index_of(&[
            ("src/lib.rs", "use super::*;\nfn f() {}\n"),
            ("src/other.rs", other),
        ]);
        let index = index?;
        assert!(
            file_use_binds_name("use super::*;\nfn f() {}\n", "i64", &index),
            "{other}"
        );
        // A `use super::*` inside an inline `mod` of the file names a module
        // of this same file, so another file's binding or external glob does
        // not reach it; a glob that climbs past the file's modules still may.
        for stays in [
            "fn f() {}\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n",
            "mod a {\n    mod b {\n        use super::super::*;\n    }\n}\n",
            "mod a {\n    fn g() {\n        use self::*;\n    }\n}\n",
        ] {
            assert!(
                !file_use_binds_name(stays, "i64", &index),
                "{other}: {stays}"
            );
        }
        for escapes in [
            "mod tests {\n    use super::super::*;\n}\n",
            "mod tests {\n    use crate::*;\n}\n",
            "mod tests {\n    use super::m::*;\n}\n",
            "fn g() {\n    use super::*;\n}\n",
        ] {
            assert!(
                file_use_binds_name(escapes, "i64", &index),
                "{other}: {escapes}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_callee_named_only_as_a_call_survives_the_binding_scan() {
    let named = |text: &str| caller_names_callee_only_as_a_call(text, "inner");
    assert!(named("fn outer(x: i64) -> i64 {\n    inner(x) + 1\n}"));
    assert!(named(
        "fn outer(x: i64) -> i64 {\n    inner(x) + inner(1)\n}"
    ));
    // A longer name that contains the callee is a different identifier.
    assert!(named(
        "fn outer(x: i64) -> i64 {\n    inner_two(x) + inner(1)\n}"
    ));
    for refused in [
        "fn outer(x: i64, inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64, (inner, _y): (fn(i64) -> i64, i64)) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64, mut inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64, &inner: &fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64, ref inner: fn(i64) -> i64) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64, [inner, _]: [fn(i64) -> i64; 2]) -> i64 {\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    const inner: fn(i64) -> i64 = |v| v;\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    static inner: fn(i64) -> i64 = |v| v;\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    let (inner, _) = (|v: i64| v, 0);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    let inner = |v: i64| v;\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    fn inner(v: i64) -> i64 {\n        v\n    }\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    use other::*;\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    use other::inner as inner;\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    macro_rules! helper { () => {}; }\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    r#inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    struct inner(i64);\n    inner(x).0\n}",
        "fn outer(x: i64) -> i64 {\n    enum inner { A(i64) }\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    union inner(i64);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    type inner(i64);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    trait inner(i64);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    mod inner(i64);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    macro inner(i64);\n    inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    other::inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    x.inner(x)\n}",
        "fn outer(x: i64) -> i64 {\n    match Some(x) { Some(inner) => inner(x), None => 0 }\n}",
        "fn outer(x: i64) -> i64 {\n    (|inner: fn(i64) -> i64| inner(x))(|v| v)\n}",
    ] {
        assert!(!named(refused), "{refused}");
    }
}

#[test]
fn enclosing_scopes_read_modules_impls_and_function_bodies_by_whole_word() {
    let source = "mod a {\n    pub fn die() {}\n}\nfn outer(_x: impl Copy) {\n    impl Z {\n        fn grow2() {}\n    }\n}\nfn implode() {\n    fn inner() {}\n}\nimpl<T: Tr> W<T> {\n    fn m() {}\n}\n";
    assert_eq!(
        scopes(source, 2, "die"),
        Some(vec![BlockScope::Module("a".to_string())])
    );
    // `outer`'s `impl Copy` argument does not hide its own body, and the
    // nested `impl Z` block is an impl scope inside it.
    let nested = scopes(source, 6, "grow2");
    assert!(matches!(
        nested.as_deref(),
        Some([BlockScope::Opaque(_), BlockScope::Impl(header)]) if header == "impl Z"
    ));
    // A name that merely contains `impl` is still a function body.
    assert!(matches!(
        scopes(source, 10, "inner").as_deref(),
        Some([BlockScope::Opaque(_)])
    ));
    assert!(matches!(
        scopes(source, 13, "m").as_deref(),
        Some([BlockScope::Impl(header)]) if header.starts_with("impl<T")
    ));
    // An item missing from its line is not located.
    assert_eq!(scopes(source, 1, "die"), None);
}

#[test]
fn enclosing_scopes_distinguish_one_line_modules() {
    let source = "mod a { pub fn die() {} } fn grow() {}\n";
    assert_eq!(
        scopes(source, 1, "die"),
        Some(vec![BlockScope::Module("a".to_string())])
    );
    assert_eq!(scopes(source, 1, "grow"), Some(Vec::new()));
}

/// #7666: a generic parameter of the callee or of its `impl` named like the
/// std type makes the return type that parameter, not std.
#[test]
fn std_return_rule_fails_closed_on_a_generic_parameter_named_like_std() -> Result<(), String> {
    let std_return = |source: &str| -> Result<bool, String> {
        let index = index_of(&[("src/lib.rs", source)])?;
        let function = index
            .functions()
            .iter()
            .find(|function| function.name == "mode")
            .cloned()
            .ok_or("fixture lost `mode`")?;
        Ok(returns_unshadowed_std_scalar_or_string(&function, &index))
    };
    for source in [
        "pub struct Mode(u8);\nfn mode() -> String {\n    todo!()\n}\n",
        "pub struct Mode(u8);\nfn mode<T: Copy>() -> u32 {\n    todo!()\n}\n",
        "pub struct Mode(u8);\nimpl<T> W<T> {\n    fn mode() -> String {\n        todo!()\n    }\n}\n",
    ] {
        if !std_return(source)? {
            return Err(format!("expected std for {source}"));
        }
    }
    for source in [
        "pub struct Mode(u8);\nfn mode<String: From<Mode>>() -> String {\n    todo!()\n}\n",
        "pub struct Mode(u8);\nfn mode<'a, u32: From<Mode>>() -> u32 {\n    todo!()\n}\n",
        "pub struct Mode(u8);\nimpl<String> W<String> {\n    fn mode() -> String {\n        todo!()\n    }\n}\n",
    ] {
        if std_return(source)? {
            return Err(format!("expected shadow for {source}"));
        }
    }
    Ok(())
}

/// #7666: the std string/scalar return rule fails closed when the matched std
/// name resolves to a workspace item, and keeps explicit std paths.
#[test]
fn std_return_rule_fails_closed_on_a_shadowed_std_name() -> Result<(), String> {
    use crate::analysis::facts::OwnedRustIndex;
    let std_return = |return_type: &str, extras: &str| -> Result<bool, String> {
        let source = format!(
            "pub struct Mode(u8);\nfn mode() -> {return_type} {{\n    todo!()\n}}\n{extras}"
        );
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new("src/lib.rs"),
            &source,
        )?;
        let function = facts
            .functions
            .iter()
            .find(|function| function.name == "mode")
            .cloned()
            .ok_or("fixture lost `mode`")?;
        let index = RustIndex::from_owned(OwnedRustIndex {
            functions: facts.functions.clone(),
            files: [(PathBuf::from("src/lib.rs"), facts)].into_iter().collect(),
            ..Default::default()
        });
        Ok(returns_unshadowed_std_scalar_or_string(&function, &index))
    };
    for (return_type, extras) in [
        ("String", ""),
        ("&str", ""),
        ("u32", ""),
        ("std::string::String", ""),
        ("::std::string::String", ""),
        ("alloc::string::String", ""),
        ("String", "use std::string::String;\n"),
        ("String", "mod tests { use super::*; }\n"),
        ("String", "use std::collections::*;\n"),
        ("String", "use core::fmt::*;\nuse alloc::string::*;\n"),
        ("String", "use super::*;\n"),
        ("String", "use crate::m::*;\n"),
        ("String", "use ::std::string::String;\n"),
        ("String", "use alloc::string::String;\n"),
        ("String", "use std::string::String as String;\n"),
        ("u32", "use std::primitive::u32;\n"),
        ("String", "extern crate alloc;\n"),
        ("String", "extern crate alloc as alloc2;\n"),
    ] {
        if !std_return(return_type, extras)? {
            return Err(format!("expected std for {return_type} | {extras}"));
        }
    }
    for (return_type, extras) in [
        ("String", "type String = Mode;\n"),
        ("String", "use crate::m::Mode as String;\n"),
        ("String", "use crate::m::String;\n"),
        ("String", "use ext::*;\n"),
        ("String", "struct String;\n"),
        ("String", "enum String {}\n"),
        ("&str", "type str = Mode;\n"),
        ("&'static str", "type str = Mode;\n"),
        ("u32", "type u32 = Mode;\n"),
        ("std::string::String", "use crate::m as std;\n"),
        (
            "std::string::String",
            "mod std { pub type String = super::Mode; }\n",
        ),
        ("alloc::string::String", "mod alloc {}\n"),
        ("::std::string::String", "mod std {}\n"),
        // The std path is only the real item while the std roots are not
        // rebound (`extern crate`, `mod`, or a renaming `use`).
        ("std::string::String", "extern crate x as std;\n"),
        ("::std::string::String", "extern crate core as std;\n"),
        (
            "String",
            "extern crate core as std;\nuse std::string::String;\n",
        ),
        ("String", "use crate::m as std;\nuse std::string::String;\n"),
        // A rename of anything else to the name, or of std's item away from it.
        ("String", "use std::fmt::Result as String;\n"),
        (
            "String",
            "use std::string::String as Other;\nuse ext::String;\n",
        ),
        // `extern crate x as String;` binds the bare name file-wide.
        ("String", "extern crate x as String;\n"),
        ("u32", "extern crate x as u32;\n"),
        // A local glob when the workspace defines or imports the name.
        ("String", "use super::*;\nuse ext::Mode as String;\n"),
        ("String", "use crate::m::*;\ntype String = Mode;\n"),
        ("String", "use ext::*;\nuse super::*;\n"),
        // A macro body generating `type $n` hides the generated names.
        (
            "String",
            "macro_rules! alias { ($n:ident) => { type $n = Mode; }; }\nalias!(String);\n",
        ),
        (
            "String",
            "macro_rules! alias { ($n:ident) => { struct $n; }; }\n",
        ),
    ] {
        if std_return(return_type, extras)? {
            return Err(format!("expected shadow for {return_type} | {extras}"));
        }
    }
    Ok(())
}

/// #7666: a trait's generic parameter named like the std type shadows it in a
/// default method; a differently named parameter does not.
#[test]
fn std_return_rule_fails_closed_on_a_trait_generic_named_like_std() -> Result<(), String> {
    let std_return = |source: &str| -> Result<bool, String> {
        let index = index_of(&[("src/lib.rs", source)])?;
        let function = index
            .functions()
            .iter()
            .find(|function| function.name == "mode")
            .cloned()
            .ok_or("fixture lost `mode`")?;
        Ok(returns_unshadowed_std_scalar_or_string(&function, &index))
    };
    let trait_source = |param: &str| {
        format!(
            "pub struct Mode(u8);\ntrait W<{param}> {{\n    fn mode() -> String {{\n        todo!()\n    }}\n}}\n"
        )
    };
    if !std_return(&trait_source("T"))? {
        return Err("expected std for a trait generic named T".to_string());
    }
    if std_return(&trait_source("String"))? {
        return Err("expected shadow for a trait generic named String".to_string());
    }
    Ok(())
}

/// #7666: an explicit `std::` path in a file with a local glob fails closed
/// when another workspace file declares `mod std` or imports a name as `std`,
/// since the glob may carry that binding in.
#[test]
fn std_path_with_a_local_glob_fails_closed_on_a_workspace_std_rebind() -> Result<(), String> {
    let std_return = |glob: &str, other: &str| -> Result<bool, String> {
        let lib = format!(
            "pub struct Mode(u8);\nfn mode() -> std::string::String {{\n    todo!()\n}}\n{glob}"
        );
        let index = index_of(&[("src/lib.rs", lib.as_str()), ("src/other.rs", other)])?;
        let function = index
            .functions()
            .iter()
            .find(|function| function.name == "mode")
            .cloned()
            .ok_or("fixture lost `mode`")?;
        Ok(returns_unshadowed_std_scalar_or_string(&function, &index))
    };
    let glob = "use crate::other::*;\n";
    // Controls: no local glob, no workspace std rebind, or a glob that names
    // only a module of this file (the test module's `use super::*`) keeps std.
    for (glob, other) in [
        (glob, "fn f() {}\n"),
        ("mod tests { use super::*; }\n", "mod std {}\n"),
        ("mod tests { use super::*; }\n", "extern crate x as std;\n"),
        ("", "mod std {}\n"),
        ("", "use crate::m as std;\n"),
        ("use std::collections::*;\n", "mod std {}\n"),
    ] {
        if !std_return(glob, other)? {
            return Err(format!("expected std for {glob} | {other}"));
        }
    }
    for other in [
        "mod std { pub type String = u8; }\n",
        "use crate::m as std;\n",
        "use ext::std;\n",
        "extern crate x as std;\n",
    ] {
        if std_return(glob, other)? {
            return Err(format!("expected shadow for {other}"));
        }
    }
    Ok(())
}
