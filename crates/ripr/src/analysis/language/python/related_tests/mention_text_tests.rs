#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{
    RelatedCandidateMemo, related_test_candidates, test_mention_text, test_text_mentions,
    text_contains,
};
use std::path::Path;

/// `text_contains` is a drop-in for `str::contains` (#12515): it answers the
/// same for short texts (the first-byte scan) and long ones (delegated),
/// including empty needles, needles longer than the text, multibyte text and
/// a match at either end.
#[test]
fn text_contains_answers_exactly_like_str_contains() {
    let long = format!("{}needle_end", "x".repeat(70));
    let texts = [
        "",
        "a",
        "price",
        "loyalty_price",
        "from pricing import loyalty_price as lp",
        "assert discounted_total(cart) == 9",
        "prix_réduit(panier) — ok",
        "ab",
        "aab",
        long.as_str(),
    ];
    let needles = [
        "",
        "a",
        "ab",
        "price",
        "loyalty_price",
        "lp",
        "réduit",
        "é",
        "needle_end",
        "x_needle",
        "from pricing import loyalty_price as lp!",
        long.as_str(),
    ];
    let mut checked = 0;
    for text in texts {
        for needle in needles {
            assert_eq!(
                text_contains(text, needle),
                text.contains(needle),
                "{needle:?} in {text:?}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, texts.len() * needles.len());
    // Both branches matched at least once and refused at least once.
    assert!(text_contains("aab", "ab") && !text_contains("aab", "ba"));
    assert!(text_contains(&long, "needle_end") && !text_contains(&long, "x_needle"));
}

/// The name guard in `keyword_or_operator_binds_text` keeps every binding
/// form it answered before and still refuses a text that never spells the
/// name.
#[test]
fn binding_forms_still_bind_after_the_name_guard() {
    use super::keyword_or_operator_binds_text as binds;
    for body in [
        "for row in rows:\n    pass",
        "with open(p) as row:\n    pass",
        "import row",
        "def row():\n    pass",
        "class row:\n    pass",
        "global row",
        "del row",
        "row += 1",
        "if (row := next(it)):\n    pass",
    ] {
        assert!(binds(body, "row", true), "{body:?}");
        assert!(!binds(body, "total", true), "{body:?}");
    }
    assert!(!binds("from pricing import row", "row", false));
    assert!(!binds("", "row", true));
}

const PRICING: &str = "def loyalty_price(total):\n    return total * 0.9\n\n\ndef discounted_total(cart):\n    return sum(cart) - 1\n";

const PRICING_TESTS: &str = "import pytest\nfrom pricing import loyalty_price as lp\nfrom pricing import discounted_total\n\n\n@pytest.fixture\ndef priced():\n    return lp(10)\n\n\ndef test_alias_call():\n    assert lp(10) == 9\n\n\ndef test_fixture_only(priced):\n    assert priced == 9\n\n\ndef test_sibling_only():\n    assert discounted_total([2, 3]) == 4\n\n\ndef test_nothing():\n    assert 1 + 1 == 2\n";

/// #12515: the prebuilt mention text holds every text the per-field
/// pre-check reads, so it never answers "no" where the fields answer "yes";
/// and the run memo, which reads it, relates exactly the tests the direct
/// scan relates.
#[test]
fn prebuilt_mention_text_relates_the_same_tests_as_the_field_scan() -> Result<(), String> {
    let owners = extract_owners(Path::new("pricing.py"), PRICING);
    let tests = extract_tests(Path::new("tests/test_pricing.py"), PRICING_TESTS);
    assert_eq!(tests.len(), 4, "fixture parses four tests");
    for test in &tests {
        let text = test_mention_text(test);
        for name in [
            "lp",
            "loyalty_price",
            "discounted_total",
            "priced",
            "pricing",
            "pytest",
            "zzz",
        ] {
            if test_text_mentions(test, name) {
                assert!(text.contains(name), "{} must keep {name}", test.name);
            }
        }
    }
    // One memo for every owner, as in a run: the mention texts built for the
    // first owner serve the rest.
    let mut memo = RelatedCandidateMemo::default();
    let mut related_somewhere = 0;
    for owner in &owners {
        let direct: Vec<_> = related_test_candidates(owner, &tests)
            .iter()
            .map(|candidate| (candidate.test.name.clone(), candidate.relation))
            .collect();
        let memoized: Vec<_> = memo
            .candidates(owner, &tests)
            .iter()
            .map(|candidate| (candidate.test.name.clone(), candidate.relation))
            .collect();
        assert_eq!(memoized, direct, "{}", owner.name);
        assert!(!direct.iter().any(|(name, _)| name == "test_nothing"));
        related_somewhere += direct.len();
    }
    assert!(
        related_somewhere > 0,
        "the fixture relates at least one test"
    );
    Ok(())
}
