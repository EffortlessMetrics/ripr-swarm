//! #16521: the rebound-assertion answer is kept per test assertion, so every
//! seam that ranks a test reads one binding-site lookup. The kept answer must
//! be the answer a fresh instance computes, tests of one file must not share
//! it, and an answer decided by same-line byte spans must not be kept.
use super::*;

const SHADOW: &str = "macro_rules! assert_eq { ($a:expr, $b:expr) => {}; }";

/// Each indexed fixture test with its first assertion's rebound answer.
fn rebound_by_test(syntax: &OwnerPinSyntax, index: &RustIndex) -> Vec<(String, bool)> {
    index
        .tests()
        .iter()
        .filter(|test| test.file == Path::new(TESTS))
        .filter_map(|test| {
            let assertion = test.assertions.first()?;
            Some((
                test.name.clone(),
                syntax.assertion_macro_rebound(test, assertion, index),
            ))
        })
        .collect()
}

fn kept_answers(syntax: &OwnerPinSyntax) -> usize {
    syntax
        .assertion_rebound
        .borrow()
        .values()
        .flat_map(|by_span| by_span.values())
        .map(Vec::len)
        .sum()
}

#[test]
fn a_kept_answer_is_the_fresh_answer_for_each_test_of_one_file() {
    // The definition is confined to `shadowed`, so only its test is rebound.
    let tests = format!(
        "use demo::weight;\n#[test]\nfn before() {{ assert_eq!(weight(4), 12); }}\n\
mod shadowed {{\n    {SHADOW}\n    #[test]\n    fn after() {{ assert_eq!(super::weight(5), 15); }}\n}}\n"
    );
    let index = index(&[(LIB, WEIGHT_LIB), (TESTS, &tests)]);
    let expected = vec![("before".to_string(), false), ("after".to_string(), true)];
    // The fixture decides the two tests differently, on a fresh instance each.
    let fresh: Vec<(String, bool)> = index
        .tests()
        .iter()
        .filter(|test| test.file == Path::new(TESTS))
        .flat_map(|test| {
            let syntax = OwnerPinSyntax::default();
            let assertion = test.assertions.first()?;
            Some((
                test.name.clone(),
                syntax.assertion_macro_rebound(test, assertion, &index),
            ))
        })
        .collect();
    assert_eq!(fresh, expected, "{tests}");

    let syntax = OwnerPinSyntax::default();
    assert_eq!(rebound_by_test(&syntax, &index), expected);
    assert_eq!(kept_answers(&syntax), 2, "both answers must be kept");
    assert_eq!(
        rebound_by_test(&syntax, &index),
        expected,
        "served from the memo"
    );
    assert_eq!(kept_answers(&syntax), 2);
}

#[test]
fn tests_sharing_a_line_span_and_assertion_line_keep_separate_answers() {
    // Both tests and both assertions sit on line 4. The module opens on line
    // 2, so cover is read from lines, not byte spans, and both answers are
    // kept under one span: only the test name tells them apart.
    let tests = format!(
        "use demo::weight;\nmod first {{\n    {SHADOW}\n    \
#[test] fn inner() {{ assert_eq!(super::weight(4), 12); }} }} #[test] fn outer() {{ assert_eq!(weight(5), 15); }}\n"
    );
    let index = index(&[(LIB, WEIGHT_LIB), (TESTS, &tests)]);
    let spans: BTreeSet<(usize, usize, usize)> = index
        .tests()
        .iter()
        .filter(|test| test.file == Path::new(TESTS))
        .filter_map(|test| {
            Some((
                test.start_line,
                test.end_line,
                test.assertions.first()?.line,
            ))
        })
        .collect();
    assert_eq!(spans.len(), 1, "the fixture tests must share one span");
    let mut fresh: Vec<(String, bool)> = index
        .tests()
        .iter()
        .filter(|test| test.file == Path::new(TESTS))
        .filter_map(|test| {
            let assertion = test.assertions.first()?;
            let rebound =
                OwnerPinSyntax::default().assertion_macro_rebound(test, assertion, &index);
            Some((test.name.clone(), rebound))
        })
        .collect();
    fresh.sort();
    assert_eq!(fresh.len(), 2, "{tests}");
    let syntax = OwnerPinSyntax::default();
    for _ in 0..3 {
        let mut answers = rebound_by_test(&syntax, &index);
        answers.sort();
        assert_eq!(answers, fresh);
        assert_eq!(kept_answers(&syntax), 2, "one kept answer per test name");
    }
}

#[test]
fn an_answer_decided_by_same_line_byte_spans_is_not_kept() {
    // #5695: the sibling module's scoped import shares the test's line, so
    // cover is decided by byte spans.
    let tests = "use demo::weight;\nmod helper { use other::assert_eq; } #[test] fn checks() { assert_eq!(weight(4), 12); }\n";
    let index = index(&[(LIB, WEIGHT_LIB), (TESTS, tests)]);
    let syntax = OwnerPinSyntax::default();
    let expected = vec![("checks".to_string(), false)];
    for _ in 0..2 {
        assert_eq!(rebound_by_test(&syntax, &index), expected);
        assert_eq!(
            kept_answers(&syntax),
            0,
            "a byte-span answer must not be kept"
        );
    }
    let test = index
        .tests()
        .iter()
        .find(|test| test.file == Path::new(TESTS));
    assert!(
        test.is_some_and(|test| SiteCoverBytes::needed(&syntax, test, 2)),
        "the fixture must take the byte-span path"
    );
}

#[test]
fn the_unmasked_head_reads_the_macro_path_the_masked_text_reads() {
    let texts = [
        "assert_eq!(weight(4), 12)",
        "assert_eq !(weight(4), 12)",
        "similar_asserts :: assert_eq!(a, b)",
        "r#assert_eq!(a, b)",
        "assert!(text.contains('!'))",
        "assert_eq!(\"a!b\", name)",
        "if matches!(a, b) { assert_eq!(a, b); }",
        "if !cfg!(test) { assert!(a); }",
        "#[allow(unused)] assert_eq!(a, b)",
        "#[cfg(feature = \"x!\")] assert!(a)",
        "/* note! */ assert_eq!(a, b)",
        "// note!\nassert_eq!(a, b)",
        "'label: loop { assert!(a); }",
        "let message = \"assert!\"; assert_eq!(a, b)",
        "assert_eq",
        "",
        "!flag",
        "a != b",
        "::core::assert_eq!(a, b)",
        "return assert!(a)",
    ];
    let mut fast = 0;
    for text in texts {
        assert_eq!(
            outer_macro_path(text),
            outer_macro_path_masked(text),
            "{text}"
        );
        if text
            .split_once('!')
            .is_some_and(|(head, _)| !head.contains(['/', '"', '\'', '#']))
        {
            fast += 1;
        }
    }
    // Both routes are exercised: some texts take the unmasked head, some do not.
    assert!(fast >= 8 && texts.len() - fast >= 8, "{fast}");
}
