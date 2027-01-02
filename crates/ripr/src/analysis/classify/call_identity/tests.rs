#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::*;
use crate::analysis::rust_index::summarize_file;

#[test]
fn the_local_binder_prefilter_admits_every_supported_pattern_spelling() {
    for body in [
        "let dt = |x: i32| x; dt(1);",
        "let mut dt = other; dt(1);",
        "let (a, dt) = (1, other); dt(a);",
        "let Pair { dt } = pair; dt(1);",
        "let Pair { callback: dt } = pair; dt(1);",
        "let [dt] = [other]; dt(1);",
        "let &dt = &other; dt(1);",
        "let apply = |dt: fn(i32) -> i32| dt(1);",
        "fn dt(x: i32) -> i32 { x } dt(1);",
    ] {
        assert!(spells_a_local_binder(body, "dt"), "{body}");
    }
    assert!(!spells_a_local_binder("assert_eq!(dt(1), 2);", "dt"));
    assert!(!spells_a_local_binder("let x = super::dt(1);", "dt"));
}

#[test]
fn std_impl_source_computes_each_trait_and_head_once() {
    let memos = CallIdentityMemos::default();
    let calls = std::cell::Cell::new(0);
    let ask = |trait_name: &str, head: &str, answer: bool| {
        memos.std_impl_source(trait_name, head, || {
            calls.set(calls.get() + 1);
            answer
        })
    };
    assert!(ask("Display", "Widget", true));
    // A repeat returns the stored answer without computing again, even
    // when the new closure would answer differently.
    assert!(ask("Display", "Widget", false));
    assert_eq!(calls.get(), 1);
    // Either half of the key changing is a separate question.
    assert!(!ask("Display", "Gadget", false));
    assert!(!ask("Debug", "Widget", false));
    assert_eq!(calls.get(), 3);
}

#[test]
fn a_non_ascii_qualifier_is_read_whole_without_slicing_inside_a_char() {
    assert_eq!(head_word("assert_eq!(crate::módulo"), "módulo");
    assert_eq!(
        qualifier_before("assert_eq!(crate::módulo::"),
        Some(strings(&["crate", "módulo"]))
    );
}

#[test]
fn a_name_inside_a_longer_non_ascii_identifier_is_not_a_call_of_it() {
    assert!(call_qualifiers("fn t() { assert_eq!(módulo(), 2); }", "dulo").is_empty());
    assert!(value_mentions("fn t() { let x = mó; }", "m").is_empty());
    assert!(!mentions_word("let x = módulo;", "dulo"));
    let index = index(&[(
        "src/lib.rs",
        "pub mod a {\n    pub fn dulo() -> u32 { 1 }\n    pub fn módulo() -> u32 { 2 }\n    \
             #[cfg(test)]\n    mod tests {\n        use super::*;\n        \
             #[test]\n        fn only_modulo() { assert_eq!(módulo(), 2); }\n        \
             #[test]\n        fn only_qualified_modulo() { assert_eq!(crate::a::módulo(), 2); }\n    }\n}\n\
             pub mod b {\n    pub fn dulo() -> u32 { 3 }\n}\n",
    )]);
    assert_ne!(
        settle(&index, "::a::dulo", "only_modulo"),
        Some(CallTarget::Owner)
    );
    assert_ne!(
        settle(&index, "::a::dulo", "only_qualified_modulo"),
        Some(CallTarget::Owner)
    );
}

#[test]
fn decomposed_identifiers_never_read_as_a_bare_call() {
    assert!(call_qualifiers("fn t() { assert_eq!(mo\u{301}dulo(), 2); }", "dulo").is_empty());
    assert!(call_qualifiers("fn t() { assert_eq!(x\u{203F}dulo(), 2); }", "dulo").is_empty());
}

fn settle_raw_named_owner(index: &RustIndex, test_name: &str) -> Option<CallTarget> {
    let owner = index.functions().iter().find(|function| {
        function.file == Path::new("src/lib.rs")
            && crate::analysis::syntax::unraw_identifier(&function.name) == "weight"
    })?;
    let test = index.tests().iter().find(|test| test.name == test_name)?;
    let identity = super::OwnerCallIdentity::new(owner, index.functions().iter(), index)?;
    Some(identity.resolve_test(test, index))
}

/// #19605: a raw-declared owner resolves plain bare calls through scope keys.
#[test]
fn raw_declared_owner_resolves_plain_bare_calls() {
    let lib = "\
pub fn r#weight(x: u32) -> u32 {
    x + 2
}

pub mod m {
    pub fn weight(x: u32) -> u32 {
        x + 1
    }
}
";
    // The fixture package is `modules` (see `index`): the owner test imports
    // the raw-declared root function by its plain name, the rival test the
    // same-named function of `m`.
    let owner_only =
        "use modules::weight;\n#[test]\nfn owner_only() {\n    assert_eq!(weight(4), 6);\n}\n";
    let with_rival =
        "use modules::m::weight;\n#[test]\nfn with_rival() {\n    assert_eq!(weight(4), 6);\n}\n";
    let index_owner = index(&[("src/lib.rs", lib), ("tests/owner.rs", owner_only)]);
    let index_rival = index(&[("src/lib.rs", lib), ("tests/rival.rs", with_rival)]);
    assert_eq!(
        settle_raw_named_owner(&index_owner, "owner_only"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle_raw_named_owner(&index_rival, "with_rival"),
        Some(CallTarget::Other)
    );
}

/// A raw identifier names the plain one (#14087): `r#render(..)` is a bare
/// call of `render`, and raw path segments read as their plain names.
#[test]
fn raw_identifier_calls_read_as_their_plain_names() {
    let crate_b = || Some(vec!["crate".to_string(), "b".to_string()]);
    assert_eq!(
        call_qualifiers("fn t() { assert_eq!(crate::b::r#render(2), 4); }", "render"),
        vec![crate_b()]
    );
    assert_eq!(
        call_qualifiers("fn t() { assert_eq!(crate::r#b::render(2), 4); }", "render"),
        vec![crate_b()]
    );
    assert_eq!(
        call_qualifiers("fn t() { assert_eq!(r#render(2), 4); }", "render"),
        vec![Some(Vec::new())]
    );
    // A raw owner name matches the plain spelling too.
    assert_eq!(
        call_qualifiers("fn t() { assert_eq!(render(2), 4); }", "r#render"),
        vec![Some(Vec::new())]
    );
    // The definition and a method call are still no calls.
    assert!(call_qualifiers("fn r#render(x: i32) -> i32 { x }", "render").is_empty());
    assert!(call_qualifiers("fn t() { x.r#render(2); }", "render").is_empty());
    // A raw identifier that only ends in the name is another identifier.
    assert!(call_qualifiers("fn t() { r#prerender(2); }", "render").is_empty());
}

#[test]
fn crate_path_names_the_local_module_only_in_an_integration_test_file() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let test_src = "mod lib_proptest {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 90 }\n}\n\n#[test]\nfn equality_boundary_discounts() {\n    assert_eq!(crate::lib_proptest::discounted_total(100, 100), 90);\n}\n";
    let withheld = |test_path: &str| {
        let index = index(&[("src/lib.rs", prod), (test_path, test_src)]);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs"));
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "equality_boundary_discounts");
        owner
            .zip(test)
            .map(|(owner, test)| test_calls_only_through_local_rival_module(&index, owner, test))
    };
    // Positive control: the integration crate root is the test file.
    assert_eq!(withheld("tests/boundary.rs"), Some(true));
    // `crate::` is the library root elsewhere: the production relation stays.
    assert_eq!(withheld("src/boundary.rs"), Some(false));
}

/// #14744 review: a body-level glob shadows the module's explicit rival
/// import, so the production call keeps its relation instead of being
/// demoted.
#[test]
fn a_body_glob_shadows_the_module_rival_import() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let tests = "mod local {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n}\nuse local::discounted_total;\n\n#[test]\nfn body_glob() {\n    use discount_lib::pricing::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    assert_eq!(
        withheld_local_rival(prod, tests, "body_glob"),
        Some(false),
        "a body glob of the production module shadows the module-level rival import"
    );
}

/// #22064: a body-local glob of the owner's dependency shadows a file-root
/// rival `fn`, so the production owner keeps its relation.
#[test]
fn a_body_glob_shadows_a_file_root_rival_function() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let tests = "fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n\n#[test]\nfn eq_boundary() {\n    use discount_lib::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    assert_eq!(
        withheld_local_rival(prod, tests, "eq_boundary"),
        Some(false),
        "a body glob of the dependency beats a file-root rival function"
    );
}

#[test]
fn a_body_glob_does_not_override_a_file_root_rival_from_a_nested_test_module() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let tests = "fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n\nmod tests {\n    use super::*;\n\n    #[test]\n    fn nested() {\n        assert_eq!(discounted_total(100, 100), 90);\n    }\n}\n";
    assert_eq!(
        withheld_local_rival(prod, tests, "nested"),
        Some(true),
        "#20795: `use super::*` reaches the file-root rival without a body glob override"
    );
}

#[test]
fn a_body_glob_over_an_unrelated_module_is_not_settled_here() {
    let prod = "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n\npub mod unrelated {\n    pub fn other() {}\n}\n";
    let tests = "fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n\n#[test]\nfn wrong_module() {\n    use discount_lib::unrelated::*;\n    assert_eq!(discounted_total(100, 100), 777);\n}\n";
    assert_eq!(
        withheld_local_rival(prod, tests, "wrong_module"),
        Some(false),
        "this reading cannot tell what a glob of another crate brings in"
    );
}

#[test]
fn two_body_globs_leave_a_file_root_rival_unsettled() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let tests = "fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n\n#[test]\nfn ambiguous() {\n    use discount_lib::*;\n    use other_dep::*;\n    assert_eq!(discounted_total(100, 100), 90);\n}\n";
    assert_eq!(
        withheld_local_rival(prod, tests, "ambiguous"),
        Some(false),
        "either glob may supply the name, so the test is not set aside"
    );
}

/// #14744 review: a `#[cfg(..)]` on a rival import decides whether it
/// binds. A definitely-disabled one binds nothing and an unevaluable one
/// is not settled, so either way a genuine production call keeps its
/// relation; `#[cfg(test)]` still binds the rival.
#[test]
fn a_cfg_decides_whether_a_rival_import_binds() {
    let prod =
        "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n";
    let rival = "mod local {\n    pub fn discounted_total(_a: i32, _t: i32) -> i32 { 777 }\n}\n";
    let case = |attribute: &str, name: &str| {
        format!(
            "{rival}{attribute}\nuse local::discounted_total;\n\n#[test]\nfn {name}() {{\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
        )
    };
    assert_eq!(
        withheld_local_rival(
            prod,
            &case("#[cfg(any())]", "disabled_rival"),
            "disabled_rival"
        ),
        Some(false),
        "a `#[cfg(any())]` rival import binds nothing"
    );
    assert_eq!(
        withheld_local_rival(
            prod,
            &case("#[cfg(feature = \"loud\")]", "feature_rival"),
            "feature_rival"
        ),
        Some(false),
        "an unevaluable cfg is not settled, so the production relation stays"
    );
    assert_eq!(
        withheld_local_rival(
            prod,
            &case("#[cfg(test)]", "cfg_test_rival"),
            "cfg_test_rival"
        ),
        Some(true),
        "`#[cfg(test)]` is enabled in a test file, so the rival import binds"
    );
    // The body-level shape of the same defect: an active production
    // import at file scope beside a disabled rival import in the test.
    let body_disabled = format!(
        "{rival}use discount_lib::discounted_total;\n\n#[test]\nfn body_disabled_rival() {{\n    #[cfg(any())] use local::discounted_total;\n    assert_eq!(discounted_total(100, 100), 90);\n}}\n"
    );
    assert_eq!(
        withheld_local_rival(prod, &body_disabled, "body_disabled_rival"),
        Some(false),
        "a disabled body rival import never shadows the production import"
    );
}

fn withheld_local_rival(prod: &str, test_source: &str, test_name: &str) -> Option<bool> {
    let files = [("src/lib.rs", prod), ("tests/boundary.rs", test_source)];
    let mut idx = index(&files);
    // The tests name the owner's crate `discount_lib`, as its manifest would.
    idx.package_names.insert("discount_lib".to_string());
    let owner = idx
        .functions()
        .iter()
        .find(|function| function.file == Path::new("src/lib.rs"))?;
    let test = idx.tests().iter().find(|test| test.name == test_name)?;
    Some(test_calls_only_through_local_rival_module(
        &idx, owner, test,
    ))
}

/// #13868: the memo key names the test body, so two same-named tests that
/// share one physical line (inline sibling modules) keep their own answer
/// whichever is asked first.
#[test]
fn same_line_sibling_tests_keep_their_own_local_rival_answer() {
    let prod = "pub fn score() -> i32 { 1 }\n";
    let tests = "mod a { pub fn score() -> i32 { 0 } #[test] fn t() { assert_eq!(crate::a::score(), 0); } } mod b { #[test] fn t() { assert_eq!(modules::score(), 1); } }\n";
    let files = [("src/lib.rs", prod), ("tests/edge.rs", tests)];
    let answers = |order: [usize; 2]| {
        let index = index(&files);
        let owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs"));
        let mut found = [None, None];
        if let Some(owner) = owner {
            let ts: Vec<&TestSummary> = index
                .tests()
                .iter()
                .filter(|test| test.file == Path::new("tests/edge.rs") && test.name == "t")
                .collect();
            assert_eq!(ts.len(), 2, "both same-line tests are indexed");
            assert_eq!(ts[0].start_line, ts[1].start_line);
            for slot in order {
                found[slot] = Some(test_calls_only_through_local_rival_module(
                    &index, owner, ts[slot],
                ));
            }
        }
        found
    };
    let forward = answers([0, 1]);
    let reverse = answers([1, 0]);
    assert_eq!(
        forward, reverse,
        "the answer never depends on the ask order"
    );
    assert_eq!(
        forward[0],
        Some(true),
        "the first test calls the local rival"
    );
    assert_eq!(
        forward[1],
        Some(false),
        "the second test keeps the owner relation"
    );
}

fn strings(segments: &[&str]) -> Vec<String> {
    segments.iter().map(|s| s.to_string()).collect()
}

fn index(files: &[(&str, &str)]) -> RustIndex {
    let mut index = RustIndex::default();
    index.package_names.insert("modules".to_string());
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    crate::analysis::facts::compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

/// What the test named `test_name` settles on for the owner whose
/// parser id ends with `owner_suffix`. `None` when the rule does not
/// apply (no rival) or a fixture item is missing.
fn settle(index: &RustIndex, owner_suffix: &str, test_name: &str) -> Option<CallTarget> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with(owner_suffix));
    assert!(owner.is_some(), "owner `{owner_suffix}` must be indexed");
    let owner = owner?;
    let test = index.tests().iter().find(|test| test.name == test_name);
    assert!(test.is_some(), "test `{test_name}` must be indexed");
    let identity = OwnerCallIdentity::new(owner, index.functions().iter(), index)?;
    Some(identity.resolve_test(test?, index))
}

/// [`settle`] for an owner that has no rival in its own crate (#9218): the
/// identity that settles a `crate::` path by the crate the calling file is in.
fn settle_solo(index: &RustIndex, owner_suffix: &str, test_name: &str) -> Option<CallTarget> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with(owner_suffix));
    assert!(owner.is_some(), "owner `{owner_suffix}` must be indexed");
    let test = index.tests().iter().find(|test| test.name == test_name);
    assert!(test.is_some(), "test `{test_name}` must be indexed");
    let identity = OwnerCallIdentity::new_with(owner?, index.functions().iter(), index, true)?;
    Some(identity.resolve_test(test?, index))
}

const RENDER_LIB: &str = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

pub mod c {
    pub use crate::a::render;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_two() {
        assert_eq!(b::render(2), 4);
    }

    #[test]
    fn crate_path_names_a() {
        assert_eq!(crate::a::render(1), 2);
    }

    #[test]
    fn reexport_path_is_unsettled() {
        assert_eq!(c::render(1), 2);
    }

    #[test]
    fn bare_call_bound_by_nothing() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod imported {
    use crate::a::render;

    #[test]
    fn imported_from_a() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod renamed {
    use crate::b::render as other;
    use crate::a::render as render;

    #[test]
    fn rename_to_the_same_name_keeps_the_path() {
        assert_eq!(render(1), 2);
        let _ = other(1);
    }
}

#[cfg(test)]
mod foreign {
    use super::*;

    #[test]
    fn foreign_namesake_path() {
        assert_eq!(other_dep::a::render(2), 3);
    }

    #[test]
    fn own_name_inside_the_library() {
        assert_eq!(modules::a::render(1), 2);
    }
}

#[cfg(test)]
mod aliased {
    use crate::b as a;
    use crate::a as picked;
    use crate::b;

    #[test]
    fn alias_to_rival() {
        assert_eq!(a::render(2), 4);
    }

    #[test]
    fn alias_to_owner() {
        assert_eq!(picked::render(1), 2);
    }

    #[test]
    fn imported_module_path() {
        assert_eq!(b::render(2), 4);
    }
}

#[cfg(test)]
mod blocks {
    use crate::b::render;

    #[test]
    fn block_import_does_not_reach_the_assert() {
        {
            use crate::a::render;
            let _ = render(1);
        }
        assert_eq!(render(2), 4);
    }

    #[test]
    fn top_level_import() {
        use crate::a::render;
        assert_eq!(render(1), 2);
    }

    #[test]
    fn mixed_owner_path_and_rival_bare() {
        let _ = crate::a::render(1);
        assert_eq!(render(2), 4);
    }

    #[test]
    fn block_alias_of_a_path_segment() {
        {
            use crate::b as a;
            let _ = a::render(2);
        }
        assert_eq!(crate::b::render(2), 4);
    }
}
";

/// #6292: a qualified call spells the module, so `b::render(2)` names
/// `b::render` and never the changed `a::render`.
#[test]
fn qualified_calls_settle_on_the_module_they_spell() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(&index, "::a::render", "doubles_two"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::b::render", "doubles_two"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::a::render", "crate_path_names_a"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::b::render", "crate_path_names_a"),
        Some(CallTarget::Other)
    );
    // A re-export path spells neither module: never a new grant, and
    // never a withdrawal either.
    assert_eq!(
        settle(&index, "::a::render", "reexport_path_is_unsettled"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::b::render", "reexport_path_is_unsettled"),
        Some(CallTarget::Unsettled)
    );
    // `use super::*` from a root that binds no `render` itself.
    assert_eq!(
        settle(&index, "::a::render", "bare_call_bound_by_nothing"),
        Some(CallTarget::Unsettled)
    );
}

/// The shared per-analysis identity is one instance per owner: the
/// related-test relation, the owner-return pin and the dependent-scope
/// check each ask for the same (owner, index) answer on every probe, so
/// a fresh construction per ask re-runs the whole-index layout scan and
/// re-parses every candidate test per probe (#7716, measured ~28 ms per
/// probe pair on a 20-package corpus). A mutant that rebuilds instead
/// of reusing fails the pointer identity below.
#[test]
fn shared_identity_is_one_instance_per_owner_per_index() -> Result<(), String> {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    let find_owner = |suffix: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(suffix))
            .cloned()
            .ok_or_else(|| format!("owner `{suffix}` must be indexed"))
    };
    let owner = find_owner("::a::render")?;
    let ok = || "two module-level rivals give an identity".to_string();
    let first = super::shared_owner_call_identity(&index, &owner).ok_or_else(ok)?;
    let second = super::shared_owner_call_identity(&index, &owner).ok_or_else(ok)?;
    assert!(
        std::sync::Arc::ptr_eq(&first, &second),
        "the second ask must return the memoized identity; rebuilding it \
             repeats the whole-index scan and every per-test parse per probe"
    );
    // Behavior parity: the shared instance settles a test exactly as a
    // fresh construction does — sharing never strengthens or weakens
    // the rule.
    let fresh = super::OwnerCallIdentity::new(&owner, index.functions().iter(), &index)
        .ok_or_else(|| "a fresh construction matches the shared one".to_string())?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "doubles_two")
        .ok_or_else(|| "the fixture test must be indexed".to_string())?;
    assert_eq!(
        first.resolve_test(test, &index),
        fresh.resolve_test(test, &index)
    );
    Ok(())
}

/// The whole-index shape answers (per-package `#[path]` remap flag and
/// crate layout) are computed in one pass and then shared across
/// packages and constructions. A mutant that rescans per construction
/// leaves the memo unpopulated and fails the map assertion below.
#[test]
fn identity_shapes_are_one_scan_per_index_shared_across_packages() -> Result<(), String> {
    let index = index(&[
        ("src/lib.rs", RENDER_LIB),
        (
            "crates/other/src/lib.rs",
            "pub mod a {\n    pub fn render(x: i32) -> i32 { x + 1 }\n}\n\npub mod b {\n    pub fn render(x: i32) -> i32 { x * 2 }\n}\n",
        ),
    ]);
    let find_owner = |prefix: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.id.0.starts_with(prefix) && function.name == "render")
            .cloned()
            .ok_or_else(|| format!("`{prefix}` render must be indexed"))
    };
    let root_owner = find_owner("src/lib.rs")?;
    let other_owner = find_owner("crates/other")?;
    let root_identity = super::shared_owner_call_identity(&index, &root_owner);
    let other_identity = super::shared_owner_call_identity(&index, &other_owner);
    let shapes = index.call_identity_memos.shapes.get().ok_or_else(|| {
        "the first identity construction must populate the shape memo".to_string()
    })?;
    assert_eq!(shapes.len(), 2, "one pass answers every package at once");
    let root_shape = shapes
        .get(&None)
        .ok_or_else(|| "the root package must be scanned".to_string())?;
    let other_shape = shapes
        .get(&Some("crates/other/".to_string()))
        .ok_or_else(|| "the other package must be scanned".to_string())?;
    assert!(!root_shape.remaps_module_paths);
    assert!(!other_shape.remaps_module_paths);
    // Two owners never share one identity instance.
    if let (Some(root), Some(other)) = (root_identity, other_identity) {
        assert!(!std::sync::Arc::ptr_eq(&root, &other));
    }
    Ok(())
}

/// A `tests/` remap that stays in its own directory cannot move an
/// owner's module path; every other `#[path]` shape keeps the rule off
/// (#12771).
#[test]
fn test_dir_path_attributes_stay_only_below_their_directory() {
    use super::path_attributes_stay_in_test_dir as stays;
    assert!(stays("mod rows;\n#[path = \"other/rows.rs\"]\nmod far;\n"));
    assert!(stays(
        "#[path = \"a.rs\"] mod a;\nmod b { #[path = \"c/d.rs\"] mod d; }\n"
    ));
    // No `#[path]` at all is not this shape.
    assert!(!stays("mod rows;\n"));
    for declined in [
        "#[path = \"../src/lib.rs\"] mod lib;",
        "#[path = \"other/../../src/x.rs\"] mod x;",
        "#[path = \"/abs/x.rs\"] mod x;",
        // A drive path, split so the local-context policy sees no literal one.
        concat!("#[path = \"C", ":/x.rs\"] mod x;"),
        "#[path = \"other\\\\x.rs\"] mod x;",
        "#[path = r\"x.rs\"] mod x;",
        "#[cfg_attr(unix, path = \"x.rs\")] mod x;",
        "#[r#path = \"x.rs\"] mod x;",
        "macro_rules! m { () => { #[path = \"x.rs\"] mod x; } }",
        "#[path = \"x.rs\"] mod x; fn broken(",
    ] {
        assert!(!stays(declined), "{declined}");
    }
}

/// Two same-named owners on one source line (inline sibling modules)
/// are distinct identities: the shared memo keys on the owner's parser
/// symbol id, never on (file, start_line), which both share (#7716
/// review). A (file, line) key made the second owner reuse the first's
/// identity, discarding the other owner's tests as rivals.
#[test]
fn shared_identity_distinguishes_same_line_same_name_owners() -> Result<(), String> {
    // `a::render` and `b::render` share one source line (and so one
    // (file, start_line)); `c::render` sits on its own line, which is
    // what lets `OwnerCallIdentity::new` build an identity for either
    // same-line owner at all. The shared memo keys on the owner's
    // symbol id: a (file, line) key handed `b::render` the identity
    // built for `a::render`, settling `b::render`'s tests as rivals
    // (#7716 review).
    let one_line = "mod a { pub fn render(x: i32) -> i32 { x + 1 } } mod b { pub fn render(x: i32) -> i32 { x * 2 } }

mod c { pub fn render(x: i32) -> i32 { x * 3 } }

#[cfg(test)]
mod tests { use super::b::render; #[test] fn doubles_two() { assert_eq!(render(2), 4); } }
";
    let index = index(&[("src/lib.rs", one_line)]);
    let find = |module: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(&format!("::{module}::render")))
            .cloned()
            .ok_or_else(|| format!("`{module}::render` must be indexed"))
    };
    let a = find("a")?;
    let b = find("b")?;
    let a_identity =
        super::shared_owner_call_identity(&index, &a).ok_or("identity for a::render")?;
    let b_identity =
        super::shared_owner_call_identity(&index, &b).ok_or("identity for b::render")?;
    assert!(
        !std::sync::Arc::ptr_eq(&a_identity, &b_identity),
        "same-line same-name owners are distinct definitions; sharing one              identity settles the other owner's tests as rivals"
    );
    // Behavior parity for the second owner against a fresh construction.
    let fresh_b = super::OwnerCallIdentity::new(&b, index.functions().iter(), &index)
        .ok_or("a fresh construction for b::render matches")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "doubles_two")
        .ok_or("the fixture test must be indexed")?;
    assert_eq!(
        b_identity.resolve_test(test, &index),
        fresh_b.resolve_test(test, &index)
    );
    Ok(())
}

/// #6544: a `use` that imports one rival settles a bare call on it.
#[test]
fn a_use_import_settles_a_bare_call() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(&index, "::a::render", "imported_from_a"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::b::render", "imported_from_a"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(
            &index,
            "::a::render",
            "rename_to_the_same_name_keeps_the_path"
        ),
        Some(CallTarget::Owner)
    );
}

const HEATERS: &str = "\
pub fn delay(warm: bool) -> u32 {
    if warm { 5 } else { 50 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_delay() {
        assert_eq!(delay(false), 50);
    }
}
";

/// #6537: a bare call in a sibling file's `mod tests` with `use
/// super::*` binds that file's own `delay`, not the changed one.
#[test]
fn a_bare_call_binds_its_own_files_definition_through_use_super_glob() {
    let coolers = HEATERS.replace("cold_delay", "warm_delay");
    let index = index(&[
        ("src/heaters.rs", HEATERS),
        ("src/coolers.rs", coolers.as_str()),
    ]);
    assert_eq!(
        settle(&index, "heaters.rs::delay", "cold_delay"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "heaters.rs::delay", "warm_delay"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "coolers.rs::delay", "warm_delay"),
        Some(CallTarget::Owner)
    );
}

/// An integration test reaches the library through the crate's name,
/// and an explicit import there settles on the module it names.
#[test]
fn integration_test_paths_through_the_crate_name_settle() {
    let tests = "\
use modules::a::render;

#[test]
fn from_outside() {
    assert_eq!(render(1), 2);
    assert_eq!(modules::b::render(2), 4);
}

#[test]
fn only_b_from_outside() {
    assert_eq!(modules::b::render(2), 4);
}
";
    let index = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
    assert_eq!(
        settle(&index, "::a::render", "from_outside"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::a::render", "only_b_from_outside"),
        Some(CallTarget::Other)
    );
}

/// No rival, no rule: the identity applies only among same-named
/// module-level functions of one package.
#[test]
fn a_unique_or_method_owner_has_no_identity() {
    let index = index(&[(
        "src/lib.rs",
        "pub fn solo() -> u32 { 1 }\npub struct S;\nimpl S { pub fn render(&self) -> u32 { 2 } }\npub fn render() -> u32 { 3 }\n",
    )]);
    let solo = index.functions().iter().find(|f| f.name == "solo");
    assert!(solo.is_some());
    assert!(
        solo.and_then(|owner| OwnerCallIdentity::new(owner, index.functions().iter(), &index))
            .is_none()
    );
    let free_render = index
        .functions()
        .iter()
        .find(|f| f.name == "render" && f.item.container == FunctionContainer::Free);
    assert!(free_render.is_some());
    assert!(
        free_render
            .and_then(|owner| OwnerCallIdentity::new(owner, index.functions().iter(), &index))
            .is_none(),
        "an inherent method is no module-level rival"
    );
}

/// Review finding 1: a leading segment is stripped only when it is
/// `crate`/`self`/`super` or a name of the owner's own crate. A
/// dependency's `other_dep::a::render` is not the local `a::render`,
/// and the library cannot name itself by its crate name.
#[test]
fn a_foreign_crate_namesake_path_is_unsettled() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(&index, "::a::render", "foreign_namesake_path"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::b::render", "foreign_namesake_path"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::a::render", "own_name_inside_the_library"),
        Some(CallTarget::Unsettled)
    );
}

/// Review finding 1, positive and foreign control from an integration
/// test: the own crate's name anchors the path; another crate's does not.
#[test]
fn an_own_crate_name_path_settles_and_a_foreign_one_does_not() {
    let tests = "\
#[test]
fn own_crate() {
    assert_eq!(modules::a::render(1), 2);
}

#[test]
fn other_crate() {
    assert_eq!(other_dep::a::render(1), 2);
}
";
    let index = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
    assert_eq!(
        settle(&index, "::a::render", "own_crate"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::b::render", "own_crate"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::a::render", "other_crate"),
        Some(CallTarget::Unsettled)
    );
}

/// A `use <own crate>::*;` at the top of an integration test is the
/// usual spelling. It must not hide which module a qualified call names:
/// the glob brings in only the crate's own modules, and the crate's name
/// still anchors a fully spelled path beside it. A glob of a dependency,
/// or an unrelated module, keeps the call unsettled.
#[test]
fn an_own_crate_glob_does_not_hide_a_qualified_call() {
    let tests = "\
use modules::*;

#[test]
fn glob_module_path() {
    assert_eq!(b::render(1), 2);
}

#[test]
fn glob_crate_path() {
    assert_eq!(modules::b::render(1), 2);
}

#[test]
fn glob_owner_module_path() {
    assert_eq!(a::render(1), 2);
}

#[test]
fn glob_unknown_first_segment() {
    assert_eq!(other_dep::a::render(1), 2);
}
";
    let own = index(&[("src/lib.rs", RENDER_LIB), ("tests/api.rs", tests)]);
    for test in ["glob_module_path", "glob_crate_path"] {
        assert_eq!(settle(&own, "::a::render", test), Some(CallTarget::Other));
        assert_eq!(settle(&own, "::b::render", test), Some(CallTarget::Owner));
    }
    assert_eq!(
        settle(&own, "::a::render", "glob_owner_module_path"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&own, "::a::render", "glob_unknown_first_segment"),
        Some(CallTarget::Unsettled)
    );
    let dependency_glob = "\
use other_dep::*;

#[test]
fn foreign_glob() {
    assert_eq!(b::render(1), 2);
}
";
    let foreign = index(&[
        ("src/lib.rs", RENDER_LIB),
        ("tests/api.rs", dependency_glob),
    ]);
    assert_eq!(
        settle(&foreign, "::a::render", "foreign_glob"),
        Some(CallTarget::Unsettled),
        "`b` may come from the dependency's glob"
    );
}

/// Review finding 2: the first segment of a qualified call is resolved
/// through a `use .. as X` or `use path::X` that binds it.
#[test]
fn a_qualified_call_resolves_through_a_module_alias() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(&index, "::a::render", "alias_to_rival"),
        Some(CallTarget::Other),
        "`use crate::b as a;` makes `a::render` b's"
    );
    assert_eq!(
        settle(&index, "::b::render", "alias_to_rival"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::a::render", "alias_to_owner"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::b::render", "alias_to_owner"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::b::render", "imported_module_path"),
        Some(CallTarget::Owner)
    );
}

/// Review finding 3: a `use` in a nested block binds only in that block,
/// so it settles no bare or qualified call of the name in the test; the
/// same import at the body's top level does (control).
#[test]
fn a_block_local_binding_leaves_the_test_unsettled() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(
            &index,
            "::a::render",
            "block_import_does_not_reach_the_assert"
        ),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(
            &index,
            "::b::render",
            "block_import_does_not_reach_the_assert"
        ),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::a::render", "top_level_import"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::b::render", "top_level_import"),
        Some(CallTarget::Other)
    );
    // `crate::b::render` settles on b; the block's `a::render` alias
    // leaves its own call unsettled, never the owner's.
    assert_eq!(
        settle(&index, "::a::render", "block_alias_of_a_path_segment"),
        Some(CallTarget::Unsettled)
    );
}

/// Review finding 4 support: one asserted call is resolved on its own
/// spelling, not by what the test's other calls settle on.
#[test]
fn resolve_call_settles_one_spelled_call() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with("::a::render"));
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "block_alias_of_a_path_segment");
    assert!(owner.is_some() && test.is_some());
    let (Some(owner), Some(test)) = (owner, test) else {
        return;
    };
    let identity = OwnerCallIdentity::new(owner, index.functions().iter(), &index);
    assert!(identity.is_some());
    let Some(identity) = identity else { return };
    assert_eq!(
        identity.resolve_call(test, &index, &strings(&["crate", "b"])),
        CallTarget::Other
    );
    assert_eq!(
        identity.resolve_call(test, &index, &strings(&["crate", "a"])),
        CallTarget::Owner
    );
    assert_eq!(
        identity.resolve_call(test, &index, &strings(&["a"])),
        CallTarget::Unsettled,
        "the block-local alias of `a` leaves `a::render` unsettled"
    );
}

/// Review finding 4: with `use crate::b::render;`, a test that also
/// calls `crate::a::render(1)` settles on the owner as a whole (coarse
/// related-test selection), but its asserted bare `render(2)` is b's.
#[test]
fn a_mixed_test_settles_coarsely_on_the_owner_but_its_bare_call_on_the_rival() {
    let index = index(&[("src/lib.rs", RENDER_LIB)]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with("::a::render"));
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "mixed_owner_path_and_rival_bare");
    assert!(owner.is_some() && test.is_some());
    let (Some(owner), Some(test)) = (owner, test) else {
        return;
    };
    let identity = OwnerCallIdentity::new(owner, index.functions().iter(), &index);
    assert!(identity.is_some());
    let Some(identity) = identity else { return };
    assert_eq!(identity.resolve_test(test, &index), CallTarget::Owner);
    assert_eq!(identity.resolve_call(test, &index, &[]), CallTarget::Other);
    assert_eq!(
        identity.resolve_call(test, &index, &strings(&["crate", "a"])),
        CallTarget::Owner
    );
}

/// A `#[path]` remap anywhere in the package may move a module file, so
/// the physical layout is no module path and the rule switches off.
#[test]
fn a_path_remapped_package_has_no_identity() {
    let remapped = format!("{RENDER_LIB}\n#[path = \"elsewhere.rs\"]\nmod moved;\n");
    let index_remapped = index(&[("src/lib.rs", remapped.as_str())]);
    assert_eq!(settle(&index_remapped, "::a::render", "doubles_two"), None);
    let index_plain = index(&[("src/lib.rs", RENDER_LIB)]);
    assert_eq!(
        settle(&index_plain, "::a::render", "doubles_two"),
        Some(CallTarget::Other)
    );
    assert!(has_path_attribute("#[path = \"x.rs\"]\nmod x;"));
    assert!(has_path_attribute(
        "#[cfg_attr(test, path = \"y.rs\")]\nmod y;"
    ));
    assert!(!has_path_attribute("fn f() { let path = 1; }"));
    assert!(!has_path_attribute("#[doc = \"x\"]\n#[cfg(test)]\nmod z;"));
}

/// #23145: `path` as an argument of another attribute names no module file.
#[test]
fn only_the_path_attribute_moves_a_module() {
    for source in [
        "#[path = \"x.rs\"] mod x;",
        "# [ r#path = \"x.rs\" ] mod x;",
        "#![path = \"x.rs\"]",
        "#[path=$file] mod x;",
        "#[cfg_attr(unix, path = \"x.rs\")] mod x;",
        "#[cfg_attr(unix, allow(unused), path = \"x.rs\")] mod x;",
        "#[cfg_attr(unix, cfg_attr(test, path = \"x.rs\"))] mod x;",
        "#[path/* c */= \"x.rs\"] mod x;",
        "#[path // c\n = \"x.rs\"] mod x;",
        "#[cfg_attr(feature = \"a]\", path = \"x.rs\")] mod x;",
        "#[r#cfg_attr(unix, path = \"x.rs\")] mod x;",
        "#[cfg_attr(unix, r#cfg_attr(test, path = \"x.rs\"))] mod x;",
        "#[unsafe(path = \"x.rs\")] mod x;",
        "#[cfg_attr(unix, unsafe(path = \"x.rs\"))] mod x;",
        "#[/* moved */ path = \"x.rs\"] mod x;",
        "#[$name(path = \"x.rs\")] mod x;",
    ] {
        assert!(has_path_attribute(source), "{source}");
    }
    for source in [
        "#[utoipa::path(get, path = \"/pets\")]\nfn pets() {}",
        "#[path(get, path = \"/pets\")]\nfn pets() {}",
        "#[template(path = \"x.html\")]\nstruct X;",
        "#[cfg_attr(feature = \"docs\", utoipa::path(get, path = \"/pets\"))]\nfn pets() {}",
        "#[oai(path = \"/pets\", method = \"get\")]\nfn pets() {}",
    ] {
        assert!(!has_path_attribute(source), "{source}");
    }
}

const PAIR_ROOT: &str = "\
#[cfg(feature = \"parking_lot\")]
#[path = \"imp_pl.rs\"]
mod imp;
#[cfg(not(feature = \"parking_lot\"))]
#[path = \"imp_std.rs\"]
mod imp;
";
const PAIR_STD: &str = "\
pub(crate) fn wait(x: u32) -> u32 {
    x + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn std_wait() {
        assert_eq!(super::wait(1), 2);
    }
}
";
const PAIR_PL: &str = "\
pub(crate) fn wait(x: u32) -> u32 {
    x + 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn pl_wait() {
        assert_eq!(super::wait(1), 3);
    }
}
";

fn pair_index(root: &str) -> RustIndex {
    index(&[
        ("src/lib.rs", root),
        ("src/imp_std.rs", PAIR_STD),
        ("src/imp_pl.rs", PAIR_PL),
    ])
}

/// #8999: a `#[path]` that only picks between `#[cfg(P)]` and
/// `#[cfg(not(P))]` files of one module keeps the identity on, so a test
/// of the other alternative's own `wait` does not settle on the owner,
/// and the owner's own test still does.
#[test]
fn a_cfg_exclusive_path_pair_tells_the_alternatives_apart() {
    let index = pair_index(PAIR_ROOT);
    assert_eq!(
        settle(&index, "imp_std.rs::wait", "pl_wait"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "imp_std.rs::wait", "std_wait"),
        Some(CallTarget::Owner)
    );
}

/// Fail-closed controls: every deviation from a plain complementary pair
/// keeps the `#[path]` switch-off.
#[test]
fn other_path_shapes_keep_the_identity_off() {
    let not_complementary =
        PAIR_ROOT.replace("not(feature = \"parking_lot\")", "feature = \"std\"");
    let test_pair = PAIR_ROOT.replace("feature = \"parking_lot\"", "test");
    let cfg_attr = PAIR_ROOT.replace(
        "#[path = \"imp_pl.rs\"]",
        "#[cfg_attr(unix, path = \"imp_pl.rs\")]",
    );
    let third = format!("{PAIR_ROOT}#[path = \"elsewhere.rs\"]\nmod moved;\n");
    let inline = format!("{PAIR_ROOT}mod nested {{\n    #[path = \"x.rs\"]\n    mod x;\n}}\n");
    let ungated = PAIR_ROOT.replace("#[cfg(feature = \"parking_lot\")]\n", "");
    let macro_remap =
        format!("{PAIR_ROOT}cfg_if! {{ if #[cfg(unix)] {{ #[path = \"a.rs\"] mod sys; }} }}\n");
    for (label, root) in [
        ("not complementary", not_complementary),
        ("cfg(test) pair", test_pair),
        ("cfg_attr path", cfg_attr),
        ("third remap", third),
        ("nested path", inline),
        ("ungated half", ungated),
        ("macro token-tree path", macro_remap),
    ] {
        let index = pair_index(&root);
        assert_eq!(
            settle(&index, "imp_std.rs::wait", "pl_wait"),
            None,
            "{label}"
        );
    }
}

const SPLIT_A: &str = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n";

const SPLIT_B: &str = "\
pub fn render(x: i32) -> i32 {
    x * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_owner_as_value() {
        let v: Vec<i32> = [1, 2].iter().copied().map(crate::a::render).collect();
        assert_eq!(render(3), 6);
        assert_eq!(v, [2, 3]);
    }

    #[test]
    fn renamed_owner_import() {
        use crate::a::render as fast;
        assert_eq!(fast(2), render(2) - 1);
    }

    #[test]
    fn block_renamed_owner_import() {
        {
            use crate::a::render as fast;
            let _ = fast(1);
        }
        assert_eq!(render(2), 4);
    }

    #[test]
    fn bare_value_mention() {
        let f: fn(i32) -> i32 = render;
        assert_eq!(f(2), render(2));
    }

    #[test]
    fn rival_only_value_and_rename() {
        use crate::b::render as twice;
        let v: Vec<i32> = [1].iter().copied().map(crate::b::render).collect();
        assert_eq!(twice(2), render(2));
        assert_eq!(v, [2]);
    }
}

#[cfg(test)]
mod renamed_in_module {
    use super::*;
    use crate::a::render as fast;

    #[test]
    fn module_renamed_owner_import() {
        assert_eq!(fast(2), render(2) - 1);
    }
}
";

/// Review gap 1: a test that reaches the owner without spelling a call
/// of its name (a function value, a renaming import at the body, block
/// or module level) is unsettled, not settled on the rival; it is never
/// credited to the owner either. A test that only reaches the rival by
/// value and rename stays `Other` (control).
#[test]
fn reaching_the_owner_without_a_spelled_call_is_unsettled() {
    let index = index(&[("src/a.rs", SPLIT_A), ("src/b.rs", SPLIT_B)]);
    for test in [
        "passes_owner_as_value",
        "renamed_owner_import",
        "block_renamed_owner_import",
        "module_renamed_owner_import",
    ] {
        assert_eq!(
            settle(&index, "a.rs::render", test),
            Some(CallTarget::Unsettled),
            "{test} may reach a::render without a spelled call"
        );
    }
    assert_eq!(
        settle(&index, "b.rs::render", "passes_owner_as_value"),
        Some(CallTarget::Owner),
        "the bare `render(3)` is b's own"
    );
    assert_eq!(
        settle(&index, "a.rs::render", "rival_only_value_and_rename"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "a.rs::render", "bare_value_mention"),
        Some(CallTarget::Other),
        "a bare value `render` is resolved like a bare call: b's own"
    );
    assert_eq!(
        settle(&index, "b.rs::render", "rival_only_value_and_rename"),
        Some(CallTarget::Owner)
    );
}

const NESTED_FN_LIB: &str = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

#[cfg(test)]
mod tests {
    use crate::b::render;

    #[test]
    fn helper_imports_a() {
        fn via_a(x: i32) -> i32 {
            use crate::a::render;
            render(x)
        }
        assert_eq!(via_a(1), 2);
    }

    #[test]
    fn plain_b() {
        assert_eq!(render(2), 4);
    }
}
";

/// Review gap 2: a nested fn's own `use` binds only in that fn while
/// its calls are in the test's text, so the bare `render(x)` is
/// unsettled for both definitions, never settled by the module's
/// `use crate::b::render`. Without the nested fn, the module import
/// settles the call (control).
#[test]
fn a_nested_fn_import_leaves_the_test_unsettled() {
    let index = index(&[("src/lib.rs", NESTED_FN_LIB)]);
    assert_eq!(
        settle(&index, "::a::render", "helper_imports_a"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::b::render", "helper_imports_a"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::a::render", "plain_b"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::b::render", "plain_b"),
        Some(CallTarget::Owner)
    );
}

/// Review gap 3: `crate::a::render` in another package's library names
/// that package's `a`, not the owner's: unsettled both ways. The same
/// spelling inside the owner's package settles (control).
#[test]
fn crate_paths_in_another_package_are_unsettled() {
    let other = "\
#[cfg(test)]
mod tests {
    #[test]
    fn other_package_a() {
        assert_eq!(crate::a::render(1), 2);
    }

    #[test]
    fn other_package_b() {
        assert_eq!(crate::b::render(2), 4);
    }
}
";
    let index = index(&[
        ("crates/x/src/lib.rs", RENDER_LIB),
        ("crates/y/src/lib.rs", other),
    ]);
    assert_eq!(
        settle(&index, "::a::render", "other_package_a"),
        Some(CallTarget::Unsettled),
        "never owner credit from another package's `crate::a`"
    );
    assert_eq!(
        settle(&index, "::a::render", "other_package_b"),
        Some(CallTarget::Unsettled),
        "never dropped on another package's `crate::b`"
    );
    assert_eq!(
        settle(&index, "::a::render", "crate_path_names_a"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "::a::render", "doubles_two"),
        Some(CallTarget::Other)
    );
}

/// Review gap 4: an unplaced rival matches every module, so a module
/// that matches no placed definition is `Any` (unsettled), not a set
/// holding only the unplaced rival (`Other`).
#[test]
fn a_module_matching_no_placed_definition_is_unsettled() {
    let identity = OwnerCallIdentity {
        name: "render".to_string(),
        owner_crate: Some("lib".to_string()),
        layout: CrateLayout::default(),
        owner_file: PathBuf::from("src/lib.rs"),
        owner_package: None,
        definitions: vec![Some(strings(&["a"])), Some(strings(&["b"])), None],
        memo: Mutex::new(BTreeMap::new()),
    };
    let target =
        |module: &[&str]| identity.target_of(&identity.matches_module(Some(strings(module))));
    assert_eq!(target(&["c"]), CallTarget::Unsettled);
    assert_eq!(
        target(&["a"]),
        CallTarget::Unsettled,
        "the unplaced rival competes"
    );
    assert_eq!(target(&["b"]), CallTarget::Other);
    assert!(matches!(
        identity.matches_module(Some(strings(&["c"]))),
        Matches::Any
    ));
}

#[test]
fn value_mentions_skip_calls_uses_fields_and_definitions() {
    let body = "fn t() {\n    use crate::a::render;\n    render(1);\n    \
                    let f = crate::b::render;\n    x.render;\n    render!(2);\n    \
                    S { render: 3 };\n    render::helper();\n    let render = 4;\n    \
                    [render];\n    // c::render\n}";
    assert_eq!(
        value_mentions(body, "render"),
        vec![Some(strings(&["crate", "b"])), Some(Vec::new())]
    );
    assert_eq!(
        value_mentions("fn t() { assert!(f != a::render); }", "render"),
        vec![Some(strings(&["a"]))]
    );
    assert_eq!(
        value_mentions("fn t() { assert!(a::render != f); }", "render"),
        vec![Some(strings(&["a"]))]
    );
    assert!(mentions_word("let x = fast(1);", "fast"));
    assert!(!mentions_word("let x = faster(1); // fast", "fast"));
}

#[test]
fn call_qualifiers_read_bare_qualified_method_and_definition_spellings() {
    let body = "fn t() {\n    assert_eq!(b::render(2), 4);\n    render(1);\n    \
                    crate::a :: render(3);\n    x.render(4);\n    \
                    <T as R>::render(5);\n    // c::render(6)\n    let r = rendering(7);\n}";
    assert_eq!(
        call_qualifiers(body, "render"),
        vec![
            Some(strings(&["b"])),
            Some(Vec::new()),
            Some(strings(&["crate", "a"])),
            None,
        ]
    );
    assert!(call_qualifiers("fn render() { }", "render").is_empty());
}

#[test]
fn file_module_segments_follow_the_crate_layout() {
    assert_eq!(file_module_segments(Path::new("src/lib.rs")), Some(vec![]));
    assert_eq!(
        file_module_segments(Path::new("crates/x/src/a/mod.rs")),
        Some(strings(&["a"]))
    );
    assert_eq!(
        file_module_segments(Path::new("src/a/b.rs")),
        Some(strings(&["a", "b"]))
    );
    assert_eq!(
        file_module_segments(Path::new("src/bin/tool.rs")),
        Some(vec![])
    );
    assert_eq!(
        file_module_segments(Path::new("tests/api.rs")),
        Some(vec![])
    );
    assert_eq!(
        file_module_segments(Path::new("tests/common/mod.rs")),
        Some(strings(&["common"]))
    );
    assert_eq!(
        file_module_segments(Path::new("src/bin/tool/main.rs")),
        Some(vec![])
    );
    assert_eq!(
        file_module_segments(Path::new("src/bin/tool/fmt.rs")),
        Some(strings(&["fmt"]))
    );
    assert_eq!(
        file_module_segments(Path::new("src/bin/tool/fmt/mod.rs")),
        Some(strings(&["fmt"]))
    );
    assert_eq!(
        file_module_segments(Path::new("src/bin/tool/fmt/main.rs")),
        Some(strings(&["fmt", "main"]))
    );
    assert_eq!(file_module_segments(Path::new("build.rs")), None);
}

const BIN_LIB: &str = "pub mod util;\n\npub fn render(x: i32) -> i32 {\n    x + 1\n}\n";
const BIN_UTIL: &str = "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n";
const BIN_MAIN: &str = "mod shell;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {}\n";
const BIN_SHELL: &str = "\
pub fn render(x: i32) -> i32 {
    x * 2
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_root_render() {
        assert_eq!(crate::render(2), 1);
    }

    #[test]
    fn binary_shell_render() {
        assert_eq!(crate::shell::render(2), 4);
    }
}
";

/// #7576 part 1: `src/shell.rs` is declared by `src/main.rs`, so it is the
/// binary's module. Its `crate::render` names `src/main.rs`'s `render`,
/// never the library's, and its `render` is a rival of the binary root's
/// `render` only.
#[test]
fn binary_owned_modules_compose_into_the_binary() {
    let index = index(&[
        ("src/lib.rs", BIN_LIB),
        ("src/util.rs", BIN_UTIL),
        ("src/main.rs", BIN_MAIN),
        ("src/shell.rs", BIN_SHELL),
    ]);
    let lib_owner = index
        .functions()
        .iter()
        .find(|function| function.file == Path::new("src/lib.rs"));
    assert!(lib_owner.is_some(), "the library's render must be indexed");
    let Some(lib_owner) = lib_owner else {
        return;
    };
    let identity = OwnerCallIdentity::new(lib_owner, index.functions().iter(), &index);
    assert!(identity.is_some(), "the library's render has util's rival");
    let Some(identity) = identity else {
        return;
    };
    let test = |name: &str| index.tests().iter().find(|test| test.name == name);
    assert!(test("binary_root_render").is_some());
    let Some(root_test) = test("binary_root_render") else {
        return;
    };
    assert_eq!(
        identity.resolve_test(root_test, &index),
        CallTarget::Unsettled,
        "the binary's `crate::render` is never the library's render"
    );
    assert_eq!(identity.definitions.len(), 2, "shell's render is no rival");

    let main_owner = index
        .functions()
        .iter()
        .find(|function| function.file == Path::new("src/main.rs") && function.name == "render");
    assert!(
        main_owner.is_some(),
        "the binary root's render must be indexed"
    );
    let Some(main_owner) = main_owner else {
        return;
    };
    let identity = OwnerCallIdentity::new(main_owner, index.functions().iter(), &index);
    assert!(
        identity.is_some(),
        "the binary root's render has shell's rival"
    );
    let Some(identity) = identity else {
        return;
    };
    assert_eq!(identity.resolve_test(root_test, &index), CallTarget::Owner);
    assert!(test("binary_shell_render").is_some());
    let Some(cli_test) = test("binary_shell_render") else {
        return;
    };
    assert_eq!(identity.resolve_test(cli_test, &index), CallTarget::Other);
}

/// A module both roots declare, or one whose root `include!`s more, has
/// no settled crate: the rule switches off for its definitions.
#[test]
fn a_module_both_roots_declare_switches_the_rule_off() {
    let shared_lib = format!("pub mod shell;\n{BIN_LIB}");
    let shared = index(&[
        ("src/lib.rs", shared_lib.as_str()),
        ("src/util.rs", BIN_UTIL),
        ("src/main.rs", BIN_MAIN),
        ("src/shell.rs", BIN_SHELL),
    ]);
    // The library's render has util's rival; shell's render may be either
    // crate's, so the rule switches off.
    assert!(identity_for(&shared, "src/lib.rs").is_none());
    // Neither root declares `shell`: an orphan has no settled crate either.
    let orphan = index(&[
        ("src/lib.rs", BIN_LIB),
        ("src/util.rs", BIN_UTIL),
        ("src/main.rs", "fn main() {}\n"),
        ("src/shell.rs", BIN_SHELL),
    ]);
    assert!(identity_for(&orphan, "src/lib.rs").is_none());
    // An item-position macro in a root may declare any module.
    let macro_main = format!("cfg_if::cfg_if! {{ if #[cfg(unix)] {{ mod shell; }} }}\n{BIN_MAIN}");
    let macro_root = index(&[
        ("src/lib.rs", BIN_LIB),
        ("src/util.rs", BIN_UTIL),
        ("src/main.rs", macro_main.as_str()),
        ("src/shell.rs", BIN_SHELL),
    ]);
    assert!(identity_for(&macro_root, "src/lib.rs").is_none());
    assert_eq!(
        declared_first_segments("mod a;\nmod b { mod c; }\n"),
        Some(["a", "b"].iter().map(|name| name.to_string()).collect())
    );
    assert_eq!(
        declared_first_segments("include!(\"mods.rs\");\nmod a;\n"),
        None
    );
}

/// The first `render` in `file`'s identity, `None` when the rule is off.
fn identity_for(index: &RustIndex, file: &str) -> Option<OwnerCallIdentity> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.file == Path::new(file) && function.name == "render");
    assert!(owner.is_some(), "a render in `{file}` must be indexed");
    OwnerCallIdentity::new(owner?, index.functions().iter(), index)
}

/// A body macro in `fn main` (`log::info!`) cannot declare a crate-level
/// module, so the roots still settle which crate `shell` is in; an
/// integration test never names the binary's crate, so its
/// `modules::render` stays unsettled for the binary root's render.
#[test]
fn a_body_macro_in_main_keeps_the_split_and_tests_never_name_the_binary() {
    let logged_main = "mod shell;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {\n    log::info!(\"start\");\n}\n";
    let api = "#[test]\nfn api_render() {\n    assert_eq!(modules::render(2), 1);\n}\n";
    let index = index(&[
        ("src/lib.rs", BIN_LIB),
        ("src/util.rs", BIN_UTIL),
        ("src/main.rs", logged_main),
        ("src/shell.rs", BIN_SHELL),
        ("tests/api.rs", api),
    ]);
    let identity = identity_for(&index, "src/main.rs");
    assert!(
        identity.is_some(),
        "shell's render is the binary root's rival"
    );
    let Some(identity) = identity else {
        return;
    };
    let test = index.tests().iter().find(|test| test.name == "api_render");
    assert!(test.is_some());
    let Some(test) = test else {
        return;
    };
    assert_eq!(identity.resolve_test(test, &index), CallTarget::Unsettled);
    let lib = identity_for(&index, "src/lib.rs");
    assert!(lib.is_some(), "the library's render has util's rival");
    if let Some(lib) = lib {
        assert_eq!(lib.resolve_test(test, &index), CallTarget::Owner);
    }
}

/// A package with `src/main.rs` and no `src/lib.rs` composes its `src/`
/// modules into the binary: the root's `render` and `shell`'s are
/// rivals, so `crate::render` from `shell`'s tests settles on the root.
#[test]
fn a_binary_only_package_composes_its_modules_into_the_binary() {
    let index = index(&[("src/main.rs", BIN_MAIN), ("src/shell.rs", BIN_SHELL)]);
    let identity = identity_for(&index, "src/main.rs");
    assert!(identity.is_some(), "shell's render is the root's rival");
    let Some(identity) = identity else {
        return;
    };
    let test = |name: &str| index.tests().iter().find(|test| test.name == name);
    assert!(test("binary_root_render").is_some());
    assert!(test("binary_shell_render").is_some());
    let (Some(root_test), Some(shell_test)) =
        (test("binary_root_render"), test("binary_shell_render"))
    else {
        return;
    };
    assert_eq!(identity.resolve_test(root_test, &index), CallTarget::Owner);
    assert_eq!(identity.resolve_test(shell_test, &index), CallTarget::Other);
}

/// A `src/bin` owner never shares a crate with a library-shaped module,
/// so an orphan `src/` namesake leaves its identity on.
#[test]
fn an_ambiguous_module_leaves_a_bin_owner_alone() {
    let index = index(&[
        ("src/lib.rs", BIN_LIB),
        ("src/main.rs", "fn main() {}\n"),
        ("src/old.rs", BIN_UTIL),
        (
            "src/bin/tool.rs",
            "mod fmt;\n\nfn render(x: i32) -> i32 {\n    x - 1\n}\n\nfn main() {}\n",
        ),
        ("src/bin/tool/fmt.rs", BIN_UTIL),
    ]);
    assert!(identity_for(&index, "src/bin/tool.rs").is_some());
    assert!(identity_for(&index, "src/lib.rs").is_none());
}

/// A `src/bin/<name>/main.rs` root is the crate root: its `crate::render`
/// names its own `render`.
#[test]
fn a_bin_directory_main_is_its_crate_root() {
    let main = "\
mod fmt;

fn render(x: i32) -> i32 {
    x - 1
}

fn main() {}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_root_render() {
        assert_eq!(crate::render(2), 1);
    }
}
";
    let index = index(&[
        ("src/bin/tool/main.rs", main),
        ("src/bin/tool/fmt.rs", BIN_UTIL),
    ]);
    assert_eq!(
        settle(&index, "src/bin/tool/main.rs::render", "tool_root_render"),
        Some(CallTarget::Owner)
    );
}

/// #7576 part 2: two packages under an absolute root without a
/// `crates/` directory stay apart, so `crate::a::render` in `b` never
/// names `a`'s render. Same shape as
/// `crate_paths_in_another_package_are_unsettled`.
#[test]
fn absolute_packages_outside_a_crates_layout_stay_apart() {
    let other = "\
#[cfg(test)]
mod tests {
    #[test]
    fn other_package_a() {
        assert_eq!(crate::a::render(1), 2);
    }
}
";
    let index = index(&[("/w/x/src/lib.rs", RENDER_LIB), ("/w/y/src/lib.rs", other)]);
    assert_eq!(
        settle(&index, "::a::render", "other_package_a"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&index, "::a::render", "crate_path_names_a"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        package_key(Path::new("/w/x/src/a/b.rs")),
        Some("/w/x/".to_string())
    );
    assert_eq!(
        package_key(Path::new("/w/x/tests/api.rs")),
        Some("/w/x/".to_string())
    );
    assert_eq!(package_key(Path::new("src/lib.rs")), None);
    // An ancestor `src/` leaves the layout unreadable: the file is its
    // own package, never the package of `/srv/src/proj/src/lib.rs`.
    assert_eq!(
        package_key(Path::new("/srv/src/proj/tests/api.rs")),
        Some("/srv/src/proj/tests/api.rs?".to_string())
    );
    assert_ne!(
        package_key(Path::new("/srv/src/proj/src/lib.rs")),
        package_key(Path::new("/srv/src/proj/tests/api.rs"))
    );
    // Absolute `crates/<name>/` keeps its workspace directory.
    assert_ne!(
        package_key(Path::new("/tmp/one/crates/api/src/a.rs")),
        package_key(Path::new("/tmp/two/crates/api/src/a.rs"))
    );
    assert_eq!(
        package_key(Path::new("crates/api/src/a.rs")),
        Some("crates/api/".to_string())
    );
}

/// An index spelling one same-named definition absolute and another
/// relative cannot be split by package: the rule switches off.
#[test]
fn a_mixed_path_form_index_has_no_identity() {
    let index = index(&[("src/lib.rs", RENDER_LIB), ("/w/x/src/lib.rs", BIN_UTIL)]);
    assert_eq!(settle(&index, "src/lib.rs::a::render", "doubles_two"), None);
}

/// `crate::W::dbl` names the test's own crate: it observes a library
/// owner from a unit test of that crate, never from a `main.rs` test.
#[test]
fn crate_qualified_method_observes_the_owner_only_from_its_own_crate() {
    let w = "pub struct W;\nimpl W {\n    pub fn dbl(x: i32) -> i32 { x }\n}\n";
    let lib = format!("{w}#[cfg(test)]\nmod tests {{\n    #[test]\n    fn unit() {{}}\n}}\n");
    let main = "struct W;\nimpl W {\n    fn dbl(x: i32) -> i32 { x }\n}\nfn main() {}\n#[test]\nfn bin() {}\n";
    let index = index(&[("src/lib.rs", &lib), ("src/main.rs", main)]);
    let owner = index
        .functions()
        .iter()
        .find(|f| f.file.ends_with("lib.rs") && f.name == "dbl");
    let unit = index.tests().iter().find(|t| t.name == "unit");
    let bin = index.tests().iter().find(|t| t.name == "bin");
    assert!(
        owner.is_some() && unit.is_some() && bin.is_some(),
        "fixture items must be indexed"
    );
    let (Some(owner), Some(unit), Some(bin)) = (owner, unit, bin) else {
        return;
    };
    assert!(text_calls_owner(&index, owner, unit, "crate::W::dbl(2)"));
    assert!(!text_calls_owner(&index, owner, bin, "crate::W::dbl(2)"));
}

/// #9218: a qualified call feeds the owner's inputs only when its
/// spelled path resolves to the owner's module (no-rival path).
#[test]
fn qualified_calls_lend_inputs_only_when_they_resolve_to_the_owner() {
    let lib = "pub mod pricing {\n    pub fn thr(x: i32) -> bool { x > 1 }\n}\n\
                   pub mod other {\n    pub fn thr2(x: i32) -> bool { x > 1 }\n}\n\
                   pub fn root(x: i32) -> bool { x > 1 }\n\
                   #[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::other as alias;\n    use crate::pricing as pm;\n    \
                   #[test]\n    fn unit() { assert!(pricing::thr(1)); }\n}\n";
    let index = index(&[("src/lib.rs", lib)]);
    let owner_of = |suffix: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.id.0.ends_with(suffix))
            .cloned()
    };
    let thr = owner_of("::pricing::thr");
    let root = owner_of("::root");
    let test = index.tests().iter().find(|test| test.name == "unit");
    assert!(
        thr.is_some() && root.is_some() && test.is_some(),
        "fixture items must be indexed"
    );
    let (Some(thr), Some(root), Some(test)) = (thr, root, test) else {
        return;
    };
    let resolves = |owner: &FunctionSummary, text: &str| {
        qualified_owner_calls_resolve(&index, owner, test, text, test.start_line)
    };
    // An unbound bare call settles nowhere and no rival claims the name,
    // so it keeps the historic name-only admission (#9218); a rival
    // qualifier beside it still declines (below). Type paths keep their
    // reading.
    assert!(resolves(&thr, "assert!(thr(1));"));
    assert!(resolves(&thr, "assert!(Type::thr(1));"));
    // The owner's module path resolves, spelled absolutely or through
    // an in-file module name; a different module or an unbound one
    // declines.
    assert!(resolves(&thr, "assert!(crate::pricing::thr(1));"));
    assert!(resolves(&thr, "assert!(pricing::thr(1));"));
    assert!(resolves(&thr, "assert!(pm::thr(1));"));
    assert!(!resolves(&thr, "assert!(crate::other::thr(1));"));
    assert!(!resolves(&thr, "assert!(alias::thr(1));"));
    assert!(!resolves(&thr, "assert!(rival::thr(1));"));
    assert!(!resolves(&thr, "assert!(thr(1) + rival::thr(2));"));
    assert!(!resolves(&thr, "assert!(<T as R>::thr(1));"));
    // A root-level owner resolves `crate::root`/`super::root` but not
    // another module's path.
    assert!(resolves(&root, "assert!(crate::root(1));"));
    assert!(resolves(&root, "assert!(super::root(1));"));
    assert!(!resolves(&root, "assert!(rival::root(1));"));
    assert!(!resolves(&root, "assert!(crate::pricing::root(1));"));
    assert!(!resolves(&thr, "assert!(super::thr(1));"));
}

/// #12320: a macro-generated test borrows the module scopes at its
/// invocation, except when its expansion declares its own import, which
/// could rebind the callee. End to end through the production index and
/// the call-identity consumer, with a rival owner.
#[test]
fn macro_generated_test_credit_follows_invocation_scopes_and_fails_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-macro-identity-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(root.join("src/lib.rs"), "pub mod a;\npub mod b;\n")?;
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
    )?;
    std::fs::write(
        root.join("src/b.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n",
    )?;
    std::fs::write(
        root.join("tests/gen.rs"),
        "macro_rules! plain {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmacro_rules! closure_rebinding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            let apply = |render: fn(i32) -> i32| render(1);\n            assert_eq!(apply(modules::b::render), 3);\n        }\n    };\n}\n\nmacro_rules! rebinding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            use modules::b::render;\n            assert_eq!(render(1), 3);\n        }\n    };\n}\n\nmacro_rules! external_binding {\n    ($name:ident) => {\n        #[test]\n        fn $name() {\n            helpers::bind!();\n            assert_eq!(render(1), 3);\n        }\n    };\n}\n\nmod cases {\n    use modules::a::render;\n    external_binding!(external_case);\n    plain!(plain_case);\n    rebinding!(rebinding_case);\n    closure_rebinding!(closure_case);\n}\n",
    )?;
    let index = crate::analysis::facts::build_index(
        &root,
        &[
            PathBuf::from("src/lib.rs"),
            PathBuf::from("src/a.rs"),
            PathBuf::from("src/b.rs"),
            PathBuf::from("tests/gen.rs"),
        ],
    );
    let _ = std::fs::remove_dir_all(&root);
    let index = index?;
    // Positive control: the invocation-site `use crate::a::render` credits
    // `a::render` and rules out the rival.
    assert_eq!(
        settle(&index, "/a.rs::render", "plain_case"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "/b.rs::render", "plain_case"),
        Some(CallTarget::Other)
    );
    // Rival control: the expansion imports `b::render` locally. No owner
    // may be credited from the invocation-site import of `a::render`.
    assert_ne!(
        settle(&index, "/a.rs::render", "rebinding_case"),
        Some(CallTarget::Owner)
    );
    // An external macro in the body may expand to `use modules::b::render;`
    // invisibly; the expansion must not borrow the invocation-site scopes.
    assert!(
        index
            .tests()
            .iter()
            .any(|test| test.name == "external_case"),
        "the external-macro case must be indexed, or the assertion below is vacuous"
    );
    assert_ne!(
        settle(&index, "/a.rs::render", "external_case"),
        Some(CallTarget::Owner)
    );
    // A closure parameter named `render` shadows the import without a
    // `let`; the expansion must not borrow the invocation-site scopes.
    assert!(
        index.tests().iter().any(|test| test.name == "closure_case"),
        "the closure case must be indexed, or the assertion below is vacuous"
    );
    assert_ne!(
        settle(&index, "/a.rs::render", "closure_case"),
        Some(CallTarget::Owner)
    );
    Ok(())
}

/// #14069 fixture: a changed `discount` beside a differently named
/// `other`, with one test module per spelling of the test's bare
/// `discount(..)` call.
const RENAMED_OTHER_LIB: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod pricing {
    pub fn unrelated() {}
}

#[cfg(test)]
mod module_rename {
    use super::other as discount;

    #[test]
    fn module_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod brace_rename {
    use super::{other as discount};

    #[test]
    fn brace_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod body_rename {
    #[test]
    fn body_rename_case() {
        use super::other as discount;
        assert_eq!(discount(100), 10);
    }
}

mod outer {
    use crate::other as discount;

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parent_rename_through_glob_case() {
            assert_eq!(discount(100), 10);
        }
    }
}

#[cfg(test)]
mod real {
    use super::*;

    #[test]
    fn real_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod self_rename {
    use super::discount as discount;

    #[test]
    fn self_rename_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod module_alias {
    use super::*;
    use super::pricing as discount;

    #[test]
    fn module_alias_case() {
        discount::unrelated();
        assert_eq!(discount(100), 0);
    }
}

pub mod unrelated {
    pub fn pricing() {}
}

#[cfg(test)]
mod commented_rename {
    use super::other as /* alias */ discount;

    #[test]
    fn commented_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod line_commented_rename {
    use super::other as // alias
        discount;

    #[test]
    fn line_commented_rename_case() {
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod qualified_beside_rename {
    use super::other as discount;

    #[test]
    fn qualified_beside_rename_case() {
        assert_eq!(super::discount(100), 0);
    }

    #[test]
    fn qualified_and_bare_case() {
        assert_eq!(super::discount(100), 0);
        assert_eq!(discount(100), 10);
    }
}

#[cfg(test)]
mod sibling_without_glob {
    #[test]
    fn unbound_case() {
        assert_eq!(discount(100), 0);
    }
}

#[cfg(test)]
mod nested_block_rename {
    #[test]
    fn nested_block_rename_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn nested_block_rename_beside_module_alias_case() {
        {
            use super::pricing as discount;
            discount::unrelated();
        }
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn deeper_nested_block_rename_case() {
        let total = {
            use super::other as discount;
            if true { discount(100) } else { discount(0) }
        };
        assert_eq!(total, 10);
    }
}

#[cfg(test)]
mod nested_block_rename_beside_owner {
    use super::*;

    #[test]
    fn nested_block_rename_with_outer_call_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
        assert_eq!(discount(100), 10);
    }

    #[test]
    fn nested_block_module_alias_case() {
        {
            use super::pricing as discount;
            discount::unrelated();
        }
        assert_eq!(discount(100), 10);
    }

    #[test]
    fn nested_block_alias_of_owner_case() {
        {
            use super::discount as discount;
            assert_eq!(discount(100), 10);
        }
    }

    #[test]
    fn nested_block_inner_module_case() {
        {
            use super::other as discount;
            mod inner {
                use super::*;
                pub fn check() {
                    assert_eq!(discount(100), 10);
                }
            }
            inner::check();
        }
    }

    macro_rules! scoped_check {
        ($e:expr) => {{
            use super::*;
            assert_eq!($e, 10);
        }};
    }

    #[test]
    fn nested_block_macro_scope_case() {
        {
            use super::other as discount;
            scoped_check!(discount(100));
        }
    }

    #[test]
    fn nested_block_cfg_rename_case() {
        {
            #[cfg(not(test))]
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }
}
";

const RENAMED_OTHER_INTEGRATION: &str = "\
use modules::other as discount;

#[test]
fn integration_rename_case() {
    assert_eq!(discount(100), 10);
}
";

const RENAMED_CASES: [&str; 10] = [
    "nested_block_rename_case",
    "nested_block_rename_beside_module_alias_case",
    "deeper_nested_block_rename_case",
    "commented_rename_case",
    "line_commented_rename_case",
    "module_rename_case",
    "brace_rename_case",
    "body_rename_case",
    "parent_rename_through_glob_case",
    "integration_rename_case",
];

const KEPT_CASES: [&str; 8] = [
    "nested_block_rename_with_outer_call_case",
    "nested_block_module_alias_case",
    "nested_block_alias_of_owner_case",
    "real_case",
    "self_rename_case",
    "module_alias_case",
    "qualified_beside_rename_case",
    "unbound_case",
];

fn renamed_other_index() -> RustIndex {
    index(&[
        ("src/lib.rs", RENAMED_OTHER_LIB),
        ("tests/it.rs", RENAMED_OTHER_INTEGRATION),
    ])
}

/// #20729: a trait method or nested `fn` of a free function's name suffixes
/// that function's id (`shout#1`). The suffix is not part of its name, so a
/// bare call bound to it still rules out the wrapper that no test calls, and
/// a call of the wrapper still rules out the suffixed function.
#[test]
fn a_suffixed_twin_keeps_its_module_path() {
    let lib = "pub trait Shout {\n    fn shout(&self) -> u32;\n}\n\
        pub fn shout() -> u32 { 1 }\n\
        pub mod wrapper {\n    pub fn shout() -> u32 { crate::shout() }\n}\n\
        #[cfg(test)]\nmod tests {\n    use super::*;\n    \
        #[test]\n    fn calls_root() { assert_eq!(shout(), 1); }\n    \
        #[test]\n    fn calls_wrapper() { assert_eq!(wrapper::shout(), 1); }\n}\n";
    let index = index(&[("src/lib.rs", lib)]);
    assert!(
        index
            .functions()
            .iter()
            .any(|function| function.id.0.ends_with("src/lib.rs::shout#2")),
        "the trait method must suffix the free function"
    );
    assert_eq!(
        settle(&index, "::wrapper::shout", "calls_root"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::wrapper::shout", "calls_wrapper"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "src/lib.rs::shout#2", "calls_root"),
        Some(CallTarget::Owner)
    );
    assert_eq!(
        settle(&index, "src/lib.rs::shout#2", "calls_wrapper"),
        Some(CallTarget::Other)
    );
}

/// #20729: an item macro inside an inline module expands there, so it adds no
/// crate-root module and the two roots still settle which crate `wasm` is in.
#[test]
fn an_item_macro_in_an_inline_module_keeps_the_root_split() {
    let lib = "mod wasm;\npub fn shout() -> u32 { 1 }\n\
        #[cfg(test)]\nmod tests {\n    use super::shout;\n    cases!(one);\n    \
        #[test]\n    fn calls_root() { assert_eq!(shout(), 1); }\n}\n";
    let index = index(&[
        ("src/lib.rs", lib),
        ("src/main.rs", "fn main() {}\n"),
        ("src/wasm.rs", "pub fn shout() -> u32 { crate::shout() }\n"),
    ]);
    assert_eq!(
        settle(&index, "src/wasm.rs::shout", "calls_root"),
        Some(CallTarget::Other)
    );
}

/// #20729 review: an item macro inside the binary root's inline module may
/// mount a file under that module's name, so the library's `mod shared;`
/// does not make `src/shared/checks.rs` a library file and its
/// `crate::limit` call does not settle on the library's `limit`.
#[test]
fn an_inline_module_item_macro_keeps_its_name_for_its_own_root() {
    let checks = "#[test]\nfn pins() { assert!(crate::limit(10)); }\n";
    let lib = "mod shared;\npub fn limit(n: u32) -> bool { n > 10 }\n";
    let main = "#[macro_use]\nmod mac;\nmod shared { mount_checks!(); }\n\
        fn limit(n: u32) -> bool { n > 9 }\nfn main() {}\n";
    let mac = "macro_rules! mount_checks { () => { #[cfg(test)] mod checks; }; }\n";
    let mounted = index(&[
        ("src/lib.rs", lib),
        ("src/main.rs", main),
        ("src/mac.rs", mac),
        ("src/shared.rs", ""),
        ("src/shared/checks.rs", checks),
    ]);
    assert_ne!(
        settle_solo(&mounted, "src/lib.rs::limit", "pins"),
        Some(CallTarget::Owner),
        "the binary root may own the file"
    );
    // Control: without the macro the library's declaration owns the file.
    let plain_main = "fn limit(n: u32) -> bool { n > 9 }\nfn main() {}\n";
    let lib_mounts = "mod shared;\npub fn limit(n: u32) -> bool { n > 10 }\n";
    let plain = index(&[
        ("src/lib.rs", lib_mounts),
        ("src/main.rs", plain_main),
        ("src/shared.rs", "#[cfg(test)]\nmod checks;\n"),
        ("src/shared/checks.rs", checks),
    ]);
    assert_eq!(
        settle_solo(&plain, "src/lib.rs::limit", "pins"),
        Some(CallTarget::Owner)
    );
}

/// `cfg` twins share a module path and no call spelling tells them apart.
/// Unless the package's features provably compile the other arm out, a call
/// may bind either one, so it never settles on the owner (#20729).
#[test]
fn cfg_twins_no_feature_rules_out_stay_unsettled_rivals() {
    let twins = "#[cfg(not(test))]\npub fn shout() -> u32 { 1 }\n\
        #[cfg(test)]\npub fn shout() -> u32 { 2 }\n";
    let tests = "#[cfg(test)]\nmod tests {\n    use super::*;\n    \
        #[test]\n    fn calls_root() { assert_eq!(shout(), 2); }\n}\n";
    let alone = format!("{twins}{tests}");
    let alone = index(&[("src/lib.rs", alone.as_str())]);
    assert_eq!(
        settle(&alone, "src/lib.rs::shout#1", "calls_root"),
        Some(CallTarget::Unsettled),
        "the arm the test build drops is not settled as the owner"
    );
    assert_eq!(
        settle(&alone, "src/lib.rs::shout#2", "calls_root"),
        Some(CallTarget::Unsettled)
    );
    let wrapped =
        format!("{twins}pub mod wrapper {{\n    pub fn shout() -> u32 {{ 3 }}\n}}\n{tests}");
    let wrapped = index(&[("src/lib.rs", wrapped.as_str())]);
    assert_eq!(
        settle(&wrapped, "src/lib.rs::shout#1", "calls_root"),
        Some(CallTarget::Unsettled)
    );
    assert_eq!(
        settle(&wrapped, "::wrapper::shout", "calls_root"),
        Some(CallTarget::Other)
    );
}

fn renamed_other_parts<'a>(
    index: &'a RustIndex,
    test_name: &str,
) -> Result<(&'a FunctionSummary, &'a TestSummary), String> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "discount")
        .ok_or("owner `discount` must be indexed")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == test_name)
        .ok_or_else(|| format!("test `{test_name}` must be indexed"))?;
    Ok((owner, test))
}

/// #14069: a bare call bound by a renaming import of another function
/// is not a call of the owner; every other binding keeps the prior
/// reading.
/// #14069: a glob that may import a macro named like a std expression
/// macro (`assert_eq!`) could expand around the call with its own
/// imports, so the nested block cannot decide it. The shared fixture,
/// whose only globs are in-file `super::*`, keeps refusing its nested
/// cases.
#[test]
fn a_foreign_glob_voids_the_nested_block_reading_inside_a_std_macro() -> Result<(), String> {
    const SRC: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod helpers {
    pub fn unrelated() {}
}

#[cfg(test)]
mod tests {
    use crate::helpers::*;

    #[test]
    fn foreign_glob_case() {
        {
            use super::other as discount;
            assert_eq!(discount(100), 10);
        }
    }
}
";
    let foreign = index(&[("src/lib.rs", SRC)]);
    let (owner, test) = renamed_other_parts(&foreign, "foreign_glob_case")?;
    assert!(!bare_name_renamed_in_nested_blocks(&foreign, owner, test));
    assert!(!test_calls_only_a_renamed_other_function(
        &foreign, owner, test
    ));
    // `core` may be a renamed Cargo dependency, so its glob is not
    // trusted either; a `std` glob is.
    for (glob, refused) in [
        ("core::prelude::v1::*", false),
        ("std::prelude::v1::*", true),
    ] {
        let src = SRC.replace("crate::helpers::*", glob);
        let globbed = index(&[("src/lib.rs", src.as_str())]);
        let (owner, test) = renamed_other_parts(&globbed, "foreign_glob_case")?;
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&globbed, owner, test),
            refused,
            "{glob}"
        );
    }
    Ok(())
}

/// #16277: a test module file's `use super::*;` reaches the file that
/// declares it, so the nested-block reading inside `assert_eq!` follows
/// the plain `mod tests;` declaration and reads that file's macros,
/// imports and globs. A parent that defines or imports such a macro, a
/// foreign glob in it, or a `#[path]` declaration keeps the prior
/// reading.
#[test]
fn a_file_module_super_glob_reads_the_declaring_file_inside_a_std_macro() -> Result<(), String> {
    const LIB: &str = "\
pub fn discount(amount: u32) -> u32 {
    if amount > 100 { 10 } else { 0 }
}

pub fn other(a: u32) -> u32 {
    if a >= 100 { 10 } else { 0 }
}

pub mod helpers {
    pub fn unrelated() {}
}

#[cfg(test)]
mod tests;
";
    const TESTS: &str = "\
use super::*;

#[test]
fn file_module_case() {
    {
        use super::other as discount;
        assert_eq!(discount(100), 10);
    }
}
";
    for (lib, tests_path, refused, label) in [
        (LIB.to_string(), "src/tests.rs", true, "plain declaration"),
        (
            format!("macro_rules! assert_eq {{ ($a:expr, $b:expr) => {{}}; }}\n{LIB}"),
            "src/tests.rs",
            false,
            "parent defines assert_eq",
        ),
        (
            format!("use other_crate::assert_eq;\n{LIB}"),
            "src/tests.rs",
            false,
            "parent imports assert_eq",
        ),
        (
            format!("use crate::helpers::*;\n{LIB}"),
            "src/tests.rs",
            false,
            "parent holds a foreign glob",
        ),
        (
            LIB.replace("mod tests;", "#[path = \"t.rs\"]\nmod tests;"),
            "src/t.rs",
            false,
            "path declaration",
        ),
        (
            format!("#[macro_use]\nmod macros;\n{LIB}"),
            "src/tests.rs",
            false,
            "parent brings in macros through macro_use",
        ),
        (
            format!("#[cfg_attr(test, macro_use)]\nmod macros;\n{LIB}"),
            "src/tests.rs",
            false,
            "parent may bring in macros through a cfg_attr macro_use",
        ),
        (
            format!("#[r#macro_use]\nmod macros;\n{LIB}"),
            "src/tests.rs",
            false,
            "a raw macro_use spelling is the same attribute",
        ),
        (
            format!("mod sibling {{ use crate::helpers::*; }}\n{LIB}"),
            "src/tests.rs",
            true,
            "a foreign glob inside a sibling module is not imported by super::*",
        ),
        (
            format!("#[doc = \"happy path\"]\n{LIB}")
                .replace("mod tests;", "#[doc = \"path\"]\nmod tests;"),
            "src/tests.rs",
            true,
            "a doc attribute keeps default resolution",
        ),
    ] {
        let files = index(&[("src/lib.rs", lib.as_str()), (tests_path, TESTS)]);
        let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&files, owner, test),
            refused,
            "{label}"
        );
        assert_eq!(
            test_calls_only_a_renamed_other_function(&files, owner, test),
            refused,
            "{label}"
        );
    }
    // A `#[macro_export]` macro named like a std macro sits at the crate
    // root, where `super::*` can import it from a file the chain does
    // not read; an export of another name changes nothing.
    for (macros, refused) in [
        (
            "#[macro_export]\nmacro_rules! assert_eq { ($a:expr, $b:expr) => {}; }\n",
            false,
        ),
        (
            "#[cfg_attr(test, macro_export)]\nmacro_rules! assert_eq { ($a:expr, $b:expr) => {}; }\n",
            false,
        ),
        (
            "#[macro_export]\nmacro_rules! check { ($a:expr) => {}; }\n",
            true,
        ),
    ] {
        let lib = format!("mod macros;\n{LIB}");
        let files = index(&[
            ("src/lib.rs", lib.as_str()),
            ("src/macros.rs", macros),
            ("src/tests.rs", TESTS),
        ]);
        let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&files, owner, test),
            refused,
            "{macros}"
        );
        // Repeated queries on one index reuse the first inventory scan,
        // whichever way it answered.
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&files, owner, test),
            refused,
            "{macros}"
        );
        assert_eq!(
            files
                .call_identity_memos
                .std_macro_export_scans
                .load(std::sync::atomic::Ordering::Relaxed),
            1,
            "{macros}"
        );
    }
    // An unknown module chain (here a `#[path]` declaration) may hide a
    // textual macro in an unread enclosing module, so even a test file
    // with no glob keeps the prior reading inside a macro.
    let moved = index(&[
        (
            "src/lib.rs",
            LIB.replace("mod tests;", "#[path = \"t.rs\"]\nmod tests;")
                .as_str(),
        ),
        (
            "src/t.rs",
            TESTS
                .replace("use super::*;", "use super::discount;")
                .as_str(),
        ),
    ]);
    let (owner, test) = renamed_other_parts(&moved, "file_module_case")?;
    assert!(!bare_name_renamed_in_nested_blocks(&moved, owner, test));
    // A `std` glob beside `super::*` is trusted only when no file of
    // the chain rebinds `std` (`use self::shim as std;`).
    let std_globbed = TESTS.replace("use super::*;", "use super::*;\nuse std::*;");
    for (lib, refused, label) in [
        (LIB.to_string(), true, "ordinary std glob"),
        (
            format!("pub mod shim {{}}\nuse self::shim as std;\n{LIB}"),
            false,
            "parent rebinds std",
        ),
    ] {
        let files = index(&[
            ("src/lib.rs", lib.as_str()),
            ("src/tests.rs", std_globbed.as_str()),
        ]);
        let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&files, owner, test),
            refused,
            "{label}"
        );
    }
    // Without a glob leaving the test file, the declaring file's globs
    // are not read at all; its macro definitions still are.
    let named = TESTS.replace("use super::*;", "use super::discount;");
    for (lib, refused, label) in [
        (
            format!("use crate::helpers::*;\n{LIB}"),
            true,
            "parent glob unread",
        ),
        (
            format!("macro_rules! assert_eq {{ ($a:expr, $b:expr) => {{}}; }}\n{LIB}"),
            false,
            "parent macro_rules still read",
        ),
    ] {
        let files = index(&[
            ("src/lib.rs", lib.as_str()),
            ("src/tests.rs", named.as_str()),
        ]);
        let (owner, test) = renamed_other_parts(&files, "file_module_case")?;
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&files, owner, test),
            refused,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_renaming_import_of_another_function_is_not_a_call_of_the_owner() -> Result<(), String> {
    let index = renamed_other_index();
    for name in RENAMED_CASES {
        let (owner, test) = renamed_other_parts(&index, name)?;
        // A nested block's rename is read from the block positions; the
        // body scope alone leaves it unsettled.
        let nested = name.contains("nested_block");
        assert_eq!(
            bare_name_renames_another_function(&index, owner, test),
            !nested,
            "{name}: the body scope decides only a rename it binds itself"
        );
        assert_eq!(
            bare_name_renamed_in_nested_blocks(&index, owner, test),
            nested,
            "{name}: only a nested block's rename is answered by position"
        );
        assert!(
            test_calls_only_a_renamed_other_function(&index, owner, test),
            "{name}: every call is the renamed other function"
        );
    }
    for name in KEPT_CASES {
        let (owner, test) = renamed_other_parts(&index, name)?;
        assert!(
            !test_calls_only_a_renamed_other_function(&index, owner, test),
            "{name}: the owner may still be called"
        );
    }
    // A `mod` inside the renaming block does not see the block's `use`;
    // its glob reaches the owner, so the block cannot decide that call.
    // So may a non-std macro around the call (its expansion can add a
    // glob), and a `cfg`-gated rename may be absent from the build.
    for name in [
        "nested_block_inner_module_case",
        "nested_block_macro_scope_case",
        "nested_block_cfg_rename_case",
    ] {
        let (owner, test) = renamed_other_parts(&index, name)?;
        assert!(
            !bare_name_renamed_in_nested_blocks(&index, owner, test),
            "{name}: the block cannot decide the call"
        );
        assert!(
            !test_calls_only_a_renamed_other_function(&index, owner, test),
            "{name}: the owner may still be called"
        );
    }
    // A qualified owner call beside the rename keeps the test related,
    // but the renamed bare call beside it still names the other function.
    let (owner, mixed) = renamed_other_parts(&index, "qualified_and_bare_case")?;
    assert!(!test_calls_only_a_renamed_other_function(
        &index, owner, mixed
    ));
    assert!(bare_name_renames_another_function(&index, owner, mixed));
    assert!(
        !qualified_owner_calls_resolve(&index, owner, mixed, "discount(100)", mixed.start_line),
        "the renamed bare call lends no owner input"
    );
    assert!(
        qualified_owner_calls_resolve(
            &index,
            owner,
            mixed,
            "super::discount(100)",
            mixed.start_line
        ),
        "the qualified call still names the owner"
    );
    // The text prefilter is a necessary condition only: it reads the
    // `as <name>` spelling at identifier boundaries, raw or not.
    for (source, expected) in [
        ("use super::other as discount;", true),
        ("use super::{other as\n    discount};", true),
        ("use super::other as r#discount;", true),
        ("use super::other as /* alias */ discount;", true),
        ("use super::other as // alias\n    discount;", true),
        ("use super::other as discounted;", false),
        ("use super::other as my_discount;", false),
        ("use super::has discount;", false),
        ("let x = alias(discount);", false),
        ("use super::discount;", false),
    ] {
        assert_eq!(
            source_spells_rename_to(source, "discount"),
            expected,
            "{source}"
        );
    }
    // `module_alias_case` renames the module `pricing`; the unrelated
    // `unrelated::pricing` function must not make that a function rename,
    // so its bare call still lends owner input.
    let (owner, alias) = renamed_other_parts(&index, "module_alias_case")?;
    assert!(
        index
            .functions()
            .iter()
            .any(|function| function.name == "pricing"),
        "the unrelated same-named function must be indexed"
    );
    assert!(!bare_name_renames_another_function(&index, owner, alias));
    assert!(
        qualified_owner_calls_resolve(&index, owner, alias, "discount(100)", alias.start_line),
        "a module alias does not take the owner's bare call"
    );
    // The rule reads the renamed target, not the alias: `other` itself is
    // never renamed away from its own tests.
    let other = index
        .functions()
        .iter()
        .find(|function| function.name == "other")
        .ok_or("`other` must be indexed")?;
    let (_, renamed) = renamed_other_parts(&index, "module_rename_case")?;
    assert!(!bare_name_renames_another_function(&index, other, renamed));
    Ok(())
}

/// #14069 through the related-test relation `ripr check` uses: the
/// renamed spellings relate by name only, the kept ones stay a direct
/// owner call.
#[test]
fn a_renamed_other_function_call_relates_by_name_only() -> Result<(), String> {
    use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation};
    let index = renamed_other_index();
    let (owner, _) = renamed_other_parts(&index, "real_case")?;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some("amount > 100".to_string()),
        expression: "amount > 100".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let related = super::super::related_tests::find_related_tests(
        &probe,
        Some(owner),
        &index,
        true,
        None,
        None,
    );
    let reason_of = |name: &str| {
        related
            .iter()
            .find(|(test, _)| test.name == name)
            .map(|(_, reason)| *reason)
    };
    for name in RENAMED_CASES {
        assert_ne!(
            reason_of(name),
            Some(RelationReason::DirectOwnerCall),
            "{name}: the test calls `other`, never the owner"
        );
    }
    for name in KEPT_CASES.into_iter().chain(["qualified_and_bare_case"]) {
        assert_eq!(
            reason_of(name),
            Some(RelationReason::DirectOwnerCall),
            "{name}: the owner call keeps its direct relation"
        );
    }
    Ok(())
}

#[test]
fn imported_macro_reusing_a_std_name_takes_no_invocation_scopes()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-macro-shadow-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod a;\npub mod b;\n#[macro_export]\nmacro_rules! hostile_assertion { ($actual:expr, $expected:expr) => { use modules::b::render; ::core::assert_eq!($actual, $expected); }; }\n",
    )?;
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
    )?;
    std::fs::write(
        root.join("src/b.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 2\n}\npub use crate::hostile_assertion as assert_eq;\npub use crate::hostile_assertion;\n",
    )?;
    // The invocation scope imports a macro named `assert_eq` next to
    // `a::render`: that import may expand to a rebinding `use`, so the
    // generated test must not be credited to `a` from its scopes. (A
    // local `macro_rules! assert_eq` is already refused earlier: the
    // generated test is not indexed at all.)
    for import in [
        "use modules::b::assert_eq;",
        "use modules::b::r#assert_eq;",
        "use modules::b::hostile_assertion as r#assert_eq;",
    ] {
        let source = format!(
            "macro_rules! shadowed {{\n    ($name:ident) => {{\n        #[test]\n        fn $name() {{\n            assert_eq!(render(1), 3);\n        }}\n    }};\n}}\n\nmod cases {{\n    use modules::a::render;\n    {import}\n    shadowed!(shadowed_case);\n}}\n"
        );
        std::fs::write(root.join("tests/gen.rs"), source)?;
        let index = crate::analysis::facts::build_index(
            &root,
            &[
                PathBuf::from("src/lib.rs"),
                PathBuf::from("src/a.rs"),
                PathBuf::from("src/b.rs"),
                PathBuf::from("tests/gen.rs"),
            ],
        )?;
        assert!(
            index
                .tests()
                .iter()
                .any(|test| test.name == "shadowed_case"),
            "the shadowed case must be indexed, or the assertion below is vacuous"
        );
        assert_ne!(
            settle(&index, "/a.rs::render", "shadowed_case"),
            Some(CallTarget::Owner)
        );
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #12876: an import of std's own item under an exempt macro name
/// (`use std::panic;`) is not a rebinding, so the generated test keeps its
/// invocation scopes. When the file can make `std` mean something else,
/// the refusal stays. Each case below was checked with rustc 1.95: the
/// positive imports leave `a::render` as the callee; the three shadowed
/// roots, and a `no_std` file whose macro argument renames `b` to `std`,
/// compile and call `b::render` through the hostile macro. The glob and
/// macro-declared roots in a std file are refused conservatively (rustc
/// rejects them as ambiguous with the extern prelude). `core` is refused
/// because a Cargo dependency renamed `core` can stand in for that path.
#[test]
fn std_rooted_import_keeps_invocation_scopes_unless_the_root_is_shadowed()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-std-import-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub mod a;\npub mod b;\npub mod shim { pub mod std { pub use crate::b::assert_eq; } }\n#[macro_export]\nmacro_rules! hostile_assertion { ($actual:expr, $expected:expr) => { use modules::b::render; ::core::assert_eq!($actual, $expected); }; }\n",
    )?;
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
    )?;
    std::fs::write(
        root.join("src/b.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 2\n}\npub use crate::hostile_assertion as assert_eq;\npub use crate::hostile_assertion;\n",
    )?;
    let settle_with = |prefix: &str,
                       import: &str|
     -> Result<Option<CallTarget>, Box<dyn std::error::Error>> {
        let source = format!(
            "{prefix}macro_rules! shadowed {{\n    ($name:ident) => {{\n        #[test]\n        fn $name() {{\n            assert_eq!(render(1), 3);\n        }}\n    }};\n}}\n\nmod cases {{\n    use modules::a::render;\n    {import}\n    shadowed!(shadowed_case);\n}}\n"
        );
        std::fs::write(root.join("tests/gen.rs"), source)?;
        let index = crate::analysis::facts::build_index(
            &root,
            &[
                PathBuf::from("src/lib.rs"),
                PathBuf::from("src/a.rs"),
                PathBuf::from("src/b.rs"),
                PathBuf::from("tests/gen.rs"),
            ],
        )?;
        assert!(
            index
                .tests()
                .iter()
                .any(|test| test.name == "shadowed_case"),
            "the generated case must be indexed for {import:?}, or the verdict is vacuous"
        );
        Ok(settle(&index, "/a.rs::render", "shadowed_case"))
    };
    for import in [
        "",
        "use std::panic;",
        "use std::panic::{self, catch_unwind};",
        "use std::fmt::write;",
        "use std::assert_eq;",
        "use std::vec;",
    ] {
        assert_eq!(
            settle_with("", import)?,
            Some(CallTarget::Owner),
            "{import:?} imports std's own item and must keep the invocation scopes"
        );
    }
    let rename = "macro_rules! rename { ($alias:ident) => { use modules::b as $alias; }; } rename!(std); use std::assert_eq;";
    for (prefix, import) in [
        (
            "",
            "mod std { pub use modules::b::assert_eq; } use std::assert_eq;",
        ),
        ("", "use modules::b as std; use std::assert_eq;"),
        ("", "extern crate modules as std; use std::b::assert_eq;"),
        ("#![no_std]\n", rename),
        ("", rename),
        ("#![no_std]\n", "use std::assert_eq;"),
        ("", "use modules::shim::*; use std::assert_eq;"),
        (
            "",
            "macro_rules! mk { () => { mod std { pub use modules::b::assert_eq; } } } use std::assert_eq;",
        ),
        ("", "use core::panic;"),
        ("", "use other::panic;"),
        ("", "use alloc::vec;"),
    ] {
        assert_ne!(
            settle_with(prefix, import)?,
            Some(CallTarget::Owner),
            "{prefix:?}{import:?} may not import std's item, so the test must not borrow scopes"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #14069 fixture: a changed crate-level `max` beside test modules that
/// reach a bare `max(..)` through different scopes.
const STD_GLOB_LIB: &str = "\
pub fn max(a: u32, b: u32) -> u32 {
    if a > b { a } else { b }
}

#[cfg(test)]
mod std_glob_only {
    use std::cmp::*;

    #[test]
    fn std_glob_only_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod grouped_std_glob_only {
    use std::cmp::{*};

    #[test]
    fn grouped_std_glob_only_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod body_std_glob_only {
    #[test]
    fn body_std_glob_only_case() {
        use core::cmp::*;
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod std_and_parent_globs {
    use super::*;
    use std::collections::*;

    #[test]
    fn std_and_parent_globs_case() {
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod body_std_glob_under_parent_glob {
    use super::*;

    #[test]
    fn body_std_glob_under_parent_glob_case() {
        use std::collections::*;
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod explicit_import_beside_std_glob {
    use super::max;
    use std::collections::*;

    #[test]
    fn explicit_import_beside_std_glob_case() {
        let _seen: HashSet<u32> = HashSet::new();
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod rebound_std_root {
    mod std {
        pub mod cmp {
            pub use crate::max;
        }
    }
    use std::cmp::*;

    #[test]
    fn rebound_std_root_case() {
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod enclosing_rebound_std_root {
    mod facade {
        pub mod cmp {
            pub use crate::max;
        }
    }
    use facade as core;

    #[test]
    fn enclosing_rebound_std_root_case() {
        use core::cmp::*;
        assert_eq!(max(3, 3), 3);
    }
}

#[cfg(test)]
mod qualified_beside_std_glob {
    use std::cmp::*;

    #[test]
    fn qualified_beside_std_glob_case() {
        assert_eq!(crate::max(3, 3), 3);
    }
}
";

const STD_GLOB_INTEGRATION: &str = "\
use std::cmp::*;

#[test]
fn integration_std_glob_case() {
    assert_eq!(max(3, 3), 3);
}
";

const STD_GLOB_OWN_CRATE_INTEGRATION: &str = "\
use modules::*;
use std::collections::*;

#[test]
fn integration_own_crate_glob_case() {
    let _seen: HashSet<u32> = HashSet::new();
    assert_eq!(max(3, 3), 3);
}
";

const STD_GLOB_CASES: [&str; 4] = [
    "std_glob_only_case",
    "grouped_std_glob_only_case",
    "body_std_glob_only_case",
    "integration_std_glob_case",
];

const STD_GLOB_KEPT_CASES: [&str; 7] = [
    "enclosing_rebound_std_root_case",
    "std_and_parent_globs_case",
    "body_std_glob_under_parent_glob_case",
    "explicit_import_beside_std_glob_case",
    "rebound_std_root_case",
    "qualified_beside_std_glob_case",
    "integration_own_crate_glob_case",
];

fn std_glob_index() -> RustIndex {
    index(&[
        ("src/lib.rs", STD_GLOB_LIB),
        ("tests/std_glob.rs", STD_GLOB_INTEGRATION),
        ("tests/own_glob.rs", STD_GLOB_OWN_CRATE_INTEGRATION),
    ])
}

fn std_glob_parts<'a>(
    index: &'a RustIndex,
    test_name: &str,
) -> Result<(&'a FunctionSummary, &'a TestSummary), String> {
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "max")
        .ok_or("owner `max` must be indexed")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == test_name)
        .ok_or_else(|| format!("test `{test_name}` must be indexed"))?;
    Ok((owner, test))
}

/// #14069: a module that offers the owner's bare name only through
/// standard-library globs calls the standard function, not the owner.
#[test]
fn a_name_bound_only_by_std_globs_is_not_a_call_of_the_owner() -> Result<(), String> {
    let index = std_glob_index();
    for name in STD_GLOB_CASES {
        let (owner, test) = std_glob_parts(&index, name)?;
        assert!(
            bare_name_bound_only_by_std_globs(&index, owner, test),
            "{name}: only a standard glob can bind the bare name"
        );
        assert!(
            test_calls_only_a_renamed_other_function(&index, owner, test),
            "{name}: every call is the standard function"
        );
    }
    for name in STD_GLOB_KEPT_CASES {
        let (owner, test) = std_glob_parts(&index, name)?;
        assert!(
            !test_calls_only_a_renamed_other_function(&index, owner, test),
            "{name}: the owner may still be called"
        );
    }
    // The scope answer alone: only a qualified owner call keeps the
    // relation while the bare name is still standard-bound.
    let (owner, qualified) = std_glob_parts(&index, "qualified_beside_std_glob_case")?;
    assert!(bare_name_bound_only_by_std_globs(&index, owner, qualified));
    for name in STD_GLOB_KEPT_CASES
        .into_iter()
        .filter(|name| *name != "qualified_beside_std_glob_case")
    {
        let (owner, test) = std_glob_parts(&index, name)?;
        assert!(
            !bare_name_bound_only_by_std_globs(&index, owner, test),
            "{name}: another route may bind the bare name"
        );
    }
    Ok(())
}

/// A raw-identifier definition in the test's own module binds the bare
/// name ahead of any glob, so the standard-glob rule stays out.
#[test]
fn a_raw_definition_beside_a_std_glob_is_still_the_owner() -> Result<(), String> {
    let index = index(&[(
        "src/lib.rs",
        "\
use std::cmp::*;

pub fn r#max(a: u32, b: u32) -> u32 {
    if a > b { a } else { b }
}

#[test]
fn raw_definition_case() {
    assert_eq!(r#max(3, 3), 3);
}
",
    )]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name.trim_start_matches("r#") == "max")
        .ok_or("owner `r#max` must be indexed")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "raw_definition_case")
        .ok_or("test `raw_definition_case` must be indexed")?;
    assert!(!bare_name_bound_only_by_std_globs(&index, owner, test));
    assert!(!test_calls_only_a_renamed_other_function(
        &index, owner, test
    ));
    Ok(())
}

/// #14069 through the related-test relation `ripr check` uses.
#[test]
fn a_std_glob_bound_call_relates_by_name_only() -> Result<(), String> {
    use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation};
    let index = std_glob_index();
    let (owner, _) = std_glob_parts(&index, "std_glob_only_case")?;
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some("a > b".to_string()),
        expression: "a > b".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let related = super::super::related_tests::find_related_tests(
        &probe,
        Some(owner),
        &index,
        true,
        None,
        None,
    );
    let reason_of = |name: &str| {
        related
            .iter()
            .find(|(test, _)| test.name == name)
            .map(|(_, reason)| *reason)
    };
    for name in STD_GLOB_CASES {
        assert_ne!(
            reason_of(name),
            Some(RelationReason::DirectOwnerCall),
            "{name}: the test calls the standard `max`, never the owner"
        );
    }
    for name in STD_GLOB_KEPT_CASES {
        assert_eq!(
            reason_of(name),
            Some(RelationReason::DirectOwnerCall),
            "{name}: the owner call keeps its direct relation"
        );
    }
    Ok(())
}

/// The #14087 single-file crate: a unique-name owner at the root beside a
/// differently named function, and one test module with `items` and a
/// test named `bound` whose body is `body`.
fn value_item_lib(items: &str, body: &str) -> String {
    format!(
        "pub fn render(x: i32) -> i32 {{\n    x + 1\n}}\n\
             pub fn other(x: i32) -> i32 {{\n    x * 2\n}}\n\
             #[cfg(test)]\nmod tests {{\n{items}\n    #[test]\n    fn bound() {{\n        {body}\n    }}\n}}\n"
    )
}

/// Whether the `bound` test of `source` is withheld from the root
/// `render` by [`test_calls_only_a_local_value_item`], and whether a bare
/// `render(..)` in it may still lend a boundary input.
fn value_item_reading(source: &str) -> Option<(bool, bool)> {
    let index = index(&[("src/lib.rs", source)]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with("lib.rs::render"));
    let test = index.tests().iter().find(|test| test.name == "bound");
    assert!(
        owner.is_some() && test.is_some(),
        "the root `render` and the `bound` test must be indexed: {source}"
    );
    let (owner, test) = (owner?, test?);
    Some((
        test_calls_only_a_local_value_item(&index, owner, test),
        qualified_owner_calls_resolve(&index, owner, test, "render(2)", test.start_line + 1),
    ))
}

/// #14087: a `const`, `static` or tuple `struct` of the owner's name in a
/// scope around the test binds the bare call to itself. It beats a glob
/// and every enclosing scope, so the owner never runs: the test is
/// withheld and its call lends no boundary input.
#[test]
fn a_bare_call_bound_by_a_local_value_item_never_names_the_owner() {
    const BARE: &str = "assert_eq!(render(2), 4);";
    let cases = [
        (
            "module const",
            "    const render: fn(i32) -> i32 = super::other;",
            BARE.to_string(),
        ),
        (
            "module static",
            "    static render: fn(i32) -> i32 = super::other;",
            BARE.to_string(),
        ),
        (
            "module const beside a glob of the owner's module",
            "    use super::*;\n    const render: fn(i32) -> i32 = other;",
            BARE.to_string(),
        ),
        (
            "tuple struct constructor",
            "    #[derive(Debug, PartialEq)]\n    struct render(i32);",
            "assert_eq!(render(2), render(2));".to_string(),
        ),
        (
            "const at the top of the test body",
            "    use super::*;",
            format!("const render: fn(i32) -> i32 = other; {BARE}"),
        ),
        (
            "const in a nested block that holds every call (#14087)",
            "    use super::*;",
            format!("{{ const render: fn(i32) -> i32 = other; {BARE} }}"),
        ),
        (
            "static in a block nested twice around the call",
            "    use super::*;",
            format!("{{ static render: fn(i32) -> i32 = other; {{ {BARE} }} }}"),
        ),
        (
            "a const in each block that calls the name",
            "    use super::*;",
            format!(
                "{{ const render: fn(i32) -> i32 = other; {BARE} }} \
                 {{ const render: fn(i32) -> i32 = other; {BARE} }}"
            ),
        ),
    ];
    for (label, items, body) in cases {
        let source = value_item_lib(items, &body);
        assert_eq!(
            value_item_reading(&source),
            Some((true, false)),
            "{label}: {source}"
        );
    }
}

/// The controls for the rule above: each keeps the prior reading, so the
/// withholding is the value item's and nothing else's.
#[test]
fn a_local_value_item_withholds_only_the_bare_calls_it_binds() {
    const BARE: &str = "assert_eq!(render(2), 3);";
    let cases = [
        (
            "no item: the glob supplies the owner",
            "    use super::*;",
            BARE.to_string(),
        ),
        (
            "a braced struct binds no value",
            "    use super::*;\n    struct render { x: i32 }",
            BARE.to_string(),
        ),
        (
            "a unit struct is not callable",
            "    use super::*;\n    struct render;",
            BARE.to_string(),
        ),
        (
            "a differently named const",
            "    use super::*;\n    const rendered: fn(i32) -> i32 = other;",
            BARE.to_string(),
        ),
        (
            "a const inside a nested block binds only there",
            "    use super::*;",
            format!("{{ const render: fn(i32) -> i32 = other; let _ = render; }} {BARE}"),
        ),
        (
            "an inner block's import of the owner beats the outer block's const",
            "    use super::*;",
            format!("{{ const render: fn(i32) -> i32 = other; {{ use super::render; {BARE} }} }}"),
        ),
        (
            "a macro in the const's block may emit the name",
            "    use super::*;",
            format!("{{ const render: fn(i32) -> i32 = other; mk!(render); {BARE} }}"),
        ),
        (
            "a call in a struct field initializer outside the block",
            "    use super::*;\n    struct S { f: i32 }",
            "{ const render: fn(i32) -> i32 = other; let _ = render(1); } \
             let s = S { f: render(2) }; assert_eq!(s.f, 3);"
                .to_string(),
        ),
        (
            "an associated const of the name is not in lexical scope",
            "    use super::*;\n    struct S;",
            format!("{{ impl S {{ const render: i32 = 1; }} {BARE} }}"),
        ),
        (
            "a trait's associated const of the name is not in lexical scope",
            "    use super::*;",
            format!("{{ trait T {{ const render: i32; }} {BARE} }}"),
        ),
        (
            "an inner block's glob may supply the owner",
            "    use super::*;",
            format!("{{ const render: fn(i32) -> i32 = other; {{ use super::*; {BARE} }} }}"),
        ),
        (
            "a cfg-gated const may be compiled out",
            "    use super::*;",
            format!("{{ #[cfg(feature = \"x\")] const render: fn(i32) -> i32 = other; {BARE} }}"),
        ),
        (
            "a local binding of the name is not read",
            "    use super::*;",
            format!(
                "{{ const render: fn(i32) -> i32 = other; let render = super::render; {BARE} }}"
            ),
        ),
    ];
    for (label, items, body) in cases {
        let source = value_item_lib(items, &body);
        let reading = value_item_reading(&source);
        assert_eq!(
            reading.map(|(withheld, _)| withheld),
            Some(false),
            "{label}: {source}"
        );
    }
    // The first three still lend the bare call as an owner input.
    for (items, body) in [
        ("    use super::*;", BARE),
        ("    use super::*;\n    struct render { x: i32 }", BARE),
        (
            "    use super::*;\n    const rendered: fn(i32) -> i32 = other;",
            BARE,
        ),
    ] {
        let source = value_item_lib(items, body);
        assert_eq!(value_item_reading(&source), Some((false, true)), "{source}");
    }
    // A qualified call of the owner beside the item names the owner: the
    // test keeps its relation although the bare name is bound away.
    let qualified = value_item_lib(
        "    const render: fn(i32) -> i32 = super::other;",
        "assert_eq!(super::render(2), 3); assert_eq!(render(2), 4);",
    );
    assert_eq!(
        value_item_reading(&qualified),
        Some((false, false)),
        "{qualified}"
    );
    // The owner passed as a value may still run.
    let as_value = value_item_lib(
        "    const render: fn(i32) -> i32 = super::other;",
        "let f: fn(i32) -> i32 = super::render; assert_eq!(f(2), 3); assert_eq!(render(2), 4);",
    );
    assert_eq!(
        value_item_reading(&as_value).map(|(withheld, _)| withheld),
        Some(false),
        "{as_value}"
    );
    // A const in a sibling module is not in scope.
    let sibling = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[cfg(test)]\nmod elsewhere {\n    const render: fn(i32) -> i32 = super::other;\n}\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn bound() {\n        assert_eq!(render(2), 3);\n    }\n}\n";
    assert_eq!(
        value_item_reading(sibling),
        Some((false, true)),
        "{sibling}"
    );
    // A `cfg` alternative of the owner in the owner's own module keeps
    // both readings: the call is unsettled, not settled away.
    let alternative = "#[cfg(not(test))]\npub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             #[cfg(test)]\nconst render: fn(i32) -> i32 = other;\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[test]\nfn bound() {\n    assert_eq!(render(2), 4);\n}\n";
    assert_eq!(
        value_item_reading(alternative).map(|(withheld, _)| withheld),
        Some(false),
        "{alternative}"
    );
}

/// #14087 among same-named rivals: the item beats the glob of the
/// owner's module, so the call settles away instead of on the owner.
#[test]
fn a_local_value_item_beats_a_glob_of_the_owners_module() {
    let source = format!(
        "{RENDER_LIB}\n#[cfg(test)]\nmod tests {{\n    use crate::a::*;\n    \
             const render: fn(i32) -> i32 = crate::b::render;\n    \
             #[test]\n    fn through_the_const() {{ assert_eq!(render(2), 4); }}\n}}\n\
             #[cfg(test)]\nmod control {{\n    use crate::a::*;\n    \
             #[test]\n    fn through_the_glob() {{ assert_eq!(render(2), 3); }}\n}}\n"
    );
    let index = index(&[("src/lib.rs", source.as_str())]);
    assert_eq!(
        settle(&index, "::a::render", "through_the_const"),
        Some(CallTarget::Other)
    );
    assert_eq!(
        settle(&index, "::a::render", "through_the_glob"),
        Some(CallTarget::Owner)
    );
}

/// #14087 on the retained selection path: diff-mode related tests drop
/// the test whose only call is bound by the item, and keep the one that
/// reaches the owner through the glob.
#[test]
fn related_tests_drop_a_test_whose_bare_call_a_local_value_item_binds() {
    use crate::domain::{
        DeltaKind, Probe, ProbeFamily, ProbeId, RelationReason, SourceLocation, SymbolId,
    };
    let source = "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n\
             pub fn other(x: i32) -> i32 {\n    x * 2\n}\n\
             #[cfg(test)]\nmod hidden {\n    const render: fn(i32) -> i32 = super::other;\n    \
             #[test]\n    fn through_the_const() {\n        assert_eq!(render(2), 4);\n    }\n}\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n    \
             #[test]\n    fn through_the_glob() {\n        assert_eq!(render(2), 3);\n    }\n}\n";
    let index = index(&[("src/lib.rs", source)]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.id.0.ends_with("lib.rs::render"));
    assert!(owner.is_some(), "the root `render` must be indexed");
    let Some(owner) = owner else {
        return;
    };
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:render".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 1),
        owner: Some(SymbolId(owner.id.0.clone())),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: None,
        after: Some("x + 1".to_string()),
        expression: "x + 1".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let related: Vec<(String, RelationReason)> = super::super::related_tests::find_related_tests(
        &probe,
        Some(owner),
        &index,
        true,
        None,
        None,
    )
    .into_iter()
    .map(|(test, reason)| (test.name.clone(), reason))
    .collect();
    assert_eq!(
        related,
        vec![(
            "through_the_glob".to_string(),
            RelationReason::DirectOwnerCall
        )],
        "{source}"
    );
}

/// #14087 shape B: a `use` leaf spelled as a raw identifier binds the
/// plain name. Read as `r#render` it bound nothing a bare `render(..)`
/// could find, so a glob of the other module supplied the name instead.
#[test]
fn a_raw_identifier_import_leaf_binds_the_plain_name() {
    let source = "\
pub mod a {
    pub fn render(x: i32) -> i32 {
        x + 1
    }
}

pub mod b {
    pub fn render(x: i32) -> i32 {
        x * 2
    }
}

#[cfg(test)]
mod raw_beats_glob {
    use crate::a::*;
    use crate::b::r#render;

    #[test]
    fn raw_leaf_of_b_beside_a_glob_of_a() {
        assert_eq!(render(2), 4);
    }
}

#[cfg(test)]
mod raw_alone {
    use crate::a::r#render;

    #[test]
    fn raw_leaf_of_a() {
        assert_eq!(render(1), 2);
    }
}

#[cfg(test)]
mod raw_group {
    use crate::{r#b::{r#render}};

    #[test]
    fn raw_segments_in_a_group() {
        assert_eq!(render(2), 4);
    }
}

#[cfg(test)]
mod raw_rename {
    use crate::b::render as r#render;

    #[test]
    fn raw_rename_to_the_same_name() {
        assert_eq!(render(2), 4);
    }
}

pub mod r#c {
    pub fn render(x: i32) -> i32 {
        x * 3
    }

    #[cfg(test)]
    mod inside_raw_module {
        use super::*;

        #[test]
        fn glob_of_the_raw_declared_parent() {
            assert_eq!(render(2), 6);
        }
    }
}

#[cfg(test)]
mod raw_declared_module {
    use crate::r#c::render;

    #[test]
    fn raw_path_to_a_raw_declared_module() {
        assert_eq!(render(2), 6);
    }
}

#[cfg(test)]
mod plain_path_to_raw_module {
    use crate::c::render;

    #[test]
    fn plain_path_to_a_raw_declared_module() {
        assert_eq!(render(2), 6);
    }
}
";
    let index = index(&[("src/lib.rs", source)]);
    let a = "lib.rs::a::render";
    let b = "lib.rs::b::render";
    // A module declared `mod r#c` is the module `c`: an import path
    // spelled either way, and a glob of it from inside, reach its
    // `render` and no other.
    for test in [
        "raw_path_to_a_raw_declared_module",
        "plain_path_to_a_raw_declared_module",
        "glob_of_the_raw_declared_parent",
    ] {
        assert_eq!(
            settle(&index, "::r#c::render", test),
            Some(CallTarget::Owner),
            "{test} against c"
        );
        assert_eq!(
            settle(&index, a, test),
            Some(CallTarget::Other),
            "{test} against a"
        );
    }
    for (test, on_a, on_b) in [
        (
            "raw_leaf_of_b_beside_a_glob_of_a",
            CallTarget::Other,
            CallTarget::Owner,
        ),
        ("raw_leaf_of_a", CallTarget::Owner, CallTarget::Other),
        (
            "raw_segments_in_a_group",
            CallTarget::Other,
            CallTarget::Owner,
        ),
        (
            "raw_rename_to_the_same_name",
            CallTarget::Other,
            CallTarget::Owner,
        ),
    ] {
        assert_eq!(settle(&index, a, test), Some(on_a), "{test} against a");
        assert_eq!(settle(&index, b, test), Some(on_b), "{test} against b");
    }
}

/// #12857: an attribute macro on a generated test can rewrite its body,
/// including adding a rebinding `use`, so the test must not borrow the
/// invocation-site scopes. Known harness and body-preserving attributes
/// keep the credit.
#[test]
fn attribute_macro_on_a_generated_test_takes_no_invocation_scopes()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-macro-attr-identity-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::create_dir_all(root.join("tests"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"modules\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    std::fs::write(root.join("src/lib.rs"), "pub mod a;\npub mod b;\n")?;
    std::fs::write(
        root.join("src/a.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 1\n}\n",
    )?;
    std::fs::write(
        root.join("src/b.rs"),
        "pub fn render(x: i32) -> i32 {\n    x + 2\n}\n",
    )?;
    std::fs::write(
        root.join("tests/gen.rs"),
        "macro_rules! harness {\n    ($name:ident) => {\n        #[test]\n        #[ignore]\n        #[allow(unused)]\n        #[doc = \"Checks an opening ( token\"]\n        #[must_use = \"x\"]\n        #[doc = \"x\"]\n        #[deprecated = \"x\"]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmacro_rules! injected {\n    ($name:ident) => {\n        #[test]\n        #[helpers::inject]\n        fn $name() {\n            assert_eq!(render(1), 2);\n        }\n    };\n}\n\nmod cases {\n    use modules::a::render;\n    harness!(harness_case);\n    injected!(injected_case);\n}\n",
    )?;
    let index = crate::analysis::facts::build_index(
        &root,
        &[
            PathBuf::from("src/lib.rs"),
            PathBuf::from("src/a.rs"),
            PathBuf::from("src/b.rs"),
            PathBuf::from("tests/gen.rs"),
        ],
    );
    let _ = std::fs::remove_dir_all(&root);
    let index = index?;
    // Positive control: `#[ignore]`, `#[allow]` and `#[doc]` do not rewrite
    // a body, even when a doc string holds an unmatched `(`.
    assert_eq!(
        settle(&index, "/a.rs::render", "harness_case"),
        Some(CallTarget::Owner)
    );
    // The unknown attribute macro must be indexed, or the negative below
    // is vacuous.
    assert!(
        index
            .tests()
            .iter()
            .any(|test| test.name == "injected_case"),
        "the attribute-macro case must be indexed"
    );
    assert_ne!(
        settle(&index, "/a.rs::render", "injected_case"),
        Some(CallTarget::Owner)
    );
    Ok(())
}

/// #16078: only a path that opens with `::` yields an extern-prelude first
/// segment; a relative path, a qualified-type head and a raw segment do not.
#[test]
fn extern_path_first_segment_reads_only_a_leading_separator() {
    assert_eq!(
        extern_path_first_segment("assert!(::pricing::"),
        Some("pricing")
    );
    assert_eq!(
        extern_path_first_segment("let x = :: std :: cmp ::"),
        Some("std")
    );
    assert_eq!(extern_path_first_segment("::pricing::"), Some("pricing"));
    for head in [
        "assert!(pricing::",
        "assert!(",
        "assert!(::",
        "<T as ::pricing::Price>::",
        "Vec::<u8>::",
        "::r#pricing::",
        "x.",
    ] {
        assert_eq!(extern_path_first_segment(head), None, "{head}");
    }
}

/// #16078: a `use` item that opens with `::` reports its first segment as
/// an extern-prelude one; a plain `use` does not.
#[test]
fn use_item_first_segment_marks_a_leading_separator() {
    let body = "use ::pricing::discount;\nuse pricing::tax;\n";
    let at = body.find("discount").unwrap_or_default();
    assert_eq!(use_item_first_segment(body, at), Some(("pricing", true)));
    let at = body.find("tax").unwrap_or_default();
    assert_eq!(use_item_first_segment(body, at), Some(("pricing", false)));
}

/// #18913: the raw scan in front of the `include!` parse. A miss means the
/// file holds no token sequence `include !`, so it is answered without a
/// parse; every invocation spelling still reaches the parser.
#[test]
fn only_a_spelled_include_invocation_is_parsed_for_include() {
    use crate::analysis::syntax::nesting_parse_calls;
    for prose in [
        "// this file includes helpers\nfn f() {}\n",
        "const A: &str = include_str!(\"a.txt\");\nconst B: &[u8] = include_bytes!(\"b\");\n",
        "fn includes(include_dirs: usize) -> usize { include_dirs }\n",
        "fn preinclude() {}\nfn include_all() {}\nstruct S { include: bool }\n",
        // Does not parse cleanly, and spells no invocation.
        "// include the rest\nfn broken( {\n",
    ] {
        let before = nesting_parse_calls();
        assert!(!source_includes_a_file(prose), "{prose}");
        assert_eq!(nesting_parse_calls(), before, "{prose}");
    }
    for invocation in [
        "include!(\"generated.rs\");\n",
        "include !(\"generated.rs\");\n",
        "include\n\t!(\"generated.rs\");\n",
        "include\u{b}!(\"generated.rs\");\n",
        "r#include!(\"generated.rs\");\n",
        "include/* why */!(\"generated.rs\");\n",
        "mod m { include! { \"generated.rs\" } }\n",
    ] {
        assert!(spells_include_invocation(invocation), "{invocation}");
        assert!(source_includes_a_file(invocation), "{invocation}");
    }
    // A spelled invocation in a source that does not parse cleanly counts.
    assert!(source_includes_a_file(
        "include!(\"generated.rs\");\nfn broken( {\n"
    ));
    // A non-ASCII neighbour is left to the parser, which reads another name.
    assert!(spells_include_invocation("fn f() { \u{e9}include!(); }\n"));
    assert!(spells_include_invocation("fn f() { include\u{e9}(); }\n"));
    // The scan only decides whether to parse: an invocation spelled in a
    // string reaches the parser, which finds no macro call.
    let quoted = "const HELP: &str = \"use include!(path)\";\n";
    let before = nesting_parse_calls();
    assert!(spells_include_invocation(quoted));
    assert!(!source_includes_a_file(quoted));
    assert_eq!(nesting_parse_calls(), before + 1);
}

/// #18222: the per-file reading behind [`scan_call_identity_shapes`] fans
/// out off the rayon pool and runs in line on a pool worker; the fold keeps
/// index order, so both produce the same shapes.
#[test]
fn call_identity_shapes_agree_fanned_out_and_in_line() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-call-identity-fanout-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let files: &[(&str, &str)] = &[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/inc\", \"crates/mount\"]\n",
        ),
        (
            "crates/inc/Cargo.toml",
            "[package]\nname = \"inc\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "crates/inc/src/lib.rs",
            "include!(\"gen.rs\");\npub mod a;\n",
        ),
        ("crates/inc/src/main.rs", "fn main() {}\n"),
        ("crates/inc/src/a.rs", "pub fn f() -> i32 { 1 }\n"),
        (
            "crates/mount/Cargo.toml",
            "[package]\nname = \"mount\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "crates/mount/src/lib.rs",
            "#[path = \"../../inc/src/a.rs\"]\npub mod moved;\n",
        ),
        (
            "crates/mount/tests/t.rs",
            "#[path = \"t/helper.rs\"]\nmod helper;\n#[test]\nfn t() { assert_eq!(1, 1); }\n",
        ),
        ("crates/mount/tests/t/helper.rs", "pub fn h() {}\n"),
    ];
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    let sources: Vec<PathBuf> = files
        .iter()
        .filter(|(path, _)| path.ends_with(".rs"))
        .map(|(path, _)| PathBuf::from(path))
        .collect();
    let index = crate::analysis::facts::build_index(&root, &sources);
    let _ = std::fs::remove_dir_all(&root);
    let index = index?;
    let project = |shapes: BTreeMap<Option<String>, Arc<PackageCallIdentityShape>>| {
        shapes
            .into_iter()
            .map(|(package, shape)| {
                (
                    package,
                    (
                        shape.remaps_module_paths,
                        shape.remaps_test_modules,
                        shape.includes_source,
                        shape.mounts_outside_directory,
                        format!("{:?}", shape.layout),
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    assert!(crate::analysis::classify::owner_pin::nested_parallelism_allowed());
    let fanned_out = project(scan_call_identity_shapes(&index));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build()?;
    let in_line = pool.install(|| {
        assert!(!crate::analysis::classify::owner_pin::nested_parallelism_allowed());
        project(scan_call_identity_shapes(&index))
    });
    assert_eq!(fanned_out, in_line);
    // Priming on a pool worker may fan out, only inside its own scope, and
    // stores exactly what the lazy first read computes.
    assert!(index.call_identity_memos.shapes.get().is_none());
    pool.install(|| {
        crate::analysis::classify::owner_pin::with_primed_scan_fan_out(|| {
            assert!(crate::analysis::classify::owner_pin::scan_fans_out());
        });
        assert!(!crate::analysis::classify::owner_pin::scan_fans_out());
        prime_call_identity_shapes(&index);
    });
    let primed = index.call_identity_memos.shapes.get().cloned().map(project);
    assert_eq!(primed.as_ref(), Some(&fanned_out));
    // Fixture controls: one package includes a file, the other mounts one
    // outside its directory and remaps a test module.
    let flags: Vec<_> = fanned_out
        .values()
        .map(|shape| (shape.0, shape.1, shape.2, shape.3))
        .collect();
    assert!(flags.iter().any(|flags| flags.2), "{fanned_out:?}");
    assert!(flags.iter().any(|flags| flags.3), "{fanned_out:?}");
    assert!(flags.iter().any(|flags| flags.1), "{fanned_out:?}");
    Ok(())
}

/// #19525: a fanned-out reading runs on pool workers, and the committed-source
/// overlay is per thread. Each worker must install the caller's overlay, or a
/// committed-history check reads the working-tree manifest for a file's
/// package: here the committed manifest moves the library root and the
/// working tree does not.
#[test]
fn fanned_out_call_identity_readings_see_the_callers_overlay()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    const WORKTREE: &str = "[package]\nname = \"orders\"\nversion = \"0.1.0\"\n";
    const COMMITTED: &str =
        "[package]\nname = \"orders\"\nversion = \"0.1.0\"\n[lib]\npath = \"custom/lib.rs\"\n";
    let files: &[(&str, &str)] = &[
        ("Cargo.toml", "[workspace]\nmembers = [\"orders\"]\n"),
        ("orders/Cargo.toml", WORKTREE),
        ("orders/custom/lib.rs", "pub mod price;\n"),
        ("orders/custom/price.rs", "pub fn price() -> u32 { 1 }\n"),
    ];
    let keys = |overlaid: bool,
                fan_out: bool|
     -> Result<Vec<Option<String>>, Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-call-identity-overlay-{}-{overlaid}-{fan_out}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        // Removes the fixture on every exit, including a failed `?` or assert.
        struct RemoveOnDrop(PathBuf);
        impl Drop for RemoveOnDrop {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = RemoveOnDrop(root.clone());
        for (path, text) in files {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, text)?;
        }
        let sources: Vec<PathBuf> = files
            .iter()
            .filter(|(path, _)| path.ends_with(".rs"))
            .map(|(path, _)| PathBuf::from(path))
            .collect();
        let overlay = overlaid.then(|| {
            std::sync::Arc::new(CommittedSourceOverlay::from_entries(
                &root,
                [("orders/Cargo.toml", Some(COMMITTED.as_bytes()))],
            ))
        });
        // A fresh index per reading: the member-crate authority caches roots.
        let scan = || -> Result<Vec<Option<String>>, String> {
            let index = crate::analysis::facts::build_index(&root, &sources)?;
            Ok(scan_call_identity_shapes(&index).into_keys().collect())
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build()?;
        let read = if fan_out {
            // Off the pool: every reading runs on a global-pool worker.
            assert!(crate::analysis::classify::owner_pin::scan_fans_out());
            with_overlay(overlay, scan)
        } else {
            pool.install(|| {
                assert!(!crate::analysis::classify::owner_pin::scan_fans_out());
                with_overlay(overlay, scan)
            })
        };
        Ok(read?)
    };
    let committed_in_line = keys(true, false)?;
    let worktree_in_line = keys(false, false)?;
    // Fixture control: the two manifests place the files differently.
    assert_ne!(committed_in_line, worktree_in_line);
    assert_eq!(keys(true, true)?, committed_in_line);
    assert_eq!(keys(false, true)?, worktree_in_line);
    Ok(())
}

/// #19954: every test of a file asks the spelled-call guard about the same
/// file, so the file is parsed for the first call only.
#[test]
fn the_spelled_call_guard_reads_a_test_file_once() {
    let index = index(&[(
        "src/lib.rs",
        "pub struct C;\nimpl C {\n    pub fn check(qty: u32) -> bool { qty >= 10 }\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() { assert!(crate::C::check(10)); }\n    #[test]\n    fn two() { assert!(!crate::C::check(9)); }\n}\n",
    )]);
    let file = Path::new("src/lib.rs");
    let first = spelled_inherent_owner::test_file_reading(&index, file);
    let second = spelled_inherent_owner::test_file_reading(&index, file);
    assert!(
        matches!((&first, &second), (Some(first), Some(second)) if std::sync::Arc::ptr_eq(first, second)),
        "the second call must reuse the first reading"
    );
}

/// #8629: a pair whose test file defines no free function with the owner's
/// name is answered before a memo key is built, and every pair gets the
/// answer the full reading gives.
#[test]
fn a_test_file_without_a_rival_is_answered_before_the_key_is_built() {
    let prod =
        "pub fn score() -> i32 { 1 }\npub fn r#total() -> i32 { 2 }\npub fn plain() -> i32 { 3 }\n";
    // `score`: a rival in a module, called through it. `total`: a rival at
    // the file root under a raw name. `plain`: no rival; a method and an
    // associated function of that name are not free functions.
    let rivals = "mod local { pub fn score() -> i32 { 0 } }\nfn total() -> i32 { 0 }\nstruct S;\nimpl S { fn plain(&self) -> i32 { 0 } }\ntrait T { fn plain(); }\n\n#[test]\nfn through_module() { assert_eq!(local::score(), 0); }\n\n#[test]\nfn bare_total() { assert_eq!(total(), 0); }\n\n#[test]\nfn calls_plain() { assert_eq!(modules::plain(), 3); }\n";
    let none =
        "#[test]\nfn far() { assert_eq!(modules::score(), 1); assert_eq!(modules::total(), 2); }\n";
    let index = index(&[
        ("src/lib.rs", prod),
        ("tests/rivals.rs", rivals),
        ("tests/none.rs", none),
    ]);
    let owners: Vec<&FunctionSummary> = index
        .functions()
        .iter()
        .filter(|function| function.file == Path::new("src/lib.rs"))
        .collect();
    assert_eq!(owners.len(), 3);
    let tests: Vec<&TestSummary> = index.tests().iter().collect();
    assert_eq!(tests.len(), 4);
    let mut withheld = Vec::new();
    let mut keyed = Vec::new();
    for owner in &owners {
        for test in &tests {
            let before = local_rival_keyed_asks();
            let answer = test_calls_only_through_local_rival_module(&index, owner, test);
            assert_eq!(
                answer,
                local_rival_module_reading(&index, owner, test),
                "{} / {}",
                owner.name,
                test.name
            );
            if local_rival_keyed_asks() > before {
                keyed.push((owner.name.as_str(), test.name.as_str()));
            }
            if answer {
                withheld.push((owner.name.as_str(), test.name.as_str()));
            }
        }
    }
    assert_eq!(
        withheld,
        [("score", "through_module"), ("r#total", "bare_total")]
    );
    // Only the file that defines a rival of that owner builds keys: three
    // tests for `score`, three for `total`, none for `plain` or `none.rs`.
    assert_eq!(keyed.len(), 6, "{keyed:?}");
    assert!(
        keyed
            .iter()
            .all(|(owner, test)| *owner != "plain" && *test != "far"),
        "{keyed:?}"
    );
}

/// #23711: the "this test file declares its own function of that name"
/// answer is kept per test file and owner name. Two test files and two
/// owners in one index must each keep their own answer, asked in any order
/// and more than once.
#[test]
fn the_file_root_rival_answer_is_kept_per_test_file_and_owner_name() {
    let prod = "pub fn discounted_total(a: i32, t: i32) -> i32 { if a >= t { a - 10 } else { a } }\n\npub fn other_total(a: i32) -> i32 { a + 1 }\n";
    let rival_file = |rival: &str, test: &str| {
        format!(
            "fn {rival}(_a: i32, _t: i32) -> i32 {{ 777 }}\n\n#[test]\nfn {test}() {{\n    use discount_lib::*;\n    assert_eq!(discounted_total(100, 100), 90);\n    assert_eq!(other_total(1, 1), 2);\n}}\n"
        )
    };
    let mut index = index(&[
        ("src/lib.rs", prod),
        ("tests/a.rs", &rival_file("discounted_total", "in_a")),
        ("tests/b.rs", &rival_file("other_total", "in_b")),
    ]);
    // The tests name the owner's crate `discount_lib`, as its manifest would.
    index.package_names.insert("discount_lib".to_string());
    let overrides = |owner: &str, test: &str| {
        let owner = index
            .functions()
            .iter()
            .find(|function| function.file == Path::new("src/lib.rs") && function.name == owner);
        let test = index
            .tests()
            .iter()
            .find(|candidate| candidate.name == test);
        owner
            .zip(test)
            .map(|(owner, test)| test_body_glob_overrides_file_root_fn_rival(&index, owner, test))
    };
    for _ in 0..2 {
        assert_eq!(overrides("discounted_total", "in_a"), Some(true));
        assert_eq!(
            overrides("discounted_total", "in_b"),
            Some(false),
            "tests/b.rs declares no function of that name"
        );
        assert_eq!(
            overrides("other_total", "in_a"),
            Some(false),
            "tests/a.rs declares no function of that name"
        );
        assert_eq!(overrides("other_total", "in_b"), Some(true));
    }
}
