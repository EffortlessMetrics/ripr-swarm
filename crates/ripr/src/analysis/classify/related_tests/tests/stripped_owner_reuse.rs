use super::*;

fn computations() -> usize {
    STRIPPED_FILE_IMPORTS_COMPUTATIONS.with(|count| count.get())
}

fn reset_computations() {
    STRIPPED_FILE_IMPORTS_COMPUTATIONS.with(|count| count.set(0));
}

#[test]
fn owner_type_imports_reuse_source_without_reusing_the_name_query() {
    const SOURCE: &str = concat!(
        "use external::Owner;\n",
        "// use external::Hidden;\n",
        "const NOTE: &str = \"use external::Quoted;\";\n",
    );
    let mut index = RustIndex::default();
    with_source(&mut index, "src/lib.rs", SOURCE);
    with_source(&mut index, "tests/outside.rs", "use external::Ignored;\n");
    with_source(&mut index, "nested/src/lib.rs", "use external::Ignored;\n");
    let adjacency = adjacency_with("complete", &[], false);
    let prefixes = owned_prefixes(&["", "nested/"]);
    let names = ["Owner", "Other", "Hidden", "Quoted", "Ignored"];
    let query = |index: &RustIndex| {
        let context = edge_context(&adjacency, &prefixes, index);
        names.map(|name| {
            owner_crate_imports_type_name(&context, "Cargo.toml", Path::new("src/lib.rs"), name)
        })
    };

    reset_computations();
    let eager = query(&index);
    assert_eq!(eager, [true, false, false, false, false]);
    assert_eq!(
        eager,
        names.map(|name| {
            imports_type_name_from_another_crate(&strip_comments_and_strings(SOURCE), name)
        })
    );
    assert_eq!(computations(), names.len(), "each eager query strips");

    let scope = crate::analysis::syntax::run_memo::enter();
    reset_computations();
    for _ in 0..3 {
        assert_eq!(query(&index), eager);
    }
    assert_eq!(
        computations(),
        1,
        "only the eligible source is stripped, once for every name"
    );

    let changed = SOURCE.replace("external::Owner", "external::Other");
    with_source(&mut index, "src/lib.rs", &changed);
    let changed_answers = [false, true, false, false, false];
    assert_eq!(query(&index), changed_answers);
    assert_eq!(computations(), 2, "changed bytes cannot use the old strip");

    drop(scope);
    assert_eq!(query(&index), changed_answers);
    assert_eq!(
        computations(),
        2 + names.len(),
        "outside a scope recomputes"
    );
    let _next_scope = crate::analysis::syntax::run_memo::enter();
    reset_computations();
    assert_eq!(query(&index), changed_answers);
    assert_eq!(computations(), 1, "a new scope has no retained product");
}

#[test]
fn test_root_binding_reuses_source_with_fresh_name_and_body_checks() {
    const SOURCE: &str = concat!(
        "mod shadow {}\n",
        "// mod hidden {}\n",
        "const NOTE: &str = \"mod quoted {}\";\n",
        "#[test]\nfn observes() { assert_eq!(fixture::score(), 1); }\n",
    );
    const BODY: &str = "assert_eq!(fixture::score(), 1);";
    let mut index = RustIndex::default();
    with_source(&mut index, "tests/check.rs", SOURCE);
    let names = ["fixture", "shadow", "hidden", "quoted"];
    let query = |index: &RustIndex| {
        names.map(|name| {
            own_crate_name_unshadowed_in_test_crate_root(
                index,
                Path::new("tests/check.rs"),
                BODY,
                name,
            )
        })
    };

    reset_computations();
    let eager = query(&index);
    assert_eq!(eager, [true, false, true, true]);
    assert_eq!(computations(), names.len());
    let scope = crate::analysis::syntax::run_memo::enter();
    reset_computations();
    for _ in 0..3 {
        assert_eq!(query(&index), eager);
    }
    assert_eq!(computations(), 1, "each query keeps its own name check");
    assert!(!own_crate_name_unshadowed_in_test_crate_root(
        &index,
        Path::new("tests/check.rs"),
        "let fixture = 1; assert_eq!(fixture, 1);",
        "fixture",
    ));
    assert_eq!(computations(), 1, "body changes do not change file bytes");

    let changed = SOURCE.replace("mod shadow {}", "mod fixture {}");
    with_source(&mut index, "tests/check.rs", &changed);
    assert_eq!(query(&index), [false, true, true, true]);
    assert_eq!(computations(), 2);
    assert!(!own_crate_name_unshadowed_in_test_crate_root(
        &index,
        Path::new("tests/nested/child.rs"),
        BODY,
        "fixture",
    ));
    with_source(&mut index, "tests/check.rs", "include!(\"unknown.rs\");\n");
    assert_eq!(query(&index), [false; 4]);
    assert_eq!(
        computations(),
        2,
        "root and splice refusals precede stripping"
    );

    drop(scope);
    with_source(&mut index, "tests/check.rs", SOURCE);
    reset_computations();
    assert_eq!(query(&index), eager);
    assert_eq!(computations(), names.len());
}

#[test]
fn imported_library_prefix_reuses_source_with_fresh_entry_and_body_checks() {
    const SOURCE: &str = concat!(
        "use fixture::{score, alternate};\n",
        "const alternate: fn() -> u8 = || 2;\n",
        "// mod fixture {}\n",
        "#[test]\nfn observes() { assert_eq!(score(), 1); }\n",
    );
    let mut index = RustIndex::default();
    index.root_library_name = Some("fixture".to_string());
    with_source(
        &mut index,
        "src/lib.rs",
        "pub fn score() -> u8 { 1 }\npub fn alternate() -> u8 { 2 }\n",
    );
    with_source(&mut index, "tests/check.rs", SOURCE);
    let observed = test("tests/check.rs", "observes", "assert_eq!(score(), 1);");
    let score = function("src/lib.rs", "score");
    let alternate = function("src/lib.rs", "alternate");
    let query = |index: &RustIndex| {
        [&score, &alternate].map(|entry| {
            imported_own_crate_prefix_is_bound_to_the_library(index, &observed, entry, 1)
        })
    };

    reset_computations();
    let eager = query(&index);
    assert_eq!(eager, [true, false], "the local const refuses alternate");
    assert_eq!(computations(), 1, "the refusal precedes stripping");
    let scope = crate::analysis::syntax::run_memo::enter();
    reset_computations();
    for _ in 0..3 {
        assert_eq!(query(&index), eager);
    }
    assert_eq!(
        computations(),
        1,
        "the actual prefix owner shares its strip"
    );
    let mut rebound = observed.clone();
    rebound.body = "let fixture = (); assert_eq!(score(), 1);".into();
    assert!(!imported_own_crate_prefix_is_bound_to_the_library(
        &index, &rebound, &score, 1,
    ));
    assert_eq!(computations(), 1, "the body is checked on every call");

    let changed = SOURCE.replace("// mod fixture {}", "mod fixture {}");
    with_source(&mut index, "tests/check.rs", &changed);
    assert_eq!(query(&index), [false, false]);
    assert_eq!(
        computations(),
        2,
        "the same path with new bytes is rescanned"
    );
    index.root_library_name = Some("another_library".to_string());
    assert_eq!(
        query(&index),
        eager,
        "a different library keeps its own route"
    );
    assert_eq!(computations(), 2, "an unused library prefix needs no strip");

    drop(scope);
    index.root_library_name = Some("fixture".to_string());
    with_source(&mut index, "tests/check.rs", SOURCE);
    reset_computations();
    assert_eq!(query(&index), eager);
    assert_eq!(query(&index), eager);
    assert_eq!(
        computations(),
        2,
        "outside the scope each owner call strips"
    );
}
