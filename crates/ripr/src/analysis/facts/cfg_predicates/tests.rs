#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

#[test]
fn plain_test_gate_excludes_conditional_attribute_expansion() {
    for (text, expected) in [
        ("#[cfg(test)]", true),
        ("#[ cfg ( test ) ]", true),
        ("#[cfg(/* ordinary gate */ test)]", true),
        ("#![cfg(test)]", false),
        ("#[cfg(all(test))]", false),
        ("#[cfg(not(test))]", false),
        ("#[cfg(any(test, feature = \"other\"))]", false),
        ("#[cfg(\"test\")]", false),
        ("#[cfg_attr(test, factory)]", false),
        ("#[cfg_attr(test, cfg(test))]", false),
        ("#[cfg(test,)]", false),
        ("#[cfg(r#test)]", false),
        ("#[tool::cfg(test)]", false),
        ("#[factory]", false),
        ("#[derive(Factory)]", false),
        ("#[test]", false),
        ("#[cfg(test)", false),
    ] {
        assert_eq!(attribute_is_plain_test_gate(text), expected, "{text}");
    }
}

#[test]
fn inactive_prelude_flags_keep_unknown_and_malformed_boundaries() {
    for attribute in [
        "#![cfg_attr(not(test), no_std)]",
        "#![cfg_attr(not(test), no_std, allow(dead_code))]",
        "#![cfg_attr(not(test), allow(dead_code), no_implicit_prelude)]",
        "#![cfg_attr(not(test), no_std, warn(dead_code, clippy::all, reason=\"test scope\"))]",
        "#![cfg_attr(not(test), no_std, deny(dead_code), forbid(unused), expect(clippy::all))]",
        "#![cfg_attr(not(test), no_implicit_prelude)]",
        "#[ cfg_attr ( any(), no_std, ) ]",
        "#[cfg_attr(all(not(test), feature = \"maybe\"), no_std)]",
        "#[cfg_attr(not(test) /* test */, no_std, no_implicit_prelude)]",
    ] {
        assert!(
            attribute_is_known_inactive_prelude_flags(attribute),
            "{attribute}"
        );
    }
    for attribute in [
        "#![no_std]",
        "#![no_implicit_prelude]",
        "#![cfg_attr(test, no_std)]",
        "#![cfg_attr(test, no_implicit_prelude)]",
        "#![cfg_attr(feature = \"maybe\", no_std)]",
        "#![cfg_attr(feature = \"maybe\", no_implicit_prelude)]",
        "#![cfg_attr(not(test), cfg_attr(not(test), no_std))]",
        "#![cfg_attr(not(test), cfg_attr(test, no_implicit_prelude))]",
        "#![cfg_attr(not(test), no_std =)]",
        "#![cfg_attr(not(test), no_std +)]",
        "#![cfg_attr(not(test), no_std::)]",
        "#![cfg_attr(not(test), no_std(opaque))]",
        "#![cfg_attr(test, no_std, allow(dead_code))]",
        "#![cfg_attr(feature=\"maybe\", no_implicit_prelude, allow(dead_code))]",
        "#![cfg_attr(not(test), no_std, allow(dead_code +))]",
        "#![cfg_attr(not(test), no_std, allow(dead_code, reason=1))]",
        "#![cfg_attr(not(test), no_std, allow(dead_code, reason=concat!(\"why\")))]",
        "#![cfg_attr(not(test), no_std, r#allow(dead_code))]",
        "#![cfg_attr(not(test), no_std, tool::allow(dead_code))]",
        "#![cfg_attr(not(test), no_std, allow(reason=\"why\", dead_code))]",
        "#![cfg_attr(not(test), no_std, allow(dead_code, reason=\"a\", reason=\"b\"))]",
        "#![cfg_attr(not(test), no_std, allow())]",
        "#![cfg_attr(not(test), no_std, allow)]",
        "#![cfg_attr(not(test), no_std, opaque_attr)]",
        "#![cfg_attr(not(test), no_std, crate_name=\"other\")]",
        "#![cfg_attr(not(test), no_std, cfg_attr(not(test), allow(dead_code)))]",
        "#![cfg_attr(not(test), r#no_std)]",
        "#![cfg_attr(not(test))]",
        "#![cfg_attr(not(test),)]",
        "#![cfg_attr(not(test), no_std]",
        "#![r#cfg_attr(not(test), no_std)]",
        "#![doc = \"cfg_attr(not(test), no_std)\"]",
    ] {
        assert!(
            !attribute_is_known_inactive_prelude_flags(attribute),
            "{attribute}"
        );
    }
}

#[test]
fn cfg_predicate_spelling_table_pins_requires_test_forms() {
    let requires_test = [
        "#[cfg(test)]",
        // Whitespace variants: trivia cannot change the term structure.
        "#[ cfg ( test ) ]",
        "#[cfg( test )]",
        "#[cfg(all(test, unix))]",
        "#[cfg(all(unix, test))]",
        "#[cfg(all(unix, windows, test))]",
        // Nested conjunctions require test at any depth (issue #3530).
        "#[cfg(all(unix, all(test, feature = \"slow\")))]",
        "#[cfg(all(all(test, unix), windows))]",
        // A trailing comma still leaves the `test` conjunct.
        "#[cfg(all(test,))]",
        // Comments and raw strings cannot break the structural conjunct.
        "#[cfg(all(feature = \"slow\" /* fake ,test, */, test))]",
        "#[cfg(all(unix, test, feature = r#\"slow,test\"#))]",
        // Inner-attribute form gates its module the same way.
        "#![cfg(test)]",
    ];

    for spelling in requires_test {
        assert_eq!(
            classify_attribute(spelling),
            CfgTestRequirement::RequiresTest,
            "structurally test-required spelling must classify requires_test: {spelling}"
        );
        assert!(
            attribute_requires_test(spelling),
            "requires_test spelling must gate on test: {spelling}"
        );
    }
}

#[test]
fn alternatives_negation_literals_and_lookalikes_stay_production() {
    let expectations: &[(&str, CfgTestRequirement)] = &[
        // Alternatives admit non-test builds.
        (
            "#[cfg(any(test, unix))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        (
            "#[cfg(all(any(test, feature = \"slow\"), unix))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        // Negation is provably not a test requirement.
        ("#[cfg(not(test))]", CfgTestRequirement::IndependentOfTest),
        (
            "#[cfg(not(any(test, unix)))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Key-value literals and lookalike identifiers cannot earn the role.
        (
            "#[cfg(target_os = \"test\")]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(feature = \"test\")]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(test_support)]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Substring control: `test` inside a value is not a conjunct.
        (
            "#[cfg(all(unix, feature = \"test\"))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(all(feature = \"slow,test\", unix))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(all(feature = r#\"slow,test\"#, unix))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        (
            "#[cfg(all(feature = \"slow\" /*,test,*/, unix))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Non-cfg attributes are not this authority's test gates.
        ("#[inline]", CfgTestRequirement::IndependentOfTest),
        ("#[tokio::test]", CfgTestRequirement::IndependentOfTest),
    ];

    for (spelling, expected) in expectations {
        assert_eq!(
            &classify_attribute(spelling),
            expected,
            "spelling must not classify requires_test: {spelling}"
        );
        assert!(
            !attribute_requires_test(spelling),
            "spelling must stay production: {spelling}"
        );
    }

    // A lookalike identifier next to a real conjunct still requires test.
    assert_eq!(
        classify_attribute("#[cfg(all(testsupport, test))]"),
        CfgTestRequirement::RequiresTest,
        "the exact `test` conjunct remains authoritative next to lookalikes"
    );
}

#[test]
fn malformed_and_unsupported_predicates_stay_unknown() {
    let unknown = [
        "#[cfg()]",
        "#[cfg(all())]",
        "#[cfg(any())]",
        // Unbalanced input cannot be established.
        "#[cfg(test",
        "#[cfg(all(test, unix)]",
        "#[cfg(test)))]",
        // String content is opaque, so a string predicate is not a term.
        "#[cfg(\"test\")]",
        // Two bare words in one predicate are not a supported shape.
        "#[cfg(test unix)]",
        "#[cfg(test, unix)]",
        // Unsupported call shapes stay unknown.
        "#[cfg(mixed(test))]",
    ];

    for spelling in unknown {
        assert_eq!(
            classify_attribute(spelling),
            CfgTestRequirement::Unknown,
            "malformed or unsupported spelling must fail closed: {spelling}"
        );
        assert!(
            !attribute_requires_test(spelling),
            "unknown must never gate on test: {spelling}"
        );
    }
}

#[test]
fn cfg_attr_forms_never_require_test() {
    let expectations: &[(&str, CfgTestRequirement)] = &[
        // A test-conditional lint does not make the item test-only.
        (
            "#[cfg_attr(test, allow(dead_code))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // A test-conditional cfg(feature) does not remove non-test builds.
        (
            "#[cfg_attr(test, cfg(feature = \"slow\"))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // The issue's own example: a test-requiring outer condition with a
        // non-test inner gate does not itself gate the item on test.
        (
            "#[cfg_attr(all(feature = \"internal-tests\", test), cfg(unix))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Conditional introduction of cfg(test) may include a test build,
        // but feature activation is not established.
        (
            "#[cfg_attr(feature = \"internal-tests\", cfg(test))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        (
            "#[cfg_attr(test, cfg(any(test, unix)))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        (
            "#[cfg_attr(any(test, unix), cfg(test))]",
            CfgTestRequirement::MayIncludeTest,
        ),
        // Plain conditional lints stay independent.
        (
            "#[cfg_attr(feature = \"x\", allow(dead_code))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Documented bound: nested cfg_attr introductions are not credited.
        (
            "#[cfg_attr(test, cfg_attr(test, cfg(test)))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        // Malformed cfg_attr forms fail closed.
        ("#[cfg_attr()]", CfgTestRequirement::Unknown),
        ("#[cfg_attr(test)]", CfgTestRequirement::Unknown),
        ("#[cfg_attr(test, cfg(test]", CfgTestRequirement::Unknown),
        (
            "#[cfg_attr(unreadable condition, cfg(test))]",
            CfgTestRequirement::Unknown,
        ),
    ];

    for (spelling, expected) in expectations {
        assert_eq!(
            &classify_attribute(spelling),
            expected,
            "cfg_attr classification drifted from the closed model: {spelling}"
        );
        assert!(
            !attribute_requires_test(spelling),
            "cfg_attr must never promote an item to test-only: {spelling}"
        );
    }
}

/// Conditional `path` introductions make a module's file target
/// configuration-dependent (#3533): every spelling that introduces `path`
/// from a `cfg_attr` must be detected so the module-path producer fails
/// closed to a typed unknown instead of resolving the default layout.
#[test]
fn cfg_attr_introduced_path_attributes_are_detected() {
    // The review's exact spelling: a conditional test target next to the
    // test gate that activates it.
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg(test)]",
        "#[cfg_attr(test, path = \"test_impl.rs\")]",
    ]));
    // Platform selection shape.
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(windows, path = \"windows.rs\")]",
    ]));
    // A non-literal introduction value, and the bare attribute head.
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(feature = \"x\", path = concat!(env!(\"OUT_DIR\"), \"gen.rs\"))]",
    ]));
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(feature = \"x\", path)]",
    ]));
    // Nested cfg_attr introductions are followed: a missed conditional
    // `path` would resolve the wrong module file (over-emission direction).
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(unix, cfg_attr(test, path = \"unix_test.rs\"))]",
    ]));
    // Whitespace inside the introduced attribute still matches.
    assert!(super::attributes_conditionally_introduce_path([
        "#[ cfg_attr( test , path = \"late.rs\" ) ]",
    ]));
    // Raw-identifier spelling of the introduced attribute (#7161).
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(windows, r#path = \"windows.rs\")]",
    ]));
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(feature = \"x\", r#path)]",
    ]));
}

#[test]
fn a_test_build_is_not_a_miri_run() {
    for (text, expected) in [
        ("#[cfg(miri)]", Some(false)),
        ("#[cfg(not(miri))]", Some(true)),
        ("#[cfg(all(test, not(miri)))]", Some(true)),
        ("#[cfg(any(miri, unix))]", None),
        ("#[cfg_attr(miri, cfg(any()))]", Some(true)),
        // Another name keeps its doubt, and so does a value under this one.
        ("#[cfg(miri_native)]", None),
        ("#[cfg(miri = \"1\")]", None),
    ] {
        assert_eq!(attribute_test_build_availability(text), expected, "{text}");
    }
    assert!(!attribute_may_introduce(
        "#[cfg_attr(miri, ignore)]",
        "ignore"
    ));
    assert!(attribute_may_introduce(
        "#[cfg_attr(not(miri), ignore)]",
        "ignore"
    ));
    assert!(attribute_may_introduce(
        "#[cfg_attr(windows, ignore)]",
        "ignore"
    ));
    assert!(attribute_introduces_bare(
        "#[cfg_attr(not(miri), ignore)]",
        "ignore"
    ));
    // Some build does satisfy it.
    assert!(!attribute_disables_every_build("#[cfg(miri)]"));
}

/// Controls: cfg_attr without a `path` introduction, direct `#[path]`,
/// cfg key-value predicates whose strings mention path, and other
/// attributes must not be read as conditional module paths.
#[test]
fn non_path_cfg_attr_shapes_are_not_path_introductions() {
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg_attr(test, allow(dead_code))]",
    ]));
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg_attr(test, cfg(test))]",
    ]));
    // A direct `#[path]` is unconditional, not a conditional introduction.
    assert!(!super::attributes_conditionally_introduce_path([
        "#[path = \"direct.rs\"]",
    ]));
    assert!(!super::attributes_conditionally_introduce_path([
        "#[r#path = \"direct.rs\"]",
    ]));
    // The word `path` inside an opaque literal or a predicate value cannot
    // manufacture an introduction.
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg(feature = \"path\")]",
    ]));
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg_attr(test, doc = \"path = x\")]",
    ]));
    // A cfg(...) introduction is skipped entirely: its key-value custom
    // options are predicates, not attributes.
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg_attr(unix, cfg(path = \"x\"))]",
    ]));
    // Non-attribute text and malformed envelopes detect nothing.
    assert!(!super::attributes_conditionally_introduce_path([
        "fn plain() {}",
        "#[cfg_attr(test, path = \"unbalanced\"",
    ]));
}

/// An unlexable `cfg_attr` fails closed (#3533 review): Rust accepts Unicode
/// identifiers in predicate position (XID_Start/XID_Continue), so
/// `#[cfg_attr(é, path = "alternate.rs")]` is valid Rust the bounded ASCII
/// lexer cannot tokenize. Converting that lexer failure to `false` would let
/// the default-layout file resolve as the module child — the wrong identity.
/// Only a `cfg_attr` head fails closed; unrelated unlexable attributes must
/// not be read as conditional paths.
#[test]
fn unlexable_cfg_attr_conditions_fail_closed_to_conditional() {
    // Unicode identifier condition that introduces a path: conditional.
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(é, path = \"alternate.rs\")]",
    ]));
    // Inner-head spelling with surrounding whitespace.
    assert!(super::attributes_conditionally_introduce_path([
        "#![ cfg_attr( φόβος , path = \"inner.rs\") ]",
    ]));
    // The condition is unreadable but no path is introduced: still
    // conditional (unreadable arguments could hide a nested introduction).
    assert!(super::attributes_conditionally_introduce_path([
        "#[cfg_attr(测试, allow(dead_code))]",
    ]));
    // Non-cfg_attr controls: Unicode in an unrelated attribute cannot
    // manufacture a conditional path.
    assert!(!super::attributes_conditionally_introduce_path([
        "#[allow(é)]",
    ]));
    assert!(!super::attributes_conditionally_introduce_path([
        "#[doc = \"café\"]",
    ]));
    // cfg_attr-prefixed lookalike heads are different attributes.
    assert!(!super::attributes_conditionally_introduce_path([
        "#[cfg_attrs(é, path = \"x.rs\")]",
    ]));
    assert!(!super::attributes_conditionally_introduce_path([
        "#[my_cfg_attr(é, path = \"x.rs\")]",
    ]));
}

#[test]
fn multiple_attributes_compose_conjunctively_without_optimism() {
    // A definitely test-required gate dominates independent gates.
    assert!(attributes_require_test([
        "#[cfg(unix)]",
        "#[cfg(all(test, windows))]",
    ]));
    // Alternatives never promote, even next to other gates.
    assert!(!attributes_require_test([
        "#[cfg(any(test, unix))]",
        "#[cfg(windows)]",
    ]));
    // An unknown gate cannot strengthen an otherwise non-test item.
    assert!(!attributes_require_test([
        "#[cfg(unix)]",
        "#[cfg(all(test]"
    ]));
    // Optimistic cfg_attr handling would flip this control; the closed
    // model keeps it production (focused negative control, #3530).
    assert!(!attributes_require_test([
        "#[cfg_attr(feature = \"internal-tests\", cfg(test))]"
    ]));
}

#[test]
fn split_leading_attribute_extracts_balanced_prefix_with_literals() {
    assert_eq!(
        split_leading_attribute("#[cfg(test)] mod tests {"),
        Some(("#[cfg(test)]", " mod tests {"))
    );
    assert_eq!(
        split_leading_attribute("#![cfg(test)]"),
        Some(("#![cfg(test)]", ""))
    );
    // Bracket-looking string content must not close the attribute early.
    assert_eq!(
        split_leading_attribute("#[cfg(feature = \"]\")] let x = 1;"),
        Some(("#[cfg(feature = \"]\")]", " let x = 1;"))
    );
    assert_eq!(
        split_leading_attribute("   #[ cfg(test) ] mod m {"),
        Some(("#[ cfg(test) ]", " mod m {"))
    );
    // Incomplete or non-attribute text yields no split (fail closed).
    assert_eq!(split_leading_attribute("#[cfg(test"), None);
    assert_eq!(split_leading_attribute("fn plain() {}"), None);
    assert_eq!(split_leading_attribute(""), None);
}

#[test]
fn deeply_nested_predicates_fail_closed_instead_of_overflowing() {
    let deep = format!(
        "#[cfg(all({}test{}))]",
        "all(".repeat(4_000),
        ")".repeat(4_000)
    );
    assert_eq!(
        super::classify_attribute(&deep),
        CfgTestRequirement::Unknown,
        "exotic nesting depth must fail closed, not abort"
    );
}

#[test]
fn chained_not_predicates_classify_in_linear_work() {
    // Each `not` used to classify its operand twice, so the work doubled per
    // level: 34 levels ran for minutes and this depth would never return.
    let chained = format!("#[cfg({}unix{})]", "not(".repeat(60), ")".repeat(60));
    assert_eq!(
        super::classify_attribute(&chained),
        CfgTestRequirement::IndependentOfTest,
        "a readable chain inside the nesting bound keeps its reading"
    );
    for (text, expected) in [
        ("#[cfg(not(test))]", CfgTestRequirement::IndependentOfTest),
        (
            "#[cfg(not(not(test)))]",
            CfgTestRequirement::IndependentOfTest,
        ),
        ("#[cfg(not(bogus(unix)))]", CfgTestRequirement::Unknown),
        ("#[cfg(not())]", CfgTestRequirement::Unknown),
        ("#[cfg(not(test,))]", CfgTestRequirement::Unknown),
        ("#[cfg(not(test, unix))]", CfgTestRequirement::Unknown),
        ("#[cfg(not(,test))]", CfgTestRequirement::Unknown),
    ] {
        assert_eq!(super::classify_attribute(text), expected, "{text}");
    }
}

#[test]
fn split_handles_leading_whitespace_and_trailing_non_ascii() {
    let text = "   #[ cfg(test) ] mod m {";
    assert_eq!(
        super::split_leading_attribute(text),
        Some(("#[ cfg(test) ]", " mod m {"))
    );
    let non_ascii = "#[cfg(test)] mod módulos {";
    assert_eq!(
        super::split_leading_attribute(non_ascii),
        Some(("#[cfg(test)]", " mod módulos {"))
    );
}

#[test]
fn test_build_availability_preserves_unknown_and_boolean_identity() {
    for (text, expected) in [
        ("#[cfg(test)]", Some(true)),
        ("#![cfg(all())]", Some(true)),
        ("#[cfg(any())]", Some(false)),
        ("#[cfg(not(test))]", Some(false)),
        ("#[cfg(all(test, any()))]", Some(false)),
        ("#[cfg(any(test, feature = \"unknown\"))]", Some(true)),
        ("#[cfg(all(unix, any()))]", Some(false)),
        ("#[cfg(any(all(), unix))]", Some(true)),
        ("#[cfg(unix)]", None),
        ("#[cfg(feature = \"test\")]", None),
        ("#[cfg(all(test, feature = \"unknown\"))]", None),
        ("#[cfg(all(test,))]", Some(true)),
        ("#[cfg(all(test,,))]", None),
        ("#[cfg(any(test, not()))]", None),
        ("#[cfg(not(test, test))]", None),
        ("#[doc = \"cfg(any())\"]", Some(true)),
        ("#[warn(dead_code)]", Some(true)),
        ("#[cfg_attr(test, cfg(any()))]", Some(false)),
        (
            "#[cfg_attr(test, cfg_attr(all(), cfg(any())))]",
            Some(false),
        ),
        ("#[cfg_attr(not(test), cfg(any()))]", Some(true)),
        ("#[cfg_attr(unix, cfg(any()))]", None),
        ("#[cfg_attr(unix, allow(dead_code))]", Some(true)),
        ("#[cfg_attr(test,)]", None),
    ] {
        assert_eq!(attribute_test_build_availability(text), expected, "{text}");
    }
}

#[test]
fn module_gate_unestablished_cfg_reads_cfg_attr_expansions() {
    for (text, expected) in [
        ("#[cfg(feature = \"lang-python\")]", Some(true)),
        (
            "#[cfg_attr(all(), cfg(feature = \"lang-python\"))]",
            Some(true),
        ),
        ("#[cfg_attr(not(any()), cfg(feature = \"x\"))]", Some(true)),
        ("#[cfg_attr(all(), cfg(any()))]", None),
        ("#[cfg(any())]", None),
        ("#[cfg_attr(any(), cfg(feature = \"x\"))]", Some(false)),
        ("#[cfg_attr(unix, cfg(feature = \"x\"))]", None),
        ("#[cfg_attr(all(), inline)]", Some(false)),
        ("#[cfg_attr(all(), doc = \"x\")]", Some(false)),
        ("#[cfg(test)]", Some(false)),
        ("#[warn(dead_code)]", None),
    ] {
        assert_eq!(
            attribute_carries_unestablished_cfg_gate(text),
            expected,
            "{text}"
        );
    }
}

#[test]
fn every_build_disable_needs_a_predicate_false_without_any_atom() {
    for (text, expected) in [
        ("#[cfg(any())]", true),
        ("#[cfg( any ( ) )]", true),
        ("#[cfg(not(all()))]", true),
        ("#[cfg(all(unix, any()))]", true),
        ("#[cfg(all(test, not(all())))]", true),
        ("#[cfg(any(any(), not(all())))]", true),
        // rustc takes one predicate with an optional trailing comma.
        ("#[cfg(any(),)]", true),
        ("#[cfg(any(),,)]", false),
        ("#[cfg(any(), any())]", false),
        ("#[cfg(,)]", false),
        // `test` is a build atom here, not a test-build fact.
        ("#[cfg(not(test))]", false),
        ("#[cfg(test)]", false),
        ("#[cfg(any(unix, any()))]", false),
        ("#[cfg(feature = \"never\")]", false),
        ("#[cfg(all())]", false),
        ("#[cfg(not(any()))]", false),
        // Conditional, inner, malformed and raw spellings never disable.
        ("#[cfg_attr(all(), cfg(any()))]", false),
        ("#![cfg(any())]", false),
        ("#[cfg(any(,))]", false),
        ("#[cfg(not())]", false),
        ("#[r#cfg(any())]", false),
        ("#[cfg(r#any())]", false),
        ("#[doc = \"cfg(any())\"]", false),
    ] {
        assert_eq!(attribute_disables_every_build(text), expected, "{text}");
    }
}

#[test]
fn test_build_availability_refuses_raw_attribute_heads() {
    for text in [
        "#[r#cfg(any())]",
        "#[r#cfg_attr(test, cfg(any()))]",
        "#[cfg_attr(test, r#cfg(any()))]",
        "#[r#cfg(test)]",
        "#[r#cfg_attr(not(test), cfg(any()))]",
        "#[cfg(r#test)]",
        "#[cfg(r#all())]",
        "#[cfg(r#any())]",
        "#[r # cfg(any())]",
        "#[r/*comment*/#cfg(any())]",
        "#[cfg(r # test)]",
        "#[cfg_attr(test, r # cfg(any()))]",
    ] {
        assert_eq!(attribute_test_build_availability(text), None, "{text}");
    }
}

#[test]
fn rust_ident_name_strips_one_raw_identifier_prefix() {
    assert_eq!(super::rust_ident_name("path"), "path");
    assert_eq!(super::rust_ident_name("r#path"), "path");
    assert_eq!(super::rust_ident_name("cfg_attr"), "cfg_attr");
    assert_eq!(super::rust_ident_name("r#type"), "type");
    assert_eq!(super::rust_ident_name("rpath"), "rpath");
    assert_eq!(super::rust_ident_name(""), "");
}

#[test]
fn source_preservation_closes_stable_crate_metadata_without_cfg_credit() {
    for spelling in [
        "#![crate_name = \"metadata\"]",
        "#![crate_name = r#\"metadata\"#]",
        "#![crate_name = \"métadata\"]",
        "#![crate_name = \"metad\\u{61}ta\"]",
        "#![crate_type = \"lib\"]",
        "#![windows_subsystem = \"windows\"]",
        "#![windows_subsystem = r#\"console\"#]",
        "#![windows_subsystem = \"cons\\u{6f}le\"]",
        "#![no_builtins]",
        "#![no_implicit_prelude]",
        "#![debugger_visualizer(natvis_file = \"visualizer.natvis\")]",
        "#[debugger_visualizer(natvis_file = \"visualizer.natvis\")]",
        "#![debugger_visualizer(gdb_script_file = \"visualizer.py\",)]",
        "#![cfg_attr(test, debugger_visualizer(gdb_script_file = r#\"cfg,crate_type,test.py\"#))]",
        "#![cfg_attr(test, no_builtins)]",
        "#![cfg_attr(feature = \"test\", windows_subsystem = \"windows\")]",
    ] {
        assert!(attribute_preserves_source_items(spelling), "{spelling}");
        assert!(
            !attribute_requires_test(spelling),
            "literal metadata acquired cfg credit: {spelling}"
        );
        assert_eq!(
            attribute_test_build_availability(spelling),
            Some(true),
            "{spelling}"
        );
    }
    for spelling in [
        "#![crate_name = 1]",
        "#![crate_name = b\"metadata\"]",
        "#![crate_name = concat!(\"metadata\")]",
        "#![crate_name = \"\"]",
        "#![crate_name = \"bad-name\"]",
        "#![crate_type = \"unknown\"]",
        "#![windows_subsystem = \"unknown\"]",
        "#![windows_subsystem = 1]",
        "#![no_builtins()]",
        "#![foreign::crate_type = \"lib\"]",
        "#![r#crate_type = \"lib\"]",
        "#[crate_type = \"lib\"]",
        "#![debugger_visualizer(natvis_file = 1)]",
        "#![debugger_visualizer(natvis_file = b\"visualizer.natvis\")]",
        "#![debugger_visualizer(natvis_file = concat!(\"visualizer.natvis\"))]",
        "#![debugger_visualizer(natvis_file = \"\")]",
        "#![debugger_visualizer(other = \"visualizer.natvis\")]",
        "#![debugger_visualizer(natvis_file = \"visualizer.natvis\", gdb_script_file = \"visualizer.py\")]",
        "#![cfg(any())]",
        "#![cfg_attr(test, opaque_attr)]",
        "#![cfg_attr(feature = \"test\", opaque_attr)]",
        "#![unsafe(no_mangle)]",
        "#![proc_macro]",
    ] {
        assert!(!attribute_preserves_source_items(spelling), "{spelling}");
    }
    for spelling in [
        "#![cfg_attr(test, crate_name = \"metadata\")]",
        "#![cfg_attr(not(test), crate_name = \"metadata\")]",
        "#![cfg_attr(test, crate_type = \"lib\")]",
        "#![cfg_attr(not(test), crate_type = \"lib\")]",
        "#![cfg_attr(not(test), cfg_attr(not(test), crate_type = \"lib\"))]",
    ] {
        assert!(
            !attribute_preserves_source_items(spelling),
            "forbidden introduction: {spelling}"
        );
        // Availability is a different authority; the preservation repair
        // must not teach its shared CFG lexer to read literal contents.
        assert_eq!(
            attribute_test_build_availability(spelling),
            Some(true),
            "{spelling}"
        );
    }
}

#[test]
fn cfg_attr_introduces_test_only_under_a_predicate_known_true() {
    for (text, only_test) in [
        ("#[cfg_attr(all(), test)]", true),
        ("#[cfg_attr(test, test)]", true),
        ("#[ cfg_attr ( all ( ) , test ) ]", true),
        ("#[cfg_attr(not(any()), test)]", true),
        ("#[cfg_attr(all(), test, ignore)]", false),
        ("#[cfg_attr(all(), test, should_panic)]", false),
        ("#[cfg_attr(all(), should_panic, test)]", false),
        ("#[cfg_attr(all(), ignore)]", false),
        ("#[cfg_attr(any(), test)]", false),
        ("#[cfg_attr(feature = \"extra\", test)]", false),
        ("#[cfg_attr(all(), tokio::test)]", false),
        ("#[cfg_attr(all(), test(arg))]", false),
        ("#[cfg_attr(all(), r#test)]", false),
        ("#[cfg_attr(all(),)]", false),
        ("#[cfg_attr(all(), test", false),
        ("#[test]", false),
        ("#![cfg_attr(all(), test)]", false),
        ("#[cfg(test)]", false),
    ] {
        assert_eq!(attribute_introduces_only_test(text), only_test, "{text}");
    }
}

#[test]
fn cfg_attr_introduces_a_bare_sibling_only_under_a_predicate_known_true() {
    for (text, word, expected) in [
        ("#[cfg_attr(all(), ignore)]", "ignore", true),
        ("#[cfg_attr(all(), test, ignore)]", "ignore", true),
        ("#[cfg_attr(all(), should_panic)]", "should_panic", true),
        ("#[cfg_attr(any(), ignore)]", "ignore", false),
        ("#[cfg_attr(feature = \"x\", ignore)]", "ignore", false),
        ("#[cfg_attr(all(), ignore = \"slow\")]", "ignore", true),
        (
            "#[cfg_attr(all(), should_panic(expected = \"x\"))]",
            "should_panic",
            true,
        ),
        ("#[cfg_attr(all(), should_panic)]", "ignore", false),
        ("#[ignore]", "ignore", false),
    ] {
        assert_eq!(attribute_introduces_bare(text, word), expected, "{text}");
    }
}

/// #17464: only a feature outside the possibly-enabled set settles a gate;
/// `test`, target atoms, features that may be on and `cfg_attr` stay open.
#[test]
fn features_that_cannot_be_on_settle_a_gate() {
    let enabled: std::collections::BTreeSet<String> = ["default", "fast"]
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    for (text, expected) in [
        ("#[cfg(feature = \"extra\")]", Some(false)),
        ("#[cfg(not(feature = \"extra\"))]", Some(true)),
        ("#[cfg(not(feature = r\"extra\"))]", Some(true)),
        ("#![cfg(not(feature = \"extra\"))]", Some(true)),
        ("#[cfg(all(feature = \"extra\", unix))]", Some(false)),
        ("#[cfg(not(all(feature = \"extra\", unix)))]", Some(true)),
        ("#[cfg(any(feature = \"extra\", unix))]", None),
        ("#[cfg(not(any(feature = \"extra\", unix)))]", None),
        ("#[cfg(feature = \"fast\")]", None),
        ("#[cfg(not(feature = \"fast\"))]", None),
        ("#[cfg(test)]", None),
        ("#[cfg(not(test))]", None),
        ("#[cfg_attr(feature = \"extra\", cfg(any()))]", None),
        ("#[cfg(feature = \"extra\"", None),
        ("#[inline]", Some(true)),
    ] {
        assert_eq!(
            attribute_availability_with_features_off(text, &enabled),
            expected,
            "{text}"
        );
    }
}

/// #19134: the inherent-entry guards accept attributes that cannot add,
/// remove, rename or replace items, and keep refusing everything else. The
/// shared narrower list is unchanged for every other consumer.
#[test]
fn entry_attributes_accept_only_item_preserving_builtins() {
    for spelling in [
        "#[derive(Clone)]",
        "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]",
        "#[derive(std::clone::Clone, core::fmt::Debug, Hash)]",
        "#[derive(core::hash::Hash, std::cmp::PartialEq)]",
        "#[non_exhaustive]",
        "#[track_caller]",
        "#[repr(C)]",
        "#[repr(u8)]",
        "#[repr(C, align(8))]",
        "#[inline]",
        "#[inline(always)]",
        "#[cold]",
        "#[must_use]",
        "#[must_use = \"use it\"]",
        "#[automatically_derived]",
        "#[doc = \"text\"]",
        "#[deprecated]",
        "#[warn(unused)]",
        "#[cfg_attr(feature = \"x\", derive(Clone))]",
        "#![cfg_attr(docsrs, feature(doc_cfg))]",
        "#![cfg_attr(not(feature = \"std\"), no_std)]",
    ] {
        assert!(attribute_preserves_entry_items(spelling), "{spelling}");
    }
    for spelling in [
        "#[derive(Serialize)]",
        "#[derive(Clone, Serialize)]",
        "#[derive(serde::Serialize)]",
        "#[derive(foo::Clone)]",
        "#[derive(std::Clone)]",
        "#[derive(std::fmt::Clone)]",
        "#[derive()]",
        "#[derive]",
        "#[my_attr]",
        "#[tokio::test]",
        "#[cfg(feature = \"x\")]",
        "#[cfg_attr(feature = \"x\", derive(Custom))]",
        "#[cfg_attr(feature = \"x\", my_attr)]",
        "#[repr(C, other = \"x\")]",
        "#[non_exhaustive = 1 + 2]",
    ] {
        assert!(!attribute_preserves_entry_items(spelling), "{spelling}");
    }
    // The shared list other consumers read does not learn these builtins.
    for spelling in ["#[derive(Clone)]", "#[non_exhaustive]", "#[track_caller]"] {
        assert!(!attribute_preserves_source_items(spelling), "{spelling}");
    }
}

#[test]
fn a_cfg_attr_ancestor_cannot_gate_an_item_only_when_it_introduces_inert_attributes() {
    for spelling in [
        "#![cfg_attr(docsrs, feature(doc_cfg))]",
        "#![cfg_attr(not(feature = \"std\"), no_std)]",
        "#![cfg_attr(docsrs, warn(unused))]",
        "#[cfg_attr(feature = \"x\", derive(Clone), non_exhaustive)]",
    ] {
        assert!(cfg_attr_cannot_gate_item(spelling), "{spelling}");
    }
    for spelling in [
        "#![cfg(docsrs)]",
        "#[cfg(feature = \"x\")]",
        "#[derive(Clone)]",
        "#[cfg_attr(feature = \"x\", path = \"other.rs\")]",
        "#[cfg_attr(feature = \"x\", macro_use)]",
        "#[cfg_attr(any(), path = \"other.rs\")]",
        "#[cfg_attr(feature = \"x\", cfg_attr(unix, path = \"other.rs\"))]",
        "#[cfg_attr(feature = \"x\", derive(Custom))]",
        "#[cfg_attr(feature = \"x\", my_attr)]",
        "#![cfg_attr(feature = \"x\", crate_name = \"other\")]",
    ] {
        assert!(!cfg_attr_cannot_gate_item(spelling), "{spelling}");
    }
}

/// #20309: the files a `cfg_attr` path can load, read for a caller that asks
/// which files may be compiled.
#[test]
fn conditional_path_literals_name_every_file_a_build_may_load() {
    for (attribute, expected) in [
        (
            r#"#[cfg_attr(windows, path = "windows.rs")]"#,
            Some(vec!["windows.rs"]),
        ),
        (
            r##"#[cfg_attr(all(unix, not(docsrs)), r#path = r"sys/unix.rs")]"##,
            Some(vec!["sys/unix.rs"]),
        ),
        (
            r#"#[cfg_attr(unix, cfg_attr(docsrs, path = "docs.rs"), path = "unix.rs")]"#,
            Some(vec!["docs.rs", "unix.rs"]),
        ),
        (r#"#[cfg_attr(any(), path = "never.rs")]"#, Some(vec![])),
        (
            r#"#[cfg_attr(unix, path = concat!("orphan", ".rs"))]"#,
            None,
        ),
        (r#"#[cfg_attr(unix, path)]"#, None),
        (r#"#[cfg_attr(feature = 'a', path = "a.rs")]"#, None),
    ] {
        assert_eq!(
            super::conditional_path_literals(attribute),
            expected.map(|names| names.into_iter().map(String::from).collect::<Vec<_>>()),
            "{attribute}"
        );
    }
}
