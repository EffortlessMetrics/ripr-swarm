#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
/// #14089: the macro name before `!(` was cut with `+ 1` after a
/// Unicode predicate, so a non-alphanumeric multibyte char sliced
/// inside itself.
#[test]
fn format_template_reads_a_name_ending_in_a_multibyte_mark() {
    assert!(!super::opens_format_template("क्!("));
    assert!(!super::opens_format_template("e\u{301}!("));
    assert!(super::opens_format_template("x\u{301}::println!("));
    assert!(super::opens_format_template("std::format!("));
    assert!(!super::opens_format_template("formats!("));
    // A mark inside the name keeps it whole: `xक्format` is not `format`.
    assert!(!super::opens_format_template("xक्format!("));
}

/// #22019: the walk back to a name's start stops at any character no name
/// holds. It once stopped only at ASCII, so a long run of text in another
/// script was walked again for every name in it.
#[test]
fn a_name_ends_at_punctuation_of_any_script() {
    let name = |text: &'static str| super::ident_ending_at(text, text.len());
    assert_eq!(name("日本、店舗"), Some("店舗"));
    assert_eq!(name("日本。total "), Some("total"));
    assert_eq!(name("a + étage"), Some("étage"));
    assert_eq!(name("e\u{301}tage"), Some("e\u{301}tage"));
    assert_eq!(name("日本、"), None);
    assert_eq!(name("  "), None);
    // An end inside a character is no place in the text.
    assert_eq!(super::ident_ending_at("日本", 4), None);
}

/// #11738: one walk of a source answers every name inside a run memo
/// scope, and the answers are the unscoped ones.
#[test]
fn declared_value_names_are_walked_once_per_source_in_a_scope() {
    let source =
        "const LIMIT: u8 = 1;\nstatic r#TABLE: [u8; 1] = [1];\nfn limit() -> u8 { LIMIT }\n";
    let unparsable = "const LIMIT: u8 = ;\n";
    let names = ["LIMIT", "TABLE", "r#TABLE", "limit", "missing"];
    let walks = || super::DECLARED_VALUE_NAME_WALKS.with(|walks| walks.get());
    let unscoped: Vec<bool> = names
        .iter()
        .map(|name| super::declares_value_named(source, name))
        .collect();
    assert_eq!(unscoped, [true, true, true, false, false]);
    assert!(
        super::declares_value_named(unparsable, "missing"),
        "an unparsable source refuses every name"
    );
    let scope = crate::analysis::syntax::run_memo::enter();
    super::DECLARED_VALUE_NAME_WALKS.with(|walks| walks.set(0));
    for _ in 0..3 {
        let scoped: Vec<bool> = names
            .iter()
            .map(|name| super::declares_value_named(source, name))
            .collect();
        assert_eq!(scoped, unscoped);
    }
    assert_eq!(walks(), 1, "one walk answers every name and repeat");
    assert!(super::declares_value_named(unparsable, "missing"));
    assert!(super::declares_value_named(unparsable, "LIMIT"));
    assert_eq!(walks(), 2, "another source is walked once");
    drop(scope);
    assert!(super::declares_value_named(source, "LIMIT"));
    assert!(!super::declares_value_named(source, "missing"));
    assert_eq!(walks(), 4, "outside a scope every ask walks");
}
use super::*;
use crate::analysis::extract::test_body_let_shadow_line;
use crate::analysis::facts::{
    FileFacts, FunctionContainer, FunctionSourceRole, SourceRoleProvenance,
    SourceRoleProvenanceEdge, SourceRoleProvenanceEdgeKind,
};
use crate::analysis::rust_index::{CallFact, OracleFact, extract_identifier_tokens};
use crate::domain::{
    DeltaKind, OracleKind, OracleStrength, ProbeFamily, ProbeId, SourceLocation, SymbolId,
};
use std::path::{Path, PathBuf};

#[test]
fn stripped_file_and_imports_is_computed_once_per_source_in_a_run_scope() {
    let source = "// use hidden::x;\nuse dep::Owner;\nmod inner {\n    use dep::Nested;\n}\nfn f() { let s = \"use quoted::y;\"; }\n";
    let other = "use dep::Other;\n";
    let expected_stripped = strip_comments_and_strings(source);
    let expected_imports = file_level_use_text(&expected_stripped);
    // Fixture construction: only the file-level import survives.
    assert!(
        expected_imports.contains("dep::Owner"),
        "{expected_imports}"
    );
    assert!(!expected_imports.contains("Nested"), "{expected_imports}");
    assert!(!expected_imports.contains("hidden"), "{expected_imports}");
    assert!(!expected_imports.contains("quoted"), "{expected_imports}");

    // Outside a scope every call recomputes, with the same answer.
    let unscoped = stripped_file_and_imports(source);
    assert_eq!(
        *unscoped,
        (expected_stripped.clone(), expected_imports.clone())
    );
    assert!(!std::rc::Rc::ptr_eq(
        &unscoped,
        &stripped_file_and_imports(source)
    ));

    let _scope = crate::analysis::syntax::run_memo::enter();
    let first = stripped_file_and_imports(source);
    let second = stripped_file_and_imports(source);
    assert!(
        std::rc::Rc::ptr_eq(&first, &second),
        "the scope must reuse the pair"
    );
    assert_eq!(*first, (expected_stripped, expected_imports));
    // A different source text never shares the entry.
    let other_pair = stripped_file_and_imports(other);
    assert!(!std::rc::Rc::ptr_eq(&first, &other_pair));
    assert!(other_pair.1.contains("dep::Other"), "{}", other_pair.1);
}

#[test]
fn a_crate_qualified_struct_literal_receiver_asks_the_crate_authority() {
    // #14407: `krate::Ty { .. }` reaches the factory under the literal
    // marker, so only the crate-prefix authority (never a constructor
    // lookup) decides it.
    let asked = std::cell::RefCell::new(Vec::new());
    let factory = |admit: bool| {
        let asked = &asked;
        move |ty: &str, name: &str| {
            asked.borrow_mut().push((ty.to_string(), name.to_string()));
            admit
        }
    };
    assert!(initializer_names_impl_type(
        "probe::Counter { n: 5 }",
        "Counter",
        &factory(true)
    ));
    assert_eq!(
        asked.borrow().as_slice(),
        &[(
            "probe::Counter".to_string(),
            CRATE_QUALIFIED_STRUCT_LITERAL.to_string()
        )]
    );
    // The authority refusing (a foreign or shadowed crate name) refuses.
    assert!(!initializer_names_impl_type(
        "other::Counter { n: 5 }",
        "Counter",
        &factory(false)
    ));
    asked.borrow_mut().clear();
    // Another type, a deeper path or a tuple-struct call never asks.
    for refused in [
        "probe::Other { n: 5 }",
        "probe::inner::Counter { n: 5 }",
        "probe::Counter(5)",
    ] {
        assert!(
            !initializer_names_impl_type(refused, "Counter", &factory(true)),
            "{refused}"
        );
    }
    assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
    // A struct variant named like its enum (`Mode::Mode { .. }`) keeps
    // the variant reading when the crate authority refuses (#14407 F4).
    assert!(initializer_names_impl_type(
        "Mode::Mode { n: 5 }",
        "Mode",
        &factory(false)
    ));
}

#[test]
fn a_library_file_maps_to_its_module_path() {
    let path = |file: &str| library_module_path(Path::new(file));
    assert_eq!(path("src/lib.rs"), Some(Vec::new()));
    assert_eq!(path("src/other.rs"), Some(vec!["other".to_string()]));
    assert_eq!(path("src/a/mod.rs"), Some(vec!["a".to_string()]));
    assert_eq!(
        path("src/a/b.rs"),
        Some(vec!["a".to_string(), "b".to_string()])
    );
    for none in ["src/main.rs", "tests/t.rs", "src/a/b.txt", "lib.rs"] {
        assert_eq!(path(none), None, "{none}");
    }
}

#[test]
fn a_latest_let_names_the_crate_qualified_literal_exactly() {
    let reads = |body: &str| let_binding_is_crate_qualified_literal(body, "c", "probe", "Counter");
    assert!(reads("let mut c = probe::Counter { n: 5 };\n"));
    assert!(reads("let c = probe::Counter { n: 5 };\n"));
    for refused in [
        // Another crate, another type, or a one-segment spelling.
        "let mut c = other::Counter { n: 5 };\n",
        "let mut c = probe::Other { n: 5 };\n",
        "let mut c = Counter { n: 5 };\n",
        // Not one head expression: the chained value may have another type.
        "let mut c = probe::Counter { n: 5 }.into();\n",
        // An annotation is read by the existing typed rule, not this one.
        "let mut c: Wrapper = probe::Counter { n: 5 };\n",
        // Another binding, or none.
        "let mut d = probe::Counter { n: 5 };\n",
        "",
        // A second `let` of the name, whose block scope a text read
        // cannot place (#14407 review).
        "let mut c = other::Gauge { n: 5 };\n{ let mut c = probe::Counter { n: 1 }; }\n",
        "let mut c = probe::Counter { n: 5 };\nlet mut c = probe::Counter { n: 1 };\n",
    ] {
        assert!(!reads(refused), "{refused:?}");
    }
    assert!(initializer_is_crate_qualified_literal(
        " probe::Counter { n: 5 };",
        "probe",
        "Counter"
    ));
}

#[test]
fn a_test_import_of_a_same_name_twin_does_not_reach_the_owner() {
    let ids = [
        "src/lib.rs::retail::price_quote",
        "src/lib.rs::wholesale::price_quote",
    ];
    let owner = "src/lib.rs::wholesale::price_quote";
    let lib = Path::new("src/lib.rs");
    let tests = ["tests".to_string()];
    let twin = |body: &str, owner: &str| {
        test_imports_same_name_twin(body, lib, &tests, owner, "price_quote", &ids)
    };
    let glob = "fn t() {\n use super::retail::*;\n price_quote(3);\n}";
    assert!(twin(glob, owner));
    let named = "fn t() {\n use crate::retail::price_quote;\n price_quote(3);\n}";
    assert!(twin(named, owner));
    // #7093 review: any Rust whitespace may follow the `use` keyword, so
    // a wrapped or tab-indented import still binds the twin.
    assert!(twin(
        "fn t() {\n use\n super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(twin(
        "fn t() {\n use\t super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(twin(
        "fn t() {\n use\n crate::retail::price_quote;\n price_quote(3);\n}",
        owner
    ));
    // RIPR-SPEC-0005: the import naming the owner's own module reaches it.
    assert!(!twin(glob, "src/lib.rs::retail::price_quote"));
    // Fail-open shapes keep the relation: no import, a parent glob, a
    // module no twin sits in (a re-export), a nested-block import, and
    // an import that does not bind the name.
    assert!(!twin("fn t() {\n price_quote(3);\n}", owner));
    assert!(!twin(
        "fn t() {\n use super::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n use super::api::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n { use super::retail::*; }\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n use super::retail::Quote;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n #[cfg(any())]\n use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n #[cfg(any())] pub use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n #[cfg(any())] pub(crate) use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    // A path-qualified or method call of the name keeps the relation.
    assert!(!twin(
        "fn t() {\n use super::retail::*;\n super::wholesale::price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n use super::retail::*;\n price_quote(1);\n wholesale::price_quote(3);\n}",
        owner
    ));
    // A named import beats a glob; two named imports or two globs stay
    // undecided.
    assert!(!twin(
        "fn t() {\n use super::wholesale::price_quote;\n use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(twin(
        "fn t() {\n use super::retail::price_quote;\n use super::wholesale::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n use super::retail::*;\n use super::other::*;\n price_quote(3);\n}",
        owner
    ));
    // A brace list or rename naming the owner leaves the import undecided.
    assert!(!twin(
        "fn t() {\n use super::wholesale::{price_quote, Quote};\n use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n use super::wholesale::price_quote as wq;\n use super::retail::*;\n price_quote(1);\n wq(3);\n}",
        owner
    ));
    // A qualified non-call mention may reach the owner too.
    assert!(!twin(
        "fn t() {\n use super::retail::*;\n let f: fn(u32) -> Quote = super::wholesale::price_quote;\n f(3);\n}",
        owner
    ));
    // Comments and strings are not imports.
    assert!(!twin(
        "fn t() {\n // use super::retail::*;\n price_quote(3);\n}",
        owner
    ));
    assert!(!twin(
        "fn t() {\n let s = \"use super::retail::*;\";\n price_quote(3);\n}",
        owner
    ));
    // Two twins in modules with the same name stay undecided.
    let nested = [
        "src/lib.rs::a::retail::price_quote",
        "src/lib.rs::b::retail::price_quote",
        owner,
    ];
    assert!(!test_imports_same_name_twin(
        glob,
        lib,
        &tests,
        owner,
        "price_quote",
        &nested
    ));
    // The import binds a module of the test's own file, so a twin that
    // only shares a path suffix (another crate, a file-backed owner, a
    // nested module of the same name) or a test in another file keeps
    // the relation.
    let undecided = |test_file: &str, owner: &str, ids: &[&str]| {
        !test_imports_same_name_twin(
            glob,
            Path::new(test_file),
            &tests,
            owner,
            "price_quote",
            ids,
        )
    };
    assert!(undecided(
        "crates/b/src/retail.rs",
        "crates/b/src/retail.rs::price_quote",
        &[
            "crates/a/src/lib.rs::retail::price_quote",
            "crates/b/src/retail.rs::price_quote"
        ],
    ));
    assert!(undecided(
        "src/lib.rs",
        "src/retail.rs::price_quote",
        &[
            "src/lib.rs::legacy::retail::price_quote",
            "src/retail.rs::price_quote"
        ],
    ));
    assert!(undecided(
        "src/lib.rs",
        owner,
        &["src/lib.rs::legacy::retail::price_quote", owner],
    ));
    assert!(undecided("tests/quote.rs", owner, &ids));
    // `super::retail` from `pricing::tests` names `pricing::retail`.
    assert!(undecided(
        "src/lib.rs",
        "src/lib.rs::pricing::retail::price_quote",
        &[
            "src/lib.rs::retail::price_quote",
            "src/lib.rs::pricing::retail::price_quote"
        ],
    ));
    assert!(!undecided("/work/repo/src/lib.rs", owner, &ids));
    // #7103 / #8059 review: `super::rows` from `inner::tests` names
    // `inner::rows`, not the file-root owner; a named import that binds
    // the nested twin must not withhold credit from that nested owner.
    let rows_owner = "src/lib.rs::rows";
    let rows_ids = ["src/lib.rs::rows", "src/lib.rs::inner::rows"];
    let rows_named = "fn pins() {\n use super::rows;\n rows(30, 3);\n}";
    let rows_module = vec!["inner".to_string(), "tests".to_string()];
    let rows_twin = |body: &str, owner: &str| {
        test_imports_same_name_twin(body, lib, &rows_module, owner, "rows", &rows_ids)
    };
    assert!(rows_twin(rows_named, rows_owner));
    assert!(!rows_twin(rows_named, "src/lib.rs::inner::rows"));
    // The import resolves against the test's own module: `self` and a
    // nested `super` name modules no twin sits in (a re-export), and a
    // nested twin is reached through its parent.
    let resolve = |body: &str, module: &[&str], ids: &[&str]| {
        let module: Vec<String> = module.iter().map(|name| (*name).to_string()).collect();
        test_imports_same_name_twin(body, lib, &module, owner, "price_quote", ids)
    };
    let self_glob = "fn t() {\n use self::retail::*;\n price_quote(3);\n}";
    assert!(!resolve(self_glob, &["tests"], &ids));
    assert!(!resolve(glob, &["pricing", "tests"], &ids));
    assert!(resolve(
        glob,
        &["pricing", "tests"],
        &["src/lib.rs::pricing::retail::price_quote", owner],
    ));
    assert!(!resolve(
        "fn t() {\n use super::super::retail::*;\n price_quote(3);\n}",
        &["tests"],
        &ids
    ));
    // `crate` is the file root only in a crate root file.
    let crate_glob = "fn t() {\n use crate::retail::*;\n price_quote(3);\n}";
    assert!(!test_imports_same_name_twin(
        crate_glob,
        Path::new("src/calib.rs"),
        &tests,
        "src/calib.rs::wholesale::price_quote",
        "price_quote",
        &[
            "src/calib.rs::retail::price_quote",
            "src/calib.rs::wholesale::price_quote"
        ],
    ));
    assert!(!test_imports_same_name_twin(
        crate_glob,
        Path::new("src/pricing.rs"),
        &tests,
        "src/pricing.rs::wholesale::price_quote",
        "price_quote",
        &[
            "src/pricing.rs::retail::price_quote",
            "src/pricing.rs::wholesale::price_quote"
        ],
    ));
}

#[test]
fn enclosing_modules_names_the_inline_modules_around_a_line() {
    let source = "mod pricing {\n    // mod fake {\n    mod tests {\n        fn t() {}\n    }\n}\nfn after() {}\n";
    assert_eq!(
        enclosing_modules(source, 4),
        Some(vec!["pricing".to_string(), "tests".to_string()])
    );
    assert_eq!(enclosing_modules(source, 7), Some(Vec::new()));
    assert_eq!(enclosing_modules(source, 99), None);
    let unicode = "mod módulo {\n    mod tests {\n        fn t() {}\n    }\n}\n";
    assert_eq!(
        enclosing_modules(unicode, 3),
        Some(vec!["módulo".to_string(), "tests".to_string()])
    );
}

#[test]
fn opaque_declarations_do_not_supply_body_owner_calls() {
    for body in ["proptest! { fn gate() {} }", "proptest! { gate(1); }"] {
        assert!(!body_contains_owner_call(body, "gate"), "{body}");
    }
    assert!(body_contains_owner_call(
        "proptest! { fn gate() {} } gate(1);",
        "gate"
    ));
}

#[test]
fn candidate_index_bounds_large_unrelated_test_set() {
    let owner = function("src/lib.rs", "target_owner");
    let mut tests = (0..2_000)
        .map(|index| {
            test(
                "tests/unrelated.rs",
                &format!("unrelated_case_{index}"),
                "helper(1)",
            )
        })
        .collect::<Vec<_>>();
    tests.push(test_with_call(
        "tests/target.rs",
        "target_owner_is_observed",
        "target_owner(1)",
        "target_owner",
    ));
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests,
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "target_owner(value)");
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let seam_callee = wrapper_seam_callee(&probe);
    let candidate_indices = candidate_index.candidate_indices(
        &probe,
        Some(&owner),
        None,
        seam_callee.as_ref().map(|(name, _)| name.as_str()),
    );

    assert_eq!(
        candidate_indices.len(),
        1,
        "one direct relation should not rescan thousands of unrelated tests"
    );

    let related = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        &candidate_index,
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "target_owner_is_observed");
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #8629: how a test relates to an owner it names does not depend on the
/// changed expression, so the second one asks nothing again. Another owner of
/// the same test keeps its own answer.
#[test]
fn every_changed_expression_of_an_owner_shares_its_test_relations() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "target_owner"),
            established_free_function("src/lib.rs", "other_owner"),
        ],
        tests: vec![test_with_call(
            "tests/target.rs",
            "both_are_named",
            "target_owner(site.other_owner(1))",
            "target_owner",
        )],
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let reason = |owner: &str, expression: &str| {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == owner);
        find_related_tests_with_candidate_index(
            &probe("src/lib.rs", expression),
            owner,
            &index,
            true,
            None,
            None,
            &candidate_index,
        )
        .first()
        .map(|(_, reason)| *reason)
    };
    let reads = || {
        index
            .call_identity_memos
            .repeated_scan_reads
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    assert_eq!(
        reason("target_owner", "value + 1"),
        Some(RelationReason::DirectOwnerCall)
    );
    let first = reads();
    assert!(first > 0, "the relation was read");
    for expression in ["value + 2", "limit > 3"] {
        assert_eq!(
            reason("target_owner", expression),
            Some(RelationReason::DirectOwnerCall)
        );
    }
    assert_eq!(reads(), first);
    assert_eq!(
        reason("other_owner", "value + 1"),
        Some(RelationReason::WeakTokenSubstring)
    );
    assert!(reads() > first, "another owner is read for itself");
}

/// #8387: a test the diff itself adds or changes leads its confidence
/// tier, ahead of name order, but is never lifted into a higher tier.
#[test]
fn diff_touched_test_leads_its_tier_without_changing_tiers() -> Result<(), String> {
    let owner = function("src/lib.rs", "target_owner");
    let untouched_direct = test_with_call(
        "tests/target.rs",
        "a_direct_call",
        "target_owner(1)",
        "target_owner",
    );
    let mut touched_direct = test_with_call(
        "tests/target.rs",
        "z_direct_call",
        "target_owner(2)",
        "target_owner",
    );
    touched_direct.start_line = 20;
    touched_direct.end_line = 30;
    let mut touched_weak = test("tests/target.rs", "zz_target_owner_name_only", "helper(1)");
    touched_weak.start_line = 40;
    touched_weak.end_line = 50;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![untouched_direct, touched_direct, touched_weak],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "target_owner(value)");
    let changed = crate::analysis::diff::ChangedFile {
        path: PathBuf::from("tests/target.rs"),
        added_lines: [25, 45]
            .into_iter()
            .map(|line| crate::analysis::diff::ChangedLine {
                line,
                text: String::new(),
                new_side_line: line,
            })
            .collect(),
        removed_lines: Vec::new(),
    };
    let touched = crate::analysis::classify::DiffTouchedTests::from_changed_files(
        &[changed],
        index.tests().iter(),
    );
    assert!(touched.touches(Path::new("tests/target.rs"), 20), "setup");
    assert!(touched.touches(Path::new("tests/target.rs"), 40), "setup");

    let names = |candidate_index: &RelatedTestCandidateIndex| {
        find_related_tests_with_candidate_index(
            &probe,
            Some(&owner),
            &index,
            true,
            None,
            None,
            candidate_index,
        )
        .into_iter()
        .map(|(test, reason)| (test.name.clone(), reason.confidence()))
        .collect::<Vec<_>>()
    };

    let baseline = names(&RelatedTestCandidateIndex::new(&index));
    assert_eq!(baseline[0].0, "a_direct_call", "name order without a diff");

    let ranked = names(&RelatedTestCandidateIndex::new(&index).with_diff_touched(touched));
    assert_eq!(
        ranked
            .iter()
            .map(|(name, _)| name.as_str())
            .take(2)
            .collect::<Vec<_>>(),
        ["z_direct_call", "a_direct_call"],
        "the diff-touched direct call leads its tier: {ranked:?}"
    );
    let weak = ranked
        .iter()
        .find(|(name, _)| name == "zz_target_owner_name_only")
        .ok_or("the touched name-only test must stay related")
        .map_err(str::to_string)?;
    assert_ne!(
        weak.1,
        RelationConfidence::High,
        "a touched name-only test is not lifted a tier"
    );
    assert_eq!(
        ranked.last().map(|(name, _)| name.as_str()),
        Some("zz_target_owner_name_only"),
        "a touched lower-tier test still trails every higher-tier test: {ranked:?}"
    );
    Ok(())
}

/// #8387: the diff-touched signal is a pure ranking key. Two same-named
/// tests in one file are two tests (#9567), and both are analyzed: the
/// same classification, reach, and set of related rows (line, oracle
/// strength, credited oracle) come out with or without the signal, which
/// may only reorder them.
#[test]
fn diff_touched_signal_does_not_change_which_duplicate_name_is_analyzed() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn score(x: i32) -> i32 {\n    if x > 3 { 1 } else { 0 }\n}\n\
mod first {\n    use super::*;\n    #[test]\n    fn dup() {\n        assert_eq!(score(5), 1);\n    }\n}\n\
mod second {\n    use super::*;\n    #[test]\n    fn dup() {\n        let _ = score(5);\n    }\n}\n";
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::default();
    index.insert_file(path.clone(), facts, true);
    let dups: Vec<_> = index.tests().iter().filter(|t| t.name == "dup").collect();
    assert_eq!(dups.len(), 2, "setup: both same-named tests are indexed");
    let later = dups
        .iter()
        .map(|t| t.start_line)
        .max()
        .ok_or("setup: no duplicate")?;
    let changed_source = crate::analysis::diff::ChangedFile {
        path: path.clone(),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: "    if x > 3 { 1 } else { 0 }".to_string(),
            new_side_line: 2,
        }],
        removed_lines: Vec::new(),
    };
    let changed_test = crate::analysis::diff::ChangedFile {
        path: path.clone(),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: later,
            text: String::new(),
            new_side_line: later,
        }],
        removed_lines: Vec::new(),
    };
    let touched = crate::analysis::classify::DiffTouchedTests::from_changed_files(
        &[changed_test],
        index.tests().iter(),
    );
    assert!(touched.touches(&path, later), "setup: later dup touched");
    let seeded = crate::analysis::probes::probes_for_file_with_relations(
        Path::new("."),
        &changed_source,
        &index,
        &[],
    );
    let subject = seeded
        .iter()
        .find(|s| s.probe.family == ProbeFamily::Predicate)
        .ok_or("setup: no predicate subject")?;

    let classify = |candidates: &RelatedTestCandidateIndex| {
        crate::analysis::classifier::classify_probe_with_candidate_index(
            &subject.probe,
            &index,
            true,
            None,
            candidates,
            &crate::analysis::classify::transitive_reach::TransitiveReachIndex::new(&index),
            None,
        )
    };
    let plain = classify(&RelatedTestCandidateIndex::new(&index));
    let ranked = classify(&RelatedTestCandidateIndex::new(&index).with_diff_touched(touched));
    assert!(
        plain.related_tests.iter().any(|t| t.name == "dup"),
        "setup: the duplicate-name test is related: {plain:?}"
    );
    assert_eq!(plain.class, ranked.class);
    assert_eq!(plain.ripr.reach.state, ranked.ripr.reach.state);
    let rows = |finding: &crate::domain::Finding| {
        let mut rows: Vec<_> = finding
            .related_tests
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    t.line,
                    t.oracle_strength.clone(),
                    t.oracle.clone(),
                )
            })
            .collect();
        rows.sort_by_key(|row| (row.0.clone(), row.1));
        rows
    };
    assert_eq!(
        rows(&plain).iter().filter(|row| row.0 == "dup").count(),
        2,
        "both same-named tests are analyzed: {plain:?}"
    );
    assert_eq!(
        rows(&plain),
        rows(&ranked),
        "the touched signal must not change the analyzed bodies or credited oracles"
    );
    Ok(())
}

#[test]
fn full_scan_oracle_detects_missing_index_candidates() {
    let owner = function("src/lib.rs", "target_owner");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/target.rs",
            "target_owner_is_observed",
            "target_owner(1)",
            "target_owner",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "target_owner(value)");
    let broken_index = RelatedTestCandidateIndex::default();

    let indexed = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        &broken_index,
    );
    let full_scan = find_related_tests_with_candidates(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        RelatedTestCandidates::FullScan,
    );

    assert!(
        indexed.is_empty(),
        "the intentionally empty candidate index must omit the relation"
    );
    assert_eq!(full_scan.len(), 1);
    assert_eq!(full_scan[0].0.name, "target_owner_is_observed");
    assert_eq!(full_scan[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn indexed_and_full_scan_match_for_helper_owner_call() {
    let owner = function("src/owner.rs", "target_owner");
    let helper = function("src/helper.rs", "helper_entry");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), helper.clone()],
        tests: vec![test_with_call(
            "tests/helper_bridge.rs",
            "reaches_through_helper",
            "helper_entry(1)",
            "helper_entry",
        )],
        ..Default::default()
    });
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: helper,
            call_text: "target_owner(value)".to_string(),
            arguments: vec!["value".to_string()],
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
    let probe = probe("src/owner.rs", "target_owner(value)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, Some(&chain), None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "reaches_through_helper");
    assert_eq!(related[0].1, RelationReason::HelperOwnerCall);
}

// #9567: operator syntax names no call, so the candidate index scans every
// test for an operator-trait owner; it must find what the full scan finds.
#[test]
fn indexed_and_full_scan_match_for_an_operator_impl_owner() -> Result<(), String> {
    let source = "pub struct Money(pub i64);\n\nimpl std::ops::Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Money(self.0 + other.0)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds_through_the_operator() {\n        assert_eq!(Money(1) + Money(2), Money(3));\n    }\n\n    #[test]\n    fn adds_integers() {\n        assert_eq!(1 + 2, 3);\n    }\n}\n";
    let file_facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        std::path::Path::new("src/lib.rs"),
        source,
    )
    .map_err(|error| error.to_string())?;
    let owner = file_facts
        .functions
        .iter()
        .find(|function| function.name == "add")
        .cloned()
        .ok_or("premise: the parser found the add impl method")?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: file_facts.functions.clone(),
        tests: file_facts.tests.clone(),
        files: std::iter::once((PathBuf::from("src/lib.rs"), file_facts)).collect(),
        ..Default::default()
    });
    assert_eq!(index.tests().len(), 2, "the parser summarized both tests");
    let probe = probe("src/lib.rs", "Money(self.0 + other.0)");
    let candidate_index = RelatedTestCandidateIndex::new(&index);

    let indexed = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        &candidate_index,
    );
    let full_scan = find_related_tests_with_candidates(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        RelatedTestCandidates::FullScan,
    );

    let names = |found: &[(&TestSummary, RelationReason)]| -> Vec<(String, RelationReason)> {
        found
            .iter()
            .map(|(test, reason)| (test.name.clone(), *reason))
            .collect()
    };
    let direct = (
        "adds_through_the_operator".to_string(),
        RelationReason::DirectOwnerCall,
    );
    assert!(
        names(&full_scan).contains(&direct),
        "{:?}",
        names(&full_scan)
    );
    assert!(
        !names(&full_scan)
            .contains(&("adds_integers".to_string(), RelationReason::DirectOwnerCall)),
        "{:?}",
        names(&full_scan)
    );
    assert_eq!(names(&indexed), names(&full_scan));
    Ok(())
}

// #6780 Devin review: parser-backed facts from a real test file. A
// closure or nested fn named like the wrapper shadows it, so the call
// earns no `HelperOwnerCall`; an unshadowed call still does.
#[test]
fn shadowed_wrapper_call_earns_no_helper_owner_call() -> Result<(), String> {
    let source = "#[test]\nfn closure_shadow() {\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(10), 5);\n}\n\n#[test]\nfn nested_fn_shadow() {\n    fn order_discount(_: u32) -> u32 { 5 }\n    assert_eq!(order_discount(10), 5);\n}\n\n#[test]\nfn call_before_shadow() {\n    assert_eq!(order_discount(10), 5);\n    let order_discount = |_: u32| 5;\n    assert_eq!(order_discount(9), 5);\n}\n\n#[test]\nfn unshadowed() {\n    assert_eq!(order_discount(10), 5);\n}\n";
    let file_facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        std::path::Path::new("tests/discount.rs"),
        source,
    )
    .map_err(|error| error.to_string())?;
    assert!(!file_facts.used_lexical_fallback);
    let owner = function("src/lib.rs", "is_bulk");
    let wrapper = function("src/lib.rs", "order_discount");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), wrapper.clone()],
        tests: file_facts.tests.clone(),
        files: std::iter::once((PathBuf::from("tests/discount.rs"), file_facts)).collect(),
        ..Default::default()
    });
    assert_eq!(index.tests().len(), 4, "the parser summarized every test");
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: wrapper,
            call_text: "if is_bulk(qty) {".to_string(),
            arguments: vec!["qty".to_string()],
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
    let probe = probe("src/lib.rs", "10 <= qty");
    let related = find_related_tests(&probe, Some(&owner), &index, true, Some(&chain), None);
    let helper: Vec<&str> = related
        .iter()
        .filter(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
        .map(|(test, _)| test.name.as_str())
        .collect();
    assert_eq!(helper, ["call_before_shadow", "unshadowed"], "{related:?}");
    Ok(())
}

#[test]
fn same_file_wrapper_test_keeps_the_helper_call_relation() {
    // #6694 / #6672: a test in the helper's own file that calls the
    // wrapper reaches the private helper through the typed chain. File
    // proximity or an owner-named test must not demote that call
    // relation to `same_test_file` / `owner_named_test`; a same-file
    // test that never calls the wrapper keeps `same_test_file`.
    let owner = function("src/lib.rs", "is_bulk");
    let wrapper = function("src/lib.rs", "order_discount");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), wrapper.clone()],
        tests: vec![
            test_with_call(
                "src/lib.rs",
                "ten_items_earn_the_bulk_discount",
                "assert_eq!(order_discount(10), 5);",
                "order_discount",
            ),
            test_with_call(
                "src/lib.rs",
                "is_bulk_named_wrapper_test",
                "assert_eq!(order_discount(9), 0);",
                "order_discount",
            ),
            test_with_call(
                "src/lib.rs",
                "quota_is_two_hundred",
                "assert_eq!(within_quota(200), true);",
                "within_quota",
            ),
        ],
        ..Default::default()
    });
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: wrapper,
            call_text: "if is_bulk(qty) {".to_string(),
            arguments: vec!["qty".to_string()],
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
    let probe = probe("src/lib.rs", "10 <= qty");

    // `find_related_tests` also asserts indexed/full-scan parity.
    {
        let related = find_related_tests(&probe, Some(&owner), &index, true, Some(&chain), None);
        let reasons: Vec<(&str, RelationReason)> = related
            .iter()
            .map(|(test, reason)| (test.name.as_str(), *reason))
            .collect();
        assert!(
            reasons.contains(&(
                "ten_items_earn_the_bulk_discount",
                RelationReason::HelperOwnerCall
            )),
            "{reasons:?}"
        );
        assert!(
            reasons.contains(&(
                "is_bulk_named_wrapper_test",
                RelationReason::HelperOwnerCall
            )),
            "{reasons:?}"
        );
        assert!(
            reasons.contains(&("quota_is_two_hundred", RelationReason::SameTestFile)),
            "{reasons:?}"
        );
    }
    // Without the chain the wrapper test is file proximity only.
    let unchained = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert!(
        unchained
            .iter()
            .all(|(_, reason)| *reason != RelationReason::HelperOwnerCall),
        "{unchained:?}"
    );
}

#[test]
fn camel_case_token_relates_no_snake_named_test_on_either_path() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "tests/other_area.rs",
            "io_error_is_reported",
            "assert!(run().is_ok());",
        )],
        ..Default::default()
    });
    let probe = probe("src/pipeline.rs", "IoError::default()");

    let indexed = find_related_tests_with_candidate_index(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        &RelatedTestCandidateIndex::new(&index),
    );
    let full_scan = find_related_tests_with_candidates(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        RelatedTestCandidates::FullScan,
    );

    // `io_error_is_reported` never calls the changed code; splitting
    // `IoError` into words would relate it on the full scan while the
    // index, queried with `ioerror`, would not.
    assert!(full_scan.is_empty(), "full scan must not split IoError");
    assert!(indexed.is_empty(), "index must not split IoError");
}

#[test]
fn indexed_body_call_matches_unicode_whitespace_before_paren() {
    let owner = function("src/owner.rs", "target_owner");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test(
            "tests/other_area.rs",
            "nonstandard_whitespace_case",
            "target_owner\u{00A0}(value);",
        )],
        ..Default::default()
    });
    let probe = probe("src/owner.rs", "target_owner(value)");

    // The legacy body scanner (`body_contains_owner_call`) trims any
    // Unicode whitespace before the call parenthesis; the candidate
    // index must index the same lexical call or the parity assertion
    // inside `find_related_tests` diverges from the full-scan oracle.
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "nonstandard_whitespace_case");
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn candidate_index_falls_back_for_short_owner_query() {
    let owner = function("src/lib.rs", "id");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test("tests/misc.rs", "id_behavior", "helper(1)")],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "id + 1");
    let candidate_index = RelatedTestCandidateIndex::new(&index);

    assert_eq!(
        candidate_index.candidate_indices(&probe, Some(&owner), None, None),
        vec![0],
        "a two-byte owner substring cannot use trigrams and must scan all tests"
    );
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::OwnerNamedTest);
}

#[test]
fn candidate_index_falls_back_for_unicode_owner_query() {
    let owner = function("src/lib.rs", "café");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test("tests/misc.rs", "unicode_case", "café(1)")],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "café(value)");
    let candidate_index = RelatedTestCandidateIndex::new(&index);

    assert_eq!(
        candidate_index.candidate_indices(&probe, Some(&owner), None, None),
        vec![0],
        "Unicode owner spellings must fail open to the legacy full candidate set"
    );
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn candidate_index_falls_back_for_raw_identifier_owner() {
    let owner = function("src/lib.rs", "r#type");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test("tests/misc.rs", "misc_case", "r#type(1)")],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "r#type(value)");
    let candidate_index = RelatedTestCandidateIndex::new(&index);

    assert_eq!(
        candidate_index.candidate_indices(&probe, Some(&owner), None, None),
        vec![0],
        "an owner spelling outside the lexical index must conservatively scan all tests"
    );

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn candidate_index_rebuild_reflects_changed_test_facts() {
    let owner = function("src/lib.rs", "target_owner");
    let probe = probe("src/lib.rs", "target_owner(value)");
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/misc.rs",
            "misc_case",
            "helper(1)",
            "helper",
        )],
        ..Default::default()
    });

    let before = RelatedTestCandidateIndex::new(&index);
    assert!(
        before
            .candidate_indices(&probe, Some(&owner), None, None)
            .is_empty(),
        "the old test facts must not fabricate a candidate"
    );

    *index.test_at_mut(0) = test_with_call(
        "tests/misc.rs",
        "misc_case",
        "target_owner(1)",
        "target_owner",
    );
    let after = RelatedTestCandidateIndex::new(&index);
    assert_eq!(
        after.candidate_indices(&probe, Some(&owner), None, None),
        vec![0],
        "a new analysis pass must derive candidates from the changed test facts"
    );
}

#[test]
fn given_owner_function_when_tests_share_name_across_packages_then_filters_to_package() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![
            test(
                "crates/crate_b/tests/score.rs",
                "crate_b_score_test",
                "score(2)",
            ),
            test(
                "crates/crate_a/tests/score.rs",
                "crate_a_score_test",
                "score(1)",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "crate_a_score_test");
}

/// #2971 / #3033 positive control: a cross-crate test that calls a
/// **uniquely-named** owner is retained via `DirectOwnerCall`. The owner
/// name `compute_hash` appears once in the workspace, so the bare call in
/// a separate crate's integration test is unambiguously calling the owner.
#[test]
fn given_unique_owner_when_cross_crate_test_calls_owner_then_retained() {
    let owner = function("crates/digest/src/lib.rs", "compute_hash");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "crates/digest-tests/tests/integration.rs",
            "hash_integration_test",
            "let result = compute_hash(b\"input\");",
            "compute_hash",
        )],
        ..Default::default()
    });
    let probe = probe("crates/digest/src/lib.rs", "compute_hash(input)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(
        related.len(),
        1,
        "cross-crate test calling unique owner should be retained"
    );
    assert_eq!(related[0].0.name, "hash_integration_test");
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// An impl-method owner is reachable only through a receiver, so a `.`
/// before the name must not disqualify the call. The `propagate_*` goldens
/// are exactly this shape — owner `Ledger::apply`, test body
/// `ledger.apply(5);` — and a `.`-rejecting matcher silently downgraded
/// them from `direct_owner_call` to `owner_named_test`, weakening the
/// relation on every method owner in the corpus.
#[test]
fn given_method_owner_when_test_calls_through_receiver_then_direct_owner_call() {
    // #7006: the owner here is genuinely a method owner (`Ledger::apply`,
    // as the contract above states) — a free-function `apply` with only
    // `ledger.apply(5)` to match now demotes to `weak_token_substring`.
    let owner = impl_function("src/lib.rs", "apply", "impl Ledger");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![TestSummary {
            name: "changes_balance".to_string(),
            file: PathBuf::from("tests/ledger_tests.rs"),
            start_line: 1,
            end_line: 4,
            body: "let mut ledger = Ledger::new(100);\nledger.apply(5);".into(),
            // Body-only: the receiver form is what must be credited.
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "self.persist(amount * 9)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "method owner must keep its calling test");
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// A method declared in `trait trait_name` at the root of `src/lib.rs`: the
/// trait's one declaring module, which a bare trait identity needs (#6732).
fn blanket_trait_decl(name: &str, trait_name: &str) -> FunctionSummary {
    let mut decl = function("src/lib.rs", name);
    decl.id = SymbolId(format!("src/lib.rs::{name}"));
    decl.item.has_self_param = true;
    decl.item.container = FunctionContainer::Trait {
        trait_name: trait_name.to_string(),
    };
    decl
}

fn impl_function(file: &str, name: &str, impl_segment: &str) -> FunctionSummary {
    let mut owner = function(file, name);
    owner.id = SymbolId(format!("{file}::{impl_segment}::{name}"));
    owner.item.has_self_param = true;
    owner
}

/// A parser-backed module-level free function: the only owner kind the
/// #7006 demotion applies to. (Named apart from the #4558
/// `free_function`, which establishes only the type-path authority.)
fn established_free_function(file: &str, name: &str) -> FunctionSummary {
    let mut owner = function(file, name);
    owner.item.container = FunctionContainer::Free;
    owner.item.has_body = true;
    owner.impl_context = FunctionImplContext::Free;
    owner
}

/// A parser-backed trait-declaration method. Its id carries no `::impl`
/// segment — the free-function-like shape is deliberate: only the
/// container fact distinguishes it from a free function, and the #7006
/// demotion must not fire for it.
fn trait_function(file: &str, name: &str, trait_name: &str) -> FunctionSummary {
    let mut owner = function(file, name);
    owner.item.container = FunctionContainer::Trait {
        trait_name: trait_name.to_string(),
    };
    owner.item.has_self_param = true;
    owner.item.has_body = true;
    owner
}

#[test]
fn impl_self_type_name_reads_trait_and_inherent_impl_segments() {
    assert_eq!(
        impl_self_type_name("src/lib.rs::impl Iterator for WhileSome::size_hint").as_deref(),
        Some("WhileSome")
    );
    assert_eq!(
        impl_self_type_name("src/lib.rs::impl Iterator for WhileSome<I>::size_hint").as_deref(),
        Some("WhileSome")
    );
    assert_eq!(
        impl_self_type_name("src/adaptors/mod.rs::impl WhileSome::size_hint").as_deref(),
        Some("WhileSome")
    );
    assert_eq!(
        impl_self_type_name("src/lib.rs::size_hint").as_deref(),
        None
    );
}

#[test]
fn impl_self_type_is_specialized_reads_type_arguments() {
    // A plain named self type is its own complete identity.
    assert!(!impl_self_type_is_specialized(
        "src/lib.rs::impl Render for f64::render"
    ));
    assert!(!impl_self_type_is_specialized(
        "src/lib.rs::impl Iterator for WhileSome::size_hint"
    ));
    // A type argument makes the compact name (`Site`) incomplete.
    assert!(impl_self_type_is_specialized(
        "src/lib.rs::impl Render for Site<u8>::render"
    ));
    assert!(impl_self_type_is_specialized(
        "src/lib.rs::impl Render for &Site<u8>::render"
    ));
    // A free function has no impl self type.
    assert!(!impl_self_type_is_specialized("src/lib.rs::render"));
}

#[test]
fn impl_trait_name_reads_only_trait_impl_segments() {
    let cases = [
        ("src/lib.rs::impl Render for f64::render", Some("Render")),
        (
            "src/lib.rs::impl fmt::Display for Site<T>::fmt",
            Some("Display"),
        ),
        (
            "src/lib.rs::impl Iterator for WhileSome<I>::size_hint",
            Some("Iterator"),
        ),
        ("src/lib.rs::impl From<f64> for Meters::from", None),
        ("src/adaptors/mod.rs::impl WhileSome::size_hint", None),
        ("src/lib.rs::size_hint", None),
    ];
    for (owner_id, expected) in cases {
        assert_eq!(impl_trait_name(owner_id).as_deref(), expected, "{owner_id}");
    }
}

/// #6732: two `render` impls. A test that calls the trait method through
/// its trait path on an `f64` argument reaches `impl Render for f64`
/// directly; the same call on a `u8` argument stays name-only.
#[test]
fn given_two_impls_when_test_calls_through_trait_path_then_argument_type_decides() {
    let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    let other = impl_function("src/lib.rs", "render", "impl Render for u8");
    for (body, expected) in [
        (
            "assert_eq!(Render::render(&-0.0f64), \"-0.0\");",
            RelationReason::DirectOwnerCall,
        ),
        (
            "assert_eq!(<f64 as Render>::render(&z), \"-0.0\");",
            RelationReason::DirectOwnerCall,
        ),
        (
            "assert_eq!(Render::render(&3u8), \"3\");",
            RelationReason::WeakTokenSubstring,
        ),
    ] {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner.clone(), other.clone()],
            tests: vec![test_with_call("tests/render.rs", "t", body, "render")],
            ..Default::default()
        });
        let probe = probe("src/lib.rs", "return String::from(\"-0.0\");");

        let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

        assert_eq!(related.len(), 1, "{body}");
        assert_eq!(related[0].1, expected, "{body}");
    }
    // The `&3u8` call that is name-only for the f64 impl reaches the u8 impl.
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other.clone()],
        tests: vec![test_with_call(
            "tests/render.rs",
            "t",
            "assert_eq!(Render::render(&3u8), \"3\");",
            "render",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "format!(\"{self}\")");
    let related = find_related_tests(&probe, Some(&other), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #6732: `(-0.0f64).to_text()` reaches `impl Render for f64` through the
/// blanket `impl<T: Render> ToText for T` body calling `self.render()`.
#[test]
fn given_blanket_to_text_when_test_pins_f64_then_reaches_render_impl() {
    let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    let mut blanket = impl_function("src/lib.rs", "to_text", "impl <T: Render> ToText for T");
    blanket.calls = vec![CallFact {
        line: 3,
        name: "render".to_string(),
        text: "self.render()".into(),
    }]
    .into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            owner.clone(),
            blanket,
            blanket_trait_decl("render", "Render"),
            blanket_trait_decl("to_text", "ToText"),
        ],
        tests: vec![test_with_call(
            "src/lib.rs",
            "negative_zero_keeps_its_sign",
            "assert_eq!((-0.0f64).to_text(), \"-0.0\");",
            "to_text",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "return String::from(\"-0.0\");");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::HelperOwnerCall);
}

/// #6732 review: indexed candidate selection must admit a blanket-only test
/// path that never names `render`.
#[test]
fn given_blanket_only_test_path_when_indexed_then_reaches_render_impl() {
    let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    let mut blanket = impl_function("src/lib.rs", "to_text", "impl <T: Render> ToText for T");
    blanket.calls = vec![CallFact {
        line: 3,
        name: "render".to_string(),
        text: "self.render()".into(),
    }]
    .into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            owner.clone(),
            blanket,
            blanket_trait_decl("render", "Render"),
            blanket_trait_decl("to_text", "ToText"),
        ],
        tests: vec![test_with_call(
            "tests/blanket.rs",
            "negative_zero",
            "assert_eq!((-0.0f64).to_text(), \"-0.0\");",
            "to_text",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "return String::from(\"-0.0\");");
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let related = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        &candidate_index,
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::HelperOwnerCall);
}

/// #6732 review: an unrelated same-name `render` call must not hide blanket reach.
#[test]
fn given_unrelated_render_call_when_test_also_calls_to_text_then_helper_owner_call() {
    let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    let other = impl_function("src/lib.rs", "render", "impl Render for Other");
    let mut blanket = impl_function("src/lib.rs", "to_text", "impl <T: Render> ToText for T");
    blanket.calls = vec![CallFact {
        line: 3,
        name: "render".to_string(),
        text: "self.render()".into(),
    }]
    .into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            owner.clone(),
            other,
            blanket,
            blanket_trait_decl("render", "Render"),
            blanket_trait_decl("to_text", "ToText"),
        ],
        tests: vec![{
            let mut test = test_with_call(
                "tests/blanket.rs",
                "mixed",
                "Other::render(&other); assert_eq!((-0.0f64).to_text(), \"-0.0\");",
                "render",
            );
            test.calls.push(CallFact {
                line: 2,
                name: "to_text".to_string(),
                text: "(-0.0f64).to_text()".into(),
            });
            test
        }],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "return String::from(\"-0.0\");");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::HelperOwnerCall);
}

/// (#6732 review) An associated function with no `self` takes its `Self`
/// from the expected return type: `let x: u8 = FromF64::from_f64(2.5f64)`
/// runs the u8 impl, so its `f64` argument must not select the f64 impl.
#[test]
fn given_trait_path_call_to_a_function_without_self_then_name_only_relation() {
    let mut owner = impl_function("src/lib.rs", "from_f64", "impl FromF64 for f64");
    owner.item.has_self_param = false;
    let mut other = impl_function("src/lib.rs", "from_f64", "impl FromF64 for u8");
    other.item.has_self_param = false;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![test_with_call(
            "tests/convert.rs",
            "t",
            "let x: u8 = FromF64::from_f64(2.5f64); assert_eq!(x, 2);",
            "from_f64",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "n");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #15277: `<f64 as FromF64>::from_f64(..)` names one impl of a function
/// without `self` outright, so it reaches that impl and no other.
#[test]
fn given_fully_qualified_call_to_a_function_without_self_then_only_the_named_impl_is_direct() {
    let mut float = impl_function("src/lib.rs", "from_f64", "impl FromF64 for f64");
    float.item.has_self_param = false;
    let mut byte = impl_function("src/lib.rs", "from_f64", "impl FromF64 for u8");
    byte.item.has_self_param = false;
    let mut other_trait = impl_function("src/lib.rs", "from_f64", "impl Parse for f64");
    other_trait.item.has_self_param = false;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![float.clone(), byte.clone(), other_trait.clone()],
        tests: vec![test_with_call(
            "tests/convert.rs",
            "t",
            "let x = <f64 as FromF64>::from_f64(2.5f64); assert_eq!(x, 2.5);",
            "from_f64",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "n");
    let reason = |owner: &FunctionSummary| {
        let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
        assert_eq!(related.len(), 1, "{}", owner.id.0);
        related[0].1
    };

    assert_eq!(reason(&float), RelationReason::DirectOwnerCall);
    assert_eq!(reason(&byte), RelationReason::WeakTokenSubstring);
    assert_eq!(reason(&other_trait), RelationReason::WeakTokenSubstring);

    // A trait-path call names no impl, so it settles none of them.
    let trait_path = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![float.clone(), byte.clone(), other_trait.clone()],
        tests: vec![test_with_call(
            "tests/convert.rs",
            "t",
            "let x = FromF64::from_f64(2.5f64); assert_eq!(x, 2.5);",
            "from_f64",
        )],
        ..Default::default()
    });
    let related = find_related_tests(&probe, Some(&float), &trait_path, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #9172: a Rust keyword in the changed expression is syntax, not a name
/// token. `ready_return` / `wait_while` must not relate to an owner they
/// never call; a real identifier token still relates through the same
/// fallback.
#[test]
fn keyword_probe_tokens_do_not_relate_tests_by_name() {
    let owner = function("src/lib.rs", "compute");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![
            test_with_call("tests/other.rs", "ready_return", "ready(false);", "ready"),
            test_with_call("tests/other.rs", "wait_while", "ready(true);", "ready"),
            test_with_call(
                "tests/other.rs",
                "while_budget_loads",
                "ready(true);",
                "ready",
            ),
            test_with_call(
                "tests/other.rs",
                "scale_factor_loads",
                "ready(true);",
                "ready",
            ),
        ],
        ..Default::default()
    });
    for expression in ["return n * 3", "while let Some(x) = q.pop()"] {
        let related = find_related_tests(
            &probe("src/lib.rs", expression),
            Some(&owner),
            &index,
            true,
            None,
            None,
        );
        assert!(related.is_empty(), "{expression}: {related:?}");
    }
    // A keyword-prefixed identifier is a different token and still relates;
    // a raw identifier (`r#match`) tokenizes to the bare keyword and is
    // dropped (fail closed: only a weak name link is withheld).
    let prefixed = find_related_tests(
        &probe("src/lib.rs", "return while_budget * n"),
        Some(&owner),
        &index,
        true,
        None,
        None,
    );
    assert_eq!(prefixed.len(), 1, "{prefixed:?}");
    assert_eq!(prefixed[0].0.name, "while_budget_loads");
    let raw = find_related_tests(
        &probe("src/lib.rs", "return r#match * n"),
        Some(&owner),
        &index,
        true,
        None,
        None,
    );
    assert!(raw.is_empty(), "{raw:?}");
    // Positive control: a non-keyword identifier token still relates.
    let related = find_related_tests(
        &probe("src/lib.rs", "return scale_factor * n"),
        Some(&owner),
        &index,
        true,
        None,
        None,
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "scale_factor_loads");
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #6732: a trait-qualified call relates to `impl impl_trait for
/// impl_type` only when the qualifier is that trait and the first
/// argument's own syntax names the type. Another trait, a type path that
/// is not the trait, an untyped argument, or an inherent owner (no trait)
/// fail closed.
#[test]
fn trait_qualified_call_resolves_by_its_first_argument() {
    let cases = [
        ("Render::render(&-0.0f64);", Some("Render"), true),
        ("crate::Render::render(&1.5f64);", Some("Render"), true),
        ("Render::render( &mut 2f64 , 3);", Some("Render"), true),
        (
            "let z: f64 = -0.0; Render::render(&z);",
            Some("Render"),
            true,
        ),
        (
            "let z = Wrap::new(1); Render::render(&z);",
            Some("Render"),
            false,
        ),
        (
            "let s = Site::new(); Render::render(&s);",
            Some("Render"),
            false,
        ),
        ("Render::render(&Site::new());", Some("Render"), false),
        ("<f64 as Render>::render(&z);", Some("Render"), true),
        ("<f64 as crate::Render>::render(&z);", Some("Render"), true),
        ("<u8 as Render>::render(&z);", Some("Render"), false),
        ("<f64 as Show>::render(&z);", Some("Render"), false),
        ("<f64 as Render>::render(&z);", None, false),
        ("Show::render(&-0.0f64);", Some("Render"), false),
        ("Codec::render(&-0.0f64);", None, false),
        ("Render::render(&-0.0f32);", Some("Render"), false),
        ("Render::render(&-0.0);", Some("Render"), false),
        ("Render::render(&make(1f64));", Some("Render"), false),
        ("Render::render(&(1f64, 2));", Some("Render"), false),
        ("Render::render(", Some("Render"), false),
        (
            "let s = \"Render::render(&1f64)\"; other.render();",
            Some("Render"),
            false,
        ),
    ];
    for (body, impl_trait, expected) in cases {
        let summary = test("tests/render.rs", "t", body);
        assert_eq!(
            method_call_resolves_to_impl(&summary, "render", "f64", impl_trait),
            expected,
            "{body} with trait {impl_trait:?}"
        );
    }
}

/// #6732: a struct, tuple-struct or variant literal argument names its
/// type; an associated function or constant does not.
#[test]
fn trait_qualified_call_resolves_a_constructor_argument() {
    for (body, expected) in [
        ("Render::render(&Site::new());", false),
        ("Render::render(&Site { x: 1 });", true),
        ("Render::render(&Site::new().cache());", false),
        ("Render::render(&Site::default());", false),
        ("Render::render(&Site::CACHE);", false),
        ("Render::render(&m::Site(1));", false),
        ("Render::render(&Kind::Site(1));", false),
        ("let s = Site::new(); Render::render(&s);", false),
        ("let s: Site = Site::new(); Render::render(&s);", true),
        ("let s = Site { x: 1 }; Render::render(&s);", true),
        ("let s = Site { x: 1 }.cache(); Render::render(&s);", false),
        ("Render::render(&Site(1));", true),
        ("Render::render(&Site::with_cache());", false),
        ("Render::render(&Site::from_parts(1));", false),
        ("Render::render(&Site::new_empty());", false),
        ("Render::render(&Site::<u8>::new());", false),
        ("<Site<u16> as Render>::render(&s);", false),
        ("<Site as Render>::render(&s);", true),
        ("Render::render(&Cache::new());", false),
    ] {
        let summary = test("tests/render.rs", "t", body);
        assert_eq!(
            method_call_resolves_to_impl(&summary, "render", "Site", Some("Render")),
            expected,
            "{body}"
        );
    }
}

/// (#6732 review) A raw call line is unmasked: a trait-path form quoted
/// in a string or comment beside an unrelated `other.render()` must not
/// resolve the call to the impl it names.
#[test]
fn quoted_trait_path_call_on_a_raw_call_line_does_not_resolve() {
    let cases = [
        "let x = other.render(); // <f64 as Render>::render(&z)",
        "let x = other.render(\"<f64 as Render>::render(\");",
        "let x = other.render(); // Render::render(&1f64)",
        "let x = other.render(); /* Render::render(&1f64) */",
    ];
    for line in cases {
        let mut summary = test("tests/render.rs", "t", line);
        summary.calls = vec![CallFact {
            line: 1,
            name: "render".to_string(),
            text: line.to_string().into(),
        }]
        .into();
        assert!(
            !method_call_resolves_to_impl(&summary, "render", "f64", Some("Render")),
            "{line}"
        );
    }
}

/// #4760: two impls of one trait method. A test that calls the method on
/// the *other* type is name-only, not `direct_owner_call`.
#[test]
fn given_two_impls_when_test_calls_other_type_then_name_only_relation() {
    let owner = impl_function("src/lib.rs", "size_hint", "impl Iterator for WhileSome");
    let other = impl_function("src/lib.rs", "size_hint", "impl Iterator for Combinations");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![test_with_call(
            "tests/size_hints.rs",
            "combinations_inexact_size_hints",
            "let it = Combinations { remaining: 3 };\nassert_eq!(it.size_hint().1, Some(3));",
            "size_hint",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, self.iter.size_hint().1)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "the same-named call is still related");
    assert_eq!(related[0].0.name, "combinations_inexact_size_hints");
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "an unresolved / other-type receiver cannot be direct_owner_call"
    );
}

/// #4760: the same two-impl workspace, but the test constructs the
/// changed type. Receiver identity keeps `direct_owner_call`.
#[test]
fn given_two_impls_when_test_calls_owner_type_then_direct_owner_call() {
    let owner = impl_function("src/lib.rs", "size_hint", "impl Iterator for WhileSome");
    let other = impl_function("src/lib.rs", "size_hint", "impl Iterator for Combinations");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![test_with_call(
            "tests/size_hints.rs",
            "while_some_size_hint_upper_bound",
            "let it = WhileSome { inner: vec![Some(1), Some(2)] };\nassert_eq!(it.size_hint().1, Some(2));",
            "size_hint",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, self.iter.size_hint().1)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "while_some_size_hint_upper_bound");
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #4760: itertools shape — extension-method construction never names
/// the type, so the receiver stays unresolved and cannot be direct.
#[test]
fn given_two_impls_when_receiver_type_is_unresolved_then_name_only_relation() {
    let owner = impl_function("src/lib.rs", "size_hint", "impl Iterator for WhileSome");
    let other = impl_function("src/lib.rs", "size_hint", "impl Iterator for Combinations");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![test_with_call(
            "tests/test_std.rs",
            "combinations_inexact_size_hints",
            "let it = (0..3).combinations(2);\nassert_eq!(it.size_hint().1, Some(3));",
            "size_hint",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, None)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #6713 bytesize shape: a free `kb` beside the associated
/// `ByteSize::kb`. Returns the free owner and the related-test reason
/// for one test body.
fn free_kb_relation(body: &str) -> Vec<RelationReason> {
    let owner = free_function("src/lib.rs", "kb");
    let mut method = impl_function("src/lib.rs", "kb", "impl ByteSize");
    method.impl_context = FunctionImplContext::Impl {
        self_type: "ByteSize".to_string(),
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), method],
        tests: vec![test_with_call(
            "tests/units.rs",
            "test_comparison",
            body,
            "kb",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "size.into() * KB");
    find_related_tests(&probe, Some(&owner), &index, true, None, None)
        .into_iter()
        .map(|(_, reason)| reason)
        .collect()
}

/// Related-test relation for the free `kb` owner when the test's call
/// facts come from the real extractor (not hand-built facts).
fn free_kb_relation_from_extracted_calls(body: &str) -> Vec<RelationReason> {
    let owner = free_function("src/lib.rs", "kb");
    let mut test = test_with_call("tests/units.rs", "test_comparison", body, "kb");
    test.calls = crate::analysis::extract::extract_call_facts(body, 1).into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "size.into() * KB");
    find_related_tests(&probe, Some(&owner), &index, true, None, None)
        .into_iter()
        .map(|(_, reason)| reason)
        .collect()
}

/// #8999: a test that calls the free function only through a local alias
/// of its module path is a direct owner call; an alias of a same-named
/// associated function, a local closure, or a quoted token is not.
#[test]
fn given_free_fn_when_test_calls_it_through_a_local_alias_then_direct_owner_call() {
    assert_eq!(
        free_kb_relation_from_extracted_calls("let f = units::kb;\nassert_eq!(f(1), 1000);"),
        vec![RelationReason::DirectOwnerCall]
    );
    for body in [
        // associated function of a type, not the free function
        "let f = ByteSize::kb;\nassert_eq!(f(1), 1000);",
        // local closure named like the owner
        "let kb = |x: u64| x * 1000;\nlet f = kb;\nassert_eq!(f(1), 1000);",
        // alias never called; the owner name only appears quoted
        "let f = units::kb;\nassert_eq!(g(1), \"kb(1)\");",
    ] {
        assert_ne!(
            free_kb_relation_from_extracted_calls(body),
            vec![RelationReason::DirectOwnerCall],
            "{body}"
        );
    }
}

/// #6713: `ByteSize::kb(1000)` calls the associated function, never the
/// free `kb`, so it cannot be a direct owner call of the free function.
#[test]
fn given_free_fn_when_test_calls_same_named_type_path_then_name_only_relation() {
    assert_eq!(
        free_kb_relation("assert!(ByteSize::mb(1) == ByteSize::kb(1000));"),
        vec![RelationReason::WeakTokenSubstring]
    );
    // A quoted or commented bare call is not a call.
    assert_eq!(
        free_kb_relation(
            "// kb(1) is the free form\nassert_eq!(ByteSize::kb(1).to_string(), \"kb(1)\");"
        ),
        vec![RelationReason::WeakTokenSubstring]
    );
}

/// #6713: a receiver call reaches a method, not the free function.
#[test]
fn given_free_fn_when_test_calls_same_named_method_then_name_only_relation() {
    assert_eq!(
        free_kb_relation("let size = Units;\nassert_eq!(size.kb(), 1000);"),
        vec![RelationReason::WeakTokenSubstring]
    );
}

/// #6713 review: a nested `fn kb(..)` declaration defines the name, it
/// does not call it, so it cannot restore the direct free-owner relation
/// over a same-named type-path call.
#[test]
fn given_free_fn_when_test_declares_same_named_fn_then_name_only_relation() {
    // Reader level: the declaration is not a free call, a later real
    // call still is.
    assert!(!text_has_free_function_call(
        "fn kb(x: u64) -> u64 { x }",
        "kb"
    ));
    assert!(!text_has_free_function_call(
        "fn  kb (x: u64) -> u64 { x }",
        "kb"
    ));
    assert!(text_has_free_function_call(
        "unsafe fn kb(x: u64) { }\nassert_eq!(kb(1), 1000);",
        "kb"
    ));
    // Relation mode: declaration plus a type-path call stays weak.
    assert_eq!(
        free_kb_relation("fn kb(x: u64) -> u64 { x }\nassert_eq!(ByteSize::kb(1), 1000);"),
        vec![RelationReason::WeakTokenSubstring]
    );
}

/// #6713 review: a bare `name(` token inside an opaque property macro is
/// macro-internal syntax, not a call the test makes, so it cannot
/// restore the direct free-owner relation over a same-named type-path
/// call — the same exclusion `body_contains_owner_call` already applies.
#[test]
fn given_free_fn_when_bare_token_is_inside_opaque_property_macro_then_name_only_relation() {
    let assertion_line = "assert_eq!(ByteSize::kb(2), 1000);";
    let body = format!(
        "{assertion_line}\nproptest!(|input in 0u8..10| {{ prop_assert_eq!(kb(input), 1000); }});"
    );
    // The captured call is the ordinary associated-call line; the bare
    // token only exists inside the opaque macro range of the body.
    let owner = free_function("src/lib.rs", "kb");
    let mut method = impl_function("src/lib.rs", "kb", "impl ByteSize");
    method.impl_context = FunctionImplContext::Impl {
        self_type: "ByteSize".to_string(),
    };
    let mut test = test_with_call("tests/units.rs", "test_comparison", &body, "kb");
    test.calls[0].text = assertion_line.to_string().into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), method],
        tests: vec![test],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "size.into() * KB");
    assert_eq!(
        find_related_tests(&probe, Some(&owner), &index, true, None, None)
            .into_iter()
            .map(|(_, reason)| reason)
            .collect::<Vec<_>>(),
        vec![RelationReason::WeakTokenSubstring]
    );
}

/// #6713 review: a macro-internal `kb(` token does not hide a genuine
/// bare call later in the body — every free-call spelling is checked
/// against the opaque ranges, so the later call keeps the direct
/// relation.
#[test]
fn given_free_fn_when_genuine_call_follows_macro_internal_token_then_direct_owner_call() {
    let owner = free_function("src/lib.rs", "kb");
    let mut method = impl_function("src/lib.rs", "kb", "impl ByteSize");
    method.impl_context = FunctionImplContext::Impl {
        self_type: "ByteSize".to_string(),
    };
    let body = "let _ = ByteSize::kb(1);\nproptest!(|input in 0u8..10| { prop_assert_eq!(kb(input), 1000); });\nassert_eq!(kb(2), 1000);";
    let mut test = test_with_call("tests/units.rs", "test_comparison", body, "kb");
    // No captured free-call fact: the captured line is the associated
    // call, so the fallback must find the later genuine bare call.
    test.calls[0].text = "let _ = ByteSize::kb(1);".to_string().into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), method],
        tests: vec![test],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "size.into() * KB");
    assert_eq!(
        find_related_tests(&probe, Some(&owner), &index, true, None, None)
            .into_iter()
            .map(|(_, reason)| reason)
            .collect::<Vec<_>>(),
        vec![RelationReason::DirectOwnerCall]
    );
}

/// #6713 controls: bare and module-qualified spellings call the free
/// function and stay direct.
#[test]
fn given_free_fn_when_test_calls_it_bare_or_through_a_module_then_direct_owner_call() {
    for body in [
        "assert_eq!(kb(1), 1000);",
        "assert_eq!(bytesize::kb(1), 1000);",
        "assert_eq!(crate::kb(1), 1000);",
        "assert_eq!(super :: kb (1), 1000);",
        "assert_eq!(ByteSize::kb(1).0, kb(1));",
    ] {
        assert_eq!(
            free_kb_relation(body),
            vec![RelationReason::DirectOwnerCall],
            "{body}"
        );
    }
}

/// #6713: the type-path reader covers `Self`, generic and qualified-self
/// spellings, and a free function whose impl context the parser did not
/// establish keeps the old relation (fail open).
#[test]
fn free_function_call_reader_rejects_type_paths_and_receivers() {
    for text in [
        "Self::kb(1)",
        "ByteSize::<u64>::kb(1)",
        "<ByteSize as Units>::kb(1)",
        "x.kb(1)",
        "x . kb(1)",
        "kbs(1)",
        "as_kb(1)",
        "kb",
        "ByteSize::kb::<u32>(1)",
        "kb::Unit",
        "kb::<u32",
        "u64::kb(1)",
        "str :: kb(1)",
    ] {
        assert!(!text_has_free_function_call(text, "kb"), "{text}");
    }
    for text in [
        "kb(1)",
        "kb (1)",
        "units::kb(1)",
        "(kb)(1) + kb(2)",
        "kb::<u32>(1)",
        "units::kb :: <Vec<u8>> (1)",
        "r#kb(1)",
        "kb::<fn() -> u8>(f)",
        // The first dot of a range is not a receiver dot (#7006 rule).
        "(0..kb(1)).sum()",
    ] {
        assert!(text_has_free_function_call(text, "kb"), "{text}");
    }

    assert_eq!(
        free_function_call_text("assert_eq!(ByteSize::kb(1).0, kb(2));", "kb"),
        Some("kb(2));")
    );
    assert_eq!(
        free_function_call_text(r#"note("kb(1)", ByteSize::kb(2), kb(3))"#, "kb"),
        Some("kb(3))")
    );
    assert_eq!(free_function_call_text("ByteSize::kb(2)", "kb"), None);
    // A spaced or turbofish free call has no `kb(` span of its own; the
    // later `ByteSize::kb(9)` must not supply one.
    assert_eq!(
        free_function_call_text("kb (1) + ByteSize::kb(9)", "kb"),
        None
    );
    assert_eq!(free_function_call_text("kb::<u8>(1) + x.kb(9)", "kb"), None);
    assert_eq!(
        free_function_call_text("kb::<u8>(1) + kb(2)", "kb"),
        Some("kb(2)")
    );

    let mut owner = free_function("src/lib.rs", "kb");
    owner.impl_context = FunctionImplContext::Unknown;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            owner.clone(),
            impl_function("src/lib.rs", "kb", "impl ByteSize"),
        ],
        tests: vec![test_with_call(
            "tests/units.rs",
            "test_comparison",
            "assert!(ByteSize::kb(1) < ByteSize::kib(1));",
            "kb",
        )],
        ..Default::default()
    });
    let related = find_related_tests(
        &probe("src/lib.rs", "size.into() * KB"),
        Some(&owner),
        &index,
        true,
        None,
        None,
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #4760: UFCS `WhileSome::size_hint(&it)` names the impl type.
#[test]
fn given_two_impls_when_test_uses_owner_ufcs_then_direct_owner_call() {
    let owner = impl_function("src/lib.rs", "size_hint", "impl Iterator for WhileSome");
    let other = impl_function("src/lib.rs", "size_hint", "impl Iterator for Combinations");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![test_with_call(
            "tests/size_hints.rs",
            "while_some_ufcs",
            "let it = WhileSome { inner: vec![] };\nassert_eq!(WhileSome::size_hint(&it).1, Some(0));",
            "size_hint",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, self.iter.size_hint().1)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// Unique impl methods keep `direct_owner_call` even when the binding
/// does not spell the type — uniqueness is enough when there is no
/// competing definition (#4760 does not apply).
#[test]
fn given_unique_impl_method_when_receiver_type_is_unresolved_then_direct_owner_call() {
    let owner = impl_function("src/lib.rs", "apply", "impl Ledger");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/ledger_tests.rs",
            "changes_balance",
            "let mut ledger = new_ledger();\nledger.apply(5);",
            "apply",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "self.persist(amount * 9)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #6951: a unique impl method whose type the test's own module
/// shadows. The test binds a test-local `Window` and calls its derived
/// `clone` — never the production owner — so the relation is name-only,
/// not `direct_owner_call`, even though the name is unique.
#[test]
fn given_unique_impl_method_when_test_module_shadows_type_then_name_only_relation() {
    let owner = impl_function("src/lib.rs", "clone", "impl Clone for Window");
    let mut shadow_test = test_with_call(
        "src/lib.rs",
        "a_clone_equals_its_original",
        "let window = Window { start: 3, end: 9 };\nassert_eq!(window.clone(), window);",
        "clone",
    );
    shadow_test.start_line = 23;
    shadow_test.end_line = 26;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![shadow_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", SHADOWED_WINDOW_SOURCE);
    let probe = probe("src/lib.rs", "start: self.start");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "the same-named call is still related");
    assert_eq!(related[0].0.name, "a_clone_equals_its_original");
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "a receiver shadowed by the test module cannot be direct_owner_call"
    );
}

/// #6951 preserve: the same unique-name shape without a shadowing
/// declaration keeps `direct_owner_call`. The file parses and the
/// receiver resolves to the production type.
#[test]
fn given_unique_impl_method_when_no_shadow_then_direct_owner_call() {
    let owner = impl_function("src/lib.rs", "apply", "impl Ledger");
    let mut ledger_test = test_with_call(
        "src/lib.rs",
        "changes_balance",
        "let mut ledger = Ledger { balance: 0 };\nledger.apply(5);",
        "apply",
    );
    ledger_test.start_line = 16;
    ledger_test.end_line = 19;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![ledger_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", UNSHADOWED_LEDGER_SOURCE);
    let probe = probe("src/lib.rs", "self.persist(amount * 9)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #6951 with ambiguity: two impls of one method, and the test module
/// shadows the owner's type. The receiver name matches, but it binds
/// the shadow — name-only, not `direct_owner_call`.
#[test]
fn given_two_impls_when_test_module_shadows_owner_type_then_name_only_relation() {
    let owner = impl_function("src/lib.rs", "size_hint", "impl Iterator for WhileSome");
    let other = impl_function("src/lib.rs", "size_hint", "impl Iterator for Combinations");
    let mut shadow_test = test_with_call(
        "src/lib.rs",
        "while_some_size_hint_upper_bound",
        "let it = WhileSome { inner: vec![Some(1)] };\nassert_eq!(it.size_hint().1, Some(1));",
        "size_hint",
    );
    shadow_test.start_line = 16;
    shadow_test.end_line = 19;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), other],
        tests: vec![shadow_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", SHADOWED_WHILE_SOME_SOURCE);
    let probe = probe("src/lib.rs", "(0, self.iter.size_hint().1)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "a shadowed receiver cannot be direct_owner_call even when the name resolves"
    );
}

/// Fixture-shaped source for the unique-name shadow test: production
/// `Window` with a hand-written `Clone`, and `mod tests` declaring its
/// own same-name `Window`. The test fn spans lines 23-26.
const SHADOWED_WINDOW_SOURCE: &str = "pub struct Window {\n    start: u32,\n    end: u32,\n}\n\nimpl Clone for Window {\n    fn clone(&self) -> Self {\n        Window {\n            start: self.start,\n            end: self.end,\n        }\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    struct Window {\n        start: u32,\n        end: u32,\n    }\n\n    #[test]\n    fn a_clone_equals_its_original() {\n        let window = Window { start: 3, end: 9 };\n        assert_eq!(window.clone(), window);\n    }\n}\n";

/// #7053 fixture: production `trait Render` with `f64` and `u8` impls,
/// plus a test module that either redeclares `Render` (`shadow`) or only
/// imports the production trait. Returns the source and the 1-based line
/// span of the test fn.
fn render_trait_source(shadow: bool, test_body: &str) -> (String, usize, usize) {
    let mut source = String::from(
        "pub trait Render { fn render(&self) -> String; }\nimpl Render for f64 { fn render(&self) -> String { String::new() } }\nimpl Render for u8 { fn render(&self) -> String { format!(\"{self}\") } }\n\n#[cfg(test)]\nmod tests {\n",
    );
    if shadow {
        source.push_str("    trait Render { fn render(&self) -> String; }\n    impl Render for f64 { fn render(&self) -> String { String::new() } }\n");
    } else {
        source.push_str("    use super::Render;\n");
    }
    source.push_str("    #[test]\n");
    let start = source.matches('\n').count() + 1;
    source.push_str(&format!("    fn t() {{ {test_body} }}\n}}\n"));
    let end = source.matches('\n').count();
    (source, start, end)
}

fn render_trait_relation(
    shadow: bool,
    test_body: &str,
    owner_segment: &str,
    two_impls: bool,
) -> RelationReason {
    let (source, start, end) = render_trait_source(shadow, test_body);
    let owner = impl_function("src/lib.rs", "render", owner_segment);
    let mut test = test_with_call("src/lib.rs", "t", test_body, "render");
    test.start_line = start;
    test.end_line = end;
    let mut functions = vec![owner.clone()];
    if two_impls {
        functions.push(impl_function("src/lib.rs", "render", "impl Render for u8"));
    }
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests: vec![test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", &source);
    let probe = probe("src/lib.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// #7053: a test module that declares its own `trait Render` makes
/// `Render::render(..)` and `.render()` name the test-local trait, so the
/// production `impl Render for f64` is not reached, in the ambiguous and
/// the unique-name branch, for the path and the receiver form.
#[test]
fn given_test_module_redeclares_owner_trait_then_name_only_relation() {
    for body in [
        r#"assert_eq!(Render::render(&-0.0f64), "");"#,
        r#"assert_eq!((-0.0f64).render(), "");"#,
    ] {
        for two_impls in [true, false] {
            assert_eq!(
                render_trait_relation(true, body, "impl Render for f64", two_impls),
                RelationReason::WeakTokenSubstring,
                "shadowed trait must not be direct_owner_call: {body} two_impls={two_impls}"
            );
        }
    }
}

/// #7053 control: the same tests with the production trait in scope (no
/// redeclaration) keep `direct_owner_call`, so the refusal is the shadow
/// and nothing else.
#[test]
fn given_test_module_imports_owner_trait_then_direct_owner_call() {
    for body in [
        r#"assert_eq!(Render::render(&-0.0f64), "");"#,
        r#"assert_eq!((-0.0f64).render(), "");"#,
    ] {
        assert_eq!(
            render_trait_relation(false, body, "impl Render for f64", true),
            RelationReason::DirectOwnerCall,
            "{body}"
        );
    }
}

/// #7087: production `trait Render` with a hand-written `impl Render for
/// f64` (`fn render` on line 3) and an out-of-line `#[cfg(test)] mod
/// helpers;` (`mod` token on line 7).
const TRAIT_LIB_SOURCE: &str = "pub trait Render { fn render(&self) -> String; }\nimpl Render for f64 {\n    fn render(&self) -> String { String::new() }\n}\n\n#[cfg(test)]\nmod helpers;\n";

/// #7087: the nested child test calls `render` on a float. The test fn
/// spans line 4.
const TRAIT_CHILD_SOURCE: &str =
    "use super::*;\n\n#[test]\nfn t() { assert_eq!((-0.0f64).render(), \"\"); }\n";

/// The relation of the nested out-of-line trait shape, with `helpers_src`
/// as the `helpers` parent module (declaring `mod render_tests;` on
/// `mod_line`). `two_impls` adds a second `render` owner so the
/// ambiguous-name branch is exercised too.
fn out_of_line_trait_relation(
    helpers_src: &str,
    mod_line: usize,
    two_impls: bool,
) -> RelationReason {
    let mut owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    owner.start_line = 3;
    let mut functions = vec![owner.clone()];
    if two_impls {
        let mut other = impl_function("src/lib.rs", "render", "impl Render for u8");
        other.start_line = 90;
        functions.push(other);
    }
    let mut child_test = test_with_call(
        "src/helpers/render_tests.rs",
        "t",
        "assert_eq!((-0.0f64).render(), \"\");",
        "render",
    );
    child_test.start_line = 4;
    child_test.end_line = 4;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests: vec![child_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", TRAIT_LIB_SOURCE);
    with_source(&mut index, "src/helpers.rs", helpers_src);
    with_source_provenance(
        &mut index,
        "src/helpers/render_tests.rs",
        TRAIT_CHILD_SOURCE,
        SourceRoleProvenance {
            edges: vec![
                composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 7, true),
                composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/render_tests.rs",
                    "render_tests",
                    mod_line,
                    false,
                ),
            ],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    let probe = probe("src/lib.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// #7087 (the out-of-line analog of #7053): the `helpers` parent module
/// declares its own `trait Render` at its root, so the nested child test's
/// `.render()` names the test-local trait, not the production impl. A
/// raw-identifier declaration shadows the same name.
#[test]
fn given_out_of_line_parent_declares_owner_trait_then_name_only_relation() {
    for helpers in [
        "trait Render { fn render(&self) -> String; }\n\nmod render_tests;\n",
        "trait r#Render { fn render(&self) -> String; }\n\nmod render_tests;\n",
    ] {
        for two_impls in [true, false] {
            assert_eq!(
                out_of_line_trait_relation(helpers, 3, two_impls),
                RelationReason::WeakTokenSubstring,
                "parent trait shadow must not be direct_owner_call: {helpers:?} two_impls={two_impls}"
            );
        }
    }
}

/// #7087 precision: the same nested layout with no parent declaration, or
/// a parent that only imports the production trait, keeps
/// `direct_owner_call`. The production root's `trait Render` is the
/// owner's own scope and never a shadow.
#[test]
fn given_out_of_line_parent_without_trait_declaration_then_direct_owner_call() {
    for (helpers, mod_line) in [
        ("mod render_tests;\n", 1),
        ("use crate::Render;\n\nmod render_tests;\n", 3),
    ] {
        for two_impls in [true, false] {
            assert_eq!(
                out_of_line_trait_relation(helpers, mod_line, two_impls),
                RelationReason::DirectOwnerCall,
                "{helpers:?} two_impls={two_impls}"
            );
        }
    }
}

/// #7123 fixture: the issue's exact repro — production `trait Counter`
/// with a default `fn advance`, plus a test module that either redeclares
/// `Counter` (`shadow`) or only imports the production items. Returns the
/// source and the 1-based line span of the test fn.
fn counter_default_source(shadow: bool, test_body: &str) -> (String, usize, usize) {
    let mut source = String::from(
        "pub trait Counter {\n    fn step(&self) -> u32;\n    fn advance(&self) -> u32 { 4 * self.step() }\n}\npub struct Unit;\nimpl Counter for Unit { fn step(&self) -> u32 { 2 } }\n\n#[cfg(test)]\nmod tests {\n",
    );
    if shadow {
        source.push_str("    trait Counter {\n        fn step(&self) -> u32;\n        fn advance(&self) -> u32 { 8 }\n    }\n    impl Counter for Unit { fn step(&self) -> u32 { 2 } }\n");
    } else {
        source.push_str("    use super::*;\n");
    }
    source.push_str("    #[test]\n");
    let start = source.matches('\n').count() + 1;
    source.push_str(&format!("    fn advances() {{ {test_body} }}\n}}\n"));
    let end = source.matches('\n').count();
    (source, start, end)
}

/// The relation of the #7123 shape: the owner is the trait-declaration
/// default method (its id carries no `::impl` segment), and the test
/// calls it through `test_body`.
fn counter_default_relation(shadow: bool, test_body: &str) -> RelationReason {
    let (source, start, end) = counter_default_source(shadow, test_body);
    let mut owner = trait_function("src/lib.rs", "advance", "Counter");
    owner.start_line = 3;
    let mut test = test_with_call("src/lib.rs", "advances", test_body, "advance");
    test.start_line = start;
    test.end_line = end;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", &source);
    let probe = probe("src/lib.rs", "4 * self.step()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// [`counter_default_relation`] for a parsed `fn` body (the shape the
/// syntax-based receiver rules read), with extra indexed functions and
/// the source optionally ending in extra items.
fn counter_default_fn_relation(
    test_body: &str,
    extra: Vec<FunctionSummary>,
    source_suffix: &str,
) -> RelationReason {
    let (mut source, start, end) = counter_default_source(false, test_body);
    source.push_str(source_suffix);
    let mut owner = trait_function("src/lib.rs", "advance", "Counter");
    owner.start_line = 3;
    let body = format!("fn advances() {{ {test_body} }}");
    let mut test = test_with_call("src/lib.rs", "advances", &body, "advance");
    test.start_line = start;
    test.end_line = end;
    let mut functions = vec![owner.clone()];
    functions.extend(extra);
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests: vec![test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", &source);
    let probe = probe("src/lib.rs", "4 * self.step()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// #7123: a test module that redeclares the production trait shadows a
/// trait-declaration default-method owner exactly like a trait-impl owner
/// (#7053): every trait-path spelling names the test-local trait, so the
/// production default never runs. The `self::` form is the issue's exact
/// repro; the bare form pins the owner-kind mechanism (pre-fix every
/// spelling was credited).
#[test]
fn given_test_module_redeclares_default_method_trait_then_name_only_relation() {
    for body in [
        r#"assert_eq!(self::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(super::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(crate::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(Counter::advance(&Unit), 8);"#,
    ] {
        assert_eq!(
            counter_default_relation(true, body),
            RelationReason::WeakTokenSubstring,
            "shadowed default-method trait must not be direct_owner_call: {body}"
        );
    }
}

/// #7123 precision: the same qualified spellings with the production
/// trait in scope (no redeclaration) keep `direct_owner_call`, so the
/// refusal is the shadow and nothing else.
#[test]
fn given_test_module_imports_default_method_trait_then_direct_owner_call() {
    for body in [
        r#"assert_eq!(self::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(super::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(crate::Counter::advance(&Unit), 8);"#,
        r#"assert_eq!(Counter::advance(&Unit), 8);"#,
    ] {
        assert_eq!(
            counter_default_relation(false, body),
            RelationReason::DirectOwnerCall,
            "{body}"
        );
    }
}

/// #11113: a trait default method called as `names.advance(..)` on a local
/// the test types as a standard collection is a name-only match, in every
/// annotation and constructor spelling the rule reads.
#[test]
fn given_std_collection_receiver_when_calling_default_method_then_name_only_relation() {
    for body in [
        "let names: Vec<u32> = Vec::new(); let ok = names.advance();",
        "let names: Vec<(&'static str, u32)> = collect_names(); let ok = names.advance();",
        "let names = vec![1u32]; let ok = names.advance();",
        "let mut seen = HashSet::new(); seen.advance();",
        "let names: &Vec<u32> = &other(); let ok = names.advance();",
        "let names: Vec<u32> = Vec::new(); for item in units() { assert!(names.advance(), \"{item:?}\"); }",
        "let names: Vec<u32> = Vec::new(); assert_eq!(names.advance(), 8);",
    ] {
        assert_eq!(
            counter_default_fn_relation(body, Vec::new(), ""),
            RelationReason::WeakTokenSubstring,
            "a std collection receiver must not be direct_owner_call: {body}"
        );
    }
}

/// #11113 discriminator: the demotion needs every spelling to be a
/// resolved std-receiver method call. An unannotated receiver, a mixed
/// body, a path or UFCS spelling, a closure binding, a rebound type and an
/// indexed impl of the trait for the std type all keep the credit.
#[test]
fn given_unresolved_or_mixed_receiver_when_calling_default_method_then_direct_owner_call() {
    for body in [
        "let r = Unit.advance();",
        "let unit = make(); let r = unit.advance();",
        "let names: Vec<u32> = Vec::new(); names.advance(); let r = Unit.advance();",
        "let names: Vec<u32> = Vec::new(); run(Unit::advance); names.advance();",
        "let names: Vec<u32> = Vec::new(); let r = Counter::advance(&names);",
        "let names: Vec<u32> = Vec::new(); let f = |names: Unit| names.advance(); f(Unit);",
        "let names: Vec<u32> = Vec::new(); for names in units() { names.advance(); }",
        "let names: Vec<u32> = Vec::new(); for names in units() { assert!(names.advance()); }",
        "let names: Vec<u32> = Vec::new(); let names = Unit; let ok = names.advance();",
        "let names: Vec<u32> = Vec::new(); names.len(); let r = make().advance();",
        "let names = Vec::<u32>::new().into_iter().collect::<Vec<_>>(); names.advance();",
    ] {
        assert_eq!(
            counter_default_fn_relation(body, Vec::new(), ""),
            RelationReason::DirectOwnerCall,
            "{body}"
        );
    }
}

/// #11113: a rebound `Vec` (a test-local type of that name) or an indexed
/// `impl Counter for Vec<_>` means the receiver may be the trait's own.
#[test]
fn given_rebound_or_implementing_std_type_when_calling_default_method_then_direct_owner_call() {
    let body = "let names: Vec<u32> = Vec::new(); let ok = names.advance();";
    assert_eq!(
        counter_default_fn_relation(body, Vec::new(), ""),
        RelationReason::WeakTokenSubstring,
        "control: the same body without a rebinding is name-only"
    );
    assert_eq!(
        counter_default_fn_relation(body, Vec::new(), "use other::Vec;\n"),
        RelationReason::DirectOwnerCall
    );
    let mut implementor = function("src/lib.rs", "step");
    implementor.item.container = FunctionContainer::TraitImpl {
        trait_path: "Counter".to_string(),
        self_ty: "Vec<u32>".to_string(),
        impl_generics: None,
    };
    assert_eq!(
        counter_default_fn_relation(body, vec![implementor], ""),
        RelationReason::DirectOwnerCall
    );
    for self_ty in ["[u32]", "T", "&Vec<u32>", "&mut Vec<u32>"] {
        let mut deref_implementor = function("src/lib.rs", "step");
        deref_implementor.item.container = FunctionContainer::TraitImpl {
            trait_path: "Counter".to_string(),
            self_ty: self_ty.to_string(),
            impl_generics: None,
        };
        assert_eq!(
            counter_default_fn_relation(body, vec![deref_implementor], ""),
            RelationReason::DirectOwnerCall,
            "an impl for {self_ty} can reach a Vec receiver"
        );
    }
}

/// #11236: an impl no indexed fn records (empty, qualified, aliased,
/// macro-generated, multi-letter blanket) still makes a std receiver the
/// trait's own, so the genuine call keeps `direct_owner_call`. The control
/// pins that an impl for a declared user type does not.
#[test]
fn given_unindexed_or_opaque_std_impl_when_calling_default_method_then_direct_owner_call() {
    let body = "let names: Vec<u32> = Vec::new(); let ok = names.advance();";
    for suffix in [
        "impl Counter for Vec<u32> {}\n",
        "impl Counter for std::vec::Vec<u32> {}\n",
        "impl Counter for std::vec::Vec<u32> { fn step(&self) -> u32 { 1 } }\n",
        "type Names = Vec<u32>;\nimpl Counter for Names {}\n",
        "macro_rules! imp { ($t:ty) => { impl Counter for $t {} }; }\nimp!(Vec<u32>);\n",
        "impl<Item> Counter for Item {}\n",
        "use crate::Counter as Alias;\nimpl Alias for Vec<u32> {}\n",
    ] {
        assert_eq!(
            counter_default_fn_relation(body, Vec::new(), suffix),
            RelationReason::DirectOwnerCall,
            "{suffix}"
        );
    }
    for suffix in [
        "struct Other;\nimpl Counter for Other {}\n",
        "impl Counter for Unit {}\n",
        "trait OtherTrait { fn step(&self) -> u32; }\nuse crate::OtherTrait as Alias;\nimpl Alias for Vec<u32> {}\n",
    ] {
        assert_eq!(
            counter_default_fn_relation(body, Vec::new(), suffix),
            RelationReason::WeakTokenSubstring,
            "an impl for a declared user type must not keep the credit: {suffix}"
        );
    }
}

/// #11113: a module file's own `use super::*;` is the ordinary test-module
/// prelude and does not rebind `Vec`; a named import, a declaration, a
/// foreign glob or a parent module that binds the name does.
#[test]
fn std_name_rebinding_reads_the_test_file_and_its_parent_module_file() {
    let rebound = |test_source: &str, parent_source: &str| {
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex::default());
        with_source(&mut index, "src/tests/iter.rs", test_source);
        with_source(&mut index, "src/tests/mod.rs", parent_source);
        std_receiver::std_name_rebound_for_tests(&index, "src/tests/iter.rs", "Vec")
    };
    assert!(!rebound("use super::*;\nfn t() {}", "pub struct Other;"));
    assert!(rebound("use super::*;\nfn t() {}", "use alloc::vec::Vec;"));
    assert!(rebound("use super::*;\nfn t() {}", "pub struct Vec;"));
    assert!(rebound("use foo::*;\nfn t() {}", "pub struct Other;"));
    assert!(rebound("use foo::Vec;\nfn t() {}", "pub struct Other;"));
    assert!(rebound("struct Vec;\nfn t() {}", "pub struct Other;"));
}

/// #11236: a `Vec` shadow in a grandparent module still rebinds the std
/// name when the test module and its parent only inherit through
/// `use super::*;`. A parent that does not use that prelude does not pull
/// in the grandparent binding.
#[test]
fn std_name_rebinding_follows_grandparent_super_glob_chain() {
    let rebound = |mod_rs: &str, inline_b: &str, module_a: &str| {
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex::default());
        with_source(&mut index, "src/a/b/t.rs", "use super::*;\nfn t() {}");
        with_source(&mut index, "src/a/b/mod.rs", mod_rs);
        with_source(&mut index, "src/a/b.rs", inline_b);
        with_source(&mut index, "src/a.rs", module_a);
        std_receiver::std_name_rebound_for_tests(&index, "src/a/b/t.rs", "Vec")
    };
    assert!(
        rebound(
            "use super::*;\n",
            "use super::*;\npub mod b;",
            "pub struct Vec;\npub mod b;"
        ),
        "grandparent declaration must rebind through chained super globs"
    );
    assert!(
        !rebound(
            "pub struct Other;\n",
            "pub mod b;",
            "pub struct Vec;\npub mod b;"
        ),
        "without a super glob on the parent, the grandparent must not rebind"
    );
}

/// The relation of the nested out-of-line trait shape for a
/// trait-declaration default-method owner (#7123, the #7087 analog):
/// `helpers_src` is the `helpers` parent module (declaring
/// `mod render_tests;` on `mod_line`), and the child test calls through
/// `super::Render`, which names the parent scope.
fn out_of_line_default_trait_relation(
    helpers_src: &str,
    mod_line: usize,
    test_body: &str,
) -> RelationReason {
    let child_source = format!("use super::*;\n\n#[test]\nfn t() {{ {test_body} }}\n");
    let mut owner = trait_function("src/lib.rs", "render", "Render");
    owner.start_line = 1;
    let mut child_test = test_with_call("src/helpers/render_tests.rs", "t", test_body, "render");
    child_test.start_line = 4;
    child_test.end_line = 4;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![child_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", TRAIT_LIB_SOURCE);
    with_source(&mut index, "src/helpers.rs", helpers_src);
    with_source_provenance(
        &mut index,
        "src/helpers/render_tests.rs",
        &child_source,
        SourceRoleProvenance {
            edges: vec![
                composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 7, true),
                composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/render_tests.rs",
                    "render_tests",
                    mod_line,
                    false,
                ),
            ],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    let probe = probe("src/lib.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// #7123 (the out-of-line analog): the `helpers` parent module declares
/// its own `trait Render` at its root, so the nested child test's
/// `super::Render::render(..)` names the test-local trait, not the
/// production default.
#[test]
fn given_out_of_line_parent_declares_default_method_trait_then_name_only_relation() {
    assert_eq!(
        out_of_line_default_trait_relation(
            "trait Render { fn render(&self) -> String; }\n\nmod render_tests;\n",
            3,
            r#"assert_eq!(super::Render::render(&-0.0f64), "");"#,
        ),
        RelationReason::WeakTokenSubstring,
        "parent default-method trait shadow must not be direct_owner_call"
    );
}

/// #7123 precision: the same nested layout with no parent declaration
/// keeps `direct_owner_call`. The production root's `trait Render` is the
/// owner's own scope and never a shadow.
#[test]
fn given_out_of_line_parent_without_default_method_trait_then_direct_owner_call() {
    assert_eq!(
        out_of_line_default_trait_relation(
            "mod render_tests;\n",
            1,
            r#"assert_eq!(super::Render::render(&-0.0f64), "");"#,
        ),
        RelationReason::DirectOwnerCall,
    );
}

/// #7111 split-file layout: the production trait is declared at the root of
/// `src/lib.rs`, its `impl Render for f64` lives in `src/impls.rs`
/// (`fn render` on line 2), and the out-of-line test module hangs off
/// `lib.rs` as `helpers` (`mod` token on line 4).
const SPLIT_LIB_SOURCE: &str = "pub trait Render { fn render(&self) -> String; }\n\n#[cfg(test)]\nmod helpers;\n\nmod impls;\n";
const SPLIT_IMPLS_SOURCE: &str =
    "impl Render for f64 {\n    fn render(&self) -> String { String::new() }\n}\n";

/// The relation of the split-file trait layout, with `helpers_src` as the
/// `helpers` parent module (declaring `mod render_tests;` on `mod_line`).
fn split_trait_relation(helpers_src: &str, mod_line: usize) -> RelationReason {
    let mut owner = impl_function("src/impls.rs", "render", "impl Render for f64");
    owner.start_line = 2;
    let mut child_test = test_with_call(
        "src/helpers/render_tests.rs",
        "t",
        "assert_eq!((-0.0f64).render(), \"\");",
        "render",
    );
    child_test.start_line = 4;
    child_test.end_line = 4;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![child_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", SPLIT_LIB_SOURCE);
    with_source(&mut index, "src/helpers.rs", helpers_src);
    with_source_provenance(
        &mut index,
        "src/impls.rs",
        SPLIT_IMPLS_SOURCE,
        SourceRoleProvenance {
            edges: vec![composed_module_edge(
                "src/lib.rs",
                "src/impls.rs",
                "impls",
                6,
                false,
            )],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    with_source_provenance(
        &mut index,
        "src/helpers/render_tests.rs",
        TRAIT_CHILD_SOURCE,
        SourceRoleProvenance {
            edges: vec![
                composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 4, true),
                composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/render_tests.rs",
                    "render_tests",
                    mod_line,
                    false,
                ),
            ],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    let probe = probe("src/impls.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// #7111 (review of #7110): the production trait declared in an ancestor
/// file of the impl's file is the owner's declaration, not a shadow, so an
/// out-of-line test importing it keeps `direct_owner_call`.
#[test]
fn given_trait_declared_in_ancestor_of_impl_file_then_direct_owner_call() {
    assert_eq!(
        split_trait_relation("use crate::Render;\n\nmod render_tests;\n", 3),
        RelationReason::DirectOwnerCall
    );
}

/// #7111 precision: a separate `trait Render` in the test's own parent
/// module still shadows in the split-file layout; only the owner's
/// ancestors are exempt.
#[test]
fn given_split_layout_with_separate_parent_trait_then_name_only_relation() {
    assert_eq!(
        split_trait_relation(
            "trait Render { fn render(&self) -> String; }\n\nmod render_tests;\n",
            3
        ),
        RelationReason::WeakTokenSubstring
    );
}

/// #7053 precision: a `trait Render` that is not in the test's own module
/// scope (a sibling module, or only the file root's production trait)
/// shadows nothing, in both name branches.
#[test]
fn given_trait_declared_outside_the_test_scope_then_direct_owner_call() {
    let body = r#"assert_eq!((-0.0f64).render(), "");"#;
    let source = format!(
        "pub trait Render {{ fn render(&self) -> String; }}\nimpl Render for f64 {{ fn render(&self) -> String {{ String::new() }} }}\n\nmod sibling {{\n    trait Render {{ fn render(&self) -> String; }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::Render;\n    #[test]\n    fn t() {{ {body} }}\n}}\n"
    );
    let end = source.matches('\n').count() - 1;
    for two_impls in [true, false] {
        let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
        let mut test = test_with_call("src/lib.rs", "t", body, "render");
        test.start_line = end;
        test.end_line = end;
        let mut functions = vec![owner.clone()];
        if two_impls {
            functions.push(impl_function("src/lib.rs", "render", "impl Render for u8"));
        }
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions,
            tests: vec![test],
            ..Default::default()
        });
        with_source(&mut index, "src/lib.rs", &source);
        let probe = probe("src/lib.rs", "String::new()");
        let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
        assert_eq!(related.len(), 1);
        assert_eq!(
            related[0].1,
            RelationReason::DirectOwnerCall,
            "two_impls={two_impls}"
        );
    }
}

/// #7053 review: a macro that declares `trait r#Render` shadows `Render`
/// (the raw prefix does not change the name).
#[test]
fn given_macro_declares_raw_identifier_owner_trait_then_name_only_relation() {
    let body = "assert_eq!((-0.0f64).render(), \"\");";
    let source = format!(
        "pub trait Render {{ fn render(&self) -> String; }}\nimpl Render for f64 {{ fn render(&self) -> String {{ String::new() }} }}\n\n#[cfg(test)]\nmod tests {{\n    macro_rules! shadow {{ () => {{ trait r#Render {{ fn render(&self) -> String; }} }}; }}\n    shadow!();\n    #[test]\n    fn t() {{ {body} }}\n}}\n"
    );
    let line = source.matches('\n').count() - 1;
    let owner = impl_function("src/lib.rs", "render", "impl Render for f64");
    let mut test = test_with_call("src/lib.rs", "t", body, "render");
    test.start_line = line;
    test.end_line = line;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", &source);
    let probe = probe("src/lib.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7053: a generic production trait (`impl Render<f64> for Meters`) is
/// shadowed by a test-local `trait Render<T>` just the same.
#[test]
fn given_test_module_redeclares_generic_owner_trait_then_name_only_relation() {
    let source = "pub struct Meters(f64);\nimpl Render<f64> for Meters { fn render(&self) -> String { String::new() } }\n\n#[cfg(test)]\nmod tests {\n    trait Render<T> { fn render(&self) -> String; }\n    #[test]\n    fn t() { assert_eq!(Meters(1.0).render(), \"\"); }\n}\n";
    let owner = impl_function("src/lib.rs", "render", "impl Render<f64> for Meters");
    let mut test = test_with_call("src/lib.rs", "t", "Meters(1.0).render()", "render");
    test.start_line = 7;
    test.end_line = 8;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", source);
    let probe = probe("src/lib.rs", "String::new()");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// Same-file production `Ledger` with no test-module shadow. The test
/// fn spans lines 16-19.
const UNSHADOWED_LEDGER_SOURCE: &str = "pub struct Ledger {\n    balance: i32,\n}\n\nimpl Ledger {\n    pub fn apply(&mut self, amount: i32) {\n        self.balance += amount;\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn changes_balance() {\n        let mut ledger = Ledger { balance: 0 };\n        ledger.apply(5);\n    }\n}\n";

/// Two-impl shape with the owner's type shadowed in `mod tests`. The
/// test fn spans lines 16-19.
const SHADOWED_WHILE_SOME_SOURCE: &str = "pub struct WhileSome {\n    inner: Vec<Option<u32>>,\n}\n\npub struct Combinations {\n    remaining: u32,\n}\n\n#[cfg(test)]\nmod tests {\n    struct WhileSome {\n        inner: Vec<Option<u32>>,\n    }\n\n    #[test]\n    fn while_some_size_hint_upper_bound() {\n        let it = WhileSome { inner: vec![Some(1)] };\n        assert_eq!(it.size_hint().1, Some(1));\n    }\n}\n";

/// #6950: production `Window` with a hand-written `Clone` (`fn clone`
/// on line 7) and an out-of-line `#[cfg(test)] mod helpers;` (`mod`
/// token on line 16).
const OUT_OF_LINE_LIB_SOURCE: &str = "pub struct Window {\n    start: u32,\n    end: u32,\n}\n\nimpl Clone for Window {\n    fn clone(&self) -> Self {\n        Window {\n            start: self.start,\n            end: self.end,\n        }\n    }\n}\n\n#[cfg(test)]\nmod helpers;\n";

/// #6950: the `helpers` parent module declares its own `Window` above
/// its `mod window_tests;` (`mod` token on line 6).
const OUT_OF_LINE_HELPERS_SOURCE: &str =
    "pub struct Window {\n    start: u32,\n    end: u32,\n}\n\nmod window_tests;\n";

/// #6950 precision: the same `helpers` module without the shadow
/// (`mod` token on line 1).
const OUT_OF_LINE_HELPERS_PLAIN_SOURCE: &str = "mod window_tests;\n";

/// #6950 review: the `helpers` module rebinds the receiver with a
/// root-level `use ... as Window` (`mod` token on line 3).
const OUT_OF_LINE_HELPERS_RENAME_SOURCE: &str =
    "use crate::other::Gauge as Window;\n\nmod window_tests;\n";

/// #6950 review: the same rebinding spelled with a raw identifier
/// (`r#Window` denotes `Window`; `mod` token on line 3).
const OUT_OF_LINE_HELPERS_RENAME_RAW_SOURCE: &str =
    "use crate::other::Gauge as r#Window;\n\nmod window_tests;\n";

/// #6950 review precision: the `helpers` module plainly imports the
/// receiver, which may re-export production (`mod` token on line 3).
const OUT_OF_LINE_HELPERS_IMPORT_SOURCE: &str = "use crate::Window;\n\nmod window_tests;\n";

/// #6950: the nested child test binds `Window` (the `helpers` shadow)
/// and clones it. The test fn spans lines 4-7.
const OUT_OF_LINE_CHILD_SOURCE: &str = "use super::*;\n\n#[test]\nfn a_clone_equals_its_original() {\n    let window = Window { start: 3, end: 9 };\n    assert_eq!(window.clone(), window);\n}\n";

/// #6950: the nested out-of-line shape (production `clone` owner in
/// `src/lib.rs`, child test calling `clone`) and the test's relation
/// reason. `lib_source` is the owner's file content, `parents` are
/// additional indexed files, and `chain` is the test file's composed
/// provenance.
fn out_of_line_clone_relation(
    lib_source: &str,
    parents: &[(&str, &str)],
    chain: SourceRoleProvenance,
) -> RelationReason {
    let mut owner = impl_function("src/lib.rs", "clone", "impl Clone for Window");
    owner.start_line = 7;
    let mut child_test = test_with_call(
        "src/helpers/window_tests.rs",
        "a_clone_equals_its_original",
        "let window = Window { start: 3, end: 9 };\nassert_eq!(window.clone(), window);",
        "clone",
    );
    child_test.start_line = 4;
    child_test.end_line = 7;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![child_test],
        ..Default::default()
    });
    with_source(&mut index, "src/lib.rs", lib_source);
    for (file, source) in parents {
        with_source(&mut index, file, source);
    }
    with_source_provenance(
        &mut index,
        "src/helpers/window_tests.rs",
        OUT_OF_LINE_CHILD_SOURCE,
        chain,
    );
    let probe = probe("src/lib.rs", "start: self.start");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    related[0].1
}

/// The composed two-edge chain for the #6950 shape: `src/lib.rs`
/// declares `mod helpers;`, which declares `mod window_tests;`.
fn out_of_line_chain() -> SourceRoleProvenance {
    SourceRoleProvenance {
        edges: vec![
            composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 16, true),
            composed_module_edge(
                "src/helpers.rs",
                "src/helpers/window_tests.rs",
                "window_tests",
                6,
                false,
            ),
        ],
        earliest_unresolved_reason: None,
        ..Default::default()
    }
}

/// #6950 (the out-of-line analog of the #6951 shadow test): the
/// `helpers` parent module declares the receiver, so the nested child
/// test's call is name-only, not `direct_owner_call`, even though the
/// child file itself declares nothing.
#[test]
fn given_out_of_line_parent_shadow_when_test_calls_owner_method_then_name_only_relation() {
    let reason = out_of_line_clone_relation(
        OUT_OF_LINE_LIB_SOURCE,
        &[("src/helpers.rs", OUT_OF_LINE_HELPERS_SOURCE)],
        out_of_line_chain(),
    );
    assert_eq!(
        reason,
        RelationReason::WeakTokenSubstring,
        "a parent-chain shadow cannot be direct_owner_call"
    );
}

/// #6950 precision: the same nested layout without the parent shadow
/// keeps `direct_owner_call`. The production root stays exempt as the
/// owner's own scope.
#[test]
fn given_out_of_line_test_without_parent_shadow_when_test_calls_owner_then_direct() {
    let reason = out_of_line_clone_relation(
        OUT_OF_LINE_LIB_SOURCE,
        &[("src/helpers.rs", OUT_OF_LINE_HELPERS_PLAIN_SOURCE)],
        SourceRoleProvenance {
            edges: vec![
                composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 16, true),
                composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/window_tests.rs",
                    "window_tests",
                    1,
                    false,
                ),
            ],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    assert_eq!(reason, RelationReason::DirectOwnerCall);
}

/// #6950 review: a root-level `use ... as Window` in the parent
/// module rebinds the receiver to a different type, so the nested
/// child test's call is name-only, not `direct_owner_call`. The raw
/// spelling (`as r#Window`) rebinds the same name.
#[test]
fn given_parent_root_rename_when_test_calls_owner_method_then_name_only_relation() {
    for helpers in [
        OUT_OF_LINE_HELPERS_RENAME_SOURCE,
        OUT_OF_LINE_HELPERS_RENAME_RAW_SOURCE,
    ] {
        let reason = out_of_line_clone_relation(
            OUT_OF_LINE_LIB_SOURCE,
            &[("src/helpers.rs", helpers)],
            SourceRoleProvenance {
                edges: vec![
                    composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 16, true),
                    composed_module_edge(
                        "src/helpers.rs",
                        "src/helpers/window_tests.rs",
                        "window_tests",
                        3,
                        false,
                    ),
                ],
                earliest_unresolved_reason: None,
                ..Default::default()
            },
        );
        assert_eq!(
            reason,
            RelationReason::WeakTokenSubstring,
            "a parent-root rename names a different type than the owner: {helpers}"
        );
    }
}

/// #6950 review precision: a plain root-level `use` of the receiver in
/// the parent module may re-export production, so the nested child
/// keeps `direct_owner_call`.
#[test]
fn given_parent_root_plain_import_when_test_calls_owner_then_direct() {
    let reason = out_of_line_clone_relation(
        OUT_OF_LINE_LIB_SOURCE,
        &[("src/helpers.rs", OUT_OF_LINE_HELPERS_IMPORT_SOURCE)],
        SourceRoleProvenance {
            edges: vec![
                composed_module_edge("src/lib.rs", "src/helpers.rs", "helpers", 16, true),
                composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/window_tests.rs",
                    "window_tests",
                    3,
                    false,
                ),
            ],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    );
    assert_eq!(reason, RelationReason::DirectOwnerCall);
}

/// #7067: the single-file ledger shape with one prepended file-level
/// `use` line, and the test's relation reason. The two prepended lines
/// shift the `changes_balance` test fn to lines 18-21.
fn single_file_use_relation(prelude: &str) -> RelationReason {
    let owner = impl_function("src/lib.rs", "apply", "impl Ledger");
    let mut ledger_test = test_with_call(
        "src/lib.rs",
        "changes_balance",
        "let mut ledger = Ledger { balance: 0 };\nledger.apply(5);",
        "apply",
    );
    ledger_test.start_line = 18;
    ledger_test.end_line = 21;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![ledger_test],
        ..Default::default()
    });
    let source = format!("{prelude}\n\n{UNSHADOWED_LEDGER_SOURCE}");
    with_source(&mut index, "src/lib.rs", &source);
    let probe = probe("src/lib.rs", "self.persist(amount * 9)");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    assert_eq!(
        related.len(),
        1,
        "the same-named call is still related: {prelude}"
    );
    related[0].1
}

/// #7067: a single-file `use ... as Ledger` rebinds the receiver to a
/// different type, so the call is name-only, not `direct_owner_call`.
/// The raw spelling (`as r#Ledger`) rebinds the same name.
#[test]
fn given_single_file_rename_when_test_calls_owner_method_then_name_only_relation() {
    for prelude in [
        "use other::Tally as Ledger;",
        "use other::Tally as r#Ledger;",
    ] {
        assert_eq!(
            single_file_use_relation(prelude),
            RelationReason::WeakTokenSubstring,
            "a single-file rename names a different type than the owner: {prelude}"
        );
    }
}

/// #7067 precision: a plain single-file `use` of the receiver may
/// re-export production, so the test keeps `direct_owner_call`.
#[test]
fn given_single_file_plain_import_when_test_calls_owner_then_direct() {
    assert_eq!(
        single_file_use_relation("use demo::Ledger;"),
        RelationReason::DirectOwnerCall
    );
}

/// #6950 fail-closed: a parent chain ripr cannot resolve refuses
/// `direct_owner_call` rather than guessing the receiver. Each variant
/// carries no shadowing declaration, so the refusal comes from the
/// chain alone: an ambiguous parent, an `include!` edge (whose scope
/// needs site localization this check does not do), a missing parent
/// file, and an unparseable parent that textually declares the name.
#[test]
fn given_out_of_line_test_when_parent_chain_is_unresolvable_then_name_only_relation() {
    let plain = OUT_OF_LINE_HELPERS_PLAIN_SOURCE;
    let lib = "pub fn placeholder() {}\n";
    let unparseable = "pub struct Window;\nmod window_tests;\nfn broken( {\n";
    assert!(
        crate::analysis::syntax::parse_clean_source_file(unparseable).is_none(),
        "fixture: the parent must fail to parse"
    );
    let mut ambiguous = out_of_line_chain();
    ambiguous.earliest_unresolved_reason = Some("rust_module_ambiguous_parent".to_string());
    let no_parents: Vec<(&str, &str)> = vec![];
    let variants = vec![
        (
            "ambiguous parent",
            OUT_OF_LINE_LIB_SOURCE,
            vec![("src/helpers.rs", plain)],
            ambiguous,
        ),
        (
            "ambiguous parent with no recorded edges",
            OUT_OF_LINE_LIB_SOURCE,
            vec![("src/helpers.rs", plain)],
            SourceRoleProvenance {
                edges: vec![],
                earliest_unresolved_reason: Some("rust_module_ambiguous_parent".to_string()),
                ..Default::default()
            },
        ),
        (
            "include edge",
            lib,
            no_parents.clone(),
            SourceRoleProvenance {
                edges: vec![SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Include,
                    parent: PathBuf::from("src/lib.rs"),
                    child: PathBuf::from("src/helpers/window_tests.rs"),
                    declaration: "include!(\"window_tests.rs\")".to_string(),
                    line: 1,
                    requires_test: false,
                    block_level: false,
                }],
                earliest_unresolved_reason: None,
                ..Default::default()
            },
        ),
        (
            "missing parent",
            lib,
            no_parents,
            SourceRoleProvenance {
                edges: vec![composed_module_edge(
                    "src/missing.rs",
                    "src/helpers/window_tests.rs",
                    "window_tests",
                    1,
                    false,
                )],
                earliest_unresolved_reason: None,
                ..Default::default()
            },
        ),
        (
            "unparseable parent",
            lib,
            vec![("src/helpers.rs", unparseable)],
            SourceRoleProvenance {
                edges: vec![composed_module_edge(
                    "src/helpers.rs",
                    "src/helpers/window_tests.rs",
                    "window_tests",
                    2,
                    false,
                )],
                earliest_unresolved_reason: None,
                ..Default::default()
            },
        ),
    ];
    for (label, lib_source, parents, chain) in variants {
        assert_eq!(
            out_of_line_clone_relation(lib_source, &parents, chain),
            RelationReason::WeakTokenSubstring,
            "{label}: an unresolvable parent chain cannot be direct_owner_call"
        );
    }
}

/// The empty-edges shape above runs through the real role-composition
/// producer here: two `#[path]` claimants on one child file holding the
/// test. The setup assertions pin what the producer actually records
/// for the contested child before the relation is checked.
#[test]
fn given_really_ambiguous_parent_when_test_calls_owner_method_then_name_only_relation()
-> Result<(), String> {
    let root = temp_dir("out-of-line-ambiguous-parent")?;
    write_manifest(&root)?;
    let files = vec![
        write(
            &root,
            "src/lib.rs",
            "pub struct Stack {\n    items: Vec<u32>,\n}\n\nimpl Stack {\n    pub fn depth(&self) -> usize {\n        self.items.len() + 1\n    }\n}\n\nmod other;\n\n#[path = \"shared.rs\"]\nmod from_lib;\n",
        )?,
        write(
            &root,
            "src/other.rs",
            "#[path = \"shared.rs\"]\nmod from_other;\n",
        )?,
        write(
            &root,
            "src/shared.rs",
            "#[test]\nfn contested_depth_check() {\n    let stack = Stack { items: Vec::new() };\n    assert_eq!(stack.depth(), 1);\n}\n",
        )?,
    ];
    let index = crate::analysis::facts::build_index(&root, &files)?;
    let shared = index
        .files()
        .get(Path::new("src/shared.rs"))
        .ok_or_else(|| "missing contested file facts".to_string())?;
    assert!(
        shared.role_provenance.edges.is_empty(),
        "setup: the real producer records no edges for the contested child"
    );
    assert_eq!(
        shared.role_provenance.earliest_unresolved_reason.as_deref(),
        Some("rust_module_ambiguous_parent"),
        "setup: the real producer names the ambiguous parent"
    );
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "depth")
        .ok_or_else(|| "missing owner fact for depth".to_string())?;
    assert_eq!(index.tests().len(), 1, "setup: one contested test");
    let probe = probe("src/lib.rs", "self.items.len() + 1");
    let related = find_related_tests(&probe, Some(owner), &index, true, None, None);
    assert_eq!(related.len(), 1, "the same-named call is still related");
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "an unresolved parent chain cannot be direct_owner_call"
    );
    Ok(())
}

/// #7006: a free function can never be invoked through method-call
/// syntax, so a test that only calls `config.parse(..)` is name-only
/// against the free-function owner `parse` — never `direct_owner_call`.
#[test]
fn given_free_function_owner_when_test_only_calls_receiver_qualified_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "config_strict_parse_reports_length",
            "let config = Config { strict: true };\nlet input = \"hey\";\nassert_eq!(config.parse(input).1, Some(3));",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "the same-named call is still related");
    assert_eq!(related[0].0.name, "config_strict_parse_reports_length");
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "a receiver-qualified-only call site cannot invoke a free function"
    );
}

/// #7006: the body-text fallback admits the same receiver-qualified
/// spelling when no `calls` fact captured it; the demotion applies on
/// that authority too.
#[test]
fn given_free_function_owner_when_body_only_calls_receiver_qualified_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let mut test = test_with_call(
        "tests/config_parse.rs",
        "config_strict_parse_reports_length",
        "let config = Config { strict: true };\nassert_eq!(config.parse(\"hey\").1, Some(3));",
        "parse",
    );
    test.calls = Vec::new().into();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "the body-text match is still related");
    assert_eq!(
        related[0].1,
        RelationReason::WeakTokenSubstring,
        "a body-only receiver-qualified match cannot invoke a free function"
    );
}

/// #7006 control: a bare `parse(` call keeps `direct_owner_call` — only
/// receiver-qualified-only sites demote.
#[test]
fn given_free_function_owner_when_test_calls_bare_then_direct_owner_call() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "free_parse_reports_length",
            "let input = \"hey\";\nassert_eq!(parse(input).1, Some(3));",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 / #7092 item 3 (module-path fail-open control): a path-qualified
/// `m::parse(` call keeps `direct_owner_call` — path qualification still
/// spells the free function and cannot be distinguished from `Type::parse(`
/// without resolver knowledge.
#[test]
fn given_free_function_owner_when_test_calls_path_qualified_then_direct_owner_call() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "qualified_parse_reports_length",
            "let input = \"hey\";\nassert_eq!(m::parse(input).1, Some(3));",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: method owners never enter the free-function branch —
/// the same receiver-qualified body that demotes against a free
/// function keeps `direct_owner_call` against `impl Config::parse`.
#[test]
fn given_method_owner_when_test_only_calls_receiver_qualified_then_direct_owner_call() {
    let owner = impl_function("src/lib.rs", "parse", "impl Config");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "config_strict_parse_reports_length",
            "let config = Config { strict: true };\nlet input = \"hey\";\nassert_eq!(config.parse(input).1, Some(3));",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: a trait-declaration method shares the `None`
/// self-type branch with free functions (its id carries no `::impl`
/// segment), but it is a method owner — `a.try_get_int(3)` keeps
/// `direct_owner_call`. Guards the `owner_return_pin_trait_method`
/// golden.
#[test]
fn given_trait_owner_when_test_only_calls_receiver_qualified_then_direct_owner_call() {
    let owner = trait_function("src/lib.rs", "try_get_int", "Buf");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/buf_tests.rs",
            "try_get_int_sign_extends",
            "let mut a = &bytes[..];\nassert_eq!(a.try_get_int(3), Ok(-1));",
            "try_get_int",
        )],
        ..Default::default()
    });
    let probe = probe(
        "src/lib.rs",
        "Ok(sign_extend(self.try_get_uint(nbytes)?, nbytes))",
    );

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: an unestablished (`Unknown` container) owner fails
/// closed — the lexical fallback cannot tell a free function from a
/// trait declaration, so the credit stays `direct_owner_call`.
#[test]
fn given_unknown_container_owner_when_test_only_calls_receiver_qualified_then_direct_owner_call() {
    let owner = function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "config_strict_parse_reports_length",
            "let config = Config { strict: true };\nlet input = \"hey\";\nassert_eq!(config.parse(input).1, Some(3));",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "(0, Some(input.len()))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: a bare turbofish `parse::<u8>(` call is still a
/// direct free-function call — the `::` opens type arguments, not a
/// receiver.
#[test]
fn given_free_function_owner_when_test_calls_turbofish_then_direct_owner_call() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "turbofish_parse_reports_value",
            "assert_eq!(parse::<u8>(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse::<u8>()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: `0..count_all(items)` computes the range bound with a
/// bare call — the second `.` of `..` is not a receiver dot.
#[test]
fn given_free_function_owner_when_call_computes_range_bound_then_direct_owner_call() {
    let owner = established_free_function("src/lib.rs", "count_all");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/count_all.rs",
            "range_over_counted_items",
            "let total: usize = (0..count_all(items)).sum();",
            "count_all",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "items.iter().count()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #7006 control: Rust permits trivia between the receiver dot and the
/// method name, so `config. parse(..)` is still a method call and must
/// not credit the free function.
#[test]
fn given_free_function_owner_when_receiver_dot_is_spaced_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "spaced_receiver_parse_reports_value",
            "assert_eq!(config. parse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7006 control: an uncalled turbofish `parse::<u8>` is a
/// function-item expression, not a call — beside a same-named method
/// call it must not rescue direct credit.
#[test]
fn given_free_function_owner_when_turbofish_is_uncalled_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "uncalled_turbofish_beside_method_call",
            "let f = parse::<u8>; assert_eq!(config.parse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7006 control: a nested `fn parse(..)` declaration satisfies the
/// identifier-and-`(` shape but never invokes the owner, so beside a
/// same-named method call the relation stays weak.
#[test]
fn given_free_function_owner_when_match_is_only_a_nested_fn_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "nested_fn_beside_method_call",
            "fn parse(x: &str) -> usize { x.len() } assert_eq!(config.parse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7092: `fn r#parse(..)` is a nested declaration, not a call of the free
/// function; beside a receiver-qualified call the relation stays weak.
#[test]
fn given_free_function_owner_when_match_is_raw_ident_nested_fn_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "raw_ident_nested_fn_beside_method_call",
            "fn r#parse(x: &str) -> usize { x.len() } assert_eq!(config.parse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7092: a suffix `parse` inside a longer Unicode identifier on a
/// receiver must not credit the free function owner.
#[test]
fn given_free_function_owner_when_receiver_uses_unicode_prefix_name_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "unicode_prefixed_receiver",
            "assert_eq!(config.αparse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #7092 item 3: `Type::parse(` does not establish a call of the module-level
/// free function (#6713 type-path refusal); the relation demotes instead of
/// keeping the documented #7006 `::`-path fail-open credit.
#[test]
fn given_free_function_owner_when_test_calls_type_qualified_then_name_only_relation() {
    let owner = established_free_function("src/lib.rs", "parse");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "tests/config_parse.rs",
            "type_qualified_parse",
            "assert_eq!(Config::parse(\"7\"), 7);",
            "parse",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "input.parse()");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

/// #2971 scope control: the same workspace as the positive control above,
/// reached through a partial index. The diff path indexes only the changed
/// files whenever `include_unchanged_tests` is false, and only the changed
/// packages under Draft/Fast, so a name seen once in that index is not
/// evidence that it is unique in the workspace. The bypass must not fire:
/// a sibling crate's unindexed same-named function would otherwise be
/// credited as the owner — the token-coincidence false-`exposed` family.
#[test]
fn given_incomplete_index_when_cross_crate_test_calls_owner_then_filtered() {
    let owner = function("crates/digest/src/lib.rs", "compute_hash");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "crates/digest-tests/tests/integration.rs",
            "hash_integration_test",
            "let result = compute_hash(b\"input\");",
            "compute_hash",
        )],
        ..Default::default()
    });
    let probe = probe("crates/digest/src/lib.rs", "compute_hash(input)");

    // The only difference from the positive control.
    let related = find_related_tests(&probe, Some(&owner), &index, false, None, None);

    assert!(
        related.is_empty(),
        "a partial index cannot establish name uniqueness, so the \
             package-prefix guard must stay unconditional"
    );
}

/// #2971 / #3033 negative control: a cross-crate test calling an
/// **ambiguously-named** function is filtered by the package-prefix guard.
/// Both crate_a and crate_b define `score`, so a bare `score()` call in
/// crate_b cannot be attributed to crate_a::score.
#[test]
fn given_ambiguous_owner_when_cross_crate_test_calls_same_name_then_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let crate_b_fn = function("crates/crate_b/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), crate_b_fn],
        tests: vec![
            test_with_call(
                "crates/crate_b/tests/score.rs",
                "crate_b_calls_score",
                "score(42)",
                "score",
            ),
            test(
                "crates/crate_a/tests/score.rs",
                "crate_a_score_test",
                "score(1)",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    // The crate_a test is in-package and passes; the crate_b test is
    // cross-crate and filtered despite calling `score()` because the name
    // is ambiguous across crates.
    assert_eq!(
        related.len(),
        1,
        "ambiguous-name cross-crate test must be filtered"
    );
    assert_eq!(related[0].0.name, "crate_a_score_test");
}

// --- #2972: dependency-edge admit for ambiguous cross-crate owner calls ---
// (review round 3: parser-backed call identity only - comments and
// strings never fabricate calls - and owner-crate import evidence via
// the captured dependency name)

/// A path-dependency adjacency over synthetic provenance — pure, no
/// filesystem, the same fixture style the graph module's own tests use.
/// Each edge names the declaring manifest, the resolved dependency
/// directory, the Cargo section it was declared in, and the declared
/// dependency name; `limitations` degrades the capture to a partial
/// inventory (`limited` status).
fn adjacency_with(
    package_graph_status: &str,
    edges: &[(&str, &str, PathDependencySection, &str)],
    limitations: bool,
) -> PathDependencyAdjacency {
    use crate::analysis::seam_cache::path_dependencies::{
        PathDependencyEdge, PathDependencyLimitation, PathDependencyLimitationKind,
        PathDependencyResolution, PathDependencySource, WorkspaceGraphProvenance,
    };
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: package_graph_status.to_string(),
        path_dependency_edges: edges
            .iter()
            .map(|(from, to, section, dependency_name)| PathDependencyEdge {
                from_manifest: (*from).to_string(),
                section: *section,
                target: None,
                dependency_name: (*dependency_name).to_string(),
                declared_path: Some("../dep".to_string()),
                resolved_path: Some((*to).to_string()),
                resolution: PathDependencyResolution::Resolved,
                source: PathDependencySource::Package,
            })
            .collect(),
        path_dependency_limitations: if limitations {
            vec![PathDependencyLimitation {
                manifest: "crates/crate_c/Cargo.toml".to_string(),
                kind: PathDependencyLimitationKind::UnfollowedWorkspaceRedirect,
                detail: "redirect not followed".to_string(),
            }]
        } else {
            Vec::new()
        },
        ..WorkspaceGraphProvenance::default()
    };
    PathDependencyAdjacency::build(&provenance)
}

fn owned_prefixes(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

/// The discovered manifest-dir inventory for the crate_a/b/c workspace
/// used by most #2972 fixtures: the scan root's own manifest (the empty
/// prefix) plus one prefix per package.
fn crate_abc_prefixes() -> Vec<String> {
    owned_prefixes(&["", "crates/crate_a/", "crates/crate_b/", "crates/crate_c/"])
}

fn edge_context<'a>(
    adjacency: &'a PathDependencyAdjacency,
    manifest_dir_prefixes: &'a [String],
    index: &'a RustIndex,
) -> DependencyEdgeContext<'a> {
    static NONE_UNINDEXED: BTreeSet<String> = BTreeSet::new();
    DependencyEdgeContext {
        test_host_manifests: Default::default(),
        functions_by_name: Default::default(),
        adjacency,
        manifest_dir_prefixes,
        index,
        unindexed_manifests: &NONE_UNINDEXED,
        root: std::path::Path::new("."),
        scip_bindings: None,
    }
}

/// A complete adjacency joining the calling test's crate to the owner's
/// crate through one normal forward dependency, plus the standard
/// prefix inventory.
fn crate_a_dependency_context() -> (PathDependencyAdjacency, Vec<String>) {
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::Dependencies,
            "crate_a",
        )],
        false,
    );
    (adjacency, crate_abc_prefixes())
}

/// The by-name lookup behind the dependency-edge admit returns, for every
/// name, exactly the functions a scan of the index returns, in index order,
/// and nothing for a name no function has.
#[test]
fn functions_named_matches_a_scan_of_the_index() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "rank"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    for name in ["score", "rank", "missing", ""] {
        let scanned: Vec<_> = index
            .functions()
            .iter()
            .filter(|function| function.name == name)
            .map(|function| function.file.clone())
            .collect();
        let named: Vec<_> = context
            .functions_named(name)
            .iter()
            .map(|function| function.file.clone())
            .collect();
        assert_eq!(named, scanned, "functions named `{name}`");
    }
    assert_eq!(context.functions_named("score").len(), 2);
}

/// #10127: the dependent-package witness is memoized by owner id, not name.
/// `crate_a` and `crate_b` both define `score`, and only `crate_c`, which
/// depends on `crate_a`, holds a test that reaches it through a wrapper.
#[test]
fn a_dependent_package_witness_is_searched_once_per_owner_not_per_name() {
    let calling = |file: &str, name: &str, callee: &str| {
        let mut caller = function(file, name);
        caller.calls = vec![CallFact {
            line: 2,
            name: callee.to_string(),
            text: format!("{callee}()").into(),
        }]
        .into();
        caller
    };
    let mut reaching_test = test("crates/crate_c/tests/it.rs", "wraps", "wrap()");
    reaching_test.calls = vec![CallFact {
        line: 1,
        name: "wrap".to_string(),
        text: "wrap()".into(),
    }]
    .into();
    let owner_a = function("crates/crate_a/src/lib.rs", "score");
    let owner_b = function("crates/crate_b/src/lib.rs", "score");
    let index_of = |entry_file: &str| {
        let functions = vec![
            owner_a.clone(),
            owner_b.clone(),
            calling(entry_file, "wrap", "score"),
        ];
        let lib = FileFacts {
            path: owner_a.file.clone(),
            functions: functions.clone(),
            ..Default::default()
        };
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(owner_a.file.clone(), lib)]),
            tests: vec![reaching_test.clone()],
            functions,
            ..Default::default()
        })
    };
    let (adjacency, prefixes) = crate_a_dependency_context();

    let index = index_of("crates/crate_c/src/lib.rs");
    let context = edge_context(&adjacency, &prefixes, &index);
    let reach = super::super::transitive_reach::TransitiveReachIndex::new(&index);
    let witness = |owner: &FunctionSummary| {
        let admission = DependentPackageAdmission::new(&context, owner);
        reach
            .witness_from_dependents("score", &admission, false)
            .map(|witness| (witness.test_name, witness.entry_symbol))
    };
    let named = Some(("wraps".to_string(), "wrap".to_string()));
    for round in 0..2 {
        assert_eq!(witness(&owner_a), named, "round {round}");
        assert_eq!(witness(&owner_b), None, "round {round}");
    }
    assert_eq!(reach.witness_searches(), 2, "one search per owner");

    // The entry half of the rule: a wrapper in the owner's own package is
    // refused even though the test's package is admitted.
    let index = index_of("crates/crate_a/src/wrap.rs");
    let context = edge_context(&adjacency, &prefixes, &index);
    let admission = DependentPackageAdmission::new(&context, &owner_a);
    let reach = super::super::transitive_reach::TransitiveReachIndex::new(&index);
    assert!(admission.admits_package_of(&reaching_test.file));
    assert!(!admission.admits(&reaching_test.file, "wrap"));
    assert_eq!(
        reach.witness_from_dependents("score", &admission, false),
        None
    );
}

#[test]
fn scip_consumer_refuses_bom_normalized_coordinate_authority() -> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};
    let root = temp_dir("scip-bom-coordinate")?;
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers=['alpha','beta','consumer']\nresolver='2'\n",
    )?;
    for package in ["alpha", "beta", "consumer"] {
        let dependencies = if package == "consumer" {
            "\n[dependencies]\nalpha={path='../alpha'}\nbeta={path='../beta'}\n"
        } else {
            ""
        };
        write(
            &root,
            &format!("{package}/Cargo.toml"),
            &format!(
                "[package]\nname='{package}'\nversion='0.0.0'\nedition='2024'\n{dependencies}"
            ),
        )?;
    }
    for scenario in [0, 1, 2, 3] {
        let duplicate = matches!(scenario, 1 | 3);
        let alpha_source = if scenario == 2 {
            "#[cfg(any())] mod inactive { pub fn f() -> u32 { 99 } }\nmod active { pub const f: fn() -> u32 = || 1; }\npub use active::f;\n"
        } else if scenario == 3 {
            "#[cfg(any())] mod inactive { pub fn f() -> u32 { 1 } } mod active { pub fn f() -> u32 { 1 } } pub use active::f;\n"
        } else if duplicate {
            "#[cfg(any())] mod inactive { pub fn r#f() -> u32 { 1 } }\nmod active { pub fn f() -> u32 { 1 } }\npub use active::f;\n"
        } else {
            "pub fn f() -> u32 { 1 }\n"
        };
        let beta_source = "pub fn f() -> u32 { 7 }\n";
        let alpha = if scenario == 2 {
            "scip rust-analyzer cargo alpha 0.1.0 alpha/f."
        } else {
            "scip rust-analyzer cargo alpha 0.1.0 alpha/f()."
        };
        let beta = "scip rust-analyzer cargo beta 0.1.0 beta/f().";
        for bom in [true, false] {
            for targets_alpha in [false, true] {
                let import = if targets_alpha { "alpha" } else { "beta" };
                let expected = if targets_alpha { 1 } else { 7 };
                let source = format!(
                    "{}use {import}::f; #[test] fn unrelated() {{ let (_, value) = (alpha::f, f()); assert_eq!(value, {expected}); }}",
                    if bom { "\u{feff}" } else { "" }
                );
                let loaded = vec![
                    (
                        write(&root, "alpha/src/lib.rs", alpha_source)?,
                        alpha_source.as_bytes().to_vec(),
                    ),
                    (
                        write(&root, "beta/src/lib.rs", beta_source)?,
                        beta_source.as_bytes().to_vec(),
                    ),
                    (
                        write(&root, "consumer/src/lib.rs", &source)?,
                        source.as_bytes().to_vec(),
                    ),
                ];
                let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
                for (path, bytes) in &loaded {
                    consumed.record(path, Some(bytes));
                }
                let index = crate::analysis::facts::build_analysis_index_from_loaded_files(
                    &root,
                    &loaded,
                    &[],
                )?
                .index;
                let owners = index
                    .functions()
                    .iter()
                    .filter(|function| {
                        function.name.trim_start_matches("r#") == "f"
                            && function.file.ends_with("alpha/src/lib.rs")
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    owners.len(),
                    if duplicate { 2 } else { 1 },
                    "retained owner inventory"
                );
                let test = index.tests().first().ok_or("missing test")?;
                let retained = index.files().get(&test.file).ok_or("missing test facts")?;
                assert_eq!(
                    retained.data().source.as_ref(),
                    source.trim_start_matches('\u{feff}'),
                    "actual coordinate normalization premise"
                );
                let pointer = source.find("alpha::f").ok_or("pointer")? + "alpha::".len();
                let call = source.find(", f()").ok_or("call")? + 2;
                let definition_byte = alpha_source
                    .rfind(if scenario == 2 { "f:" } else { "f()" })
                    .ok_or("alpha definition")?;
                let definition_line = alpha_source[..definition_byte]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
                let definition_column = alpha_source[..definition_byte]
                    .rfind('\n')
                    .map_or(definition_byte, |last| definition_byte - last - 1);
                let scip = Index {
                    documents: vec![
                        Document {
                            relative_path: "alpha/src/lib.rs".into(),
                            position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart
                                as i32,
                            occurrences: vec![Occurrence {
                                symbol: alpha.into(),
                                range: vec![
                                    definition_line as i32,
                                    definition_column as i32,
                                    (definition_column + 1) as i32,
                                ],
                                symbol_roles: SymbolRole::Definition as i32,
                                ..Occurrence::default()
                            }],
                            ..Document::default()
                        },
                        Document {
                            relative_path: "beta/src/lib.rs".into(),
                            position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart
                                as i32,
                            occurrences: vec![Occurrence {
                                symbol: beta.into(),
                                range: vec![0, 7, 8],
                                symbol_roles: SymbolRole::Definition as i32,
                                ..Occurrence::default()
                            }],
                            ..Document::default()
                        },
                        Document {
                            relative_path: "consumer/src/lib.rs".into(),
                            position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart
                                as i32,
                            occurrences: vec![
                                Occurrence {
                                    symbol: alpha.into(),
                                    range: vec![0, pointer as i32, (pointer + 1) as i32],
                                    ..Occurrence::default()
                                },
                                Occurrence {
                                    symbol: if targets_alpha { alpha } else { beta }.into(),
                                    range: vec![0, call as i32, (call + 1) as i32],
                                    ..Occurrence::default()
                                },
                            ],
                            ..Document::default()
                        },
                    ],
                    ..Index::default()
                };
                let bytes = scip.encode_to_vec();
                let index_path = root.join("index.scip");
                let manifest_path = root.join("manifest.json");
                std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
                let sources=loaded.iter().map(|(path,bytes)|serde_json::json!({"relative_path":crate::analysis::workspace::normalize_path(path),"source_sha256":format!("{:x}",Sha256::digest(bytes))})).collect::<Vec<_>>();
                let manifest = serde_json::json!({"schema_version":"ripr-scip-admission-manifest-v1","index_sha256":format!("{:x}",Sha256::digest(&bytes)),"producer":{"name":"retained-coordinate-consumer","version":"1"},"project_root_relative":".","source_files":sources});
                std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
                let bindings = ScipReferenceBindings::from_admitted_index(
                    &root,
                    &index_path,
                    &manifest_path,
                    &consumed,
                    index
                        .files()
                        .iter()
                        .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
                )
                .map_err(|e| e.reason())?;
                let (adjacency, prefixes) = crate_a_dependency_context();
                let mut context = edge_context(&adjacency, &prefixes, &index);
                context.root = &root;
                context.scip_bindings = Some(&bindings);
                for owner in owners {
                    let owner_facts = index.files().get(&owner.file).ok_or("owner source")?;
                    let owner_range = owner
                        .body
                        .range_in(&owner_facts.data().source)
                        .ok_or("actual indexed owner must share its retained source allocation")?;
                    let expected = !bom
                        && targets_alpha
                        && scenario != 2
                        && Some(owner_range.start) == alpha_source.rfind("fn f");
                    assert_eq!(
                        scip_reference_admits_owner_call(Some(&context), owner, test, "f"),
                        expected,
                        "BOM={bom}, actual_alpha={targets_alpha}, definition scenario={scenario}, owner={:?}",
                        owner.id
                    );
                    for owner_path in [owner.file.clone(), root.join(&owner.file)] {
                        assert_eq!(
                            bindings.call_resolves_to_owner(
                                &root,
                                &test.file,
                                1,
                                index
                                    .files()
                                    .get(&test.file)
                                    .ok_or("test source")?
                                    .data()
                                    .source
                                    .lines()
                                    .next()
                                    .ok_or("test source line")?,
                                "f",
                                &owner_path,
                                &owner.name,
                                owner_range.clone(),
                                1
                            ),
                            expected,
                            "relative/absolute retained owner handoff: {}",
                            owner_path.display()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

/// #8116 review 5783736897: one call that resolves to the owner must not
/// relate a test whose other same-named call binds a different symbol, in
/// either call order. Only a test whose every such call resolves relates.
#[test]
fn scip_consumer_requires_every_same_name_call_to_resolve_to_owner() -> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};
    let root = temp_dir("scip-every-call")?;
    write_manifest(&root)?;
    let source = "pub fn score(value: u32) -> u32 { value + 1 }\n#[test]\nfn observes() {\n    let value = 3;\n    let _ = score(value);\n    assert_eq!(score(value), value + 1);\n}\n";
    let relative = write(&root, "src/lib.rs", source)?;
    let index = crate::analysis::facts::build_index(&root, &[relative])?;
    let owner = index
        .functions()
        .iter()
        .find(|owner| owner.name == "score")
        .ok_or("missing indexed owner")?;
    let test = index.tests().first().ok_or("missing indexed test")?;
    assert_eq!(
        test.calls
            .iter()
            .filter(|call| call.name == "score")
            .count(),
        2,
        "fixture must parse both calls"
    );
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/score().";
    let lines: Vec<&str> = source.lines().collect();
    let column = |line: usize| -> Result<i32, String> {
        lines
            .get(line)
            .and_then(|text| text.find("score("))
            .and_then(|col| i32::try_from(col).ok())
            .ok_or_else(|| "missing call column".to_string())
    };
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(std::path::Path::new("src/lib.rs"), Some(source.as_bytes()));
    let (adjacency, prefixes) = crate_a_dependency_context();
    let resolves = |first: &str, second: &str| -> Result<bool, String> {
        let call = |line: usize, symbol: &str| -> Result<Occurrence, String> {
            let col = column(line)?;
            Ok(Occurrence {
                symbol: symbol.into(),
                range: vec![line as i32, col, col + 5],
                ..Occurrence::default()
            })
        };
        let scip = Index {
            documents: vec![Document {
                relative_path: "src/lib.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![
                    Occurrence {
                        symbol: alpha.into(),
                        range: vec![0, 7, 12],
                        symbol_roles: SymbolRole::Definition as i32,
                        ..Occurrence::default()
                    },
                    call(4, first)?,
                    call(5, second)?,
                ],
                ..Document::default()
            }],
            ..Index::default()
        };
        let bytes = scip.encode_to_vec();
        let index_path = root.join("index.scip");
        let manifest_path = root.join("manifest.json");
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "schema_version": "ripr-scip-admission-manifest-v1",
            "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "producer": {"name":"synthetic-every-call-regression", "version":"1"},
            "project_root_relative":".",
            "source_files":[{"relative_path":"src/lib.rs", "source_sha256":format!("{:x}",Sha256::digest(source.as_bytes()))}]
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        let bindings = ScipReferenceBindings::from_admitted_index(
            &root,
            &index_path,
            &manifest_path,
            &consumed,
            index
                .files()
                .iter()
                .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
        )
        .map_err(|e| e.reason())?;
        let mut context = edge_context(&adjacency, &prefixes, &index);
        context.root = &root;
        context.scip_bindings = Some(&bindings);
        Ok(scip_reference_admits_owner_call(
            Some(&context),
            owner,
            test,
            "score",
        ))
    };
    assert!(
        resolves(alpha, alpha)?,
        "every call resolving to the owner relates the test"
    );
    assert!(
        !resolves(alpha, beta)?,
        "a discarded owner call must not relate a test asserting on another symbol"
    );
    assert!(
        !resolves(beta, alpha)?,
        "call order must not change the refusal"
    );
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    Ok(())
}

/// Call facts keep one `score` per line, so the line itself must show that a
/// second call, written with type arguments, may bind another function.
#[test]
fn scip_consumer_refuses_a_line_that_also_calls_a_same_name_with_type_arguments()
-> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/score().";
    let (adjacency, prefixes) = crate_a_dependency_context();
    for (label, body, related) in [
        ("single", "    assert_eq!(alpha::score(3), 4);", true),
        (
            "owner-first",
            "    alpha::score(3); assert_eq!(beta::score::<u32>(3), 4);",
            false,
        ),
        (
            "owner-last",
            "    beta::score::<u32>(3); assert_eq!(alpha::score(3), 4);",
            false,
        ),
    ] {
        let root = temp_dir(&format!("scip-type-arguments-{label}"))?;
        write_manifest(&root)?;
        let source = format!(
            "pub fn score(value: u32) -> u32 {{ value + 1 }}\n#[test]\nfn observes() {{\n{body}\n}}\n"
        );
        let relative = write(&root, "src/lib.rs", &source)?;
        let index = crate::analysis::facts::build_index(&root, &[relative])?;
        let owner = index
            .functions()
            .iter()
            .find(|owner| owner.name == "score")
            .ok_or("missing indexed owner")?;
        let test = index.tests().first().ok_or("missing indexed test")?;
        assert_eq!(
            test.calls
                .iter()
                .filter(|call| call.name == "score")
                .count(),
            1,
            "{label}: the facts keep one call for the line"
        );
        let reference = |path: &str, symbol: &str| -> Option<Occurrence> {
            let column = body.find(path)? + path.len() - "score".len();
            let column = i32::try_from(column).ok()?;
            Some(Occurrence {
                symbol: symbol.into(),
                range: vec![3, column, column + 5],
                ..Occurrence::default()
            })
        };
        let mut occurrences = vec![Occurrence {
            symbol: alpha.into(),
            range: vec![0, 7, 12],
            symbol_roles: SymbolRole::Definition as i32,
            ..Occurrence::default()
        }];
        occurrences.extend(reference("alpha::score", alpha));
        occurrences.extend(reference("beta::score", beta));
        assert_eq!(occurrences.len(), if related { 2 } else { 3 }, "{label}");
        let bytes = Index {
            documents: vec![Document {
                relative_path: "src/lib.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences,
                ..Document::default()
            }],
            ..Index::default()
        }
        .encode_to_vec();
        let index_path = root.join("index.scip");
        let manifest_path = root.join("manifest.json");
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "schema_version": "ripr-scip-admission-manifest-v1",
            "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "producer": {"name":"synthetic-type-argument-regression", "version":"1"},
            "project_root_relative":".",
            "source_files":[{"relative_path":"src/lib.rs", "source_sha256":format!("{:x}",Sha256::digest(source.as_bytes()))}]
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(std::path::Path::new("src/lib.rs"), Some(source.as_bytes()));
        let bindings = ScipReferenceBindings::from_admitted_index(
            &root,
            &index_path,
            &manifest_path,
            &consumed,
            index
                .files()
                .iter()
                .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
        )
        .map_err(|e| e.reason())?;
        let mut context = edge_context(&adjacency, &prefixes, &index);
        context.root = &root;
        context.scip_bindings = Some(&bindings);
        assert_eq!(
            scip_reference_admits_owner_call(Some(&context), owner, test, "score"),
            related,
            "{label}"
        );
        std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn scip_consumer_uses_retained_source_columns_with_indentation_and_unicode() -> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};
    let root = temp_dir("scip-retained-columns")?;
    write_manifest(&root)?;
    let source = "pub fn score() -> u32 { 1 }\n#[test]\nfn observes() {\n    let prefix = \"🚀\"; let pointer = score; assert_eq!(score(), 1);\n}\n";
    let relative = write(&root, "src/lib.rs", source)?;
    let index = crate::analysis::facts::build_index(&root, &[relative])?;
    let owner = index
        .functions()
        .iter()
        .find(|owner| owner.name == "score")
        .ok_or("missing indexed owner")?;
    let test = index.tests().first().ok_or("missing indexed test")?;
    let line = source.lines().nth(3).ok_or("missing call source")?;
    let call = line.find("score()").ok_or("missing call")?;
    let pointer = line.find("score;").ok_or("missing pointer")?;
    let fact = test
        .calls
        .iter()
        .find(|fact| fact.name == "score")
        .ok_or("missing call fact")?;
    assert_eq!(fact.line, 4);
    assert_ne!(
        fact.text.find("score()"),
        Some(call),
        "setup must exercise trimmed call text"
    );
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/score().";
    let mut scip = Index {
        documents: vec![Document {
            relative_path: "src/lib.rs".into(),
            position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
            occurrences: vec![
                Occurrence {
                    symbol: alpha.into(),
                    range: vec![0, 7, 12],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                },
                Occurrence {
                    symbol: alpha.into(),
                    range: vec![3, pointer as i32, (pointer + 5) as i32],
                    ..Occurrence::default()
                },
                Occurrence {
                    symbol: alpha.into(),
                    range: vec![3, call as i32, (call + 5) as i32],
                    ..Occurrence::default()
                },
            ],
            ..Document::default()
        }],
        ..Index::default()
    };
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(std::path::Path::new("src/lib.rs"), Some(source.as_bytes()));
    let admit = |scip: &Index| -> Result<ScipReferenceBindings, String> {
        let bytes = scip.encode_to_vec();
        let index_path = root.join("index.scip");
        let manifest_path = root.join("manifest.json");
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "schema_version": "ripr-scip-admission-manifest-v1",
            "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "producer": {"name":"synthetic-consumer-regression", "version":"1"},
            "project_root_relative":".",
            "source_files":[{"relative_path":"src/lib.rs", "source_sha256":format!("{:x}",Sha256::digest(source.as_bytes()))}]
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        ScipReferenceBindings::from_admitted_index(
            &root,
            &index_path,
            &manifest_path,
            &consumed,
            index
                .files()
                .iter()
                .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
        )
        .map_err(|e| e.reason())
    };
    let (adjacency, prefixes) = crate_a_dependency_context();
    let resolves = |bindings: &ScipReferenceBindings| {
        let mut context = edge_context(&adjacency, &prefixes, &index);
        context.root = &root;
        context.scip_bindings = Some(bindings);
        scip_reference_admits_owner_call(Some(&context), owner, test, "score")
    };
    let bindings = admit(&scip)?;
    assert!(
        resolves(&bindings),
        "actual indexed call keeps original Unicode/indentation columns"
    );
    scip.documents[0].occurrences[2].symbol = beta.into();
    assert!(
        !resolves(&admit(&scip)?),
        "pointer reference cannot bind unrelated call"
    );
    scip.documents[0].occurrences.push(Occurrence {
        symbol: alpha.into(),
        range: vec![3, call as i32, (call + 5) as i32],
        ..Occurrence::default()
    });
    assert!(
        !resolves(&admit(&scip)?),
        "conflicting same-span bindings stay unknown"
    );
    std::fs::write(root.join("src/lib.rs"), "// changed live file\n").map_err(|e| e.to_string())?;
    assert!(
        resolves(&bindings),
        "consumer reads the retained index, not the changed live file"
    );
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    Ok(())
}

/// #2972 positive control: the owner name `score` is ambiguous (crate_a
/// and crate_b both define it), so the #2971 uniqueness bypass cannot
/// fire. A captured, callable forward path-dependency edge — the calling
/// test's crate declares a normal path dependency named `crate_a` —
/// plus the `use crate_a::score;` import in the stripped test body is
/// the evidence that attributes the bare call.
#[test]
fn given_ambiguous_owner_when_cross_crate_dependent_test_calls_owner_then_edge_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![
            test(
                "crates/crate_c/tests/score.rs",
                "crate_c_score_test",
                "use crate_a::score; score(7)",
            ),
            test(
                "crates/crate_a/tests/score.rs",
                "crate_a_score_test",
                "score(1)",
            ),
        ],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        2,
        "the dependent crate's calling test must be admitted: {related:?}"
    );
    let admitted: Vec<_> = related
        .iter()
        .filter(|(test, _)| test.name == "crate_c_score_test")
        .collect();
    assert_eq!(
        admitted.len(),
        1,
        "crate_c test missing or duplicated: {related:?}"
    );
    assert_eq!(admitted[0].1, RelationReason::DirectOwnerCall);
}

/// #21526: SCIP admission must run before syntax-only inherent identity
/// refuses a cross-package field-receiver call (`wrapper.widget.refresh()`).
#[test]
fn scip_relates_cross_package_field_receiver_without_syntax_direct_call() -> Result<(), String> {
    use crate::analysis::scip::{
        ScipReferenceBindings,
        generated::scip::{Document, Index, Occurrence, PositionEncoding, SymbolRole},
    };
    use prost::Message;
    use sha2::{Digest, Sha256};
    let root = temp_dir("scip-field-receiver-21526")?;
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers=['alpha','consumer']\nresolver='2'\n",
    )?;
    write(
        &root,
        "alpha/Cargo.toml",
        "[package]\nname='alpha'\nversion='0.0.0'\nedition='2024'\n",
    )?;
    write(
        &root,
        "consumer/Cargo.toml",
        "[package]\nname='consumer'\nversion='0.0.0'\nedition='2024'\n[dev-dependencies]\nalpha={path='../alpha'}\n",
    )?;
    let alpha_source = "pub struct Widget;\nimpl Widget { pub fn refresh(&self) {} }\n";
    let consumer_source = "#[test]\nfn via_field() {\n    struct Wrapper { widget: alpha::Widget }\n    let wrapper = Wrapper { widget: alpha::Widget };\n    wrapper.widget.refresh();\n}\n";
    let alpha_path = write(&root, "alpha/src/lib.rs", alpha_source)?;
    let consumer_path = write(&root, "consumer/tests/it.rs", consumer_source)?;
    let index = crate::analysis::facts::build_index(&root, &[alpha_path, consumer_path])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "refresh")
        .ok_or("missing refresh owner")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "via_field")
        .ok_or("missing via_field test")?;
    assert!(
        !owner_call_relation_reason(
            test,
            Some(owner),
            "refresh",
            &[],
            index
                .files()
                .get(&test.file)
                .map(|facts| facts.data().source.as_ref()),
            &index,
            false,
            true,
        )
        .establishes_reach(false),
        "field-receiver call is name-only before SCIP"
    );
    let call_fact = test
        .calls
        .iter()
        .find(|call| call.name == "refresh")
        .ok_or("missing refresh call fact")?;
    let call_source_line = index
        .files()
        .get(&test.file)
        .and_then(|facts| {
            facts
                .data()
                .source
                .lines()
                .nth(call_fact.line.saturating_sub(1))
        })
        .ok_or("missing refresh source line")?;
    let call_column = call_source_line
        .find("refresh")
        .ok_or("missing refresh call column")? as i32;
    let call_line =
        i32::try_from(call_fact.line.saturating_sub(1)).map_err(|error| error.to_string())?;
    let impl_line = alpha_source
        .lines()
        .enumerate()
        .find_map(|(line, text)| text.contains("fn refresh").then_some(line))
        .ok_or("missing refresh definition line")?;
    let def_column = alpha_source
        .lines()
        .nth(impl_line)
        .and_then(|line| line.find("refresh"))
        .ok_or("missing refresh definition column")? as i32;
    let symbol = "scip rust-analyzer cargo alpha 0.0.0 alpha/Widget#refresh().";
    let bytes = Index {
        documents: vec![
            Document {
                relative_path: "alpha/src/lib.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: symbol.into(),
                    range: vec![
                        impl_line as i32,
                        def_column,
                        def_column + "refresh".len() as i32,
                    ],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "consumer/tests/it.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: symbol.into(),
                    range: vec![call_line, call_column, call_column + "refresh".len() as i32],
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
        ],
        ..Index::default()
    }
    .encode_to_vec();
    let index_path = root.join("index.scip");
    let manifest_path = root.join("manifest.json");
    std::fs::write(&index_path, &bytes).map_err(|err| err.to_string())?;
    let manifest = serde_json::json!({
        "schema_version": "ripr-scip-admission-manifest-v1",
        "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
        "producer": {"name":"synthetic-field-receiver-21526", "version":"1"},
        "project_root_relative":".",
        "source_files":[
            {"relative_path":"alpha/src/lib.rs", "source_sha256":format!("{:x}",Sha256::digest(alpha_source.as_bytes()))},
            {"relative_path":"consumer/tests/it.rs", "source_sha256":format!("{:x}",Sha256::digest(consumer_source.as_bytes()))}
        ]
    });
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|err| err.to_string())?;
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(
        std::path::Path::new("alpha/src/lib.rs"),
        Some(alpha_source.as_bytes()),
    );
    consumed.record(
        std::path::Path::new("consumer/tests/it.rs"),
        Some(consumer_source.as_bytes()),
    );
    let bindings = ScipReferenceBindings::from_admitted_index(
        &root,
        &index_path,
        &manifest_path,
        &consumed,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
    )
    .map_err(|err| err.reason())?;
    let adjacency = adjacency_with(
        "complete",
        &[(
            "consumer/Cargo.toml",
            "alpha",
            PathDependencySection::DevDependencies,
            "alpha",
        )],
        false,
    );
    let prefixes = owned_prefixes(&["", "alpha/", "consumer/"]);
    let mut context = edge_context(&adjacency, &prefixes, &index);
    context.root = &root;
    context.scip_bindings = Some(&bindings);
    assert!(
        scip_reference_admits_owner_call(Some(&context), owner, test, "refresh"),
        "SCIP must admit the field-receiver refresh call"
    );
    let owner_path = owner.file.to_str().ok_or("non-utf8 owner path")?;
    let probe = probe(owner_path, "refresh body");
    let related = find_related_tests(&probe, Some(owner), &index, true, None, Some(&context));
    assert!(
        related.iter().any(|(related_test, reason)| {
            related_test.name == "via_field" && *reason == RelationReason::DirectOwnerCall
        }),
        "related tests must include SCIP-admitted field receiver: {related:?}"
    );
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

/// #2972 review: dev dependencies are callable from the declaring
/// package's test targets — exactly the surface being classified — so a
/// captured dev-dependency edge admits the same way a normal one does
/// when the body imports the owner through the declared name.
#[test]
fn given_forward_dev_dependency_edge_when_cross_crate_test_calls_owner_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::DevDependencies,
            "crate_a",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a dev-dependency edge is callable from the test target: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #2972 review: imports are module-scoped. The `use crate_a::score;`
/// lives at file level, outside the test function body the summary
/// carries — the import scan reads the whole stripped file source, so a
/// genuine dependent test is not lost.
#[test]
fn given_module_level_import_when_cross_crate_test_calls_owner_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let test_file = PathBuf::from("crates/crate_c/tests/score.rs");
    let source = "use crate_a::score;

#[test]
fn crate_c_score_test() {
    score(7);
}
";
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "score(7)",
        )],
        files: std::collections::BTreeMap::from([(
            test_file.clone(),
            FileFacts {
                path: test_file.clone(),
                source: source.into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::Dependencies,
            "crate_a",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a module-level import must be seen by the whole-file scan: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #3619 review, second round: an import inside a nested module is
/// invisible to tests outside it. A file-level import is required; the
/// nested-module form must not credit an unrelated bare call.
#[test]
fn given_nested_module_import_when_bare_call_has_no_file_level_import_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let test_file = PathBuf::from("crates/crate_c/tests/score.rs");
    let source = "mod helpers {
    use crate_a::score;
}

#[test]
fn crate_c_score_test() {
    score(7);
}
";
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "score(7)",
        )],
        files: std::collections::BTreeMap::from([(
            test_file.clone(),
            FileFacts {
                path: test_file.clone(),
                source: source.into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::Dependencies,
            "crate_a",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a nested-module import must not credit a test outside it: {related:?}"
    );
}

/// #2972 review round 3: a nested `use` path ending on the owner name is
/// import evidence too — the dependency supplies the module path that
/// binds the owner.
#[test]
fn given_nested_use_path_import_when_cross_crate_test_calls_owner_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::math::score; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a nested use path from the declared dependency must admit: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #2972 review round 3: a brace-list import naming the owner as a
/// whole item is import evidence; items the conservative parser cannot
/// read stay failed closed (no test here admits through them).
#[test]
fn given_brace_list_use_import_when_cross_crate_test_calls_owner_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::math::{score, other}; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a brace-list import naming the owner must admit: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #2972 review round 3: a call qualified through the dependency's
/// declared name binds the owner without any import — the second
/// evidence form.
#[test]
fn given_qualified_call_through_dependency_name_when_no_import_exists_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "let ok = crate_a::score(7);",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a call qualified through the declared dependency name must admit: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #2972 discrimination: the same workspace shape, but the probe's owner
/// lives in crate_b. The only edge connects crate_c to crate_a — and the
/// test even imports crate_a's `score` — so the bare call stays
/// unattributed for crate_b::score: the captured edge to the owner's
/// package, not the call or the name, is what admits.
#[test]
fn given_ambiguous_owner_when_test_crate_has_no_edge_to_owner_crate_then_stays_filtered() {
    let owner = function("crates/crate_b/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![
            test(
                "crates/crate_c/tests/score.rs",
                "crate_c_score_test",
                "use crate_a::score; score(7)",
            ),
            test(
                "crates/crate_b/tests/score.rs",
                "crate_b_score_test",
                "score(2)",
            ),
        ],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_b/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a crate the edge does not reach must stay filtered: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_b_score_test");
}

/// #2972 review: the reverse direction admits nothing. The owner's crate
/// declares the path dependency on the calling test's crate, which gives
/// the owner crate a route to the test crate — not the other way round —
/// so even an import of the owner name through the (nonexistent)
/// forward declaration cannot attribute the call.
#[test]
fn given_reverse_dependency_edge_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![
            test(
                "crates/crate_c/tests/score.rs",
                "crate_c_score_test",
                "use crate_a::score; score(7)",
            ),
            test(
                "crates/crate_a/tests/score.rs",
                "crate_a_score_test",
                "score(1)",
            ),
        ],
        ..Default::default()
    });
    // crate_a declares a path dependency on crate_c: the reverse direction.
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_a/Cargo.toml",
            "crates/crate_c",
            PathDependencySection::Dependencies,
            "crate_c",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a reverse edge provides no route from the test crate to the owner: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_a_score_test");
}

/// #2972 review: a build-dependency edge is not callable from test code
/// (build dependencies are visible only to the build script), so it
/// admits nothing even though it joins the two packages.
#[test]
fn given_build_only_dependency_edge_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::BuildDependencies,
            "crate_a",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a build-only edge must not attribute test calls: {related:?}"
    );
}

/// #2972 fail-closed: an ambiguous owner with no usable graph (the
/// adjacency reports an unavailable manifest scan) admits nothing; the
/// #2971 package-prefix filter stands.
#[test]
fn given_unavailable_graph_when_cross_crate_test_calls_ambiguous_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![
            test(
                "crates/crate_d/tests/score.rs",
                "crate_d_score_test",
                "score(9)",
            ),
            test(
                "crates/crate_a/tests/score.rs",
                "crate_a_score_test",
                "score(1)",
            ),
        ],
        ..Default::default()
    });
    let adjacency = adjacency_with("unavailable", &[], false);
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Unavailable);
    let prefixes = owned_prefixes(&["", "crates/crate_a/", "crates/crate_b/", "crates/crate_d/"]);
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "an unavailable graph must not produce edge admits: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_a_score_test");
}

/// #2972 graph-status honesty: a `limited` capture is a partial edge
/// inventory and this relation surface has no disclosure channel, so the
/// admit requires a complete graph — the same fail-closed posture the
/// #2971 rule takes toward an incomplete index.
#[test]
fn given_limited_graph_when_cross_crate_test_calls_ambiguous_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::Dependencies,
            "crate_a",
        )],
        true,
    );
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Limited);
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a partial edge inventory must not produce edge admits: {related:?}"
    );
}

/// #2972 identity guard: the calling test's own package also defines
/// `score`, so the bare call most plausibly names the local definition.
/// The dependency edge cannot establish that the call crosses packages
/// and the match stays filtered (the token-coincidence family).
#[test]
fn given_local_same_name_definition_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
            function("crates/crate_c/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a local same-named definition must defeat the edge admit: {related:?}"
    );
}

/// #2972 competing-candidate guard: the calling crate depends on both
/// crate_a and crate_b through callable sections, and both define
/// `score`. A bare `score()` call is ambiguous between two
/// edge-connected candidates, so neither owner is credited through the
/// edge.
#[test]
fn given_competing_edge_connected_candidate_when_cross_crate_test_calls_owner_then_stays_filtered()
{
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_a",
                PathDependencySection::Dependencies,
                "crate_a",
            ),
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_b",
                PathDependencySection::Dependencies,
                "crate_b",
            ),
        ],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "two edge-connected same-named candidates must fail closed: {related:?}"
    );
}

/// #2972 review round 3: the test imports `score` from a DIFFERENT
/// dependency than the one whose edge reaches the owner's package. The
/// bare call plausibly binds the other dependency's name, so the
/// crate_a edge admits nothing.
#[test]
fn given_import_from_another_dependency_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use other_dep::score; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "an import naming another dependency must defeat the edge admit: {related:?}"
    );
}

/// #2972 review round 3: an aliased import renames the item, so a bare
/// `score(` call cannot bind through it; the alias defeats the admit.
#[test]
fn given_aliased_import_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score as compute; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "an aliased import must not read as owner-import evidence: {related:?}"
    );
}

/// #2972 review round 3 (fabricated-call guard): the only `score(`
/// occurrence lives in a comment. The parser-backed calls carry no bare
/// owner call, so the comment fabricates nothing and the import alone
/// admits nothing.
#[test]
fn given_comment_only_call_evidence_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test_with_call(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; // score(9)",
            "helper",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a commented-out call must not ride through the edge admit: {related:?}"
    );
}

/// #2972 review round 3 (fabricated-call guard): the only `score(`
/// occurrence lives inside a string literal. Same refusal as the
/// comment case — captured calls, not body text, carry call identity.
#[test]
fn given_string_literal_call_evidence_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test_with_call(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; let s = \"score(9)\";",
            "helper",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a string-literal call must not ride through the edge admit: {related:?}"
    );
}

/// #2972 unattributable-definition guard: an indexed same-named
/// definition whose file no discovered manifest directory covers can
/// never be refuted as the call target, so it defeats the edge admit.
/// The prefix inventory here lacks the scan-root manifest, which is the
/// shape that leaves root-level files unattributable.
#[test]
fn given_unattributed_same_name_definition_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
            function("src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            PathDependencySection::Dependencies,
            "crate_a",
        )],
        false,
    );
    let prefixes = owned_prefixes(&["crates/crate_a/", "crates/crate_b/", "crates/crate_c/"]);
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "an unattributable same-named definition must defeat the edge admit: {related:?}"
    );
}

/// #2972 review (nested-package identity): a `package_prefix` collapse
/// would read `crates/outer/inner/src/lib.rs` as `crates/outer/`, but
/// the nearest-manifest attribution resolves the owner to
/// `crates/outer/inner/Cargo.toml`. A test crate that depends only on
/// `outer` has no edge to `inner`, so the call stays filtered — even
/// though the test imports `outer`'s own `score`.
#[test]
fn given_nested_package_owner_when_test_depends_only_on_outer_crate_then_stays_filtered() {
    let owner = function("crates/outer/inner/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/outer/inner/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use outer::score; score(7)",
        )],
        ..Default::default()
    });
    // crate_c declares a normal path dependency on outer — not on the
    // nested inner package that owns the changed function.
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/outer",
            PathDependencySection::Dependencies,
            "outer",
        )],
        false,
    );
    let prefixes = owned_prefixes(&[
        "",
        "crates/outer/",
        "crates/outer/inner/",
        "crates/crate_b/",
        "crates/crate_c/",
    ]);
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/outer/inner/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "an outer-crate edge must not attribute a nested-package owner: {related:?}"
    );
}

/// Positive companion to the nested-package guard: an edge that reaches
/// the nested owning package itself admits, proving the guard fires on
/// the resolved manifest identity and not on the nested path shape.
#[test]
fn given_nested_package_owner_when_test_depends_on_the_nested_crate_then_admits() {
    let owner = function("crates/outer/inner/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/outer/inner/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use inner::score; score(7)",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/outer/inner",
            PathDependencySection::Dependencies,
            "inner",
        )],
        false,
    );
    let prefixes = owned_prefixes(&[
        "",
        "crates/outer/",
        "crates/outer/inner/",
        "crates/crate_b/",
        "crates/crate_c/",
    ]);
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/outer/inner/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "an edge to the nested owning package must admit: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_test");
}

/// #2972 review (local binding): a `let score = |x| x;` closure in the
/// test body is invisible to `index.functions()` and is the most plausible
/// resolution target for the bare call, so the edge-connected crate's
/// owner is not credited even with an import present.
#[test]
fn given_local_let_binding_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; let score = |x| x; assert_eq!(score(7), 7);",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a local binding of the owner name must defeat the edge admit: {related:?}"
    );
}

/// #2972 review (call form): a method call resolves on the receiver's
/// type, not the calling crate's scope, so a method-shaped `score` call
/// admits nothing even across a captured callable edge.
#[test]
fn given_method_call_form_when_cross_crate_test_calls_owner_then_stays_filtered() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/tests/score.rs",
            "crate_c_score_test",
            "use crate_a::score; let report = harness.score(7);",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert!(
        related.is_empty(),
        "a method-call form must not ride through the edge admit: {related:?}"
    );
}

/// #2972 review (identity authority): a custom Cargo test target path
/// outside `src/`/`tests/` carries no `package_prefix`, but the
/// nearest-manifest attribution still resolves it to the owning
/// package's manifest, so a genuine dependent-crate test keeps working.
#[test]
fn given_custom_cargo_test_target_path_when_edge_connects_then_admits() {
    let owner = function("crates/crate_a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("crates/crate_a/src/lib.rs", "score"),
            function("crates/crate_b/src/lib.rs", "score"),
        ],
        tests: vec![test(
            "crates/crate_c/custom/suite.rs",
            "crate_c_score_suite",
            "use crate_a::score; score(7)",
        )],
        ..Default::default()
    });
    let (adjacency, prefixes) = crate_a_dependency_context();
    let context = edge_context(&adjacency, &prefixes, &index);
    let probe = probe("crates/crate_a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context));

    assert_eq!(
        related.len(),
        1,
        "a custom-target test in an edge-connected crate must be attributed: {related:?}"
    );
    assert_eq!(related[0].0.name, "crate_c_score_suite");
}

#[test]
fn given_same_named_tests_when_finding_related_then_orders_by_file_path() {
    let owner = function("src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![
            test("tests/z_case.rs", "score_shared", "score(3)"),
            test("tests/a_case.rs", "score_shared", "score(1)"),
        ],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 2);
    assert_eq!(related[0].0.file, PathBuf::from("tests/a_case.rs"));
    assert_eq!(related[1].0.file, PathBuf::from("tests/z_case.rs"));
}

#[test]
fn path_substring_inside_another_word_is_not_related_beside_a_named_test() {
    let owner = function("crates/core/src/config.rs", "load_config");
    let substring_only = test(
        "crates/core/tests/reconfigure.rs",
        "checks_value",
        "assert_eq!(value, 3);",
    );
    let alone = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![substring_only.clone()],
        ..Default::default()
    });
    let beside = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![
            substring_only,
            test(
                "crates/core/tests/config.rs",
                "config_file",
                "assert!(true);",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("crates/core/src/config.rs", "marker");

    let alone = find_related_tests(&probe, Some(&owner), &alone, true, None, None);
    let beside = find_related_tests(&probe, Some(&owner), &beside, true, None, None);

    // `config` inside `reconfigure` names a different file; it used to
    // relate as a weak token substring and fan every probe out. It only
    // stays as the fallback when nothing else relates, so an empty list
    // does not read as `no_static_path`.
    let names = |related: &[(&TestSummary, RelationReason)]| {
        related
            .iter()
            .map(|(test, reason)| (test.name.clone(), *reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&alone),
        vec![(
            "checks_value".to_string(),
            RelationReason::WeakTokenSubstring
        )]
    );
    assert!(
        names(&beside).iter().all(|(name, _)| name == "config_file"),
        "{beside:?}"
    );
}

#[test]
fn given_trait_owner_tested_only_through_plural_file_then_reach_stays_weak() {
    // `impl Display for Price` in `src/price.rs`, exercised through
    // `to_string()` in `tests/prices.rs`: no whole-word rule relates the
    // test, and an empty list would read as `no_static_path`. The
    // substring fallback keeps the proximity relation so reach stays
    // `Weak` for an owner a trait call may reach unseen.
    let owner = function("src/price.rs", "fmt");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test(
            "tests/prices.rs",
            "formats_two_decimals",
            "assert_eq!(Price(100).to_string(), \"1.00\");",
        )],
        ..Default::default()
    });
    let probe = probe(
        "src/price.rs",
        "write!(f, \"{}.{:02}\", self.0 / 100, self.0 % 100)",
    );

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    let reach = crate::analysis::classify::reach::reach_evidence(&related, Some(&owner), || true);

    assert_eq!(related.len(), 1, "{related:?}");
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
    assert_eq!(reach.state, crate::domain::StageState::Weak, "{reach:?}");
}

#[test]
fn canonical_companion_stems_remain_same_test_file() {
    let owner = function("crates/core/src/config.rs", "load_config");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![
            test(
                "crates/core/tests/config.rs",
                "config_file",
                "assert!(true);",
            ),
            test(
                "crates/core/tests/config_test.rs",
                "config_test_file",
                "assert!(true);",
            ),
            test(
                "crates/core/tests/config_tests.rs",
                "config_tests_file",
                "assert!(true);",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("crates/core/src/config.rs", "marker");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 3);
    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason == RelationReason::SameTestFile)
    );
}

#[test]
fn mod_and_crate_root_stems_carry_module_identity_not_bare_stem() {
    // #5395: `serialize/mod.rs` and `tokenizer/mod.rs` share only the stem
    // `mod`; two crate roots share only `lib`.
    // An empty index: the probe path stands for itself.
    let index = RustIndex::default();
    let same = |probe: &str, test: &str| {
        let probe_path = super::probe_index_path(Path::new(probe), None, None, &index);
        super::same_test_file(Path::new(probe), probe_path.as_deref(), Path::new(test))
    };
    assert!(!same(
        "html5ever/src/serialize/mod.rs",
        "html5ever/src/tokenizer/mod.rs"
    ));
    assert!(!same("crates/a/src/lib.rs", "crates/b/src/lib.rs"));
    assert!(!same("crates/a/src/main.rs", "crates/a/tests/main.rs"));
    // `mod.rs` is its directory's module, so its companions still pair.
    assert!(same(
        "html5ever/src/serialize/mod.rs",
        "html5ever/tests/serialize.rs"
    ));
    assert!(same(
        "html5ever/src/serialize/mod.rs",
        "html5ever/src/serialize_tests.rs"
    ));
    assert!(same("src/serialize.rs", "tests/serialize/mod.rs"));
    // Inline tests in the changed file are its own, crate root included.
    assert!(same("crates/a/src/lib.rs", "crates/a/src/lib.rs"));
    assert!(same(
        "html5ever/src/serialize/mod.rs",
        "html5ever/src/serialize/mod.rs"
    ));
    // A path tail is not the same file: without an indexed path to
    // resolve against, only an exact (normalized) path matches.
    assert!(same("./src/lib.rs", "src/lib.rs"));
    assert!(!same("fixtures/x/input/src/lib.rs", "src/lib.rs"));
    assert!(!same("crates/a/src/lib.rs", "src/lib.rs"));
    // A root-relative probe never claims a member crate's crate root.
    assert!(!same("src/lib.rs", "crates/a/src/lib.rs"));
    assert!(!same("src/main.rs", "crates/x/src/main.rs"));
    // An unnormalized `..` parent names no module.
    assert!(!same("a/../mod.rs", "b/../mod.rs"));
}

#[test]
fn same_leaf_name_in_another_module_or_crate_is_not_a_companion() {
    // #7527: module identity is the module path within the owning crate,
    // not the leaf name.
    let index = RustIndex::default();
    let same = |probe: &str, test: &str| {
        let probe_path = super::probe_index_path(Path::new(probe), None, None, &index);
        super::same_test_file(Path::new(probe), probe_path.as_deref(), Path::new(test))
    };
    // Same-named modules in different branches of one crate.
    assert!(!same("src/foo.rs", "src/bar/foo.rs"));
    assert!(!same("src/foo.rs", "src/bar/foo/mod.rs"));
    assert!(!same("src/bar/foo.rs", "src/foo.rs"));
    assert!(!same("src/foo/mod.rs", "src/bar/foo_tests.rs"));
    assert!(!same("crates/a/src/foo.rs", "crates/a/src/bar/foo.rs"));
    // A root crate's module is not a member crate's test, either way.
    assert!(!same("src/serialize.rs", "crates/b/tests/serialize.rs"));
    assert!(!same("src/serialize/mod.rs", "crates/b/tests/serialize.rs"));
    assert!(!same("src/serialize.rs", "crates/b/src/serialize.rs"));
    assert!(!same("crates/a/src/serialize.rs", "tests/serialize.rs"));
    assert!(!same(
        "crates/a/src/serialize.rs",
        "crates/b/tests/serialize.rs"
    ));
    // A member crate kept under `src/` is its own crate.
    assert!(same("src/tools/x/src/foo.rs", "src/tools/x/tests/foo.rs"));
    assert!(!same("src/foo.rs", "src/tools/x/tests/foo.rs"));
    // Deliberate companions keep pairing: beside the module, in a
    // `tests` directory beside it, inside it, and in the crate's `tests/`.
    assert!(same("src/bar/foo.rs", "src/bar/foo_tests.rs"));
    assert!(same("src/bar/foo.rs", "src/bar/tests/foo.rs"));
    assert!(same("src/foo.rs", "src/tests/foo.rs"));
    assert!(same("src/bar/foo.rs", "src/bar/foo/foo_tests.rs"));
    assert!(same("src/bar/foo/mod.rs", "src/bar/foo/tests/foo.rs"));
    assert!(same("src/bar/foo.rs", "tests/foo.rs"));
    assert!(same("src/bar/foo.rs", "tests/foo_test.rs"));
    assert!(same("crates/a/src/bar/foo.rs", "crates/a/tests/foo/mod.rs"));
    // A nested module of the same name is a child, not a companion.
    assert!(!same("src/foo.rs", "src/foo/foo.rs"));
    // Unscopable paths keep the leaf-name match.
    assert!(same("/abs/ws/src/foo.rs", "tests/foo.rs"));
    assert!(same("lib/foo.rs", "lib/foo_tests.rs"));
}

#[test]
fn root_crate_change_does_not_relate_a_member_crates_same_named_test_file() {
    // #7527: a root-package owner has no package prefix, so the package
    // guard never ran and `crates/b/tests/serialize.rs` paired with the
    // root crate's `src/serialize.rs` on the leaf name. The same-named
    // module in another branch of the crate paired the same way.
    let owner = function("src/serialize.rs", "write_escaped");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![
            test(
                "crates/b/tests/serialize.rs",
                "member_case",
                "assert!(true);",
            ),
            test(
                "src/wire/serialize.rs",
                "other_module_case",
                "assert!(true);",
            ),
            test("tests/serialize.rs", "companion_case", "assert!(true);"),
        ],
        ..Default::default()
    });
    let probe = probe("src/serialize.rs", "marker");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);
    let same_file: Vec<&str> = related
        .iter()
        .filter(|(_, reason)| *reason == RelationReason::SameTestFile)
        .map(|(test, _)| test.name.as_str())
        .collect();

    assert_eq!(same_file, ["companion_case"], "{related:?}");
}

#[test]
fn mod_rs_change_does_not_relate_another_modules_inline_tests() {
    // #5395 (html5ever pin): a change in `serialize/mod.rs` listed the
    // inline tests of `tokenizer/mod.rs` as `same_test_file`.
    let owner = function("html5ever/src/serialize/mod.rs", "write_escaped");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![
            test(
                "html5ever/src/tokenizer/mod.rs",
                "check_lines",
                "assert!(true);",
            ),
            test(
                "html5ever/src/serialize/mod.rs",
                "escapes_text",
                "assert!(true);",
            ),
            // The module's companion file relates by module identity,
            // which only the candidate index's module-stem buckets
            // select; the cfg(test) full-scan parity check fails if
            // they are missing.
            test(
                "html5ever/tests/serialize.rs",
                "companion_smoke",
                "assert!(true);",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("html5ever/src/serialize/mod.rs", "marker");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    let mut names: Vec<&str> = related.iter().map(|(test, _)| test.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["companion_smoke", "escapes_text"]);
    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason == RelationReason::SameTestFile)
    );
}

#[test]
fn root_prefixed_probe_resolves_to_its_indexed_path() {
    // #6791: under `--root` the probe path is joined onto the root while
    // index paths are root-relative. The changed file is the longest
    // indexed tail, never a shorter one that a different file shares.
    let mut index = RustIndex::default();
    for file in ["src/lib.rs", "crates/a/src/lib.rs"] {
        index.insert_file_only(
            PathBuf::from(file),
            crate::analysis::rust_index::summarize_file(
                PathBuf::from(file),
                "fn f() {}\n".to_string(),
            ),
        );
    }
    let resolve = |probe: &str| super::probe_index_path(Path::new(probe), None, None, &index);
    assert_eq!(
        resolve("ws/crates/a/src/lib.rs").as_deref(),
        Some("crates/a/src/lib.rs")
    );
    assert_eq!(resolve("ws/src/lib.rs").as_deref(), Some("src/lib.rs"));
    assert_eq!(resolve("./src/lib.rs").as_deref(), Some("src/lib.rs"));
    // A tail that only shares characters, not a segment, is no match.
    assert_eq!(resolve("ws/xsrc/lib.rs").as_deref(), Some("ws/xsrc/lib.rs"));
    // The owner's file wins over a longer indexed tail that reaches into
    // the root's own segments: under root `app`, the root package's
    // `app/src/lib.rs` probe is not the member `app/src/lib.rs`.
    let mut rooted = RustIndex::default();
    for file in ["src/lib.rs", "app/src/lib.rs"] {
        rooted.insert_file_only(
            PathBuf::from(file),
            crate::analysis::rust_index::summarize_file(
                PathBuf::from(file),
                "fn f() {}\n".to_string(),
            ),
        );
    }
    let root_owner = function("src/lib.rs", "f");
    assert_eq!(
        super::probe_index_path(
            Path::new("app/src/lib.rs"),
            None,
            Some(&root_owner),
            &rooted
        )
        .as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        super::probe_index_path(Path::new("app/src/lib.rs"), None, None, &rooted).as_deref(),
        Some("app/src/lib.rs")
    );
    // No indexed tail: the probe keeps its own path.
    assert_eq!(
        resolve("ws/crates/b/src/main.rs").as_deref(),
        Some("ws/crates/b/src/main.rs")
    );
}

#[test]
fn member_crate_root_change_does_not_claim_the_root_crates_inline_tests() {
    // #6791: a module-level change (no owner function) in member crate
    // `member/src/lib.rs` under an absolute root, as the editor sidecar
    // passes, listed the workspace root crate's `src/lib.rs` inline
    // tests as `same_test_file` because the probe path ends with
    // `src/lib.rs`. An absolute path outside `crates/` derives no package
    // prefix, so no package guard filters them.
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![
            test("src/lib.rs", "root_inline", "assert!(true);"),
            test("member/src/lib.rs", "own_inline", "assert!(true);"),
        ],
        ..Default::default()
    });
    for file in ["src/lib.rs", "member/src/lib.rs"] {
        index.insert_file_only(
            PathBuf::from(file),
            crate::analysis::rust_index::summarize_file(
                PathBuf::from(file),
                "fn f() {}\n".to_string(),
            ),
        );
    }
    let mut probe = probe("/abs/ws/member/src/lib.rs", "marker");
    probe.owner = None;

    let related = find_related_tests(&probe, None, &index, true, None, None);

    let names: Vec<&str> = related.iter().map(|(test, _)| test.name.as_str()).collect();
    assert_eq!(names, ["own_inline"]);
    assert_eq!(related[0].1, RelationReason::SameTestFile);
}

#[test]
fn analysis_root_resolves_an_ownerless_probe_exactly() {
    // #6791 review: under root `/tmp/app`, an ownerless change in the
    // root package's `src/lib.rs` has the probe path `/tmp/app/src/lib.rs`,
    // whose longer tail `app/src/lib.rs` is a member's file. Tail
    // inference picks the member; the known root picks the right file.
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![
            test("src/lib.rs", "root_inline", "assert!(true);"),
            test("app/src/lib.rs", "member_inline", "assert!(true);"),
        ],
        ..Default::default()
    });
    for file in ["src/lib.rs", "app/src/lib.rs"] {
        index.insert_file_only(
            PathBuf::from(file),
            crate::analysis::rust_index::summarize_file(
                PathBuf::from(file),
                "fn f() {}\n".to_string(),
            ),
        );
    }
    let root = Path::new("/tmp/app");
    assert_eq!(
        super::probe_index_path(Path::new("/tmp/app/src/lib.rs"), Some(root), None, &index)
            .as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        super::probe_index_path(Path::new("/tmp/app/src/lib.rs"), None, None, &index).as_deref(),
        Some("app/src/lib.rs")
    );
    // A relative root strips the same way: under `--root app` the root
    // package's `app/src/lib.rs` is `src/lib.rs`, although the whole
    // probe path is itself an indexed member path.
    assert_eq!(
        super::probe_index_path(
            Path::new("app/src/lib.rs"),
            Some(Path::new("app")),
            None,
            &index
        )
        .as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        super::probe_index_path(Path::new("app/src/lib.rs"), None, None, &index).as_deref(),
        Some("app/src/lib.rs")
    );

    let mut probe = probe("/tmp/app/src/lib.rs", "marker");
    probe.owner = None;
    let candidates = RelatedTestCandidateIndex::new(&index).with_analysis_root(root);
    let related = find_related_tests_with_candidate_index(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        &candidates,
    );
    let names: Vec<&str> = related.iter().map(|(test, _)| test.name.as_str()).collect();
    assert_eq!(names, ["root_inline"]);
    assert_eq!(related[0].1, RelationReason::SameTestFile);
}

#[test]
fn relative_root_ownerless_probe_keeps_its_own_inline_tests() {
    // #7617: under a relative `--root ws`, the probe path is
    // `ws/member/src/lib.rs` but test paths are root-relative. The
    // package guard must come from the root-relative path, or it carries
    // the root (`ws/member/`) and drops the file's own inline tests.
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![
            test("src/lib.rs", "root_inline", "assert!(true);"),
            test("member/src/lib.rs", "own_inline", "assert!(true);"),
        ],
        ..Default::default()
    });
    for file in ["src/lib.rs", "member/src/lib.rs"] {
        index.insert_file_only(
            PathBuf::from(file),
            crate::analysis::rust_index::summarize_file(
                PathBuf::from(file),
                "fn f() {}\n".to_string(),
            ),
        );
    }
    let mut probe = probe("ws/member/src/lib.rs", "marker");
    probe.owner = None;
    let candidates = RelatedTestCandidateIndex::new(&index).with_analysis_root(Path::new("ws"));

    let related = find_related_tests_with_candidate_index(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        &candidates,
    );

    let names: Vec<&str> = related.iter().map(|(test, _)| test.name.as_str()).collect();
    assert_eq!(names, ["own_inline"]);
    assert_eq!(related[0].1, RelationReason::SameTestFile);
}

#[test]
fn foreign_separator_probe_still_resolves_the_canonical_companion() {
    // The probe path was recorded with Windows separators; the stem
    // extraction must split on both flavors so `config_tests` stays a
    // canonical companion (SameTestFile, medium confidence) instead of
    // degrading to WeakTokenSubstring on a Unix host.
    let owner = function("crates/core/src/config.rs", "load_config");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test(
            "crates/core/tests/config_tests.rs",
            "config_tests_file",
            "assert!(true);",
        )],
        ..Default::default()
    });
    let probe = probe("crates\\core\\src\\config.rs", "marker");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SameTestFile);
}

#[cfg(unix)]
#[test]
fn non_utf8_stems_fail_closed_instead_of_lossily_collapsing() {
    use std::os::unix::ffi::OsStringExt;
    // Two DISTINCT names whose lossy renderings would both collapse to
    // the same `foo<FFFD>` stem: the companion check must not fire.
    let probe_file = std::path::PathBuf::from(std::ffi::OsString::from_vec(
        b"crates/core/src/foo\x80.rs".to_vec(),
    ));
    let test_file = std::path::PathBuf::from(std::ffi::OsString::from_vec(
        b"crates/core/tests/foo\x81_tests.rs".to_vec(),
    ));
    let index = RustIndex::default();
    let probe_path = super::probe_index_path(&probe_file, None, None, &index);
    assert_eq!(probe_path, None);
    assert!(!super::same_test_file(
        &probe_file,
        probe_path.as_deref(),
        &test_file
    ));
}

#[test]
fn given_probe_token_in_test_name_when_owner_is_not_called_then_test_is_related() {
    let owner = function("src/lib.rs", "tax_total");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "tests/tax.rs",
            "vat_boundary_is_checked_by_macro",
            "assert_eq!(macro_tax_case!(100), 120);",
        )],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "vat >= threshold");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "vat_boundary_is_checked_by_macro");
    assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
}

#[test]
fn test_path_names_probe_stem_needs_the_file_or_a_tests_child() {
    let named = |path: &str| super::test_path_names_probe_stem(Path::new(path), "pricing");
    assert!(named("tests/pricing.rs"));
    assert!(named("crates/core/tests/pricing_edge_tests.rs"));
    assert!(named("src/pricing/tests.rs"));
    assert!(named("src/pricing/boundary_tests.rs"));
    assert!(named("src\\pricing\\tests.rs"));
    // A directory or word that only contains the stem is not the file.
    assert!(!named("src/pricing/discount_rules.rs"));
    assert!(!named("src/repricing/tests.rs"));
    assert!(!named("tests/pricingtable.rs"));
    assert!(!super::test_path_names_probe_stem(
        Path::new("tests/pricing.rs"),
        ""
    ));
}

/// The allocation-free word search agrees with the padded-substring
/// rule it replaces on every short name over `_`, ASCII, and multi-byte
/// characters, overlapping and repeated occurrences included.
#[test]
fn test_name_has_word_matches_the_padded_substring_rule() {
    let alphabet = ["a", "b", "_", "é"];
    let mut strings = vec![String::new()];
    let mut level = vec![String::new()];
    // Six characters reach `ba_a_a` / `a_a`: the only whole-word match
    // overlaps a rejected one, which a non-overlapping search misses.
    for _ in 0..6 {
        level = level
            .iter()
            .flat_map(|text| alphabet.iter().map(move |letter| format!("{text}{letter}")))
            .collect();
        strings.extend(level.iter().cloned());
    }
    let words: Vec<&String> = strings
        .iter()
        .filter(|word| (1..=3).contains(&word.chars().count()))
        .collect();
    let mut checked = 0usize;
    for name in &strings {
        for word in &words {
            assert_eq!(
                super::test_name_has_word(name, word),
                format!("_{name}_").contains(&format!("_{word}_")),
                "{name:?} / {word:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 300_000, "only {checked} pairs checked");
}

#[test]
fn test_name_token_match_needs_whole_words_and_a_specific_token() {
    let none = BTreeSet::new();
    let names =
        |test_name: &str, token: &str| super::test_name_names_probe_token(test_name, token, &none);
    // A CamelCase token is not split into words: that would relate
    // tests the old substring match never did.
    assert!(!names("stage_evidence_keeps_weak_reach", "StageEvidence"));
    assert!(!names(
        "malformed_source_variant_is_distinct",
        "MalformedSource"
    ));
    assert!(names("stageevidence_keeps_weak", "StageEvidence"));
    assert!(names("vat_boundary_is_checked", "vat"));
    // Substrings inside other words carry no identity.
    assert!(!names("renews_the_lease", "new"));
    assert!(!names("weakly_exposed_stays", "Weak"));
    assert!(!names("private_key_rotates", "vat"));
    // Generic Rust names never link a test, even as a whole word.
    assert!(!names("format_renders_json", "format"));
    assert!(!names("creates_new_owner", "new"));
    assert!(!names("ab_case", "ab"));
    // A word common across the suite's test names links nothing; a
    // multi-word token containing it still does.
    let common = BTreeSet::from(["changed".to_string()]);
    assert!(!super::test_name_names_probe_token(
        "a_matching_literal_does_not_bypass_the_changed_arm",
        "changed",
        &common
    ));
    assert!(super::test_name_names_probe_token(
        "changed_arm_is_reported",
        "changed_arm",
        &common
    ));
}

#[test]
fn common_test_tokens_count_each_test_once_above_the_floor() {
    let tests = (0..17)
        .map(|index| test("tests/t.rs", &format!("changed_changed_case_{index}"), ""))
        .chain(std::iter::once(test("tests/t.rs", "vat_boundary", "")))
        .collect::<Vec<_>>();
    let common = super::CommonTestTokens::new(&tests)
        .for_package(None)
        .name_words
        .clone();
    assert!(
        common.contains("changed"),
        "17 tests exceed the floor of 16"
    );
    assert!(common.contains("case"));
    assert!(!common.contains("vat"), "one test is not common");
    let sixteen = &tests[..16];
    assert!(
        !super::CommonTestTokens::new(sixteen)
            .for_package(None)
            .name_words
            .contains("changed"),
        "a repeated word inside one name counts once, and 16 tests do not exceed the floor"
    );
}

#[test]
fn given_probe_token_only_inside_another_word_of_test_name_then_test_is_not_related() {
    let owner = function("src/lib.rs", "tax_total");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![
            test(
                "tests/lease.rs",
                "renews_the_lease_with_format",
                "assert_eq!(renew(1), 2);",
            ),
            test(
                "tests/tax.rs",
                "tax_total_adds_rate",
                "assert_eq!(tax_total(1), 2);",
            ),
        ],
        ..Default::default()
    });
    let probe = probe("src/lib.rs", "return Renewal::new(format!(\"x\"))");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related
            .iter()
            .all(|(test, _)| test.name == "tax_total_adds_rate"),
        "unexpected relations: {related:?}"
    );
    assert!(!related.is_empty());
}

#[test]
fn given_macro_name_contains_owner_when_no_owner_call_then_test_is_not_directly_related() {
    let owner = function("src/internal.rs", "inner");
    let macro_test = TestSummary {
        name: "macro_wrapper_boundary".to_string(),
        file: PathBuf::from("tests/macro_boundary.rs"),
        start_line: 1,
        end_line: 5,
        body: "let result = call_inner!(10, 3); assert_eq!(result, 7);".into(),
        calls: vec![CallFact {
            line: 1,
            name: "call_inner".to_string(),
            text: "call_inner!(10, 3)".to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![macro_test],
        ..Default::default()
    });
    let probe = probe("src/internal.rs", "if a >= b");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "macro wrapper name containing the owner must not become a direct owner call"
    );
}

#[test]
fn given_body_contains_qualified_owner_call_then_fallback_is_directly_related() {
    let owner = function("src/internal.rs", "inner");
    let call_test = TestSummary {
        name: "public_api_calls_inner".to_string(),
        file: PathBuf::from("tests/public_api.rs"),
        start_line: 1,
        end_line: 5,
        body: "let result = crate_under_test::internal::inner(10, 3);".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![call_test],
        ..Default::default()
    });
    let probe = probe("src/internal.rs", "if a >= b");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn given_workspace_paths_when_extracting_package_prefix_then_handles_nested_markers() {
    assert_eq!(
        package_prefix(Path::new("crates/foo/src/support/src/lib.rs")).as_deref(),
        Some("crates/foo/")
    );
    assert_eq!(
        package_prefix(Path::new("crates/foo/tests/support/tests/cases.rs")).as_deref(),
        Some("crates/foo/")
    );
    assert_eq!(
        package_prefix(Path::new("vendor/foo/src/support/src/lib.rs")).as_deref(),
        Some("vendor/foo/src/support/")
    );
    assert_eq!(
        package_prefix(Path::new("crates/ripr/examples/sample/src/lib.rs")).as_deref(),
        Some("crates/ripr/examples/sample/")
    );
    // A workspace below the analysis root keeps the directories above
    // `crates/`, so two workspaces' `crates/alpha` stay two packages (#15299).
    assert_eq!(
        package_prefix(Path::new("w2/crates/alpha/src/lib.rs")).as_deref(),
        Some("w2/crates/alpha/")
    );
    assert_eq!(
        package_prefix(Path::new("rust/crates/alpha/tests/a.rs")).as_deref(),
        Some("rust/crates/alpha/")
    );
    assert_ne!(
        package_prefix(Path::new("w1/crates/alpha/src/lib.rs")),
        package_prefix(Path::new("w2/crates/alpha/src/lib.rs"))
    );
}

#[test]
fn given_non_workspace_paths_when_extracting_package_prefix_then_returns_none() {
    assert_eq!(package_prefix(Path::new("src/lib.rs")), None);
    assert_eq!(package_prefix(Path::new("tests/basic.rs")), None);
    assert_eq!(package_prefix(Path::new("README.md")), None);
}

#[test]
fn given_mixed_separator_path_when_normalizing_then_uses_workspace_relative_form() {
    let normalized = normalize_path(Path::new("./crates\\ripr\\src\\lib.rs"));
    assert_eq!(normalized, "crates/ripr/src/lib.rs");
}

// --- #4558: type-path calls `T::name(` across crates ---

/// A method of `impl <self_type>` in `file`, with a parser-style id.
fn impl_method(file: &str, self_type: &str, name: &str) -> FunctionSummary {
    let mut method = function(file, name);
    method.id = SymbolId(format!("{file}::impl {self_type}::{name}"));
    method.impl_context = FunctionImplContext::Impl {
        self_type: self_type.to_string(),
    };
    method
}

fn free_function(file: &str, name: &str) -> FunctionSummary {
    let mut free = function(file, name);
    free.impl_context = FunctionImplContext::Free;
    free
}

/// tracing's shape: `crate_a` (declared `crate-a`, like `tracing-core`)
/// owns `impl LevelFilter { fn current() }`; the calling test's crate
/// `crate_c` defines its own free `current` and a `SpanStack::current`,
/// and `crate_b`, which `crate_c` also depends on, has `Span::current`.
fn level_filter_index(test_body: &str, extra: Vec<FunctionSummary>) -> RustIndex {
    let mut functions = vec![
        impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current"),
        free_function("crates/crate_c/src/lib.rs", "current"),
        impl_method("crates/crate_c/src/stack.rs", "SpanStack", "current"),
        impl_method("crates/crate_b/src/span.rs", "Span", "current"),
    ];
    functions.extend(extra);
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests: vec![test_with_call(
            "crates/crate_c/tests/max_level.rs",
            "max_level_hint",
            test_body,
            "current",
        )],
        ..Default::default()
    })
}

fn level_filter_related(index: &RustIndex, owner: &FunctionSummary) -> Vec<RelationReason> {
    let adjacency = adjacency_with(
        "complete",
        &[
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_a",
                PathDependencySection::Dependencies,
                "crate-a",
            ),
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_b",
                PathDependencySection::Dependencies,
                "crate-b",
            ),
        ],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let context = edge_context(&adjacency, &prefixes, index);
    let probe = probe("crates/crate_a/src/metadata.rs", "Self::WARN");
    find_related_tests(&probe, Some(owner), index, true, None, Some(&context))
        .into_iter()
        .map(|(_, reason)| reason)
        .collect()
}

/// #4558 positive control: the type-path call names the owner's impl
/// type, imported from the owner's crate through its declared name
/// (hyphen folded), so the free `current` and the other types'
/// `current` methods cannot be its target.
#[test]
fn type_path_call_imported_from_owner_crate_admits_across_crates() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    let body = "use crate_a::LevelFilter; assert_eq!(LevelFilter::current(), LevelFilter::DEBUG)";
    let index = level_filter_index(body, Vec::new());
    assert_eq!(
        level_filter_related(&index, &owner),
        vec![RelationReason::DirectOwnerCall]
    );
    // The fully qualified spelling needs no import.
    let index = level_filter_index("crate_a::LevelFilter::current()", Vec::new());
    assert_eq!(
        level_filter_related(&index, &owner),
        vec![RelationReason::DirectOwnerCall]
    );
    // A `let current` binding cannot shadow `LevelFilter::current()`.
    let index = level_filter_index(
        "use crate_a::LevelFilter; let current = LevelFilter::current(); assert_eq!(current, LevelFilter::DEBUG)",
        Vec::new(),
    );
    assert_eq!(
        level_filter_related(&index, &owner),
        vec![RelationReason::DirectOwnerCall]
    );
    // The owner's crate re-exporting its own type through `self::` keeps
    // the identity.
    let mut index = level_filter_index(body, Vec::new());
    with_source(
        &mut index,
        "crates/crate_a/src/lib.rs",
        "pub use self::metadata::{Level, LevelFilter};\nuse crate::metadata::*;\n",
    );
    assert_eq!(
        level_filter_related(&index, &owner),
        vec![RelationReason::DirectOwnerCall]
    );
}

/// #4558 re-walk: globs rooted at the standard library, a module the
/// file declares, or a name imported through a local or standard path
/// cannot bring in another crate's type (tracing-core's
/// `use core::{num}` then `use num::*;`).
#[test]
fn type_path_call_admits_past_local_and_standard_globs() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    let body = "use crate_a::LevelFilter; LevelFilter::current()";
    for source in [
        "use core::{\n    fmt,\n    num,\n};\nfn f() { use num::*; }\n",
        "mod inner;\nuse inner::*;\n",
        "use std::collections::*;\n",
    ] {
        let mut index = level_filter_index(body, Vec::new());
        with_source(&mut index, "crates/crate_a/src/field.rs", source);
        assert_eq!(
            level_filter_related(&index, &owner),
            vec![RelationReason::DirectOwnerCall],
            "{source}: must relate"
        );
    }
}

fn with_source(index: &mut RustIndex, file: &str, source: &str) {
    index.insert_file_only(
        PathBuf::from(file),
        FileFacts {
            source: source.into(),
            ..FileFacts::default()
        },
    );
}

/// [`with_source`] with composed module provenance: `chain` is the
/// file's `role_provenance`, exactly as role composition records it.
fn with_source_provenance(
    index: &mut RustIndex,
    file: &str,
    source: &str,
    chain: SourceRoleProvenance,
) {
    index.insert_file_only(
        PathBuf::from(file),
        FileFacts {
            source: source.into(),
            role_provenance: chain,
            ..FileFacts::default()
        },
    );
}

/// One composed out-of-line `mod` edge.
fn composed_module_edge(
    parent: &str,
    child: &str,
    name: &str,
    line: usize,
    requires_test: bool,
) -> SourceRoleProvenanceEdge {
    SourceRoleProvenanceEdge {
        kind: SourceRoleProvenanceEdgeKind::Module,
        parent: PathBuf::from(parent),
        child: PathBuf::from(child),
        declaration: format!("mod {name};"),
        line,
        requires_test,
        block_level: false,
    }
}

/// A scratch workspace root for [`crate::analysis::facts::build_index`],
/// mirroring the role-composition tests.
fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-related-tests-{name}-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn write_manifest(root: &Path) -> Result<(), String> {
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='related-tests'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| error.to_string())
}

fn write(root: &Path, relative: &str, source: &str) -> Result<PathBuf, String> {
    let full = root.join(relative);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&full, source).map_err(|error| error.to_string())?;
    Ok(PathBuf::from(relative))
}

/// #4558 review: the owner's crate brings a same-named type in from
/// another crate (or globs one in), so `crate_a::...::LevelFilter` may
/// not be the owner's type; and a quoted type path beside a real
/// same-named call is not the call.
#[test]
fn type_path_call_refuses_foreign_type_names_and_quoted_paths() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    let body = "use crate_a::other::LevelFilter; LevelFilter::current()";
    for source in [
        "pub use external::LevelFilter;\n",
        "pub use external::filter::{Directive, LevelFilter as LevelFilter};\n",
        "pub use external::*;\n",
        "use ::external::*;\n",
        "use external::num;\nuse num::*;\n",
    ] {
        let mut index = level_filter_index(body, Vec::new());
        with_source(&mut index, "crates/crate_a/src/other.rs", source);
        assert!(
            level_filter_related(&index, &owner).is_empty(),
            "{source}: must not relate"
        );
    }
    let quoted =
        "use crate_a::LevelFilter; assert_eq!(other.current(), \"LevelFilter::current()\")";
    let index = level_filter_index(quoted, Vec::new());
    assert!(level_filter_related(&index, &owner).is_empty());
}

/// #4905: related tests with the test crate's manifest on disk so its
/// library name is established; `crate_c` names its dependency on
/// `crate_a` under `[dependencies]` unless `dev` is set.
fn reexport_related(
    body: &str,
    crate_c_files: &[(&str, &str)],
    manifest: &str,
) -> Result<Vec<RelationReason>, String> {
    reexport_related_with(
        body,
        crate_c_files,
        manifest,
        PathDependencySection::Dependencies,
        false,
    )
}

/// [`reexport_related`] with the dependency section of `crate_c`'s edge
/// to `crate_a`, and whether `crate_c` is left partially unindexed.
fn reexport_related_with(
    body: &str,
    crate_c_files: &[(&str, &str)],
    manifest: &str,
    section: PathDependencySection,
    crate_c_unindexed: bool,
) -> Result<Vec<RelationReason>, String> {
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let root = temp_dir("reexport")?;
    let _cleanup = RemoveOnDrop(root.clone());
    std::fs::create_dir_all(root.join("crates/crate_c")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("crates/crate_c/Cargo.toml"), manifest).map_err(|e| e.to_string())?;
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    let mut index = level_filter_index(body, Vec::new());
    // The library root mounts `filter` unless the case supplies its own.
    if !crate_c_files
        .iter()
        .any(|(file, _)| *file == "crates/crate_c/src/lib.rs")
    {
        with_source(&mut index, "crates/crate_c/src/lib.rs", "pub mod filter;\n");
    }
    for (file, source) in crate_c_files {
        with_source(&mut index, file, source);
    }
    let adjacency = adjacency_with(
        "complete",
        &[(
            "crates/crate_c/Cargo.toml",
            "crates/crate_a",
            section,
            "crate-a",
        )],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let unindexed: BTreeSet<String> = if crate_c_unindexed {
        BTreeSet::from(["crates/crate_c/Cargo.toml".to_string()])
    } else {
        BTreeSet::new()
    };
    let mut context = edge_context(&adjacency, &prefixes, &index);
    context.root = &root;
    context.unindexed_manifests = &unindexed;
    let probe = probe("crates/crate_a/src/metadata.rs", "Self::WARN");
    let related = find_related_tests(&probe, Some(&owner), &index, true, None, Some(&context))
        .into_iter()
        .map(|(_, reason)| reason)
        .collect();
    Ok(related)
}

/// A real, complete parsed workspace. The unrelated free `current` forces
/// the dependency-edge route; the external dependency stays outside the index.
fn assert_parsed_reexport_case(
    library_source: &str,
    test_prefix: &str,
    foreign_source: &str,
    admits: bool,
) -> Result<(), String> {
    assert_parsed_reexport_case_with_body(
        library_source,
        test_prefix,
        foreign_source,
        "std::assert_eq!(LevelFilter::current(), 7);",
        admits,
    )
}

fn assert_parsed_reexport_case_with_body(
    library_source: &str,
    test_prefix: &str,
    foreign_source: &str,
    test_body: &str,
    admits: bool,
) -> Result<(), String> {
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let scratch = temp_dir("reexport-path-remap")?;
    let _cleanup = RemoveOnDrop(scratch.clone());
    let root = scratch.join("workspace");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    write(
        &scratch,
        "foreign_dep/Cargo.toml",
        "[package]\nname='foreign_dep'\nversion='0.1.0'\nedition='2024'\n[workspace]\n",
    )?;
    write(
        &scratch,
        "foreign_dep/src/lib.rs",
        "pub struct LevelFilter;\nimpl LevelFilter { pub fn current() -> u32 { 7 } }\npub mod filter { pub use crate::LevelFilter; }\npub mod metadata { pub use crate::LevelFilter; }\n",
    )?;
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers=['crates/crate_a','crates/crate_b','crates/crate_c']\nresolver='2'\n",
    )?;
    write(
        &root,
        "crates/crate_a/Cargo.toml",
        "[package]\nname='crate-a'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root,
        "crates/crate_c/Cargo.toml",
        "[package]\nname='crate-c'\nversion='0.1.0'\nedition='2024'\n[dependencies]\ncrate-a={path='../crate_a'}\nforeign_dep={path='../../../foreign_dep'}\n",
    )?;
    write(
        &root,
        "crates/crate_b/Cargo.toml",
        "[package]\nname='crate-b'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    let test_source = format!(
        "use crate_c::filter::LevelFilter;\n{test_prefix}\n#[test]\nfn observes_current() {{ {test_body} }}\n"
    );
    let mut files = vec![
        write(
            &root,
            "crates/crate_b/src/lib.rs",
            "pub fn current() -> u32 { 0 }\n",
        )?,
        write(&root, "crates/crate_a/src/lib.rs", "pub mod metadata;\n")?,
        write(
            &root,
            "crates/crate_a/src/metadata.rs",
            "pub struct LevelFilter;\nimpl LevelFilter { pub fn current() -> u32 { 2 } }\n",
        )?,
        write(
            &root,
            "crates/crate_c/src/filter.rs",
            "pub use crate_a::metadata::LevelFilter;\n",
        )?,
        write(&root, "crates/crate_c/foreign.rs", foreign_source)?,
        write(&root, "crates/crate_c/tests/check.rs", &test_source)?,
    ];
    let lib = PathBuf::from("crates/crate_c/src/lib.rs");
    write(&root, &lib.to_string_lossy(), library_source)?;
    files.push(lib);
    let prefixes = crate::analysis::seam_cache::workspace_manifest_dir_prefixes(&root);
    let adjacency = PathDependencyAdjacency::build(
        &crate::analysis::seam_cache::path_dependencies::workspace_graph_provenance(&root),
    );
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Complete);
    assert!(
        adjacency
            .forward_dependency_declarations(
                "crates/crate_c/Cargo.toml",
                "crates/crate_a/Cargo.toml"
            )
            .is_some()
    );
    let index = crate::analysis::facts::build_index(&root, &files)?;
    assert_eq!(index.files().len(), files.len());
    assert!(
        index
            .files()
            .contains_key(&PathBuf::from("crates/crate_c/foreign.rs"))
    );
    let indexed_files: Vec<_> = index.files().iter().map(|(path, _)| path.clone()).collect();
    let unindexed = manifests_with_unindexed_files(&prefixes, &files, &indexed_files);
    assert!(unindexed.is_empty());
    assert_eq!(index.tests().len(), 1);
    let owner = index
        .functions()
        .iter()
        .find(|function| {
            function.name == "current"
                && function.file == std::path::Path::new("crates/crate_a/src/metadata.rs")
        })
        .ok_or("missing owner")?;
    assert!(matches!(
        owner.item.container,
        FunctionContainer::Inherent { .. }
    ));
    assert_eq!(
        index
            .functions()
            .iter()
            .filter(|function| function.name == "current")
            .count(),
        2
    );
    let context = DependencyEdgeContext {
        test_host_manifests: Default::default(),
        functions_by_name: Default::default(),
        adjacency: &adjacency,
        manifest_dir_prefixes: &prefixes,
        index: &index,
        unindexed_manifests: &unindexed,
        root: &root,
        scip_bindings: None,
    };
    let test = &index.tests()[0];
    let test_source = &index
        .files()
        .get(&test.file)
        .ok_or("missing test source")?
        .source;
    let dependencies = BTreeSet::from(["crate_a".to_string()]);
    let reexport = ReexportChain {
        owner_manifest: "crates/crate_a/Cargo.toml",
        test_manifest: "crates/crate_c/Cargo.toml",
        library_dependency_names: &dependencies,
    };
    // Assert the guard itself before the full relation, so an unrelated
    // refusal cannot make a negative vacuously pass.
    assert_eq!(
        type_reexported_from_owner_dependency(&context, &reexport, test_source, "LevelFilter",),
        admits,
        "guard: library={library_source:?}, test={test_prefix:?}"
    );
    let related = find_related_tests(
        &probe("crates/crate_a/src/metadata.rs", "2"),
        Some(owner),
        &index,
        true,
        None,
        Some(&context),
    );
    assert_eq!(
        !related.is_empty(),
        admits,
        "relation: library={library_source:?}, test={test_prefix:?}"
    );
    if admits {
        assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
    }
    Ok(())
}

#[test]
fn reexport_hop_refuses_path_remaps_with_complete_index() -> Result<(), String> {
    for (attribute, admits) in [
        ("", true),
        ("#[path = \"../foreign.rs\"]", false),
        ("#[ path = \"../foreign.rs\"]", false),
        ("#[cfg_attr(all(), path = \"../foreign.rs\")]", false),
        ("#[/*comment*/path = \"../foreign.rs\"]", false),
        (
            "#[cfg_attr(all(), cfg_attr(all(), path = \"../foreign.rs\"))]",
            false,
        ),
    ] {
        assert_parsed_reexport_case(
            &format!("{attribute}\n pub mod filter;\n"),
            "",
            "pub use foreign_dep::*;\n",
            admits,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_refuses_include_token_spacing_with_complete_index() -> Result<(), String> {
    assert_parsed_reexport_case("pub mod filter;", "", "pub use foreign_dep::*;", true)?;
    for invocation in ["include!", "include !", "include /*gap*/ !", "include\n!"] {
        assert_parsed_reexport_case(
            &format!("#[cfg(any())] pub mod filter;\n{invocation}(\"../foreign.rs\");"),
            "",
            "pub mod filter { pub use foreign_dep::*; }",
            false,
        )?;
    }
    assert_parsed_reexport_case(
        "macro_rules! mount { () => { include !(\"../foreign.rs\"); }; }\n#[cfg(any())] pub mod filter;\nmount!();",
        "",
        "pub mod filter { pub use foreign_dep::*; }",
        false,
    )?;
    Ok(())
}

#[test]
fn reexport_hop_refuses_forwarded_include_identifiers() -> Result<(), String> {
    // Every case retains a complete, plausible owner re-export in filter.rs.
    // Only the macro expansion selects the external type instead.
    for (definition, invocation) in [
        (
            "($i:ident) => { $i!(\"../foreign.rs\"); }",
            "mount!(include);",
        ),
        (
            "($i:ident) => { $i!(\"../foreign.rs\"); }",
            "mount! { r#include }",
        ),
        (
            "($i:ident) => { $i!(\"../foreign.rs\"); }",
            "mount![/*gap*/ include];",
        ),
        (
            "($i:path) => { $i!(\"../foreign.rs\"); }",
            "mount!(include);",
        ),
    ] {
        assert_parsed_reexport_case(
            &format!(
                "macro_rules! mount {{ {definition}; }}\n#[cfg(any())] pub mod filter;\n{invocation}"
            ),
            "",
            "pub mod filter { pub use foreign_dep::*; }",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_reads_guards_after_character_literals() -> Result<(), String> {
    for literal in ["'\"'", "'\\\"'", "b'\"'", "'\\u{22}'"] {
        let ty = if literal.starts_with('b') {
            "u8"
        } else {
            "char"
        };
        assert_parsed_reexport_case(
            &format!("const QUOTE: {ty} = {literal};\npub mod filter;"),
            "",
            "pub use foreign_dep::*;",
            true,
        )?;
        for invocation in ["include!", "include /*gap*/ !", "r#include !"] {
            assert_parsed_reexport_case(
                &format!(
                    "#[cfg(any())] pub mod filter;\nconst QUOTE: {ty} = {literal};\n{invocation}(\"../foreign.rs\");"
                ),
                "",
                "pub mod filter { pub use foreign_dep::*; }",
                false,
            )?;
        }
        assert_parsed_reexport_case(
            &format!(
                "const QUOTE: {ty} = {literal};\nextern /*gap*/ crate foreign_dep as crate_a;\npub mod filter;"
            ),
            "",
            "pub use foreign_dep::*;",
            false,
        )?;
        assert_parsed_reexport_case(
            &format!("const QUOTE: {ty} = {literal};\n#[path = \"../foreign.rs\"] pub mod filter;"),
            "",
            "pub use foreign_dep::*;",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_refuses_aliased_include_imports() -> Result<(), String> {
    for import in [
        "use std::include as mount;",
        "use core::include as mount;",
        "use std::{include as mount};",
        "use std::include /*gap*/ as mount;",
    ] {
        assert_parsed_reexport_case(
            &format!("{import}\n#[cfg(any())] pub mod filter;\nmount!(\"../foreign.rs\");"),
            "",
            "pub mod filter { pub use foreign_dep::*; }",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_reads_all_test_bindings_after_character_literals() -> Result<(), String> {
    for quote in ["const QUOTE: char = '\"';", "const QUOTE: char = '\\\"';"] {
        for (binding, body, admits) in [
            ("", "std::assert_eq!(LevelFilter::current(), 2);", true),
            (
                "type Unrelated = foreign_dep::filter::LevelFilter;",
                "std::assert_eq!(LevelFilter::current(), 2);",
                true,
            ),
            (
                "use foreign_dep as crate_c;",
                "std::assert_eq!(LevelFilter::current(), 7);",
                false,
            ),
            (
                "mod crate_c { pub use foreign_dep::filter; }",
                "std::assert_eq!(LevelFilter::current(), 7);",
                false,
            ),
            (
                "",
                "type LevelFilter = foreign_dep::filter::LevelFilter; std::assert_eq!(LevelFilter::current(), 7);",
                false,
            ),
            (
                "",
                "use foreign_dep::filter::*; std::assert_eq!(LevelFilter::current(), 7);",
                false,
            ),
        ] {
            assert_parsed_reexport_case_with_body(
                "pub mod filter;",
                &format!("{quote}\n{binding}"),
                "pub use foreign_dep::*;",
                body,
                admits,
            )?;
        }
    }
    Ok(())
}

#[test]
fn reexport_hop_reads_test_extern_after_character_literal() -> Result<(), String> {
    // The helper writes the LevelFilter import before this prefix. Losing
    // the extern declaration must not leave that import falsely admitted.
    let quote = "const QUOTE: char = '\"';";
    assert_parsed_reexport_case("pub mod filter;", quote, "pub use foreign_dep::*;", true)?;
    for keywords in ["extern crate", "extern /*gap*/ crate", "extern\ncrate"] {
        assert_parsed_reexport_case(
            "pub mod filter;",
            &format!("{quote}\n{keywords} foreign_dep as crate_c;"),
            "pub use foreign_dep::*;",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_refuses_extern_crate_token_spacing_with_complete_index() -> Result<(), String> {
    assert_parsed_reexport_case("pub mod filter;", "", "pub use foreign_dep::*;", true)?;
    for keywords in [
        "extern crate",
        "extern\ncrate",
        "extern\tcrate",
        "extern /*gap*/ crate",
    ] {
        assert_parsed_reexport_case(
            "pub mod filter;",
            &format!("{keywords} foreign_dep as crate_c;"),
            "pub use foreign_dep::*;",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_refuses_library_extern_crate_token_spacing() -> Result<(), String> {
    for keywords in [
        "extern crate",
        "extern\ncrate",
        "extern\tcrate",
        "extern /*gap*/ crate",
    ] {
        assert_parsed_reexport_case(
            &format!("{keywords} foreign_dep as crate_a;\npub mod filter;"),
            "",
            "pub use foreign_dep::*;",
            false,
        )?;
    }
    Ok(())
}

#[test]
fn reexport_hop_ignores_quoted_lexical_guard_text() -> Result<(), String> {
    assert_parsed_reexport_case(
        "const NOTE: &str = \"include !\"; /* include ! */ pub mod filter;",
        "const NOTE: &str = \"extern\ncrate\"; // extern crate",
        "pub use foreign_dep::*;",
        true,
    )
}

#[test]
fn reexport_hop_preserves_unrelated_macro_definitions() -> Result<(), String> {
    for library_source in [
        "macro_rules! marker { ($value:expr) => { const MARKER: u32 = $value; }; }\nmarker!(2);\nmacro_rules! harmless { () => { \"include\" }; }\npub mod filter;",
        "use std::stringify as marker;\nconst LABEL: &str = marker!(2);\npub mod filter;",
    ] {
        assert_parsed_reexport_case(library_source, "", "pub use foreign_dep::*;", true)?;
    }
    Ok(())
}

const CRATE_C_MANIFEST: &str = "[package]\nname='crate-c'\nversion='0.1.0'\n";
const TRACING_BODY: &str =
    "use crate_c::filter::LevelFilter; assert_eq!(LevelFilter::current(), LevelFilter::DEBUG)";

/// #4905 positive: `crate_c::filter::LevelFilter` is one named
/// `pub use crate_a::...::LevelFilter;` away from the owner's type.
#[test]
fn type_path_call_follows_one_named_reexport_hop() -> Result<(), String> {
    for module_file in [
        "crates/crate_c/src/filter.rs",
        "crates/crate_c/src/filter/mod.rs",
    ] {
        let related = reexport_related(
            TRACING_BODY,
            &[(module_file, "pub use crate_a::metadata::LevelFilter;\n")],
            CRATE_C_MANIFEST,
        )?;
        assert_eq!(
            related,
            vec![RelationReason::DirectOwnerCall],
            "{module_file}"
        );
    }
    Ok(())
}

/// #4905 negatives: each leaves the chain unresolved.
#[test]
fn type_path_call_refuses_unresolved_reexport_chains() -> Result<(), String> {
    let hop = "pub use crate_a::metadata::LevelFilter;\n";
    let filter = "crates/crate_c/src/filter.rs";
    type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);
    let cases: Vec<Case<'_>> = vec![
        // No re-export file at all.
        (TRACING_BODY, vec![], CRATE_C_MANIFEST),
        // A rename, a glob and a foreign root do not resolve.
        (
            TRACING_BODY,
            vec![(filter, "pub use crate_a::metadata::LevelFilter as Other;\n")],
            CRATE_C_MANIFEST,
        ),
        (
            TRACING_BODY,
            vec![(filter, "pub use crate_a::metadata::*;\n")],
            CRATE_C_MANIFEST,
        ),
        (
            TRACING_BODY,
            vec![(filter, "pub use external::LevelFilter;\n")],
            CRATE_C_MANIFEST,
        ),
        // A local definition or a second import also naming the type.
        (
            TRACING_BODY,
            vec![
                (filter, hop),
                (
                    "crates/crate_c/src/lib.rs",
                    "pub mod filter;\npub struct LevelFilter;\n",
                ),
            ],
            CRATE_C_MANIFEST,
        ),
        (
            TRACING_BODY,
            vec![
                (filter, hop),
                (
                    "crates/crate_c/src/other.rs",
                    "pub use external::LevelFilter;\n",
                ),
            ],
            CRATE_C_MANIFEST,
        ),
        // A glob in the module file could supply the name instead.
        (
            TRACING_BODY,
            vec![(
                filter,
                "pub use other::*;\npub use crate_a::metadata::LevelFilter;\n",
            )],
            CRATE_C_MANIFEST,
        ),
        // A path remap in the library defeats layout resolution.
        (
            TRACING_BODY,
            vec![
                (filter, hop),
                (
                    "crates/crate_c/src/lib.rs",
                    "#[path = \"x.rs\"] mod filter;\n",
                ),
            ],
            CRATE_C_MANIFEST,
        ),
        // Another module path than the file holds.
        (
            "use crate_c::other::LevelFilter; LevelFilter::current()",
            vec![(filter, hop)],
            CRATE_C_MANIFEST,
        ),
        // A moved library root leaves the crate name unestablished.
        (
            TRACING_BODY,
            vec![(filter, hop)],
            "[package]\nname='crate-c'\n[lib]\npath='lib/x.rs'\n",
        ),
        // A private or nested-scope hop is not an established
        // module-level re-export.
        (
            TRACING_BODY,
            vec![(filter, "use crate_a::metadata::LevelFilter;\n")],
            CRATE_C_MANIFEST,
        ),
        (
            TRACING_BODY,
            vec![(
                filter,
                "mod inner { pub use crate_a::metadata::LevelFilter; }\n",
            )],
            CRATE_C_MANIFEST,
        ),
        // Two imports of the type in the module file itself.
        (
            TRACING_BODY,
            vec![(
                filter,
                "pub use crate_a::metadata::LevelFilter;\npub use crate_a::LevelFilter;\n",
            )],
            CRATE_C_MANIFEST,
        ),
        // The test file globs, or binds the library name locally.
        (
            "use crate_c::filter::LevelFilter; use other::*; LevelFilter::current()",
            vec![(filter, hop)],
            CRATE_C_MANIFEST,
        ),
        (
            "use crate_c::filter::LevelFilter; mod crate_c {} LevelFilter::current()",
            vec![(filter, hop)],
            CRATE_C_MANIFEST,
        ),
        // The test renames another crate to the library name.
        (
            "use external as crate_c; use crate_c::filter::LevelFilter; LevelFilter::current()",
            vec![(filter, hop)],
            CRATE_C_MANIFEST,
        ),
        (
            "extern crate external as crate_c; use crate_c::filter::LevelFilter; LevelFilter::current()",
            vec![(filter, hop)],
            CRATE_C_MANIFEST,
        ),
        // The library root declares `filter` inline: the layout file is
        // not the module, whatever it re-exports.
        (
            TRACING_BODY,
            vec![
                (
                    "crates/crate_c/src/lib.rs",
                    "pub mod filter { pub use external::*; }\n",
                ),
                (filter, hop),
            ],
            CRATE_C_MANIFEST,
        ),
        // The library root never mounts `filter`.
        (
            TRACING_BODY,
            vec![
                ("crates/crate_c/src/lib.rs", "pub mod other;\n"),
                (filter, hop),
            ],
            CRATE_C_MANIFEST,
        ),
        // Both layout files exist: ambiguous.
        (
            TRACING_BODY,
            vec![(filter, hop), ("crates/crate_c/src/filter/mod.rs", "\n")],
            CRATE_C_MANIFEST,
        ),
    ];
    for (body, files, manifest) in cases {
        let related = reexport_related(body, &files, manifest)?;
        assert!(related.is_empty(), "{body} {files:?}: must not relate");
    }
    Ok(())
}

/// #4905: a nested module path resolves by layout; a dev-only edge to
/// the owner (invisible to library code) or a partially indexed test
/// package refuses the same hop.
#[test]
fn reexport_hop_needs_a_library_edge_and_a_whole_test_package() -> Result<(), String> {
    let hop = "pub use crate_a::metadata::LevelFilter;\n";
    let nested = "use crate_c::filter::level::LevelFilter; LevelFilter::current()";
    assert_eq!(
        reexport_related(
            nested,
            &[
                ("crates/crate_c/src/filter.rs", "pub mod level;\n"),
                ("crates/crate_c/src/filter/level.rs", hop),
            ],
            CRATE_C_MANIFEST
        )?,
        vec![RelationReason::DirectOwnerCall]
    );
    let files = [("crates/crate_c/src/filter.rs", hop)];
    assert!(
        reexport_related_with(
            TRACING_BODY,
            &files,
            CRATE_C_MANIFEST,
            PathDependencySection::DevDependencies,
            false,
        )?
        .is_empty(),
        "dev-dependency hop must not relate"
    );
    assert!(
        reexport_related_with(
            TRACING_BODY,
            &files,
            CRATE_C_MANIFEST,
            PathDependencySection::Dependencies,
            true,
        )?
        .is_empty(),
        "partially indexed test package must not relate"
    );
    Ok(())
}

/// #4905: the tracing-subscriber shape: `filter/mod.rs` re-exports
/// `LevelFilter` from its private `level` module through a brace list,
/// beside a crate-local glob, and `level.rs` re-exports it from the
/// owner's crate. A `pub(crate)` inner hop admits the same way.
#[test]
fn reexport_hop_follows_one_crate_local_hop_to_the_dependency() -> Result<(), String> {
    let filter_mod = "mod filter_fn;\nmod level;\npub use self::filter_fn::*;\npub use self::level::{LevelFilter, ParseError as LevelParseError};\n";
    for level in [
        "pub use crate_a::metadata::{LevelFilter, ParseLevelFilterError as ParseError};\nimpl Layer for LevelFilter {}\n",
        "pub(crate) use crate_a::metadata::LevelFilter;\npub struct ParseError;\n",
    ] {
        let related = reexport_related(
            TRACING_BODY,
            &[
                ("crates/crate_c/src/filter/mod.rs", filter_mod),
                (
                    "crates/crate_c/src/filter/filter_fn.rs",
                    "pub struct FilterFn;\n",
                ),
                ("crates/crate_c/src/filter/level.rs", level),
            ],
            CRATE_C_MANIFEST,
        )?;
        assert_eq!(related, vec![RelationReason::DirectOwnerCall], "{level}");
    }
    // A `crate::` or `super::` first hop to a sibling module.
    for (filter_mod, sibling) in [
        (
            "pub use crate::level::LevelFilter;\n",
            "crates/crate_c/src/level.rs",
        ),
        (
            "pub use super::level::LevelFilter;\n",
            "crates/crate_c/src/level.rs",
        ),
    ] {
        let related = reexport_related(
            TRACING_BODY,
            &[
                ("crates/crate_c/src/lib.rs", "pub mod filter;\nmod level;\n"),
                ("crates/crate_c/src/filter.rs", filter_mod),
                (sibling, "pub(crate) use crate_a::metadata::LevelFilter;\n"),
            ],
            CRATE_C_MANIFEST,
        )?;
        assert_eq!(
            related,
            vec![RelationReason::DirectOwnerCall],
            "{filter_mod}"
        );
    }
    Ok(())
}

/// #4905 negatives for the crate-local hop and the test file's scope.
#[test]
fn reexport_hop_refuses_unresolved_crate_local_chains() -> Result<(), String> {
    let filter_mod = "mod level;\npub use self::level::LevelFilter;\n";
    let level = "crates/crate_c/src/filter/level.rs";
    let filter = "crates/crate_c/src/filter/mod.rs";
    let hop = "pub use crate_a::metadata::LevelFilter;\n";
    type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>);
    let cases: Vec<Case<'_>> = vec![
        // A private inner hop is not visible to the parent module.
        (
            TRACING_BODY,
            vec![
                (filter, filter_mod),
                (level, "use crate_a::metadata::LevelFilter;\n"),
            ],
        ),
        // The inner module is not mounted.
        (
            TRACING_BODY,
            vec![
                (filter, "pub use self::level::LevelFilter;\n"),
                (level, hop),
            ],
        ),
        // A third hop is not followed.
        (
            TRACING_BODY,
            vec![
                (filter, "mod level;\npub use self::level::LevelFilter;\n"),
                (level, "mod inner;\npub use self::inner::LevelFilter;\n"),
                ("crates/crate_c/src/filter/level/inner.rs", hop),
            ],
        ),
        // A glob rooted outside the crate anywhere in the library.
        (
            TRACING_BODY,
            vec![
                (filter, filter_mod),
                (level, hop),
                ("crates/crate_c/src/other.rs", "pub use external::*;\n"),
            ],
        ),
        // A function-local import in the test shadows the type.
        (
            "use crate_c::filter::LevelFilter; fn t() { use external::LevelFilter; LevelFilter::current() }",
            vec![(filter, filter_mod), (level, hop)],
        ),
        // The chain module rebinds the dependency key locally.
        (
            TRACING_BODY,
            vec![
                (filter, filter_mod),
                (
                    level,
                    "use crate::other::ext as crate_a;\npub use crate_a::metadata::LevelFilter;\n",
                ),
            ],
        ),
        // `mod level;` nested in an inline module mounts `inner::level`,
        // not `filter::level`.
        (
            TRACING_BODY,
            vec![
                (
                    filter,
                    "mod inner { mod level; }\npub use self::level::LevelFilter;\n",
                ),
                (level, hop),
            ],
        ),
        // A `pub(crate)` first hop is invisible to the test crate.
        (
            TRACING_BODY,
            vec![(
                "crates/crate_c/src/filter.rs",
                "pub(crate) use crate_a::metadata::LevelFilter;\n",
            )],
        ),
    ];
    for (body, files) in cases {
        let related = reexport_related(body, &files, CRATE_C_MANIFEST)?;
        assert!(related.is_empty(), "{body} {files:?}: must not relate");
    }
    Ok(())
}

/// #9619: the file's one glob of the owner's dependency spells the same
/// type-path call.
#[test]
fn type_path_call_admits_the_sole_glob_of_the_owner_dependency() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    for body in [
        "use crate_a::*; LevelFilter::current()",
        "use crate_a::metadata::*; LevelFilter::current()",
    ] {
        let index = level_filter_index(body, Vec::new());
        assert_eq!(
            level_filter_related(&index, &owner),
            vec![RelationReason::DirectOwnerCall],
            "{body}: must relate"
        );
    }
}

/// #9619 negatives: each leaves the alias or glob unresolved.
#[test]
fn type_path_call_refuses_renames_and_ambiguous_glob_spellings() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    for body in [
        // A rename stays refused: the owner pin refuses `use .. as T`.
        "use crate_a::LevelFilter as Filter; Filter::current()",
        "use crate_a::{Level, LevelFilter as Filter}; Filter::current()",
        // A second glob could supply the type.
        "use crate_a::*; use crate_b::*; LevelFilter::current()",
        "use crate_a::*; use std::collections::*; LevelFilter::current()",
        // A local type shadows the globbed name.
        "use crate_a::*; struct LevelFilter; LevelFilter::current()",
        // Another import names the type.
        "use crate_a::*; use other::LevelFilter; LevelFilter::current()",
        // Tab- and newline-separated `use` keywords are still statements.
        "use crate_a::*;\nuse\tother::LevelFilter; LevelFilter::current()",
        "use crate_a::*;\nuse\nother::LevelFilter; LevelFilter::current()",
        "use crate_a::*;\nuse\tcrate_b::*; LevelFilter::current()",
        // The glob belongs to a dependency that is not the owner's.
        "use crate_b::*; LevelFilter::current()",
        // A function-local or nested-module import can shadow the glob.
        "use crate_a::*; fn t() { use other::LevelFilter; LevelFilter::current() }",
        "use crate_a::*; mod inner { use other::LevelFilter; } LevelFilter::current()",
        // A function-local glob could supply the type as well.
        "use crate_a::*; fn t() { use crate_b::*; LevelFilter::current() }",
        // A brace glob hides a second path.
        "use crate_a::{metadata::*}; LevelFilter::current()",
        // No glob and no import at all.
        "LevelFilter::current()",
    ] {
        let index = level_filter_index(body, Vec::new());
        assert!(
            level_filter_related(&index, &owner).is_empty(),
            "{body}: must not relate"
        );
    }
    // The owner's crate bringing in a foreign type of the same name still
    // refuses the glob spelling.
    {
        let body = "use crate_a::*; LevelFilter::current()";
        let mut index = level_filter_index(body, Vec::new());
        with_source(
            &mut index,
            "crates/crate_a/src/other.rs",
            "pub use external::LevelFilter;\n",
        );
        assert!(
            level_filter_related(&index, &owner).is_empty(),
            "{body}: foreign import in owner crate must not relate"
        );
    }
}

/// #4558 fail-closed rows: each keeps the call from reaching the owner.
#[test]
fn type_path_call_fails_closed_without_owner_identity() {
    let owner = impl_method("crates/crate_a/src/metadata.rs", "LevelFilter", "current");
    let imported = "use crate_a::LevelFilter; LevelFilter::current()";
    let rows: Vec<(&str, &str, Vec<FunctionSummary>)> = vec![
        (
            "no import of the type",
            "LevelFilter::current()",
            Vec::new(),
        ),
        (
            "renamed import",
            "use crate_a::Other as LevelFilter; LevelFilter::current()",
            Vec::new(),
        ),
        (
            "glob import beside another glob",
            "use crate_a::*; use crate_b::*; LevelFilter::current()",
            Vec::new(),
        ),
        (
            "type imported from an unrelated crate",
            "use crate_b::LevelFilter; LevelFilter::current()",
            Vec::new(),
        ),
        (
            "another impl of a type with the same name",
            imported,
            vec![impl_method(
                "crates/crate_c/src/filter.rs",
                "LevelFilter",
                "current",
            )],
        ),
        (
            "a definition whose context is unknown (trait default, lexical)",
            imported,
            vec![function("crates/crate_b/src/traits.rs", "current")],
        ),
        (
            "a call on another type",
            "use crate_a::LevelFilter; SpanStack::current()",
            Vec::new(),
        ),
    ];
    for (label, body, extra) in rows {
        let index = level_filter_index(body, extra);
        assert!(
            level_filter_related(&index, &owner).is_empty(),
            "{label}: must not relate"
        );
    }
    // An owner whose impl context is unknown never takes the type-path
    // admit, even with the import.
    let mut unknown_owner = owner.clone();
    unknown_owner.impl_context = FunctionImplContext::Unknown;
    let mut index = level_filter_index(imported, Vec::new());
    *index.function_at_mut(0) = unknown_owner.clone();
    assert!(level_filter_related(&index, &unknown_owner).is_empty());
}

// --- #6617: the inherent type-path admit on a package-narrowed index ---

/// `impl Gauge { fn reading() }` in `crate_a`, as the parser records an
/// inherent method.
fn inherent_gauge_reading() -> FunctionSummary {
    let mut owner = impl_method("crates/crate_a/src/lib.rs", "Gauge", "reading");
    owner.item.container = crate::analysis::facts::FunctionContainer::Inherent {
        self_ty: "Gauge".to_string(),
    };
    owner
}

/// The Draft-mode shape of the old-deps corpus subject: `crate_a` (the
/// changed owner package) and `crate_c` (its dependent, whose test calls
/// the owner) are indexed; `crate_b`, which `crate_c` also depends on and
/// which defines a free `reading`, is not. `extra` adds indexed
/// definitions; `unindexed` names the packages the index left partial.
fn narrowed_gauge_related(
    owner: &FunctionSummary,
    test_body: &str,
    extra: Vec<FunctionSummary>,
    unindexed: &[&str],
    workspace_complete: bool,
) -> Vec<RelationReason> {
    let mut functions = vec![owner.clone()];
    functions.extend(extra);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests: vec![test_with_call(
            "crates/crate_c/tests/direct.rs",
            "gauge_reads_forty_two",
            test_body,
            "reading",
        )],
        ..Default::default()
    });
    let adjacency = adjacency_with(
        "complete",
        &[
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_a",
                PathDependencySection::Dependencies,
                "crate_a",
            ),
            (
                "crates/crate_c/Cargo.toml",
                "crates/crate_b",
                PathDependencySection::Dependencies,
                "crate_b",
            ),
        ],
        false,
    );
    let prefixes = crate_abc_prefixes();
    let unindexed_manifests: BTreeSet<String> = unindexed
        .iter()
        .map(|manifest| (*manifest).to_string())
        .collect();
    let context = DependencyEdgeContext {
        test_host_manifests: Default::default(),
        functions_by_name: Default::default(),
        adjacency: &adjacency,
        manifest_dir_prefixes: &prefixes,
        index: &index,
        unindexed_manifests: &unindexed_manifests,
        root: std::path::Path::new("."),
        scip_bindings: None,
    };
    let probe = probe("crates/crate_a/src/lib.rs", "42");
    find_related_tests(
        &probe,
        Some(owner),
        &index,
        workspace_complete,
        None,
        Some(&context),
    )
    .into_iter()
    .map(|(_, reason)| reason)
    .collect()
}

const DIRECT_IMPORT: &str = "use crate_a::Gauge; assert_eq!(Gauge::reading(), 42)";
const SPARE: &str = "crates/crate_b/Cargo.toml";

/// #6617 positive: inherent `T::name` resolution prefers inherent items,
/// so with the owner's whole package indexed no unindexed crate can hold
/// a competing target; the dependent crate's test relates although the
/// index does not span the workspace.
#[test]
fn inherent_type_path_call_admits_on_narrowed_index_with_whole_owner_package() {
    let owner = inherent_gauge_reading();
    assert_eq!(
        narrowed_gauge_related(&owner, DIRECT_IMPORT, Vec::new(), &[SPARE], false),
        vec![RelationReason::DirectOwnerCall]
    );
    // #9619: the file's one glob of the owner's dependency spells the
    // same type.
    {
        let body = "use crate_a::*; assert_eq!(Gauge::reading(), 42)";
        assert_eq!(
            narrowed_gauge_related(&owner, body, Vec::new(), &[SPARE], false),
            vec![RelationReason::DirectOwnerCall],
            "{body}: must relate"
        );
    }
    // An indexed free `reading` in the sibling crate cannot be the
    // target of `Gauge::reading()` either.
    assert_eq!(
        narrowed_gauge_related(
            &owner,
            DIRECT_IMPORT,
            vec![free_function("crates/crate_b/src/lib.rs", "reading")],
            &[],
            false,
        ),
        vec![RelationReason::DirectOwnerCall]
    );
}

/// #6617 negatives: the narrowed-index route keeps every #4558 import
/// boundary and refuses whenever its own premise does not hold.
#[test]
fn inherent_type_path_call_on_narrowed_index_fails_closed() {
    let owner = inherent_gauge_reading();
    let rows: Vec<(&str, &str, Vec<FunctionSummary>, Vec<&str>)> = vec![
        (
            "aliased import",
            "use crate_a::Gauge as Knob; assert_eq!(Knob::reading(), 42)",
            Vec::new(),
            vec![SPARE],
        ),
        (
            "glob import beside the other dependency's glob",
            "use crate_a::*; use crate_b::*; assert_eq!(Gauge::reading(), 42)",
            Vec::new(),
            vec![SPARE],
        ),
        (
            "same type name from the other dependency",
            "use crate_b::Gauge; assert_eq!(Gauge::reading(), 42)",
            Vec::new(),
            vec![SPARE],
        ),
        (
            "owner package only partly indexed",
            DIRECT_IMPORT,
            Vec::new(),
            vec![SPARE, "crates/crate_a/Cargo.toml"],
        ),
        (
            "another indexed impl of a type with the same name",
            DIRECT_IMPORT,
            vec![impl_method(
                "crates/crate_c/src/gauge.rs",
                "Gauge",
                "reading",
            )],
            vec![SPARE],
        ),
    ];
    for (label, body, extra, unindexed) in rows {
        assert!(
            narrowed_gauge_related(&owner, body, extra, &unindexed, false).is_empty(),
            "{label}: must not relate"
        );
    }
    // A trait-impl owner can share `T::name` with a trait default or a
    // blanket impl in an unindexed crate: only the complete index admits.
    let mut trait_owner = owner.clone();
    trait_owner.item.container = crate::analysis::facts::FunctionContainer::TraitImpl {
        trait_path: "Read".to_string(),
        self_ty: "Gauge".to_string(),
        impl_generics: None,
    };
    assert!(
        narrowed_gauge_related(&trait_owner, DIRECT_IMPORT, Vec::new(), &[SPARE], false).is_empty()
    );
    assert_eq!(
        narrowed_gauge_related(&trait_owner, DIRECT_IMPORT, Vec::new(), &[], true),
        vec![RelationReason::DirectOwnerCall]
    );
    // A bare call keeps the whole-workspace precondition.
    let mut free_owner = free_function("crates/crate_a/src/lib.rs", "reading");
    free_owner.item.container = crate::analysis::facts::FunctionContainer::Free;
    assert!(
        narrowed_gauge_related(
            &free_owner,
            "use crate_a::reading; assert_eq!(reading(), 42)",
            Vec::new(),
            &[SPARE],
            false,
        )
        .is_empty()
    );
}

/// #6617: the partial-package inventory names exactly the packages with
/// an analyzable file outside the index; unattributable files name none.
#[test]
fn manifests_with_unindexed_files_names_partial_packages() {
    let prefixes = owned_prefixes(&["crates/crate_a/", "crates/crate_b/", "crates/crate_c/"]);
    let analyzable: Vec<PathBuf> = [
        "crates/crate_a/src/lib.rs",
        "crates/crate_b/src/lib.rs",
        "crates/crate_c/src/lib.rs",
        "crates/crate_c/tests/direct.rs",
        "scripts/loose.rs",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let indexed: Vec<PathBuf> = ["crates/crate_a/src/lib.rs", "crates/crate_c/src/lib.rs"]
        .iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(
        manifests_with_unindexed_files(&prefixes, &analyzable, &indexed),
        BTreeSet::from([
            "crates/crate_b/Cargo.toml".to_string(),
            "crates/crate_c/Cargo.toml".to_string(),
        ])
    );
    assert!(manifests_with_unindexed_files(&prefixes, &analyzable, &analyzable).is_empty());
}

// #13868: the masked test-file source is built once per run, however
// many (probe x test x call x hop) evaluations read lines from it.
// The fixture is exact: 1 call per test, 1 hop, no async polling, and
// the first `||` arm admits, so the sibling qualified-path mask never
// runs; P*K counts this cache's OWN invocations only.
fn masked_line_fixture(
    file_lines: usize,
    test_count: usize,
) -> (
    RustIndex,
    RelatedTestCandidateIndex,
    Probe,
    FunctionSummary,
    crate::analysis::classify::helper_transfer::HelperChain,
) {
    let file = "tests/big.rs";
    let call_line = |at: usize| 100 + at * 10;
    let mut lines: Vec<String> = (1..=file_lines)
        .map(|at| format!("// filler line {at} with text to mask"))
        .collect();
    lines[4] = "let decoy = \"entry_fn(9)\";".to_string();
    let mut tests = Vec::new();
    for at in 0..test_count {
        lines[call_line(at) - 1] = "entry_fn(1);".to_string();
        let mut summary = test_with_call(file, &format!("case_{at}"), "entry_fn(1);", "entry_fn");
        summary.calls[0].line = call_line(at);
        summary.calls[0].text = "entry_fn(1);".into();
        tests.push(summary);
    }
    let source = lines.join("\n");
    let owner = function("src/lib.rs", "target_owner");
    let entry = function("src/lib.rs", "entry_fn");
    let facts = FileFacts {
        path: PathBuf::from(file),
        source: source.into(),
        tests: tests.clone(),
        ..Default::default()
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), entry.clone()],
        tests,
        files: std::iter::once((PathBuf::from(file), facts)).collect(),
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: entry,
            call_text: "target_owner(value)".to_string(),
            arguments: vec!["value".to_string()],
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
    let probe = probe("src/lib.rs", "target_owner(value)");
    (index, candidate_index, probe, owner, chain)
}

#[test]
fn masked_call_line_masks_each_file_once_per_run_at_any_size() {
    for file_lines in [2_000usize, 4_000, 8_000] {
        let (index, candidate_index, probe, owner, chain) = masked_line_fixture(file_lines, 20);
        let mut related_names: Vec<Vec<String>> = Vec::new();
        for _ in 0..8 {
            let related = find_related_tests_with_candidate_index(
                &probe,
                Some(&owner),
                &index,
                true,
                Some(&chain),
                None,
                &candidate_index,
            );
            assert_eq!(related.len(), 20, "every fixture test relates");
            assert!(
                related
                    .iter()
                    .all(|(_, reason)| *reason == RelationReason::HelperOwnerCall),
                "the helper-entry route admits every fixture test"
            );
            related_names.push(related.iter().map(|(test, _)| test.name.clone()).collect());
        }
        // Sequential runs: exactly one mask build for the one file,
        // however large, across 8 probes x 20 tests x 1 call x 1 hop.
        // (Concurrent first misses may duplicate a build; see the
        // cache's SyncMemo note.)
        assert_eq!(candidate_index.masked_call_line_calls_for_test(), 160);
        assert_eq!(candidate_index.masked_call_line_builds_for_test(), 1);
        // The full-scan oracle agrees on every probe's relations.
        let full_scan = find_related_tests_with_candidates(
            &probe,
            Some(&owner),
            &index,
            true,
            Some(&chain),
            None,
            RelatedTestCandidates::FullScan,
        );
        let full_names: Vec<String> = full_scan
            .iter()
            .map(|(test, _)| test.name.clone())
            .collect();
        assert_eq!(related_names[0], full_names);
    }
}

#[test]
fn masked_call_line_never_runs_without_a_matching_hop_call() {
    // No helper chain: the entry check never evaluates a call line.
    let (index, candidate_index, probe, owner, _chain) = masked_line_fixture(2_000, 4);
    let related = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        None,
        None,
        &candidate_index,
    );
    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason != RelationReason::HelperOwnerCall)
    );
    assert_eq!(candidate_index.masked_call_line_calls_for_test(), 0);
    assert_eq!(candidate_index.masked_call_line_builds_for_test(), 0);
}

#[test]
fn masked_call_line_skips_calls_that_never_name_the_hop_caller() {
    let file = "tests/big.rs";
    let mut lines: Vec<String> = (1..=2_000)
        .map(|at| format!("// filler line {at}"))
        .collect();
    lines[99] = "other_fn(1);".to_string();
    let source = lines.join("\n");
    let owner = function("src/lib.rs", "target_owner");
    let entry = function("src/lib.rs", "entry_fn");
    let mut summary = test_with_call(file, "target_owner_case", "other_fn(1);", "other_fn");
    summary.calls[0].line = 100;
    let tests = vec![summary];
    let facts = FileFacts {
        path: PathBuf::from(file),
        source: source.into(),
        tests: tests.clone(),
        ..Default::default()
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), entry.clone()],
        tests,
        files: std::iter::once((PathBuf::from(file), facts)).collect(),
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: entry,
            call_text: "target_owner(value)".to_string(),
            arguments: vec!["value".to_string()],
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
    let probe = probe("src/lib.rs", "target_owner(value)");
    let _related = find_related_tests_with_candidate_index(
        &probe,
        Some(&owner),
        &index,
        true,
        Some(&chain),
        None,
        &candidate_index,
    );
    assert_eq!(candidate_index.masked_call_line_calls_for_test(), 0);
    assert_eq!(candidate_index.masked_call_line_builds_for_test(), 0);
}

#[test]
fn masked_call_line_falls_back_to_call_text_without_indexed_file() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test_with_call(
            "tests/absent.rs",
            "absent_case",
            "entry_fn(1);",
            "entry_fn",
        )],
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let test = index.test_at(0);
    assert_eq!(
        candidate_index.masked_call_line(&index, test, 1, "entry_fn(1);"),
        "entry_fn(1);",
        "a synthetic index without file facts keeps the call text"
    );
    assert_eq!(candidate_index.masked_call_line_builds_for_test(), 0);
    // Byte-identical to the direct (full-scan) route.
    assert_eq!(
        candidate_index.masked_call_line(&index, test, 1, "entry_fn(1);"),
        masked_call_line(&index, test, 1, "entry_fn(1);")
    );
}

#[test]
fn masked_call_line_builds_once_per_distinct_file() {
    let owner = function("src/lib.rs", "target_owner");
    let entry = function("src/lib.rs", "entry_fn");
    let mut tests = Vec::new();
    let mut files = BTreeMap::new();
    for at in 0..5 {
        let file = format!("tests/part_{at}.rs");
        let source = "// head\nentry_fn(1);\n// tail\n".to_string();
        let mut summary = test_with_call(&file, &format!("case_{at}"), "entry_fn(1);", "entry_fn");
        summary.calls[0].line = 2;
        summary.calls[0].text = "entry_fn(1);".into();
        tests.push(summary.clone());
        files.insert(
            PathBuf::from(&file),
            FileFacts {
                path: PathBuf::from(&file),
                source: source.into(),
                tests: vec![summary],
                ..Default::default()
            },
        );
    }
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone(), entry.clone()],
        tests,
        files,
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let chain = crate::analysis::classify::helper_transfer::HelperChain {
        hops: vec![crate::analysis::classify::helper_transfer::HelperHop {
            caller: entry,
            call_text: "target_owner(value)".to_string(),
            arguments: vec!["value".to_string()],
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
    let probe = probe("src/lib.rs", "target_owner(value)");
    for _ in 0..2 {
        let related = find_related_tests_with_candidate_index(
            &probe,
            Some(&owner),
            &index,
            true,
            Some(&chain),
            None,
            &candidate_index,
        );
        assert_eq!(related.len(), 5);
    }
    assert_eq!(candidate_index.masked_call_line_calls_for_test(), 10);
    assert_eq!(candidate_index.masked_call_line_builds_for_test(), 5);
}

#[test]
fn masked_call_line_returns_only_the_masked_requested_line() {
    let file = "tests/lines.rs";
    let source = "let a = \"entry_fn(9)\";\nentry_fn(1); // entry_fn(2)\nlet b = 3;\n";
    let summary = test_with_call(file, "line_case", "entry_fn(1);", "entry_fn");
    let facts = FileFacts {
        path: PathBuf::from(file),
        source: source.into(),
        tests: vec![summary.clone()],
        ..Default::default()
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![summary],
        files: std::iter::once((PathBuf::from(file), facts)).collect(),
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let test = index.test_at(0);
    let line = candidate_index.masked_call_line(&index, test, 2, "unused");
    assert_eq!(line, masked_call_line(&index, test, 2, "unused"));
    assert!(is_spaced_direct_call_site(&line, "entry_fn"));
    let string_line = candidate_index.masked_call_line(&index, test, 1, "unused");
    assert!(
        !is_spaced_direct_call_site(&string_line, "entry_fn"),
        "string contents stay masked: {string_line:?}"
    );
    assert_eq!(
        candidate_index.masked_call_line(&index, test, 99, "unused"),
        "",
        "a line past the end yields an empty line"
    );
    assert_eq!(candidate_index.masked_call_line_builds_for_test(), 1);
}

/// #14270: the diff-mode relation must apply the same test-local rival
/// refusal as the repo-exposure grip path (#13999). A test that reaches
/// `discounted_total` only through a module its own file declares
/// (`mod local { pub fn discounted_total(..) }` reached by a bare or a
/// glob `use`) names the rival, never the production owner in
/// `src/lib.rs`, so it earns no `direct_owner_call` and establishes no
/// reach. The plain owner-import control on the same production source
/// keeps `direct_owner_call`. Sources mirror
/// `fixtures/evidence-promotion-honesty-corpus/repo-exposure-subjects/test-local-rival-{bare,glob}-use`.
#[test]
fn test_local_rival_use_does_not_credit_the_production_owner() -> Result<(), String> {
    const PROD: &str = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n";
    let relation = |test_source: &str| -> Result<Vec<(String, RelationReason)>, String> {
        let mut index = RustIndex::default();
        for (path, source) in [("src/lib.rs", PROD), ("tests/boundary.rs", test_source)] {
            let facts =
                crate::analysis::syntax::ra::summarize_file_with_parser(Path::new(path), source)
                    .map_err(|error| error.to_string())?;
            index.insert_file(PathBuf::from(path), facts, true);
        }
        // The tests name the owner's crate `discount_lib`, as its manifest would.
        index.package_names.insert("discount_lib".to_string());
        assert!(
            index
                .functions()
                .iter()
                .any(|function| function.name == "discounted_total"),
            "setup: the production owner is indexed"
        );
        let owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs"))
            .cloned()
            .ok_or("setup: production owner indexed")?;
        let probe = probe("src/lib.rs", "amount >= threshold");
        Ok(
            find_related_tests(&probe, Some(&owner), &index, true, None, None)
                .into_iter()
                .map(|(test, reason)| (test.name.clone(), reason))
                .collect(),
        )
    };
    for (test_source, rival_test) in [
        (
            "mod local {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n}\nuse local::discounted_total;\n\n#[test]\nfn bare_rival() {\n    assert_eq!(discounted_total(100, 100), 777);\n}\n",
            "bare_rival",
        ),
        (
            "mod local {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n}\nuse local::*;\n\n#[test]\nfn glob_rival() {\n    assert_eq!(discounted_total(100, 100), 777);\n}\n",
            "glob_rival",
        ),
    ] {
        let related = relation(test_source)?;
        assert!(
            related.iter().any(|(name, _)| name == rival_test),
            "{rival_test}: the rival test must be present in the related set before its reason is judged, got {related:?}"
        );
        assert!(
            related.iter().all(|(name, reason)| name != rival_test
                || *reason == RelationReason::WeakTokenSubstring),
            "{rival_test}: a test-local rival call must demote to weak_token_substring, got {related:?}"
        );
        assert!(
            !related
                .iter()
                .any(|(_, reason)| reason.establishes_reach(true)),
            "{rival_test}: no related test may establish reach to the production owner, got {related:?}"
        );
    }
    // Plain owner-import control: no rival module, the imported name is
    // the production owner, so the direct credit stays.
    let control = relation(
        "use discount_lib::discounted_total;\n\n#[test]\nfn owner_import_control() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    )?;
    assert!(
        control.iter().any(|(name, reason)| {
            name == "owner_import_control" && *reason == RelationReason::DirectOwnerCall
        }),
        "owner-import control must keep direct_owner_call, got {control:?}"
    );
    // #14744 review: a body-level production glob shadows the module-level
    // rival import, so the production call keeps its direct credit.
    let body_glob = relation(
        "mod local {\n    pub fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n}\nuse local::discounted_total;\n\n#[test]\nfn body_glob_owner() {\n    use discount_lib::pricing::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    )?;
    assert!(
        body_glob.iter().any(|(name, reason)| {
            name == "body_glob_owner" && *reason == RelationReason::DirectOwnerCall
        }),
        "a body glob of the production module shadows the rival import, got {body_glob:?}"
    );
    // #22064: a file-root decoy `fn` is shadowed by a body glob the same way.
    let file_root = relation(
        "fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 777 }\n\n#[test]\nfn eq_boundary() {\n    use discount_lib::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    )?;
    assert!(
        file_root.iter().any(|(name, reason)| {
            name == "eq_boundary" && *reason == RelationReason::DirectOwnerCall
        }),
        "a body glob must credit the owner over a file-root rival, got {file_root:?}"
    );
    Ok(())
}

fn function(file: &str, name: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("{file}::{name}")),
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 3,
        body: String::new().into(),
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
    }
}

fn test(file: &str, name: &str, body: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        body: body.into(),
        calls: vec![CallFact {
            line: 1,
            name: "score".to_string(),
            text: body.to_string().into(),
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

/// Like `test` but with a configurable call name — needed for cross-crate
/// tests where the owner name is not hardcoded to `"score"`.
/// #3714: an ErrorPath probe on a wrapper seam, for SeamCalleeCall tests.
/// #3714 round-2 (devin hIL0i): the captured call sits AFTER the shadow
/// binding in the body (binding on body line 1, call on body line 2), so
/// the positional defeat applies.
fn shadowing_test_with_call_after_binding() -> TestSummary {
    let mut summary = test_with_call(
        "tests/utils.rs",
        "misc_edge_case",
        "fn build() -> usize { 0 }
let try_parse_summary = build();
let r = try_parse_summary;",
        "try_parse_summary",
    );
    summary.calls[0].line = 3;
    summary
}

/// #3714 round-2 (devin hIL0i): the captured call sits AFTER the
/// `let mut` shadow binding (binding body line 0, call body line 1).
fn let_mut_shadowing_test_with_call_after_binding() -> TestSummary {
    let mut summary = test_with_call(
        "tests/utils.rs",
        "misc_edge_case",
        "let mut try_parse_summary = || Ok(3);
let r = try_parse_summary();",
        "try_parse_summary",
    );
    summary.calls[0].line = 2;
    summary
}

/// The callee name only, for assertions that predate the qualifier.
fn seam_callee_name(probe: &Probe) -> Option<String> {
    wrapper_seam_callee(probe).map(|(name, _)| name)
}

fn wrapper_error_probe(file: &str, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:wrapper".to_string()),
        location: SourceLocation::new(file, 5, 1),
        owner: Some(SymbolId(format!("{file}::owner"))),
        family: ProbeFamily::ErrorPath,
        delta: DeltaKind::Value,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

#[test]
fn given_generic_named_test_calling_seam_callee_when_wrapper_probe_then_related_seam_callee_call() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "try_parse_summary"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let result = try_parse_summary(\"@bad;\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

#[test]
fn given_owner_named_same_file_test_calling_seam_callee_when_wrapper_probe_then_name_relation_stays()
 {
    // RIPR-SPEC-0108 honesty cases `rust_wrapper_callee_only_pin_non_promotion`
    // and `rust_wrapper_foreign_pin_non_promotion`: a test named after the
    // owner in the owner's file that only calls the seam's converted callee
    // keeps its proximity relation. Labelling it `seam_callee_call` moves it
    // onto the callee-only reach path (`weak`) and reports the uncalled
    // wrapper as `weakly_exposed` instead of `no_static_path` (#5335).
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "try_parse_summary"),
        ],
        tests: vec![test_with_call(
            "src/lib.rs",
            "parse_summary_rejects_bad_input",
            "let result = try_parse_summary(\"@bad;\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "{related:?}");
    assert_eq!(related[0].1, RelationReason::OwnerNamedTest, "{related:?}");
    assert!(!related[0].1.establishes_reach(true), "{related:?}");
}

#[test]
fn given_a_namesake_qualified_call_when_wrapper_probe_then_no_seam_callee_call() {
    // The wrapper converts `strict::decode`; the test calls
    // `lenient::decode`, a different function with the same terminal
    // name. The captured call must not relate as the seam's callee
    // (#5335).
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "strict::decode"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let result = lenient::decode(raw);",
            "decode",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "strict::decode(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason != RelationReason::SeamCalleeCall),
        "{related:?}"
    );
}

#[test]
fn given_a_matching_qualified_call_when_wrapper_probe_then_seam_callee_call() {
    // The same qualifier as the wrapper's callee is the matching path and
    // keeps the callee-call relation.
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "strict::decode"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let result = strict::decode(raw);",
            "decode",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "strict::decode(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "{related:?}");
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall, "{related:?}");
}

#[test]
fn given_a_multi_segment_qualified_call_when_wrapper_probe_then_seam_callee_call() {
    // The wrapper's qualifier is a multi-segment path; the call's
    // qualifier is the same path. The comparison must reduce both to the
    // same terminal segment, not treat `crate::strict` and `strict` as
    // different (#5335).
    for (wrapper, call) in [
        (
            "crate::strict::decode(raw).map_err(Into::into)",
            "crate::strict::decode(raw)",
        ),
        (
            "super::strict::decode(raw).map_err(Into::into)",
            "super::strict::decode(raw)",
        ),
    ] {
        let owner = function("src/lib.rs", "parse_summary");
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/lib.rs", "parse_summary"),
                function("src/lib.rs", "strict::decode"),
            ],
            tests: vec![test_with_call(
                "tests/utils.rs",
                "misc_edge_case",
                &format!("let result = {call};"),
                "decode",
            )],
            ..Default::default()
        });
        let probe = wrapper_error_probe("src/lib.rs", wrapper);

        let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

        assert_eq!(related.len(), 1, "{wrapper}: {related:?}");
        assert_eq!(
            related[0].1,
            RelationReason::SeamCalleeCall,
            "{wrapper}: {related:?}"
        );
    }
}

#[test]
fn given_a_multi_segment_wrapper_and_a_different_qualifier_when_wrapper_probe_then_no_seam_callee_call()
 {
    // A different qualifier still conflicts even when the wrapper's path
    // has multiple segments.
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "strict::decode"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let result = other::decode(raw);",
            "decode",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe(
        "src/lib.rs",
        "crate::strict::decode(raw).map_err(Into::into)",
    );

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason != RelationReason::SeamCalleeCall),
        "{related:?}"
    );
}

#[test]
fn given_a_relative_path_wrapper_and_a_concrete_call_when_wrapper_probe_then_seam_callee_call() {
    // A relative path keyword does not name a specific module, so it
    // cannot distinguish the wrapper from a concrete-qualified call
    // (#5335).
    for (wrapper, call) in [
        ("Self::decode(raw).map_err(Into::into)", "Foo::decode(raw)"),
        (
            "crate::decode(raw).map_err(Into::into)",
            "mymod::decode(raw)",
        ),
        (
            "self::decode(raw).map_err(Into::into)",
            "mymod::decode(raw)",
        ),
        // A child-module test spells the same module `super`; the
        // wrapper's concrete `strict` must not conflict with it.
        (
            "crate::strict::decode(raw).map_err(Into::into)",
            "super::decode(raw)",
        ),
        // A leading `::` path must still yield a callee name.
        (
            "::krate::decode(raw).map_err(Into::into)",
            "::krate::decode(raw)",
        ),
    ] {
        let owner = function("src/lib.rs", "parse_summary");
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![
                function("src/lib.rs", "parse_summary"),
                function("src/lib.rs", "decode"),
            ],
            tests: vec![test_with_call(
                "tests/utils.rs",
                "misc_edge_case",
                &format!("let result = {call};"),
                "decode",
            )],
            ..Default::default()
        });
        let probe = wrapper_error_probe("src/lib.rs", wrapper);

        let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

        assert_eq!(related.len(), 1, "{wrapper}: {related:?}");
        assert_eq!(
            related[0].1,
            RelationReason::SeamCalleeCall,
            "{wrapper}: {related:?}"
        );
    }
}

#[test]
fn given_a_concrete_wrapper_and_a_different_concrete_call_when_wrapper_probe_then_no_seam_callee_call()
 {
    // A concrete qualifier that really differs still conflicts.
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "strict::decode"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let result = other::decode(raw);",
            "decode",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "strict::decode(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related
            .iter()
            .all(|(_, reason)| *reason != RelationReason::SeamCalleeCall),
        "{related:?}"
    );
}

#[test]
fn given_owner_named_same_file_test_calling_nothing_relevant_when_wrapper_probe_then_name_relation_stays()
 {
    // Should-stay-negative control for #5335: the same owner-shaped name
    // and shared file without a seam-callee call keep their proximity
    // relation and gain no callee-call relation.
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "try_parse_summary"),
        ],
        tests: vec![test_with_call(
            "src/lib.rs",
            "parse_summary_rejects_bad_input",
            "other_helper();",
            "other_helper",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "{related:?}");
    assert_eq!(related[0].1, RelationReason::OwnerNamedTest, "{related:?}");
    assert!(!related[0].1.establishes_reach(true), "{related:?}");
}

#[test]
fn given_generic_named_test_calling_nothing_when_wrapper_probe_then_not_related() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "other_helper();",
            "other_helper",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a test that calls nothing relevant must not relate"
    );
}

#[test]
fn given_test_calling_both_owner_and_callee_when_wrapper_probe_then_direct_owner_call_wins() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "try_parse_summary"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let a = parse_summary(\"x\"); let b = try_parse_summary(\"y\");",
            "parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

#[test]
fn given_test_defining_shadow_fn_when_wrapper_probe_then_no_seam_callee_call() {
    // Round-1 review (devin hC): a same-named fn defined in the test
    // body impersonates the seam callee; the admit is defeated.
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "fn try_parse_summary(raw: &str) -> usize { raw.len() }
let r = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a same-named local fn must not establish SeamCalleeCall"
    );
}

#[test]
fn given_test_shadowing_callee_with_let_when_wrapper_probe_then_no_seam_callee_call() {
    // Round-1 review (devin hC): a local binding named like the callee
    // also defeats the name-level admit (#2972 defeat discipline).
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![shadowing_test_with_call_after_binding()],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a local binding shadowing the callee must not establish SeamCalleeCall"
    );
}

// Round-2 review (devin hDROE): `let mut <callee>` binds a mutable
// local; the pattern-region scan covers the binding modifier.
#[test]
fn given_test_shadowing_callee_with_let_mut_when_wrapper_probe_then_no_seam_callee_call() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![let_mut_shadowing_test_with_call_after_binding()],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a mutable local binding shadowing the callee must not establish SeamCalleeCall"
    );
}

// --- #3727 Slice A: parser-backed shadow authority (flag law) ---
//
// The relation consumes the test's parser-produced fact fields on
// parser-backed files and the byte-level lexical scanners under
// fallback. Each test below summarizes a REAL test file through the
// parser producer and then varies only the fallback condition on the
// file's `FileFacts` (or drops the entry entirely), so the two
// authorities face byte-identical inputs.

/// Wrapper-seam scenario over one real test-file source: the index is
/// built from the parser producer, then `adapt` varies the fallback
/// condition on the file's `FileFacts`.
fn shadow_flag_law_index(
    source: &str,
    adapt: impl FnOnce(&mut FileFacts),
) -> Result<(RustIndex, Probe), String> {
    let mut file_facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        std::path::Path::new("tests/utils.rs"),
        source,
    )
    .map_err(|error| error.to_string())?;
    adapt(&mut file_facts);
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner],
        tests: file_facts.tests.clone(),
        files: std::iter::once((PathBuf::from("tests/utils.rs"), file_facts)).collect(),
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");
    Ok((index, probe))
}

// #3739 review (coderabbit h6ce-): the shadowing binding's use must be
// a CAPTURED CALL (`try_parse_summary()`), not a bare read —
// `extract_call_facts` records only call expressions, so a bare read
// never reaches the exact-name call gate and the negative tests below
// would pass vacuously, before either shadow authority runs. The
// binding stays initialized and names the callee, so the gate is
// reached and BOTH authorities must then defeat it.
const SHADOWING_TEST_SOURCE: &str = "fn build() -> usize { 0 }\n\n#[test]\nfn misc_edge_case() {\n    let try_parse_summary = || build();\n    let r = try_parse_summary();\n}\n";

#[test]
fn given_parser_backed_file_when_facts_shadow_callee_then_no_seam_callee_call() -> Result<(), String>
{
    let (index, probe) = shadow_flag_law_index(SHADOWING_TEST_SOURCE, |_facts| {})?;
    let owner = index.functions()[0].clone();

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "parser-backed facts must defeat the shadowed seam-callee admit: {related:?}"
    );
    Ok(())
}

/// Removal control (#3727 acceptance): with the parser-path facts
/// DELETED — the file absent from the index — the consumer falls back
/// to the lexical scanners and the #3728 pin still holds (defeat, no
/// over-credit).
#[test]
fn given_parser_facts_deleted_when_wrapper_probe_then_lexical_fallback_still_defeats()
-> Result<(), String> {
    let (mut index, probe) = shadow_flag_law_index(SHADOWING_TEST_SOURCE, |_facts| {})?;
    assert!(
        index.remove_file(&PathBuf::from("tests/utils.rs")),
        "the removal control deletes the parser-backed file facts"
    );
    let owner = index.functions()[0].clone();

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "with facts deleted the lexical fallback must still defeat the shadowed admit"
    );
    Ok(())
}

/// Removal control variant: the file falls back explicitly
/// (`used_lexical_fallback = true`, fact fields empty, exactly what the
/// lexical producer emits) — the lexical scanners decide and the pin
/// still holds.
#[test]
fn given_lexical_fallback_file_when_wrapper_probe_then_lexical_scanners_still_defeats()
-> Result<(), String> {
    let (index, probe) = shadow_flag_law_index(SHADOWING_TEST_SOURCE, |facts| {
        facts.used_lexical_fallback = true;
        for test in &mut facts.tests {
            test.nested_fn_names = Vec::new().into();
            test.let_bindings = Vec::new().into();
        }
    })?;
    let owner = index.functions()[0].clone();

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a fallback file must route through the lexical scanners, which still defeat"
    );
    Ok(())
}

/// Empty fact sets on a parser-backed file are REAL "no shadow"
/// results: a clean wrapper-callee call stays related through the
/// fact authority (the flag — not set emptiness — is the
/// discriminator).
#[test]
fn given_parser_backed_file_with_no_shadow_facts_then_seam_callee_call_stays_related()
-> Result<(), String> {
    let clean_source = "#[test]\nfn misc_edge_case() {\n    let result = try_parse_summary(\"@bad;\");\n    assert!(result.is_err());\n}\n";
    let (index, probe) = shadow_flag_law_index(clean_source, |_facts| {})?;
    let owner = index.functions()[0].clone();

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1, "a clean callee call must stay related");
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
    Ok(())
}

// #3714 round-2 review (coderabbit hGkkh, critical): a `let ` occurrence
// inside a string literal or an initializer-less binding must not hang
// the scan. Pre-fix, the cursor never advanced past the occurrence and
// the loop spun forever; the suite would time out on this input.
#[test]
fn shadow_scan_terminates_on_string_and_initializer_less_let_occurrences() {
    // `let ` inside a string literal near the end of the body.
    let string_occurrence = "assert_eq!(message, \"let x\");";
    assert!(
        test_body_let_shadow_line(string_occurrence, "try_parse_summary").is_none(),
        "a `let ` inside a string literal is not a shadow"
    );
    // An initializer-less binding (`let flag;`) has no depth-zero `=`.
    let initializer_less = "let flag;
if flag { }";
    assert!(
        test_body_let_shadow_line(initializer_less, "try_parse_summary").is_none(),
        "an initializer-less binding is not a shadow"
    );
}

// #3714 round-2 review (devin hIL0i), positive pin: a `let` binding
// shadows only uses at or after its own line, so a captured call that
// PRECEDES the shadow binding is a real seam-callee call and the
// `SeamCalleeCall` relation survives. The whole-body defeat this
// refinement replaces dropped exactly this relation.
#[test]
fn given_captured_call_before_shadow_binding_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    // Same body as `shadowing_test_with_call_after_binding`, but the
    // captured call sits on file line 1 — before the binding on file
    // line 2 (test `start_line` is 1, binding body line 1).
    let mut summary = test_with_call(
        "tests/utils.rs",
        "misc_edge_case",
        "fn build() -> usize { 0 }
let try_parse_summary = build();
let r = try_parse_summary;",
        "try_parse_summary",
    );
    summary.calls[0].line = 1;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![summary],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3728 round-3 review (coderabbit, devin): shadow-shaped text in a
// comment must not defeat a real call — the scans run on a masked body.
#[test]
fn given_shadow_fn_shape_in_comment_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "// fn try_parse_summary(raw: &str) -> usize { 0 }
let r = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3728 round-3 review (devin): a `let <callee> = ..` shape mentioned
// inside a string literal opens before the scanner's region and used to
// defeat a real call; masking erases string contents first.
#[test]
fn given_shadow_let_shape_in_string_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let note = \"let try_parse_summary = earlier\";
let r = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3728 round-4 review (devin): a quote character literal before the
// shadow definition must not blind the mask — the shared
// mask_comments_and_strings masks char literals wholesale, so the
// `fn <callee>` item still defeats the captured call. A stripper that
// treats the literal's quote byte as a string opener would erase the
// definition and fabricate the relation.
#[test]
fn given_quote_char_literal_before_shadow_fn_when_wrapper_probe_then_no_relation() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let quote = '\"';
fn try_parse_summary(raw: &str) -> usize { raw.len() }
let r = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a real fn shadow behind a char literal must still defeat the admit"
    );
}

// #3728 round-5 review (devin): an initializer-less declaration must
// not borrow a later binding's `=` — the pattern scan stops at the
// declaration's own depth-zero `;`, so a captured call between the two
// declarations keeps its relation. Pre-fix, `let flag;` reported the
// LATER `let <callee> = ..` shadow line as its own and defeated the
// call in between.
#[test]
fn given_initializer_less_declaration_between_calls_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    let mut summary = test_with_call(
        "tests/utils.rs",
        "misc_edge_case",
        "try_parse_summary(\"setup\");
let flag;
try_parse_summary(\"real\");
let try_parse_summary = build();",
        "try_parse_summary",
    );
    // The captured call sits between the initializer-less declaration
    // (body line 1) and the real same-named binding (body line 3).
    summary.calls[0].line = 3;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![summary],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3728 round-5 review (devin): ordinary strings may span lines; the
// shared masker keeps `Str` state across the newline, so shadow-shaped
// string text on a continuation line cannot impersonate a local fn.
#[test]
fn given_shadow_shape_in_multiline_string_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let note = \"first
fn try_parse_summary()\";
let r = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3714 round-2 review (coderabbit hGkkm): a binding whose name merely
// BEGINS with the callee is a different binding — the unbounded prefix
// check would falsely defeat the admit and drop the test's relation.
// (#6303) A receiver resolves to a type only through its own syntax: a
// constructor-named associated call, a struct literal, or a
// parenthesised binding. A type named nearby, or a non-constructor
// associated call, does not resolve it.
#[test]
fn method_call_receiver_resolves_only_from_its_own_expression() {
    let cases = [
        ("let c = Site::make_cache(); c.build();", false),
        ("let c = Cache::new(Site::default()); (c).build();", false),
        ("let c = Cache::new(Site::default()); (&c).build();", false),
        ("let s = Site::new(); (s).build();", true),
        ("let s = Site::new(); (&mut s).build();", true),
        ("Site::new().build();", true),
        ("Site::with_langs(1).build();", false),
        ("Site { langs: 1 }.build();", true),
        ("(Site::default()).build();", true),
        ("Cache::new(Site::default()).build();", false),
        ("Site::builder().langs(1).build();", false),
        ("make(Site::new()).build();", false),
        ("Site::new().unused(); helper().build();", false),
        ("Site::<u8>::new().build();", true),
        ("make::<u8>(Site::new()).build();", false),
        ("a.foo::<u8>(Site::new()).build();", false),
        ("wrap!(Site::new()).build();", false),
        ("(f)(Site::new()).build();", false),
        ("v[0](Site::new()).build();", false),
        ("(Site::new().cache()).build();", false),
        ("(Site::new(), 1).build();", false),
        ("((Site::new())).build();", true),
        ("x = (Site::new()); (Site::default()).build();", true),
        ("if cond { Site::new() } else { other() }.build();", false),
        ("match v { _ => Site::new() }.build();", false),
        ("(Site::FACTORY()).build();", false),
        ("return (Site::new()).build();", true),
        ("let s = Site::new(); return (s).build();", true),
        ("match v { _ => (Site::new()).build() };", true),
        ("within(Site::new()).build();", false),
        ("let w = W { field:Site::new().build() };", true),
        ("let w = W { field:Site { langs: 1 }.build() };", true),
        ("let w = W { field:Cache::new().build() };", false),
        ("r#return (Site::new()).build();", false),
        ("x.r#match (Site::new()).build();", false),
        ("r#in (Site::new()).build();", false),
        ("éreturn (Site::new()).build();", false),
        ("ñin (Site::new()).build();", false),
        ("$return (Site::new()).build();", false),
        ("$break 'a (Site::new()).build();", false),
        ("$ return (Site::new()).build();", false),
        (
            "let s = Cache::new(); (s).build(); let s = Site::new();",
            false,
        ),
        (
            "let s = Cache::new(); s.build(); let s = Site::new();",
            false,
        ),
        (
            "let s = Cache::new(); let s = Site::new(); s.build();",
            true,
        ),
        ("m::Site(1).build();", false),
        ("crate::m::Site(1).build();", false),
        ("m::Cache(1).build();", false),
        (
            "let s = Cache::new(); let s = Site { x: s.build() };",
            false,
        ),
        ("let s = Cache::new(); let s = Site::new(s.build());", false),
        ("let c = Site::new().cache(); c.build();", false),
        ("let c = Site::new()?; c.build();", false),
        ("let s = m::Site(1); s.build();", false),
        ("let s = Site { langs: 1 }; s.build();", true),
        ("$ /* c */ return (Site::new()).build();", false),
        ("loop { break $ break (Site::new()).build(); }", false),
        ("'outer: loop { break 'outer (Site::new()).build(); }", true),
        ("loop { r#break 'a (Site::new()).build(); }", false),
        ("loop { other 'a (Site::new()).build(); }", false),
    ];
    for (body, expected) in cases {
        let summary = test("tests/site.rs", "t", body);
        assert_eq!(
            method_call_resolves_to_impl_type(&summary, "build", "Site"),
            expected,
            "{body}"
        );
    }
}

/// #7415: keep the conservative corpus boundary separate from runtime
/// truth. Arbitrary factories and imported bare variants do not gain
/// receiver proof merely because the method name is unique. A typed
/// parameter names its declared type only with an index that can read the
/// file's imports (see the index-backed parameter test), so this
/// index-less probe still refuses it.
#[test]
fn use_item_rebinds_free_function_head_ignores_parent_globs() {
    assert!(
        crate::analysis::syntax::parse_clean_source_file("use ext::fixture;\n")
            .and_then(|parse| {
                parse
                    .tree()
                    .syntax()
                    .descendants()
                    .find_map(ast::Use::cast)
                    .map(|item| use_item_rebinds_free_function_head(&item, "fixture", None))
            })
            .is_some_and(|rebinds| rebinds)
    );
    assert!(
        crate::analysis::syntax::parse_clean_source_file("use super::*;\n")
            .and_then(|parse| {
                parse
                    .tree()
                    .syntax()
                    .descendants()
                    .find_map(ast::Use::cast)
                    .map(|item| use_item_rebinds_free_function_head(&item, "read_as_object", None))
            })
            .is_some_and(|rebinds| !rebinds)
    );
}

#[test]
fn free_function_declared_is_file_scoped_issue_8917() -> Result<(), String> {
    let root = temp_dir("8917-free-fn-file-scope")?;
    write_manifest(&root)?;
    let other = write(&root, "tests/other.rs", "fn Site() {}\n")?;
    let site = write(&root, "tests/site.rs", "struct Site;\n")?;
    let files = vec![other.clone(), site.clone()];
    let index = crate::analysis::facts::build_index(&root, &files)?;
    assert!(!free_function_declared(&index, &site, "Site"));
    assert!(free_function_declared(&index, &other, "Site"));
    Ok(())
}

#[test]
fn free_function_declared_sees_functions_pushed_after_the_bucket_was_built() -> Result<(), String> {
    let root = temp_dir("free-fn-bucket-invalidation")?;
    write_manifest(&root)?;
    let other = write(&root, "tests/other.rs", "fn Site() {}\n")?;
    let files = vec![other.clone()];
    let mut index = crate::analysis::facts::build_index(&root, &files)?;
    assert!(!free_function_declared(&index, &other, "Later"));
    let mut later = index
        .functions()
        .iter()
        .find(|function| function.name == "Site")
        .cloned()
        .ok_or("fixture declares Site")?;
    later.name = "Later".to_string();
    index.push_function(later);
    assert!(free_function_declared(&index, &other, "Later"));
    Ok(())
}

#[test]
fn enclosing_fn_type_alias_does_not_block_free_fixture_head_issue_8917() -> Result<(), String> {
    let root = temp_dir("8917-type-alias-fixture")?;
    write_manifest(&root)?;
    let files = vec![
        write(
            &root,
            "src/lib.rs",
            "pub struct Site;\n\
                 impl Site {\n\
                     pub fn build(&self) -> i32 { 0 }\n\
                 }\n\
                 pub fn fixture() -> Site { Site }\n",
        )?,
        write(
            &root,
            "tests/t.rs",
            "#[test]\n\
                 fn t() {\n\
                     type Site = i32;\n\
                     let _ = fixture().build();\n\
                 }\n",
        )?,
    ];
    let index = crate::analysis::facts::build_index(&root, &files)?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "build" && function.file == Path::new("src/lib.rs"))
        .ok_or_else(|| "missing build owner".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "t")
        .ok_or_else(|| "missing test".to_string())?;
    assert!(
        inherent_receiver_call_resolves(test, "build", "Site", Some(&index), Some(owner)),
        "local type alias must not deny a free-function receiver head"
    );
    Ok(())
}

#[test]
fn test_module_rebinds_free_function_matches_start_line_issue_8917() -> Result<(), String> {
    let root = temp_dir("8917-dup-test-start-line")?;
    write_manifest(&root)?;
    let path = write(
        &root,
        "tests/dup.rs",
        "mod with_use {\n\
             use ext::fixture;\n\
             fn dup() { let _ = fixture(); }\n\
             }\n\
             fn dup() { let _ = fixture(); }\n",
    )?;
    let files = vec![path.clone()];
    let index = crate::analysis::facts::build_index(&root, &files)?;
    let second = TestSummary {
        name: "dup".to_string(),
        file: path.clone(),
        start_line: 5,
        end_line: 5,
        body: "let _ = fixture();".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let mut first = second.clone();
    first.start_line = 3;
    first.body = "let _ = fixture();".into();
    assert!(
        test_module_rebinds_free_function(&index, &first, "fixture"),
        "dup inside with_use should see the module use rebind"
    );
    assert!(
        !test_module_rebinds_free_function(&index, &second, "fixture"),
        "root dup must not inherit with_use's import"
    );
    // #8629: the answers are kept, so asking for every receiver of a test
    // does not walk its file again.
    let imports_tuple = parent_tuple_import::test_module_imports_parent_tuple_struct;
    let rebinds = parent_tuple_import::rebinds_free_function;
    assert!(rebinds(&index, &first, "fixture"));
    assert!(!rebinds(&index, &second, "fixture"));
    assert!(!imports_tuple(&index, &first, "fixture"));
    let reads = || {
        index
            .call_identity_memos
            .repeated_scan_reads
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    assert_eq!(reads(), 3);
    for _ in 0..3 {
        assert!(rebinds(&index, &first, "fixture"));
        assert!(!rebinds(&index, &second, "fixture"));
        assert!(!imports_tuple(&index, &first, "fixture"));
    }
    assert_eq!(reads(), 3);
    Ok(())
}

#[test]
fn imported_unit_variant_receiver_uses_the_tests_own_module() -> Result<(), String> {
    let root = temp_dir("imported-unit-variant-own-module")?;
    write_manifest(&root)?;
    let path = write(
        &root,
        "src/lib.rs",
        r#"
enum Rule { Upper }
impl Rule { fn apply(&self) -> i32 { 8 } }

enum Decoy { Upper }
impl Decoy { fn apply(&self) -> i32 { 3 } }

#[cfg(test)]
mod confirms {
use super::Rule::*;
#[test]
fn own_import() { assert_eq!(Upper.apply(), 8); }
}

#[cfg(test)]
mod wrong_receiver {
use super::Decoy::*;
#[test]
fn sibling_import() { assert_eq!(Upper.apply(), 3); }
}

#[cfg(test)]
mod sibling_binding {
use super::Decoy;
#[allow(non_upper_case_globals)]
const Upper: Decoy = Decoy::Upper;
}

#[cfg(test)]
mod shadowed {
use super::Rule::*;
use super::Decoy;
#[allow(non_upper_case_globals)]
const Upper: Decoy = Decoy::Upper;

#[test]
fn own_shadow() { assert_eq!(Upper.apply(), 3); }
}

#[cfg(test)]
mod block_shadowed {
use super::Rule::*;
#[test]
fn body_import() {
    use super::Decoy::Upper;
    assert_eq!(Upper.apply(), 3);
}
}
"#,
    )?;
    let index = crate::analysis::facts::build_index(&root, &[path])?;
    let mut owners = index.functions().iter().filter(|function| {
        function.name == "apply"
            && matches!(
                &function.item.container,
                FunctionContainer::Inherent { self_ty } if self_ty == "Rule"
            )
    });
    let owner = owners.next().ok_or("fixture did not index Rule::apply")?;
    assert!(owners.next().is_none(), "fixture duplicated Rule::apply");
    for (name, expected) in [
        ("own_import", true),
        ("sibling_import", false),
        ("own_shadow", false),
        ("body_import", false),
    ] {
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == name)
            .ok_or_else(|| format!("fixture did not index {name}"))?;
        assert_eq!(
            inherent_receiver_call_resolves(test, "apply", "Rule", Some(&index), Some(owner)),
            expected,
            "{name}",
        );
    }
    Ok(())
}

/// #8629: a test with many assertions is read for one method. Only an operand
/// that spells the method can hold its call, so the others are never parsed,
/// and a body that does not spell it is not parsed at all.
#[test]
fn only_operands_that_spell_the_method_are_parsed() -> Result<(), String> {
    let root = temp_dir("operands-that-spell-the-method")?;
    write_manifest(&root)?;
    let others = (0..20)
        .map(|n| format!("    assert_eq!(other({n}), {n} + 1);\n"))
        .collect::<String>();
    let path = write(
        &root,
        "src/lib.rs",
        &format!(
            "pub struct Meter;\nimpl Meter {{\n    pub fn limit(&self) -> u32 {{ 3 }}\n    \
             pub fn floor(&self) -> u32 {{ 1 }}\n}}\npub fn other(n: u32) -> u32 {{ n + 1 }}\n\
             #[cfg(test)]\nmod tests {{\nuse super::*;\n#[test]\nfn reads() {{\n{others}    \
             assert_eq!(Meter.limit(), 3);\n}}\n}}\n"
        ),
    )?;
    let index = crate::analysis::facts::build_index(&root, &[path])?;
    let owner = |name: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("fixture did not index {name}"))
    };
    let test = index.tests().first().ok_or("fixture did not index reads")?;
    let resolves = |method: &str| -> Result<(bool, usize), String> {
        let before = index.source_syntax.fragment_count();
        let found = inherent_receiver_call_resolves(
            test,
            method,
            "Meter",
            Some(&index),
            Some(owner(method)?),
        );
        Ok((found, index.source_syntax.fragment_count() - before))
    };
    assert_eq!(resolves("floor")?, (false, 0));
    // The test body and the one operand `Meter.limit()`.
    assert_eq!(resolves("limit")?, (true, 2));
    Ok(())
}

#[test]
fn inherent_receiver_corpus_boundary_and_live_scope() {
    for (body, method, ty, expected) in [
        (
            "fn t() { assert_eq!(ByteSize::gb(43).as_kib(), 1.0); }",
            "as_kib",
            "ByteSize",
            false,
        ),
        (
            "fn t() { assert_eq!(ByteSize::kib(9).as_mb(), 1.0); }",
            "as_mb",
            "ByteSize",
            false,
        ),
        (
            // Constructor-named calls need the indexed return type; without
            // an index the rule fails closed (index-backed positive control
            // lives in the test_grip_evidence receiver-rule tests).
            "fn t() { assert_eq!(ByteSize::new(43).as_kib(), 1.0); }",
            "as_kib",
            "ByteSize",
            false,
        ),
        (
            "fn t() { let size: ByteSize = make(); assert_eq!(size.as_kib(), 1.0); }",
            "as_kib",
            "ByteSize",
            true,
        ),
        (
            "fn t() { assert_eq!(Other::new(43).as_kib(), 1.0); }",
            "as_kib",
            "ByteSize",
            false,
        ),
        (
            "fn t(account: Account) { assert_eq!(account.monthly_fee(), 5); }",
            "monthly_fee",
            "Account",
            false,
        ),
        (
            "fn t() { let account: Account = make(); assert_eq!(account.monthly_fee(), 5); }",
            "monthly_fee",
            "Account",
            true,
        ),
        (
            "fn t() { let account: Other = make(); assert_eq!(account.monthly_fee(), 5); }",
            "monthly_fee",
            "Account",
            false,
        ),
        (
            "fn t() { for original in [\"x\"] { assert_eq!(UpperCase.apply_to_field(original), \"X\"); } }",
            "apply_to_field",
            "RenameRule",
            false,
        ),
        (
            "fn t() { assert_eq!(LowerCase.apply_to_variant(\"X\"), \"x\"); }",
            "apply_to_variant",
            "RenameRule",
            false,
        ),
        (
            "fn t() { assert_eq!(RenameRule::UpperCase.apply_to_field(\"x\"), \"X\"); }",
            "apply_to_field",
            "RenameRule",
            true,
        ),
        (
            "fn t() { let value = JsonValue::Null; { let value = Foreign::new(); let _ = value; } assert_eq!(value.as_object(), None); }",
            "as_object",
            "JsonValue",
            true,
        ),
        (
            "fn t() { let value = Foreign::new(); { let value = JsonValue::Null; let _ = value; } assert_eq!(value.as_object(), None); }",
            "as_object",
            "JsonValue",
            false,
        ),
    ] {
        let summary = test("src/lib.rs", "t", body);
        assert_eq!(
            inherent_receiver_call_resolves(&summary, method, ty, None, None),
            expected,
            "{body}"
        );
    }
}

#[test]
fn qualified_receiver_initializers_cannot_resolve_from_a_compact_type_name() {
    for body in [
        "foreign::Site { langs: 1 }.build();",
        "foreign :: Site { langs: 1 }.build();",
        "foreign::Site(1).build();",
        "foreign:: Site(1).build();",
        "foreign::r#Site(1).build();",
        "foreign::r#Site { langs: 1 }.build();",
        "é::Site { langs: 1 }.build();",
        "foreign::é::Site(1).build();",
        "éSite { langs: 1 }.build();",
        "e\u{301}Site { langs: 1 }.build();",
        "éSite(1).build();",
        "éSite::new().build();",
        "::Site { langs: 1 }.build();",
        "foreign::Site::new().build();",
        "(foreign :: Site::new()).build();",
        "let s = foreign::Site { langs: 1 }; s.build();",
        "let s = foreign::Site(1); (s).build();",
        "let s = foreign::Site::new(); s.build();",
        "let s: foreign::Site = make(); s.build();",
        "let s: ::Site = make(); s.build();",
        "let s: Site :: Foreign = make(); s.build();",
        "let s: Site<u8> :: Foreign = make(); s.build();",
        "Render::build(&foreign::Site { langs: 1 });",
        "Render::build(&foreign::Site(1));",
    ] {
        let summary = test("tests/site.rs", "foreign_only", body);
        assert!(
            !method_call_resolves_to_impl(&summary, "build", "Site", Some("Render")),
            "a compact Site name cannot identify the qualified receiver: {body}"
        );
    }
}

#[test]
fn rust_source_whitespace_cannot_hide_receiver_qualification() {
    for whitespace in ['\u{0085}', '\u{200E}', '\u{200F}', '\u{2028}', '\u{2029}'] {
        for initializer in ["Site { langs: 1 }", "Site(1)"] {
            let body = format!("foreign::{whitespace}{initializer}.build();");
            let summary = test("tests/site.rs", "qualified_whitespace", &body);
            assert!(
                !method_call_resolves_to_impl_type(&summary, "build", "Site"),
                "Rust whitespace erased the qualifier: {body:?}"
            );
            let body = format!("return{whitespace}{initializer}.build();");
            let summary = test("tests/site.rs", "bare_whitespace", &body);
            assert!(
                method_call_resolves_to_impl_type(&summary, "build", "Site"),
                "Rust whitespace hid a bare receiver: {body:?}"
            );
        }
    }
}

#[test]
fn an_independent_bare_receiver_still_resolves_beside_a_foreign_call() {
    for body in [
        "foreign::Site { langs: 1 }.build(); Site { langs: 2 }.build();",
        "let s = foreign::Site(1); s.build(); let s = Site(2); s.build();",
        "foreign::Site::new().build(); Site::new().build();",
        "foreign::Site::new().build(); Shape::Circle(1).build();",
        "let s: Site<u8> = make(); s.build();",
    ] {
        let summary = test("tests/site.rs", "mixed", body);
        let impl_type = if body.contains("Shape::Circle") {
            "Shape"
        } else {
            "Site"
        };
        assert!(
            method_call_resolves_to_impl_type(&summary, "build", impl_type),
            "{body}"
        );
    }
}

#[test]
fn bare_generic_type_annotations_keep_receiver_identity() {
    for annotation in [
        "Site<u8>",
        "Site<fn() -> ()>",
        "Site<fn() -> Vec<u8>>",
        "Site::<fn() -> ()>",
        "Site :: <fn() -> ()>",
        "Site:: <fn() -> ()>",
        "Site<{ 1 > 0 }>",
        "Site<{ 1 < 2 }>",
        "Site<{ 1 == 1 }>",
        "Site<Box<dyn Iterator<Item = u8>>>",
        "Site<{ let n = 1; n == 1 }>",
        "Site<'>'>",
    ] {
        let body = format!("let s: {annotation} = make(); s.build();");
        let summary = test("tests/site.rs", "bare_generic", &body);
        assert!(
            method_call_resolves_to_impl_type(&summary, "build", "Site"),
            "bare annotation lost its receiver identity: {body}"
        );
        let body = format!("let s: {annotation} :: Foreign = make(); s.build();");
        let summary = test("tests/site.rs", "qualified_generic", &body);
        assert!(
            !method_call_resolves_to_impl_type(&summary, "build", "Site"),
            "generic arguments cannot hide a qualified type tail: {body}"
        );
    }
}

#[test]
fn ufcs_inside_assertion_macro_still_resolves_owner_type() {
    let body = "let v = V::default();\nassert_eq!(V::name(&v), \"ab\");";
    let summary = test("tests/t.rs", "t", body);
    assert!(
        method_call_resolves_to_impl_type(&summary, "name", "V"),
        "assert_eq!(V::name(..)) must still credit the owner UFCS spelling (#22216 review)"
    );
}

#[test]
fn ufcs_owner_type_after_unrelated_qualified_call_still_resolves() {
    let body = "let q = other::make();\nlet v = V::default();\nassert_eq!(V::name(&v), \"ab\");";
    let summary = test("tests/t.rs", "t", body);
    assert!(
        method_call_resolves_to_impl_type(&summary, "name", "V"),
        "an earlier unrelated `::` call must not block bare Type::method UFCS credit (#22216 review)"
    );
}

#[test]
fn annotation_compatibility_does_not_expand_initializer_admission() {
    for body in [
        "let s: Site<[u8; 4]> = make(); s.build();",
        "let s: Site<{ true; false }> = make(); s.build();",
        "let s: Site::<{ 1 == 1 }> = make(); s.build();",
        "let s: Site::<{ 1 == 2 }> = make(); s.build();",
        "let s: Site::<Box<dyn Iterator<Item = u8>>> = make(); s.build();",
        "let s = Site::with_cache::<fn() -> ()>(); s.build();",
        "let s: Site<fn() -> ()] = make(); s.build();",
        "let s: Site<u8> == make(); s.build();",
        "let s: Site<u8> => make(); s.build();",
        "let s: Site == make(); s.build();",
        "let s: Site => make(); s.build();",
    ] {
        let summary = test("tests/site.rs", "unsupported", body);
        assert!(
            !method_call_resolves_to_impl_type(&summary, "build", "Site"),
            "annotation preservation expanded an unsupported path: {body}"
        );
    }
}

// (#6732) A suffixed numeric literal names its primitive type, so
// `(-0.0f64).render()` resolves to `impl Render for f64` exactly as
// `let z: f64 = -0.0; z.render()` does. Unsuffixed literals, hex digits
// that only look like a float suffix, and other suffixes stay unresolved.
#[test]
fn suffixed_numeric_literal_receiver_resolves_to_its_primitive_type() {
    let cases = [
        ("assert_eq!((-0.0f64).render(), \"-0.0\");", "f64", true),
        ("assert_eq!(1.5f64.render(), \"1.5\");", "f64", true),
        ("(&3u8).render();", "u8", true),
        ("(- 2i64).render();", "i64", true),
        ("0xffu8.render();", "u8", true),
        ("1_000usize.render();", "usize", true),
        ("1.5e3f32.render();", "f32", true),
        ("1e-3f64.render();", "f64", true),
        ("(1.5f32).render();", "f64", false),
        ("1.5.render();", "f64", false),
        ("(-0.0).render();", "f64", false),
        ("3.render();", "i32", false),
        ("0x1f32.render();", "f32", false),
        ("0x1f32.render();", "i32", false),
        ("2u8.render();", "u16", false),
        ("(make(1u8)).render();", "u8", false),
        ("(1u8, 2u8).render();", "u8", false),
    ];
    for (body, impl_type, expected) in cases {
        let summary = test("tests/render.rs", "t", body);
        assert_eq!(
            method_call_resolves_to_impl_type(&summary, "render", impl_type),
            expected,
            "{body} as {impl_type}"
        );
    }
}

// (#7019 review) A captured call line is raw: a suffixed literal quoted in
// a string or comment beside an unrelated `other.render()` must not
// resolve the call to the literal's primitive impl.
#[test]
fn quoted_suffixed_literal_on_a_raw_call_line_does_not_resolve() {
    let cases = [
        "let x = other.render(); println!(\"2u8.render()\");",
        "let x = other.render(); // 2u8.render()",
        "let x = other.render(); /* (2u8).render() */",
    ];
    for line in cases {
        let mut summary = test("tests/render.rs", "t", line);
        summary.calls = vec![CallFact {
            line: 1,
            name: "render".to_string(),
            text: line.to_string().into(),
        }]
        .into();
        assert!(
            !method_call_resolves_to_impl_type(&summary, "render", "u8"),
            "{line}"
        );
    }
}

#[test]
fn suffixed_numeric_literal_type_reads_only_well_formed_literals() {
    let cases = [
        ("5f64", Some("f64")),
        ("1_0.2_5f32", Some("f32")),
        ("2E+3f64", Some("f64")),
        ("0o17u32", Some("u32")),
        ("0b1010i8", Some("i8")),
        ("12i128", Some("i128")),
        ("12isize", Some("isize")),
        ("1.5u8", None),
        ("0xu8", None),
        ("0b12u8", None),
        ("1.f64", None),
        ("1e f64", None),
        ("1ef64", None),
        ("f64", None),
        ("x1f64", None),
        ("12", None),
    ];
    for (literal, expected) in cases {
        assert_eq!(
            suffixed_numeric_literal_type(literal),
            expected,
            "{literal}"
        );
    }
}

// (#6605 review) A captured call line is raw and one line long: a comment
// or line break between the callee and `(` must not turn the call's
// argument into the receiver.
#[test]
fn receiver_binding_respects_block_scope_closure_for_and_assoc_consts() {
    for (body, expected) in [
        (
            "let s = Cache::new(); { let s = Site::new(); } s.build();",
            false,
        ),
        ("let s = Site::new(); xs.iter().map(|s| s.build());", false),
        ("let s = Site::new(); for s in caches { s.build(); }", false),
        ("let s = Site::DEFAULT_CACHE; s.build();", false),
        ("let s = Site::new(); s.build();", true),
        (
            "let s = Cache::new(); let s = Site::new(); s.build();",
            true,
        ),
    ] {
        let summary = test("tests/site.rs", "t", body);
        assert_eq!(
            method_call_resolves_to_impl_type(&summary, "build", "Site"),
            expected,
            "{body}"
        );
    }
    let body = "let x: f64 = 0.0; { let x: u8 = 0; } Render::render(&x);";
    let summary = test("tests/render.rs", "t", body);
    assert!(
        method_call_resolves_to_impl(&summary, "render", "f64", Some("Render")),
        "{body}"
    );
    assert!(
        !method_call_resolves_to_impl(&summary, "render", "u8", Some("Render")),
        "{body}"
    );
    let body = "let s: Site = make(); let label = \"ok\"; xs.iter().map(|s| s.build());";
    let summary = test("tests/site.rs", "t", body);
    assert!(
        !method_call_resolves_to_impl_type(&summary, "build", "Site"),
        "{body}"
    );
    let body = "let s: Site = make(); if let Some(s) = cache { } else { s.build(); }";
    let summary = test("tests/site.rs", "t", body);
    assert!(
        method_call_resolves_to_impl_type(&summary, "build", "Site"),
        "{body}"
    );
    let body = "let s: Site = make(); for s in std::iter::once(s.build()) {}";
    let summary = test("tests/site.rs", "t", body);
    assert!(
        method_call_resolves_to_impl_type(&summary, "build", "Site"),
        "{body}"
    );
}

#[test]
fn bracketed_receiver_is_not_read_from_a_raw_call_line() {
    let cases = [
        (
            "f /* c */ (Site::new()).build();",
            "f /* c */ (Site::new()).build();",
        ),
        (
            "let o = f\n    (Site::new()).build();",
            "    (Site::new()).build();",
        ),
        (
            "f // return\n    (Site::new()).build();",
            "    (Site::new()).build();",
        ),
        (
            "$ return (Site::new()).build();",
            "$ return (Site::new()).build();",
        ),
    ];
    for (body, line) in cases {
        let mut summary = test("tests/site.rs", "t", body);
        summary.calls = vec![CallFact {
            line: 1,
            name: "build".to_string(),
            text: line.to_string().into(),
        }]
        .into();
        assert!(
            !method_call_resolves_to_impl_type(&summary, "build", "Site"),
            "{body}"
        );
    }
}

// (#6605 review) Nesting depth is bounded by input, not the stack: the
// recursive form overflowed a 2 MiB debug stack near 10_000 levels.
#[test]
fn deeply_nested_parenthesised_receiver_does_not_overflow_the_stack() {
    let depth = 12_000;
    let body = format!(
        "{}Site::new(){}.build();",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let summary = test("tests/site.rs", "t", &body);
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || method_call_resolves_to_impl_type(&summary, "build", "Site"));
    let resolved = handle.ok().and_then(|h| h.join().ok());
    assert_eq!(resolved, Some(true));
}

// (#5481 review) A binding's type is its annotation or initializer head;
// types nested in arguments and wrappers fail closed.
#[test]
fn let_statement_type_head_reads_annotation_or_initializer_head() {
    let cases = [
        ("let x: Site = make()", Some("Site")),
        ("let x: &mut Site = make()", Some("Site")),
        ("let mut x = Site::new()", Some("Site")),
        ("let x = crate::m::Site::new()", None),
        ("let x = Site { langs: Vec::new() }", Some("Site")),
        ("let x = Site(1)", Some("Site")),
        ("let x = &Site::default()", Some("Site")),
        ("let x = Cache::new(Site::default())", Some("Cache")),
        ("let x = Box::new(Site::new())", Some("Box")),
        ("let x = Site::<u8>::new()", Some("Site")),
        ("let x = Site::<Vec<u8>>::new()", Some("Site")),
        ("let x = Site::<u8", None),
        ("let x = make_site()", Some("make_site")),
        ("let x = Site::make_cache()", None),
        ("let x = Site::builder().build()", None),
        ("let x = Site::new_empty()", None),
        ("let x = Vec::with_capacity(4)", None),
        ("let x = Shape::Circle", Some("Shape")),
        ("let x = Shape::Circle(1.0)", Some("Shape")),
        ("let x = Site::DEFAULT_CACHE", None),
        // Prefixes are a convention, not a return type (#8782 item 2).
        ("let x = Site::with_cache()", None),
        ("let x = Site::FACTORY()", None),
        ("let x = |s: Site| s", None),
        ("let x = Site::new().cache()", None),
        ("let x = Site::new()?", None),
        ("let x = &mut Site::new()", Some("Site")),
    ];
    for (stmt, expected) in cases {
        assert_eq!(let_statement_type_head(stmt), expected, "{stmt}");
    }
}

#[test]
fn given_near_name_binding_when_wrapper_probe_then_relation_survives() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            function("src/lib.rs", "parse_summary"),
            function("src/lib.rs", "try_parse_summary"),
        ],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "let try_parse_summary_result = try_parse_summary(\"x\");",
            "try_parse_summary",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::SeamCalleeCall);
}

// #3714 round-2 review (devin hGdAZ): harmless outer grouping must not
// hide the wrapper conversion — the parenthesized form still attributes
// the callee and (via the shared scanner) still carries the typed
// limitation gate.
#[test]
fn given_parenthesized_wrapper_when_expecting_callee_then_extracts_callee() {
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "(try_parse_summary(raw)).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "return (try_parse_summary(raw).map_err(Into::into));"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "{ try_parse_summary(raw).map_err(Into::into) }"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    // Grouping that does not span the whole expression stays fail-closed.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "(a) + (try_parse_summary(raw).map_err(Into::into))"
        ))
        .as_deref(),
        None
    );
}

#[test]
fn given_unrelated_function_sharing_token_when_wrapper_probe_then_no_seam_callee_call() {
    let owner = function("src/lib.rs", "parse_summary");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![function("src/lib.rs", "parse_summary")],
        tests: vec![test_with_call(
            "tests/utils.rs",
            "misc_edge_case",
            "try_parse_summary_impl(\"@bad;\");",
            "try_parse_summary_impl",
        )],
        ..Default::default()
    });
    let probe = wrapper_error_probe("src/lib.rs", "try_parse_summary(raw).map_err(Into::into)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "a near-name callee must not establish SeamCalleeCall: captured call names match exactly"
    );
}

#[test]
fn given_parseable_variant_seam_when_probe_then_no_seam_callee_attribution() {
    // A parseable `Err(V)` construction IS the variant identity; the
    // pre-existing variant-bound paths own attribution there.
    assert!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "return Err(ParseSummaryError::MalformedSource);"
        ))
        .is_none()
    );
    // The wrapper seam itself yields the converted callee.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "try_parse_summary(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    // Chained receivers resolve to the last segment; non-call shapes fail
    // closed; `return ` prefixes are stripped.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "self.client().try_parse_summary(raw) .map_err (Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    assert!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "value.map_err(Into::into)"
        ))
        .is_none()
    );
    // #3714 round-1 review (devin f2 / coderabbit glUM-f0): the
    // return-form display recovers the callee.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "return try_parse_summary(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    // #3714 round-1 review (devin ik): an argument's own nested
    // conversion must not be mistaken for the seam conversion — the LAST
    // top-level conversion's receiver is the callee.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "validate(raw.map_err(wrap)?, other).map_err(Into::into)"
        ))
        .as_deref(),
        Some("validate")
    );
    // A conversion mentioned inside a string literal is not top-level.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "report(\"use .map_err(x) here\").map_err(Into::into)"
        ))
        .as_deref(),
        Some("report")
    );
    // #3714 round-2 review (devin hDRNH): lifetimes and labels are not
    // character literals — the scanner must not swallow the conversion
    // behind them.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "parse::<View<'_>>(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("parse")
    );
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "try_parse_summary::<'a>(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "'outer: loop { break 'outer; }
try_parse_summary(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
    // An escaped-quote character literal is still a char literal.
    assert_eq!(
        seam_callee_name(&wrapper_error_probe(
            "src/lib.rs",
            "skip('\'');
try_parse_summary(raw).map_err(Into::into)"
        ))
        .as_deref(),
        Some("try_parse_summary")
    );
}

fn test_with_call(file: &str, name: &str, body: &str, call_name: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        body: body.into(),
        calls: vec![CallFact {
            line: 1,
            name: call_name.to_string(),
            text: body.to_string().into(),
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

fn probe(file: &str, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new(file, 2, 1),
        owner: Some(SymbolId(format!("{file}::owner"))),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// A probe with no function owner — models a module-level struct field.
fn struct_field_probe(file: &str, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:struct-field".to_string()),
        location: SourceLocation::new(file, 46, 1),
        owner: None,
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Value,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn oracle_fact(assertion: &str, kind: OracleKind, strength: OracleStrength) -> OracleFact {
    OracleFact {
        line: 2,
        text: assertion.to_string(),
        kind,
        strength,
        observed_tokens: extract_identifier_tokens(assertion),
        ok_value_observed: None,
    }
}

fn test_with_assertions(
    file: &str,
    name: &str,
    body: &str,
    assertions: Vec<OracleFact>,
) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 10,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions,
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

// --- #1052 repro ---
// A module-level struct-field probe (owner_fn=None) whose changed expression
// token (`open_in`) appears in the assertion observed_tokens of an exact-value
// oracle test.  The oracle test MUST be selected as related.
#[test]
fn given_struct_field_probe_when_assertion_references_field_token_then_oracle_test_is_related() {
    let assertion_text = "assert_eq!(lane.open_in, OpenIn::Browser);";
    let oracle_test = test_with_assertions(
        "crates/ripr/tests/repo_lane.rs",
        "repo_lane_deserializes_fields_correctly",
        &format!("let lane = RepoLane {{ open_in: OpenIn::Browser, .. }}; {assertion_text}"),
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![oracle_test],
        ..Default::default()
    });
    // Struct field probe: expression contains `open_in` (7 chars, >= 5)
    let probe = struct_field_probe("crates/ripr/src/config.rs", "open_in");

    let related = find_related_tests(&probe, None, &index, true, None, None);

    assert_eq!(related.len(), 1);
    assert_eq!(related[0].0.name, "repo_lane_deserializes_fields_correctly");
    assert_eq!(related[0].1, RelationReason::AssertionTargetAffinity);
}

/// #13843: a help-text field literal shares prose words (`framework`,
/// `capability`) with unrelated assertions. Those words relate a test
/// only when its assertion quotes the probe's literal whole; a code token
/// (`open_in` above) still relates on its own.
#[test]
fn literal_only_prose_words_relate_a_test_only_through_the_whole_literal() {
    let probe = struct_field_probe(
        "crates/ripr/src/cli/command_metadata.rs",
        "summary: \"Show capability status per framework.\",",
    );
    let related_names = |assertion: &str| {
        let test = test_with_assertions(
            "crates/ripr/src/cli/tests.rs",
            "renders_the_help",
            assertion,
            vec![oracle_fact(
                assertion,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            tests: vec![test],
            ..Default::default()
        });
        find_related_tests(&probe, None, &index, true, None, None)
            .into_iter()
            .map(|(test, reason)| (test.name.clone(), reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        related_names(
            "assert!(violations.iter().any(|v| v.contains(\"names framework `Test::More`\")));"
        ),
        Vec::new(),
        "a shared prose word is no tie"
    );
    assert_eq!(
        related_names("assert!(help.contains(\"Show capability status per framework.\"));"),
        vec![(
            "renders_the_help".to_string(),
            RelationReason::AssertionTargetAffinity
        )],
        "an assertion quoting the literal whole still relates"
    );
    let capture = ProbeLiterals::new("error: format!(\"missing manifest {manifest_path:?}\")");
    assert!(
        capture.admits("manifest_path", "assert_eq!(err.manifest_path, expected);"),
        "a format-string capture is a live binding, not prose"
    );
    let escaped = ProbeLiterals::new("msg: format!(\"{{status}}\")");
    assert!(
        !escaped.admits("status", "assert_eq!(report.status, Status::Ok);"),
        "an escaped brace is a literal, not a capture"
    );
    let raw = ProbeLiterals::new("summary: r#\"Show \"capability\" status\"#, // \"status\"");
    assert_eq!(raw.literals, vec!["Show \"capability\" status".to_string()]);
    let one_word = ProbeLiterals::new("name: \"status\",");
    assert!(!one_word.admits("status", "assert_eq!(report.status, Status::Ok);"));
    assert!(one_word.admits("status", "assert_eq!(row.name, \"status\");"));
    let quote_char = ProbeLiterals::new("sep: '\"', label: \"Show status\"");
    assert_eq!(quote_char.literals, vec!["Show status".to_string()]);
    assert!(!raw.admits("status", "assert!(report.status.is_ok());"));
}

/// #13896: a literal-only word cannot return through the loose test-name
/// fallback after assertion-target affinity has correctly rejected it.
#[test]
fn literal_only_probe_word_does_not_seed_substring_fallback() {
    let assertion_text = "assert_eq!(report.status, Status::Ok);";
    let unrelated = test_with_assertions(
        "tests/cli.rs",
        "status_check",
        assertion_text,
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![unrelated],
        ..Default::default()
    });
    let probe = struct_field_probe("src/options.rs", "summary: \"Show status\",");
    let indexed = find_related_tests_with_candidate_index(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        &RelatedTestCandidateIndex::new(&index),
    );
    let full_scan = find_related_tests_with_candidates(
        &probe,
        None,
        &index,
        true,
        None,
        None,
        RelatedTestCandidates::FullScan,
    );
    assert_eq!(
        (indexed.len(), full_scan.len()),
        (0, 0),
        "indexed related: {indexed:?}; full scan related: {full_scan:?}"
    );
}

/// #13896: braces in an ordinary help string are data, not an inline
/// format capture. The real `format!` and escaped-brace controls above
/// retain their separate meanings.
#[test]
fn plain_string_braces_are_not_format_captures() {
    let plain = ProbeLiterals::new("summary: \"Use {status} to filter results\"");
    assert!(
        !plain.admits("status", "assert_eq!(report.status, Status::Ok);"),
        "a plain string literal must not mint a live `status` binding"
    );
}

/// #9173: a package's root `build.rs` runs under Cargo before the package
/// compiles, so a test merely named for a token of the changed
/// expression (here from a string literal) must not relate to it.
#[test]
fn root_build_script_probe_relates_no_name_token_test() {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "tests/test_lints.rs",
            "test_allow_attributes",
            "let x = 1; let _ = x;",
        )],
        ..Default::default()
    });
    let expression = ".arg(\"--cap-lints=allow\")";

    for file in ["build.rs", "./build.rs", "member/build.rs"] {
        let probe = probe(file, expression);
        let indexed = find_related_tests_with_candidate_index(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            &RelatedTestCandidateIndex::new(&index),
        );
        let full_scan = find_related_tests_with_candidates(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            RelatedTestCandidates::FullScan,
        );
        assert!(
            indexed.is_empty(),
            "indexed related for {file}: {indexed:?}"
        );
        assert!(full_scan.is_empty(), "full scan related for {file}");
    }

    // An absolute checkout path under `src` is judged root-relative: the
    // root `build.rs` still relates nothing, a real `src/build.rs` does.
    let root = Path::new("/work/src/shop");
    let candidate_index = RelatedTestCandidateIndex::new(&index).with_analysis_root(root);
    for (file, expected) in [
        ("/work/src/shop/build.rs", 0),
        ("/work/src/shop/src/build.rs", 1),
    ] {
        let probe = probe(file, expression);
        let related = find_related_tests_with_candidate_index(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            &candidate_index,
        );
        assert_eq!(related.len(), expected, "{file}: {related:?}");
    }

    // Discriminating control: the same expression in a `src/` file keeps
    // the name-token relation, and `src/build.rs` is an ordinary module.
    for file in ["src/probe.rs", "src/build.rs"] {
        let probe = probe(file, expression);
        let related = find_related_tests(&probe, None, &index, true, None, None);
        assert_eq!(related.len(), 1, "control for {file}");
        assert_eq!(related[0].1, RelationReason::WeakTokenSubstring);
    }
}

/// #9173: the mount scanner reads structure, not text. Each negative
/// fails if comment/string masking, argument joining or exact-component
/// matching is removed.
#[test]
fn mount_scanner_reads_structure_not_text() {
    for mount in [
        "include!(\"../build.rs\");",
        "include!(\n    \"../build.rs\"\n);",
        "#[path = \"../build.rs\"]\nmod script;",
        "#[path=\"..\\\\build.rs\"] mod script;",
        "/* old */ include!(r#\"../build.rs\"#);",
        "let c = 'x'; include!(\"../build.rs\");",
    ] {
        assert!(source_mounts_build_script(mount), "mount: {mount}");
    }
    for plain in [
        "// include!(\"../build.rs\");",
        "/* include!(\"../build.rs\"); */",
        "/* /* nested */ include!(\"../build.rs\"); */",
        "let s = \"include!(\\\"../build.rs\\\")\";",
        "let s = r#\"#[path = \"../build.rs\"]\"#;",
        "include!(\"../mybuild.rs\");",
        "include!(\"../build.rs.bak\");",
        "include!( concat!(env!(\"OUT_DIR\"), \"/gen.rs\") );",
        "include!(\"../fixtures/data.rs\"); // build.rs OUT_DIR",
        "mod build; let _ = \"build.rs\";",
    ] {
        assert!(!source_mounts_build_script(plain), "plain: {plain}");
    }
}

/// #9173: a source file of the build script's own package that mounts it
/// (`src/lib.rs`, `tests/common/mod.rs`, a test) restores the ordinary
/// relation; a mount in a workspace member, a nested package, or an
/// unrelated mention does not.
#[test]
fn mounting_package_source_restores_build_script_relation() -> Result<(), String> {
    let expression = ".arg(\"--cap-lints=allow\")";
    const TEST: &str = "#[test]\nfn test_allow_attributes() {}\n";
    const MOUNT: &str = "include!(\"../build.rs\");\n";
    let index_with = |files: &[(&str, &str)]| -> Result<RustIndex, String> {
        let mut tests = Vec::new();
        let mut file_map = BTreeMap::new();
        for (path, source) in files {
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
                std::path::Path::new(path),
                source,
            )
            .map_err(|error| error.to_string())?;
            tests.extend(facts.tests.clone());
            file_map.insert(PathBuf::from(path), facts);
        }
        Ok(RustIndex::from_owned(
            crate::analysis::facts::OwnedRustIndex {
                tests,
                files: file_map.into_iter().collect(),
                ..Default::default()
            },
        ))
    };
    let related_for = |index: &RustIndex, file: &str| {
        let probe = probe(file, expression);
        find_related_tests(&probe, None, index, true, None, None).len()
    };
    let mounted = format!("{MOUNT}{TEST}");

    // Mounted from a test, the library root, or a test helper module.
    for files in [
        vec![("tests/lints.rs", mounted.as_str())],
        vec![("tests/lints.rs", TEST), ("src/lib.rs", MOUNT)],
        vec![("tests/lints.rs", TEST), ("src/main.rs", MOUNT)],
        vec![("tests/lints.rs", TEST), ("tests/common/mod.rs", MOUNT)],
    ] {
        let index = index_with(&files)?;
        assert_eq!(related_for(&index, "build.rs"), 1, "mounted: {files:?}");
    }

    // Unmounted, or only mentioned in a comment.
    let plain = index_with(&[("tests/lints.rs", TEST)])?;
    assert_eq!(related_for(&plain, "build.rs"), 0);
    let commented = index_with(&[
        ("tests/lints.rs", TEST),
        ("src/lib.rs", "// include!(\"../build.rs\");\n"),
    ])?;
    assert_eq!(related_for(&commented, "build.rs"), 0);

    // Root package versus a workspace member: the member's mount does
    // not re-enable the root script, and the root's mount does not
    // re-enable the member's.
    let workspace = index_with(&[
        ("tests/lints.rs", TEST),
        ("member/tests/lints.rs", &mounted),
    ])?;
    assert_eq!(related_for(&workspace, "build.rs"), 0);
    assert!(related_for(&workspace, "member/build.rs") > 0);

    // Nested packages: `a/b` mounting its own script does not enable `a`.
    let nested = index_with(&[("a/tests/lints.rs", TEST), ("a/b/tests/lints.rs", &mounted)])?;
    assert_eq!(related_for(&nested, "a/build.rs"), 0);
    assert!(related_for(&nested, "a/b/build.rs") > 0);
    Ok(())
}

/// #9171: a path keyword in an owner-less probe (`pub(crate) use ..`,
/// `crate::seed()`) is syntax, not a name for the changed behavior. A test
/// whose assertion merely spells `crate::helper::pick(1)` must not relate.
#[test]
fn path_keyword_in_owner_less_probe_relates_no_assertion_test() {
    let assertion_text = "assert_eq!(crate::helper::pick(1), 2);";
    let unrelated = test_with_assertions(
        "tests/other.rs",
        "picks_two",
        assertion_text,
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    // The fixture really does carry the keyword as an assertion token.
    assert!(
        unrelated.assertions[0]
            .observed_tokens
            .iter()
            .any(|token| token == "crate"),
        "fixture must observe the `crate` token: {:?}",
        unrelated.assertions[0].observed_tokens
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![unrelated],
        ..Default::default()
    });

    for expression in [
        "pub(crate) use std::collections::BTreeSet;",
        "pub const LIMIT: u32 = crate::seed() + 2;",
    ] {
        let probe = probe("src/lib.rs", expression);
        let indexed = find_related_tests_with_candidate_index(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            &RelatedTestCandidateIndex::new(&index),
        );
        let full_scan = find_related_tests_with_candidates(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            RelatedTestCandidates::FullScan,
        );
        assert!(
            indexed.is_empty(),
            "indexed related for {expression}: {indexed:?}"
        );
        assert!(full_scan.is_empty(), "full scan related for {expression}");
    }

    // Discriminating control: a real identifier shared with the assertion
    // still relates through the same signal.
    let probe = probe("src/lib.rs", "pub const PICKED: u32 = pick_seed;");
    let helper_assertion = "assert_eq!(pick_seed, 2);";
    let related_test = test_with_assertions(
        "tests/other.rs",
        "picks_seed",
        helper_assertion,
        vec![oracle_fact(
            helper_assertion,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![related_test],
        ..Default::default()
    });
    let related = find_related_tests(&probe, None, &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::AssertionTargetAffinity);
}

/// #9171 review: every strict or reserved Rust keyword long enough to pass
/// `ASSERTION_TOKEN_MIN_LEN` is refused as an affinity seed.
#[test]
fn every_long_rust_keyword_is_refused_as_assertion_affinity_seed() {
    // `false` is dropped by the tokenizer's noise filter before this gate.
    let keywords = RUST_KEYWORDS
        .iter()
        .copied()
        .filter(|keyword| keyword.len() >= ASSERTION_TOKEN_MIN_LEN && *keyword != "false");
    for keyword in keywords {
        let assertion_text = format!("assert_eq!({keyword} + 1, 2);");
        let unrelated = test_with_assertions(
            "tests/other.rs",
            "checks_result",
            &assertion_text,
            vec![oracle_fact(
                &assertion_text,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        assert!(
            unrelated.assertions[0]
                .observed_tokens
                .iter()
                .any(|token| token == keyword),
            "fixture must observe `{keyword}`: {:?}",
            unrelated.assertions[0].observed_tokens
        );
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            tests: vec![unrelated],
            ..Default::default()
        });
        let probe = probe("src/lib.rs", &format!("pub const LIMIT: u32 = {keyword};"));
        let indexed = find_related_tests_with_candidate_index(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            &RelatedTestCandidateIndex::new(&index),
        );
        let full_scan = find_related_tests_with_candidates(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            RelatedTestCandidates::FullScan,
        );
        assert!(
            indexed.is_empty(),
            "indexed related for {keyword}: {indexed:?}"
        );
        assert!(full_scan.is_empty(), "full scan related for {keyword}");
    }
}

/// #9171 review: `union` and `macro_rules` are not reserved words, but as
/// declaration introducers they are syntax shared by unrelated code. They
/// must not relate an assertion that merely declares its own item, in both
/// selection paths, while a genuine identifier use still relates.
#[test]
fn declaration_introducer_in_probe_relates_no_assertion_test() {
    fn related_counts(probe_text: &str, assertion_text: &str) -> (usize, usize, bool) {
        let test = test_with_assertions(
            "tests/other.rs",
            "checks_result",
            assertion_text,
            vec![oracle_fact(
                assertion_text,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let observed_declaration_token = test.assertions[0]
            .observed_tokens
            .iter()
            .any(|token| token == "union" || token == "macro_rules");
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            tests: vec![test],
            ..Default::default()
        });
        let probe = probe("src/lib.rs", probe_text);
        let indexed = find_related_tests_with_candidate_index(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            &RelatedTestCandidateIndex::new(&index),
        );
        let full_scan = find_related_tests_with_candidates(
            &probe,
            None,
            &index,
            true,
            None,
            None,
            RelatedTestCandidates::FullScan,
        );
        (indexed.len(), full_scan.len(), observed_declaration_token)
    }

    // Negatives: declaration introducers on both sides.
    for (probe_text, assertion_text) in [
        (
            "pub union ChangedItem { pub changed_slot: u64 }",
            "assert_eq!({ union OtherItem { sibling_slot: u32 } 2 }, 2);",
        ),
        (
            "pub union ChangedItem<T: Copy> { pub changed_slot: T }",
            "assert_eq!({ union OtherItem<T: Copy> { sibling_slot: T } 2 }, 2);",
        ),
        (
            "macro_rules! changed_item { () => { 3 } }",
            "assert_eq!({ macro_rules! other_item { () => { 3 } } other_item!() }, 3);",
        ),
    ] {
        let (indexed, full_scan, observed) = related_counts(probe_text, assertion_text);
        assert!(
            observed,
            "fixture must observe the introducer token: {assertion_text}"
        );
        assert_eq!(indexed, 0, "indexed related for {probe_text}");
        assert_eq!(full_scan, 0, "full scan related for {probe_text}");
    }

    // Positives: a real identifier `union` / `macro_rules` still relates,
    // whichever side spells it as an identifier.
    for (probe_text, assertion_text) in [
        (
            "pub const JOINED: usize = a.union(&b).len();",
            "assert_eq!(x.union(&y).len(), 2);",
        ),
        (
            "pub const JOINED: usize = a.union(&b).len();",
            "assert_eq!({ union OtherItem { sibling_slot: u32 } x.union(&y).len() }, 2);",
        ),
        (
            "pub const COUNT: usize = macro_rules.len();",
            "assert_eq!(macro_rules.len(), 2);",
        ),
    ] {
        let (indexed, full_scan, _) = related_counts(probe_text, assertion_text);
        assert_eq!(
            indexed, 1,
            "indexed related for {probe_text} / {assertion_text}"
        );
        assert_eq!(
            full_scan, 1,
            "full scan related for {probe_text} / {assertion_text}"
        );
    }

    // A `where` clause counts only as a whole word: `union Name wherever`
    // is not a declaration, so the identifier use keeps the token.
    assert!(is_declaration_only_token(
        "union Name where T: Copy",
        "union"
    ));
    assert!(!is_declaration_only_token("union Name wherever", "union"));

    // Mixed: the assertion declares a `union` item only, the probe uses
    // the identifier; the declaration side must not satisfy the match.
    let (indexed, full_scan, _) = related_counts(
        "pub const JOINED: usize = a.union(&b).len();",
        "assert_eq!({ union OtherItem { sibling_slot: u32 } 2 }, 2);",
    );
    assert_eq!((indexed, full_scan), (0, 0));
}

/// Another crate's common assertion token does not silence the only
/// local test that asserts it: commonness is counted per package.
#[test]
fn given_token_common_only_in_another_crate_then_local_assertion_still_relates() {
    let assertion = |text: &str| {
        vec![oracle_fact(
            text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )]
    };
    let mut tests = (0..17)
        .map(|index| {
            test_with_assertions(
                "crates/b/tests/reports.rs",
                &format!("report_{index}"),
                "",
                assertion("assert_eq!(report.severity, Level::High);"),
            )
        })
        .collect::<Vec<_>>();
    tests.push(test_with_assertions(
        "crates/a/tests/config.rs",
        "loads_the_configured_level",
        "",
        assertion("assert_eq!(cfg.severity, Level::Low);"),
    ));
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests,
        ..Default::default()
    });
    let probe = struct_field_probe("crates/a/src/settings.rs", "severity");

    let related = find_related_tests(&probe, None, &index, true, None, None);

    assert_eq!(
        related
            .iter()
            .map(|(test, _)| test.name.as_str())
            .collect::<Vec<_>>(),
        vec!["loads_the_configured_level"]
    );
}

/// The #1052 signal ties a field probe to a test through a token its
/// assertion observes. When most of the suite observes that token, the
/// match names no particular test, so none relates through it; a token
/// only one test observes still relates that test.
#[test]
fn given_field_token_observed_across_the_suite_then_assertion_affinity_does_not_relate() {
    let observer = |index: usize| {
        let assertion_text = "assert_eq!(report.severity, Severity::High);";
        test_with_assertions(
            "crates/ripr/tests/reports.rs",
            &format!("report_case_{index}"),
            assertion_text,
            vec![oracle_fact(
                assertion_text,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        )
    };
    let specific_text = "assert_eq!(lane.open_in, OpenIn::Browser);";
    let mut tests = (0..17).map(observer).collect::<Vec<_>>();
    tests.push(test_with_assertions(
        "crates/ripr/tests/repo_lane.rs",
        "repo_lane_reads_open_in",
        specific_text,
        vec![oracle_fact(
            specific_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    ));
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests,
        ..Default::default()
    });

    let common = struct_field_probe("crates/ripr/src/config.rs", "severity");
    assert!(
        find_related_tests(&common, None, &index, true, None, None).is_empty(),
        "a token 17 of 18 tests observe relates none of them"
    );
    let specific = struct_field_probe("crates/ripr/src/config.rs", "open_in");
    let related = find_related_tests(&specific, None, &index, true, None, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].1, RelationReason::AssertionTargetAffinity);
}

#[test]
fn given_foreign_separator_file_stem_when_associated_then_assertion_text_is_preserved() {
    let assertion_text = "assert_eq!(value, 3);";
    let oracle_test = test_with_assertions(
        "crates/ripr/tests/config.rs",
        "checks_value",
        assertion_text,
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![oracle_test],
        ..Default::default()
    });
    let forward_probe = struct_field_probe("crates/ripr/src/config.rs", "marker");
    let windows_probe = struct_field_probe("crates\\ripr\\src\\config.rs", "marker");

    let forward_related = find_related_tests(&forward_probe, None, &index, true, None, None);
    let windows_related = find_related_tests(&windows_probe, None, &index, true, None, None);

    assert_eq!(forward_related.len(), 1);
    assert_eq!(windows_related.len(), 1);
    assert_eq!(forward_related[0].0.name, windows_related[0].0.name);
    assert_eq!(forward_related[0].1, RelationReason::SameTestFile);
    assert_eq!(windows_related[0].1, RelationReason::SameTestFile);
    assert_eq!(
        forward_related[0].0.assertions[0].text, assertion_text,
        "path normalization must not rewrite assertion text"
    );
    assert_eq!(
        windows_related[0].0.assertions[0].text, assertion_text,
        "path normalization must not rewrite assertion text"
    );
}

#[test]
fn given_dotfile_probe_when_associated_then_only_matching_companion_is_related() {
    let matching_test = test_with_assertions(
        "crates/ripr/tests/.config.rs",
        "checks_config_value",
        "assert_eq!(value, 3);",
        Vec::new(),
    );
    let unrelated_test = test_with_assertions(
        "crates/ripr/tests/config.rs",
        "checks_value",
        "assert_eq!(value, 3);",
        Vec::new(),
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![matching_test, unrelated_test],
        ..Default::default()
    });
    let forward_probe = struct_field_probe("crates/ripr/src/.config", "marker");
    let windows_probe = struct_field_probe("crates\\ripr\\src\\.config", "marker");

    for probe in [forward_probe, windows_probe] {
        let related = find_related_tests(&probe, None, &index, true, None, None);

        assert_eq!(related.len(), 1);
        assert_eq!(related[0].0.file, Path::new("crates/ripr/tests/.config.rs"));
        assert_eq!(related[0].1, RelationReason::SameTestFile);
    }
}

#[test]
#[cfg(unix)]
fn given_non_utf8_stems_when_classify_extracts_then_lossy_collision_fails_closed() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    // Two distinct non-UTF-8 leaf names share one lossy rendering;
    // deriving stems through lossy conversion would fabricate
    // file-name affinity between unrelated entities, so extraction
    // must fail closed instead (#3599).
    let first = Path::new(OsStr::from_bytes(b"crates/app/src/pricing_\xff.rs"));
    let second = Path::new(OsStr::from_bytes(b"crates/app/src/pricing_\xfe.rs"));
    assert_eq!(normalized_file_stem(first), "");
    assert_eq!(normalized_file_stem(second), "");
    // Valid-UTF-8 stems are unchanged, including dotfiles and
    // `./`-prefixed forms that `normalize_path` trims.
    assert_eq!(normalized_file_stem(Path::new("src/config.rs")), "config");
    assert_eq!(normalized_file_stem(Path::new("./src/config.rs")), "config");
}

// --- #1054 repro ---
// Two sibling struct-field probes (`open_in` and `open_cap`) are both
// asserted by the SAME exact-value oracle test.  Both MUST select that test
// consistently (no asymmetry).
#[test]
fn given_sibling_struct_field_probes_when_both_asserted_then_both_select_same_oracle_test() {
    let assertion_open_in = "assert_eq!(lane.open_in, OpenIn::Browser);";
    let assertion_open_cap = "assert_eq!(lane.open_cap, 8);";
    let body = format!("let lane = RepoLane::default(); {assertion_open_in} {assertion_open_cap}");
    let oracle_test = test_with_assertions(
        "crates/ripr/tests/repo_lane.rs",
        "repo_lane_fields_have_expected_defaults",
        &body,
        vec![
            oracle_fact(
                assertion_open_in,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            ),
            oracle_fact(
                assertion_open_cap,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            ),
        ],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![oracle_test],
        ..Default::default()
    });

    let probe_open_in = struct_field_probe("crates/ripr/src/config.rs", "open_in");
    let probe_open_cap = struct_field_probe("crates/ripr/src/config.rs", "open_cap");

    let related_in = find_related_tests(&probe_open_in, None, &index, true, None, None);
    let related_cap = find_related_tests(&probe_open_cap, None, &index, true, None, None);

    assert_eq!(
        related_in.len(),
        1,
        "open_in probe must find the oracle test"
    );
    assert_eq!(
        related_cap.len(),
        1,
        "open_cap probe must find the oracle test"
    );
    assert_eq!(
        related_in[0].0.name, related_cap[0].0.name,
        "sibling fields must select the same oracle test"
    );
}

// --- Anti-over-association: short 4-char token rejected ---
// A struct-field probe whose only shared token with a test assertion is a
// common 4-char name (`port`) must NOT select that test via the
// assertions_reference_owner signal — the >= 5 threshold rejects it.
// The test and probe live in different-stem files and the test name does
// not contain the probe token, so same_file_or_named also does not fire.
#[test]
fn given_struct_field_probe_when_shared_token_is_4_chars_then_assertions_signal_does_not_fire() {
    // Test file stem "rendering" != probe file stem "scheduler".
    // Test name "rendering_is_initialized" does not contain "port".
    let assertion_text = "assert_eq!(srv.port, 8080);";
    let unrelated_test = test_with_assertions(
        "crates/ripr/tests/rendering.rs",
        "rendering_is_initialized",
        assertion_text,
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![unrelated_test],
        ..Default::default()
    });
    // Probe expression is `port` (4 chars) — below the >= 5 threshold.
    let probe = struct_field_probe("crates/ripr/src/scheduler.rs", "port");

    let related = find_related_tests(&probe, None, &index, true, None, None);

    assert!(
        related.is_empty(),
        "a 4-char shared token must not trigger assertions_reference_owner"
    );
}

// --- Anti-over-association: owner_fn=Some blocks the signal ---
// When owner_fn is Some, assertions_reference_owner must NOT fire even if
// probe tokens appear in assertion observed_tokens.  The calls_owner / name
// proximity gates govern function-bodied probes.
#[test]
fn given_function_owner_probe_when_assertion_references_probe_token_then_signal_does_not_fire() {
    let owner = function("src/lib.rs", "discounted_total");
    let assertion_text =
        "assert_eq!(token_label(\"discount_threshold\"), \"token:discount_threshold\");";
    let unrelated_test = test_with_assertions(
        "tests/tokens.rs",
        "token_label_includes_token_text",
        assertion_text,
        vec![oracle_fact(
            assertion_text,
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![unrelated_test],
        ..Default::default()
    });
    // Probe expression contains `discount_threshold` (>= 5 chars) which is
    // also in the assertion observed_tokens — but owner_fn is Some, so the
    // assertions_reference_owner signal must NOT fire.
    let probe = probe("src/lib.rs", "amount >= discount_threshold");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "assertions_reference_owner must not fire when owner_fn is Some"
    );
}

#[test]
fn absolute_root_probe_matches_relative_companion_test_file() -> Result<(), String> {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "src/tests/gate_watchdog_tests.rs",
            "terminal_states_are_exact",
            "classify_gate_watchdog(&input);",
        )],
        ..Default::default()
    });
    let probe = struct_field_probe(
        "/repo/ub-review/src/gate_watchdog.rs",
        "pub(crate) state: GateWatchdogState",
    );

    let related = find_related_tests(&probe, None, &index, true, None, None);
    let Some((test, reason)) = related.first() else {
        return Err("absolute root probe did not match its relative companion test".to_string());
    };
    if test.file != Path::new("src/tests/gate_watchdog_tests.rs")
        || *reason != RelationReason::SameTestFile
    {
        return Err(format!("unexpected companion-test relation: {related:?}"));
    }
    Ok(())
}

#[test]
fn absolute_workspace_probe_keeps_relative_cross_crate_guard() -> Result<(), String> {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "crates/other/tests/state_tests.rs",
            "state_is_exact",
            "state();",
        )],
        ..Default::default()
    });
    let probe = struct_field_probe(
        "/repo/ripr/crates/core/src/state.rs",
        "pub(crate) state: State",
    );

    let related = find_related_tests(&probe, None, &index, true, None, None);
    if !related.is_empty() {
        return Err(format!("cross-crate test must stay unrelated: {related:?}"));
    }
    Ok(())
}

/// #3235: two non-`crates/` packages addressed by absolute paths carry no
/// derivable package scope. Before the fail-closed guard the prefix came
/// back `None` and the package scoping was silently disabled, admitting
/// wrong-package name/token coincidences. The fixture is a pure weak
/// match — the test never calls the owner, only its name contains it.
#[test]
fn given_absolute_owner_and_absolute_wrong_package_test_when_weak_match_then_filtered() {
    let owner = function("/ws/pkg-a/src/lib.rs", "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "/ws/pkg-b/tests/coincidence.rs",
            "pkg_b_score_named_test",
            "observe(&input);",
            "observe",
        )],
        ..Default::default()
    });
    let probe = probe("/ws/pkg-a/src/lib.rs", "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "wrong-package weak match across unscopable absolute paths must be filtered: {related:?}"
    );
}

/// #3235 positive control: the #2971 strong path still admits a
/// cross-package test that calls a uniquely-named owner even when both
/// paths are absolute — failing closed must not break the deliberate
/// unique-owner bypass.
#[test]
fn given_absolute_paths_when_unique_owner_is_called_cross_package_then_retained() {
    let owner = function("/ws/pkg-a/src/lib.rs", "compute_hash");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            "/ws/pkg-b/tests/integration.rs",
            "hash_integration_test",
            "let result = compute_hash(b\"input\");",
            "compute_hash",
        )],
        ..Default::default()
    });
    let probe = probe("/ws/pkg-a/src/lib.rs", "compute_hash(input)");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert_eq!(
        related.len(),
        1,
        "uniquely-owned call must stay admitted across absolute paths"
    );
    assert_eq!(related[0].1, RelationReason::DirectOwnerCall);
}

/// #3235: the Windows drive-prefixed form must fail closed through the
/// same authority as the Unix-rooted form on every host. Pure weak match:
/// the test never calls the owner. The tokens are built at runtime so no
/// literal drive-letter path sits in the source tree.
#[test]
fn given_drive_prefixed_owner_and_absolute_wrong_package_test_when_weak_match_then_filtered() {
    let owner_file = format!("F:{}ws/pkg-a/src/lib.rs", '/');
    let wrong_package_test = format!("F:{}ws/pkg-b/tests/coincidence.rs", '/');
    let owner = function(&owner_file, "score");
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![owner.clone()],
        tests: vec![test_with_call(
            &wrong_package_test,
            "pkg_b_score_named_test",
            "observe(&input);",
            "observe",
        )],
        ..Default::default()
    });
    let probe = probe(&owner_file, "score + 1");

    let related = find_related_tests(&probe, Some(&owner), &index, true, None, None);

    assert!(
        related.is_empty(),
        "drive-prefixed wrong-package weak match must be filtered: {related:?}"
    );
}

/// #3235 struct-probe symmetry: an unscopable-absolute module-level probe
/// against an absolute wrong-package test fails closed too.
#[test]
fn given_absolute_struct_probe_and_absolute_wrong_package_test_when_weak_match_then_filtered()
-> Result<(), String> {
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: vec![test(
            "/ws/pkg-b/tests/gate_watchdog_tests.rs",
            "gate_watchdog_is_exact",
            "observe(&input);",
        )],
        ..Default::default()
    });
    let probe = struct_field_probe("/ws/pkg-a/src/gate_watchdog.rs", "pub(crate) state: State");

    let related = find_related_tests(&probe, None, &index, true, None, None);
    if !related.is_empty() {
        return Err(format!(
            "struct-probe wrong-package weak match must be filtered: {related:?}"
        ));
    }
    Ok(())
}

/// #3717: string masking must preserve balanced quotes so string-aware
/// downstream scanners over masked source do not treat trailing code
/// as an unclosed string.
#[test]
fn given_source_with_string_literals_when_stripped_then_quotes_remain_balanced() {
    let source = "let x = \"hello world\";\nlet y = \"escaped \\\" quote\";\nuse crate::bar;";
    let stripped = strip_comments_and_strings(source);
    let quote_count = stripped.chars().filter(|&c| c == '"').count();
    assert_eq!(
        quote_count % 2,
        0,
        "quotes in stripped output must be balanced, got {quote_count}: {stripped:?}"
    );
    assert!(
        stripped.contains("use crate::bar;"),
        "post-string statement must remain visible outside quotes: {stripped:?}"
    );
    // Delimiters preserved, content blanked
    assert!(
        stripped.starts_with("let x = \"           \";"),
        "string contents replaced with spaces: {stripped:?}"
    );
}

#[test]
fn given_unresolved_property_macros_when_relating_then_no_invented_tests() -> Result<(), String> {
    let source = r#"
pub fn gate(x: u32) -> bool {
    x > 10
}

proptest! {
    #[test]
    fn gate_threshold(x in 0u32..100) {
        prop_assert_eq!(gate(x), x > 10);
    }

    fn unmarked(x in 0u32..100) {
        prop_assert!(gate(x));
    }
}

quickcheck! {
    fn qc_gate(x: u32) -> bool {
        gate(x) == (x > 10)
    }
}
"#;
    let file_facts =
        crate::analysis::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), source)
            .map_err(|error| error.to_string())?;
    let owner = file_facts
        .functions
        .iter()
        .find(|function| function.name == "gate")
        .cloned()
        .ok_or("gate owner")?;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: file_facts.functions.clone(),
        tests: file_facts.tests.clone(),
        files: std::iter::once((PathBuf::from("src/lib.rs"), file_facts)).collect(),
        ..Default::default()
    });
    let mut related_probe = probe("src/lib.rs", "x > 10");
    related_probe.owner = Some(owner.id.clone());

    let related = find_related_tests(&related_probe, Some(&owner), &index, true, None, None);
    let names = related
        .iter()
        .map(|(test, _)| test.name.as_str())
        .collect::<Vec<_>>();
    assert!(
        names.is_empty(),
        "opaque macros must not mint tests: {names:?}"
    );
    Ok(())
}

/// #6537: two files each define `delay` and test it from their own
/// `mod tests { use super::*; .. }`. The coolers test's bare `delay(..)`
/// binds `coolers::delay`, so it neither relates to nor reaches the
/// changed `heaters::delay`; the heaters test still relates directly.
#[test]
fn a_sibling_files_same_named_function_test_does_not_relate() -> Result<(), String> {
    let heaters = "pub fn delay(warm: bool) -> u32 {\n    if warm { 5 } else { 50 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn cold_delay() {\n        assert_eq!(delay(false), 50);\n    }\n}\n";
    let coolers = heaters.replace("cold_delay", "warm_delay");
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut files = std::collections::BTreeMap::new();
    for (path, source) in [
        ("src/heaters.rs", heaters),
        ("src/coolers.rs", coolers.as_str()),
    ] {
        let facts =
            crate::analysis::syntax::ra::summarize_file_with_parser(Path::new(path), source)
                .map_err(|error| error.to_string())?;
        functions.extend(facts.functions.iter().cloned());
        tests.extend(facts.tests.iter().cloned());
        files.insert(PathBuf::from(path), facts);
    }
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions,
        tests,
        files,
        ..Default::default()
    });
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0 == "src/heaters.rs::delay")
        .cloned()
        .ok_or("heaters::delay owner")?;
    let mut changed = probe("src/heaters.rs", "if warm { 5 } else { 50 }");
    changed.owner = Some(owner.id.clone());

    let related = find_related_tests(&changed, Some(&owner), &index, true, None, None);
    let names = related
        .iter()
        .map(|(test, reason)| (test.name.as_str(), *reason))
        .collect::<Vec<_>>();
    assert_eq!(names, vec![("cold_delay", RelationReason::DirectOwnerCall)]);
    Ok(())
}

/// #1924 measurement: string-churn profile of the classify relate path.
///
/// Builds a high-cardinality fixture (200 tests sharing long path
/// prefixes and module names, 200 probes) and drives the indexed relate
/// path, reporting generator-input string-byte volumes (total vs
/// deduplicated) and wall time. This is the profile the interning gate
/// requires: it pins the duplication ratio as a fact about the code
/// and fixture. The volumes cover generator inputs only, not every
/// retained string: each summary keeps its own body/name/file copy,
/// `CallFact.text` repeats the generator body, and the candidate
/// index holds derived clones alongside per-test-distinct owner
/// strings, so the reported ratio is an input-only ratio, not a
/// bound on retained duplication in either direction. The go/no-go
/// judgment lives on #1924 with the measured numbers; this test
/// asserts measurement validity (completion, exact counts, pinned
/// volumes), not a gate threshold. The wall timer covers only the
/// indexed relate calls plus result consumption: query construction
/// is prebuilt outside it.
#[test]
fn classify_string_churn_profile_reports_volumes() -> Result<(), String> {
    use std::collections::HashSet;
    use std::time::Instant;

    const GROUPS: usize = 20;
    const PER_GROUP: usize = 10;
    const COUNT: usize = GROUPS * PER_GROUP;

    // Owned generator inputs: the volume source of truth.
    let mut files: Vec<String> = Vec::with_capacity(COUNT);
    let mut names: Vec<String> = Vec::with_capacity(COUNT);
    let mut bodies: Vec<String> = Vec::with_capacity(COUNT);
    let mut summaries = Vec::with_capacity(COUNT);
    for g in 0..GROUPS {
        for t in 0..PER_GROUP {
            let i = g * PER_GROUP + t;
            let file = format!("crates/ripr/tests/integration/area_{g:02}/checks_{g:02}.rs");
            let name = format!("check_{i:03}_behaves");
            let owner = format!("verify_{i:03}");
            let body = format!("assert!({owner}(input));");
            files.push(file.clone());
            names.push(name.clone());
            bodies.push(body.clone());
            let mut summary = test(&file, &name, &body);
            summary.calls = vec![CallFact {
                line: 1,
                name: owner,
                text: body.into(),
            }]
            .into();
            summaries.push(summary);
        }
    }
    let index_built = Instant::now();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: summaries,
        ..Default::default()
    });
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let index_elapsed = index_built.elapsed();

    // Relate every probe against its own owner. Query construction
    // (owner-name formatting, `FunctionSummary` and `Probe` builds)
    // happens once up front, outside every timer: the wall measurement
    // must cover only the indexed production path under test, not
    // harness formatting. The test-only indexed/full-scan parity check
    // rebuilds its candidate index and runs a full scan per call, so it
    // stays outside the timer, as does the candidate-evaluation count.
    // Each indexed evaluation runs the per-candidate string matching
    // (lowering, normalization, substring checks) that interning would
    // have to beat.
    let mut timed_queries = Vec::with_capacity(COUNT);
    for (i, expected) in names.iter().enumerate() {
        let owner_name = format!("verify_{i:03}");
        let owner = function("src/owners.rs", &owner_name);
        let probe = probe("src/owners.rs", &format!("{owner_name}(value)"));
        timed_queries.push((probe, owner, expected.clone()));
    }
    let mut candidate_evaluations = 0usize;
    let mut parity_own = 0usize;
    for (probe, owner, expected) in &timed_queries {
        candidate_evaluations += candidate_index
            .candidate_indices(probe, Some(owner), None, None)
            .len();
        let related = find_related_tests(probe, Some(owner), &index, true, None, None);
        if related.iter().any(|(test, _)| test.name == *expected) {
            parity_own += 1;
        }
    }
    let started = Instant::now();
    let mut related_own = 0usize;
    for (probe, owner, expected) in &timed_queries {
        let related = find_related_tests_with_candidate_index(
            probe,
            Some(owner),
            &index,
            true,
            None,
            None,
            &candidate_index,
        );
        if related.iter().any(|(test, _)| test.name == *expected) {
            related_own += 1;
        }
    }
    let elapsed = started.elapsed();

    // Generator-input volumes only. Summaries retain their own
    // body/name/file copies, `CallFact.text` repeats each generator
    // body, and the candidate index holds derived clones alongside
    // per-test-distinct owner strings, so these totals describe the
    // inputs, not the retained string volume (see the note above).
    let mut total_bytes: usize = 0;
    let mut unique: HashSet<&str> = HashSet::new();
    for part in files.iter().chain(names.iter()).chain(bodies.iter()) {
        total_bytes += part.len();
        unique.insert(part.as_str());
    }
    let unique_bytes: usize = unique.iter().map(|s| s.len()).sum();
    let unique_files: HashSet<&str> = files.iter().map(|file| file.as_str()).collect();

    if parity_own != COUNT {
        return Err(format!(
            "parity pass must relate every own test, got {parity_own}/{COUNT}"
        ));
    }
    if related_own != COUNT {
        return Err(format!(
            "indexed pass must relate every own test, got {related_own}/{COUNT}"
        ));
    }
    if unique_files.len() != GROUPS {
        return Err(format!(
            "fixture must span exactly {GROUPS} files, got {}",
            unique_files.len()
        ));
    }
    // Pinned generator-input volumes: the #1924 interning decision
    // rests on these exact totals (18,800 total bytes, 9,800 unique,
    // ratio 1.92). A fixture change that moves them must fail here and
    // force an explicit re-measurement plus a #1924 update, never pass
    // silently on a bare consistency check.
    const EXPECTED_TOTAL_BYTES: usize = 18_800;
    const EXPECTED_UNIQUE_BYTES: usize = 9_800;
    if total_bytes != EXPECTED_TOTAL_BYTES || unique_bytes != EXPECTED_UNIQUE_BYTES {
        return Err(format!(
            "generator-input volumes drifted: unique {unique_bytes} total {total_bytes}, \
                 expected unique {EXPECTED_UNIQUE_BYTES} total {EXPECTED_TOTAL_BYTES}; \
                 re-measure and update #1924 before re-pinning"
        ));
    }
    if candidate_evaluations == 0 {
        return Err("candidate index must select candidates".to_string());
    }
    // The trigram index must narrow matching to ~O(matches per probe),
    // not the full P×T scan: on this fixture each probe matches its own
    // test, so anything far above one evaluation per probe means the
    // narrowing regressed (and the #1924 interning premise would need a
    // re-measurement, since per-candidate string work scales with it).
    if candidate_evaluations > COUNT * 2 {
        return Err(format!(
            "candidate index must narrow matching, got {candidate_evaluations} evaluations for {COUNT} probes"
        ));
    }
    eprintln!(
        "ripr-churn-profile tests={COUNT} probes={COUNT} full_scan_opportunities={} \
             indexed_candidate_evaluations={candidate_evaluations} \
             generator_input_string_total_bytes={total_bytes} \
             generator_input_string_unique_bytes={unique_bytes} \
             generator_input_duplication_ratio={:.2} index_build_ms={} indexed_relate_wall_ms={}",
        COUNT * COUNT,
        total_bytes as f64 / unique_bytes as f64,
        index_elapsed.as_millis(),
        elapsed.as_millis()
    );
    Ok(())
}
