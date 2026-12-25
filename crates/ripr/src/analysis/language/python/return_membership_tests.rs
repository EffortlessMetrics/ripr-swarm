//! #17435: checking the changed key for membership can already distinguish
//! the edit. Checking an unrelated member, including an assertion message,
//! cannot establish that connection.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const BEFORE: &str = "    return args + tuple(map(type, args))";
const AFTER: &str = "    return args + tuple(map(type, args[1:]))";

fn classify_key(new: &str, body: &str) -> Result<Finding, String> {
    let path = Path::new("src/pkg/keys.py");
    let owners = extract_owners(path, &format!("def typedkey(*args):\n{new}\n"));
    let tests = extract_tests(Path::new("tests/test_keys.py"), body);
    classify_change_with_old(path, 2, new, Some(BEFORE), &owners, &tests)
        .ok_or_else(|| "changed return should have a finding".to_string())
}

fn unittest(check: &str) -> String {
    format!(
        "import unittest\nimport pkg.keys\n\nclass KeyTests(unittest.TestCase):\n    def test_cache(self):\n        cache = {{pkg.keys.typedkey(1): 0}}\n        {check}\n"
    )
}

#[test]
fn membership_of_changed_key_recommends_the_existing_test() -> Result<(), String> {
    let cases = [
        unittest("self.assertNotIn(pkg.keys.typedkey(1.0), cache)"),
        unittest("self.assertIn(pkg.keys.typedkey(1.0), {(1.0, float)})"),
        "from pkg.keys import typedkey as key\n\ndef test_cache():\n    cache = {key(1): 0}\n    assert key(1.0) not in cache\n".to_string(),
        "from pkg.keys import typedkey\n\ndef test_cache():\n    assert typedkey(1.0) in {(1.0, float)}\n".to_string(),
    ];
    for test in cases {
        let finding = classify_key(AFTER, &test)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{test}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{test}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s.starts_with("uncredited_key_membership: ")),
            "{test}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .all(|s| !s.starts_with("suggested_test_file: ")),
            "{test}"
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains("run the existing membership test")),
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn unrelated_or_mutation_blind_membership_keeps_the_repair() -> Result<(), String> {
    for check in [
        "self.assertIn(1, {1}, pkg.keys.typedkey(1.0))",
        "self.assertIn(1.0, pkg.keys.typedkey(1.0))",
        "self.assertIn(pkg.keys.typedkey(1.0), {pkg.keys.typedkey(1.0)})",
        "self.assertIn(pkg.keys.typedkey(1), cache)",
        "self.assertNotIn(pkg.keys.typedkey(), cache)",
        "self.assertNotIn(pkg.keys.typedkey(1.0), {1, 2})",
        "self.assertNotIn(pkg.keys.typedkey(2.0), cache)",
        "self.assertNotIn(pkg.keys.typedkey(2), cache)",
        "self.assertNotIn(pkg.keys.typedkey(1.0), {(2, float)})",
        "self.assertNotIn(pkg.keys.typedkey(1.0), cache, cache.clear())",
        "self.assertNotIn(pkg.keys.typedkey(1.0), cache, msg=cache.clear())",
    ] {
        let finding = classify_key(AFTER, &unittest(check))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{check}");
        assert!(
            finding
                .evidence
                .iter()
                .all(|s| !s.starts_with("uncredited_key_membership: ")),
            "{check}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s.starts_with("suggested_test_file: ")),
            "{check}"
        );
    }
    let foreign = "import pkg.keys
import other

def test_cache():
    cache = {pkg.keys.typedkey(1): 0}
    assert other.typedkey(1.0) not in cache
";
    let wrong_owner = classify_key(AFTER, foreign)?;
    assert!(
        wrong_owner
            .evidence
            .iter()
            .all(|s| !s.starts_with("uncredited_key_membership: "))
    );
    let alias = "from pkg.keys import typedkey as key\nimport pkg.keys\n\ndef test_cache():\n    assert pkg.keys.typedkey(1.0) in {key(1.0)}\n";
    let recomputed = classify_key(AFTER, alias)?;
    assert!(
        recomputed
            .evidence
            .iter()
            .all(|s| !s.starts_with("uncredited_key_membership: "))
    );
    let other_edit = classify_key(
        "    return args + tuple(map(str, args))",
        &unittest("self.assertNotIn(pkg.keys.typedkey(1.0), cache)"),
    )?;
    assert!(
        other_edit
            .evidence
            .iter()
            .all(|s| !s.starts_with("uncredited_key_membership: "))
    );
    Ok(())
}

#[test]
fn an_opaque_project_cache_needs_the_contrasting_key_checks() -> Result<(), String> {
    let opaque = unittest("self.assertNotIn(pkg.keys.typedkey(1.0), cache)")
        .replace("{pkg.keys.typedkey(1): 0}", "self.cache(3)");
    let range = opaque.replace("self.cache(3)", "range(3)");
    for test in [&opaque, &range] {
        let finding = classify_key(AFTER, test)?;
        assert!(
            finding
                .evidence
                .iter()
                .all(|s| !s.starts_with("uncredited_key_membership: ")),
            "{test}"
        );
    }
    let contrasted = opaque.replace(
        "        self.assertNotIn(",
        "        self.assertIn(pkg.keys.typedkey(1), cache)\n        self.assertNotIn(",
    );
    let finding = classify_key(AFTER, &contrasted)?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.starts_with("uncredited_key_membership: "))
    );
    assert!(finding.missing.iter().any(|s| s.contains("Run the test")));
    assert!(finding.missing.iter().all(|s| !s.contains("assertIn(")));

    // #17435: the real cachetools test populates its initially empty cache
    // through a wrapper before checking the int and float keys in sequence.
    let populated = contrasted.replace(
        "        self.assertIn(",
        "        wrapper = cached(cache, key=pkg.keys.typedkey)(self.func)\n        wrapper(1)\n        self.assertEqual(len(cache), 1)\n        self.assertIn(",
    );
    let finding = classify_key(AFTER, &populated)?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.starts_with("uncredited_key_membership: "))
    );
    for test in [
        populated.replace(", cache)", ", self.cache(3))"),
        populated.replace("1.0), cache)", "1.0), cache, msg=cache.clear())"),
        populated.replace(
            "        self.assertNotIn(",
            "        cache.clear()\n        self.assertNotIn(",
        ),
    ] {
        let finding = classify_key(AFTER, &test)?;
        assert!(
            finding
                .evidence
                .iter()
                .all(|s| !s.starts_with("uncredited_key_membership: ")),
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn a_reach_into_the_container_after_its_initializer_keeps_the_repair() -> Result<(), String> {
    // An emptied container makes `not in` pass for both revisions, so the
    // initializer no longer says what the assertion reads (review on #18548).
    let check = "self.assertNotIn(pkg.keys.typedkey(1.0), cache)";
    for between in [
        "cache.clear()",
        "del cache[pkg.keys.typedkey(1)]",
        "alias = cache",
        "reset(cache)",
        "print('cache')",
        "self.assertIn(pkg.keys.typedkey(1), cache, cache.clear())",
    ] {
        let test = unittest(&format!("{between}\n        {check}"));
        let finding = classify_key(AFTER, &test)?;
        assert!(
            finding
                .evidence
                .iter()
                .all(|s| !s.starts_with("uncredited_key_membership: ")),
            "{test}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s.starts_with("suggested_test_file: ")),
            "{test}"
        );
    }
    let pytest = "from pkg.keys import typedkey as key\n\ndef test_cache():\n    cache = {key(1): 0}\n    cache.clear()\n    assert key(1.0) not in cache\n";
    let cleared = classify_key(AFTER, pytest)?;
    assert!(
        cleared
            .evidence
            .iter()
            .all(|s| !s.starts_with("uncredited_key_membership: "))
    );
    // A statement that does not name the container, or another membership
    // check that only reads it, leaves the read intact.
    for between in ["caches = 1", "self.assertIn(pkg.keys.typedkey(1), cache)"] {
        let test = unittest(&format!("{between}\n        {check}"));
        let kept = classify_key(AFTER, &test)?;
        assert!(
            kept.evidence
                .iter()
                .any(|s| s.starts_with("uncredited_key_membership: ")),
            "{test}"
        );
    }
    Ok(())
}
