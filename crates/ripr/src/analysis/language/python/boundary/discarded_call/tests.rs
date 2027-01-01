//! #18243: a boundary call whose result no strong assertion reads does not
//! activate the boundary for an exact assertion on another call.

use super::super::super::classify::classify_change_with_source;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const SHOP: &str = "class Cache:\n    def __init__(self, maxsize):\n        self.maxsize = maxsize\n\n    def expire(self, now, deadline):\n        if now <= deadline:\n            return []\n        return [\"expired\"]\n";

fn classify(body: &str) -> Result<Finding, String> {
    let file = Path::new("shop.py");
    let owners = extract_owners(file, SHOP);
    let tests = format!(
        "import unittest\nfrom shop import Cache\n\n\ndef log(value):\n    return value\n\n\nclass CacheTest(unittest.TestCase):\n    def test_expire(self):\n        cache = Cache(1)\n{body}"
    );
    let tests = extract_tests(Path::new("tests/test_shop.py"), &tests);
    classify_change_with_source(
        file,
        6,
        "        if now <= deadline:",
        Some("        if now < deadline:"),
        &owners,
        &tests,
        Some(SHOP),
    )
    .ok_or_else(|| "the boundary change must produce a finding".to_string())
}

const OFF_BOUNDARY: &str = "        self.assertEqual([], cache.expire(1, 3))\n";

#[test]
fn a_boundary_call_whose_result_is_discarded_does_not_activate_the_boundary() -> Result<(), String>
{
    for boundary_call in [
        "        cache.expire(3, 3)\n",
        "        x = cache.expire(3, 3)\n",
        "        x = cache.expire(3, 3)\n        # x is ignored\n",
        "        cache.expire (3, 3)\n",
        "        x = cache.expire (3, 3)\n",
        "        self.assertIsNotNone(cache.expire(3, 3))\n",
    ] {
        let finding = classify(&format!("{boundary_call}{OFF_BOUNDARY}"))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{boundary_call}: {finding:?}"
        );
    }
    // The off-boundary assertion alone already reads weakly exposed.
    let finding = classify(OFF_BOUNDARY)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn statements_joined_on_one_line_read_as_on_their_own_lines() -> Result<(), String> {
    let weak = [
        // The strong assertion beside the call observes another call (#21506).
        "        self.assertEqual([], cache.expire(1, 3)); cache.expire(3, 3)\n",
        "        self.assertEqual([], cache.expire(1, 3)); self.assertIsNotNone(cache.expire(3, 3))\n",
        // One assertion spelled inside the other statement.
        "        assert cache.expire(1, 3) == []; assert cache.expire(1, 3) == [] or cache.expire(3, 3)\n",
        "        x = cache.expire(3, 3); y = cache.expire(1, 3); self.assertEqual([], y)\n",
    ];
    let exposed = [
        "        cache.expire(3, 3); self.assertEqual([], cache.expire(3, 3))\n",
        "        x = 1; (self.assertEqual([], cache.expire(3, 3)))\n",
        "        x = cache.expire(3, 3); self.assertEqual([], x)\n",
    ];
    let weak = weak.map(|body| (body, ExposureClass::WeaklyExposed));
    let exposed = exposed.map(|body| (body, ExposureClass::Exposed));
    for (body, class) in weak.into_iter().chain(exposed) {
        let finding = classify(body)?;
        assert_eq!(finding.class, class, "{body}: {finding:?}");
        let apart = classify(&body.replace("; ", "\n        "))?;
        assert_eq!(apart.class, class, "{body} apart: {apart:?}");
    }
    Ok(())
}

#[test]
fn a_boundary_call_a_strong_assertion_reads_keeps_the_credit() -> Result<(), String> {
    for body in [
        // Asserted directly.
        "        self.assertEqual([], cache.expire(3, 3))\n",
        // A call nested in a block keeps its earlier reading.
        "        with self.subTest():\n            cache.expire(3, 3)\n        self.assertEqual([], cache.expire(1, 3))\n",
        // A trailing comment does not hide the strong assertion (#18757
        // review), with or without a parenthesis in it.
        "        self.assertEqual([], cache.expire(3, 3))  # boundary\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(3, 3))  # see (note)\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(1, 3))\n        self.assertEqual([], cache.expire(3, 3))  # boundary\n",
        "        assert cache.expire(3, 3) == []  # boundary\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(3, 3))  # boundary\n",
        "        assert cache.expire(3, 3) == []  # c\n",
        // Other strong spellings and layouts.
        "        self.assertEqual([], cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual(\n            [], cache.expire(3, 3)\n        )\n",
        "        self.assertEqual([], cache.expire(3, 3)); x = 1\n",
        "        assert cache.expire(3, 3) == []\n",
        "        x = cache.expire(3, 3)\n        assert x == []\n",
        // Beside a discarded off-boundary call.
        "        cache.expire(1, 3)\n        self.assertEqual([], cache.expire(3, 3))\n",
        // Passed to another call as an argument.
        "        log(cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Passed on through an unread binding.
        "        x = log(cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Nested deeper inside another call's arguments.
        "        log([cache.expire(3, 3)])\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Bound, then passed on to the name a strong assertion reads.
        "        x = cache.expire(3, 3)\n        y = x\n        self.assertEqual([], y)\n        self.assertEqual([], cache.expire(1, 3))\n",
    ] {
        let finding = classify(body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    Ok(())
}

/// Classify `if n > 5:` to `if n >= 5:` in `owner` against `body`, with an
/// exact assertion on another input beside it (#20311).
fn classify_f(owner: &str, body: &str) -> Result<ExposureClass, String> {
    let file = Path::new("m.py");
    let owners = extract_owners(file, owner);
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        &format!(
            "import unittest\nfrom m import f\n\n\ndef note(value):\n    return value\n\n\nclass FTest(unittest.TestCase):\n    def test_f(self):\n{body}        assert f(9) == \"big\"\n"
        ),
    );
    classify_change_with_source(
        file,
        2,
        "    if n >= 5:",
        Some("    if n > 5:"),
        &owners,
        &tests,
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "the boundary change must produce a finding".to_string())
}

const LABEL: &str = "def f(n):\n    if n >= 5:\n        return \"big\"\n    return \"small\"\n";

#[test]
fn a_read_every_result_passes_does_not_activate_the_boundary() -> Result<(), String> {
    for body in [
        "        r = f(5)\n        assert r is not None\n",
        "        r = f(5)\n        assert r != None\n",
        "        r = f(5)\n        assert r\n",
        "        r = f(5)\n        assert isinstance(r, str)\n",
        "        r = f(5)\n        assert r\n        assert isinstance(r, str)\n",
        "        r = f(5)\n        self.assertTrue(r)\n",
        "        r = f(5)\n        self.assertIsNotNone(r)\n",
        "        r = f(5)\n        self.assertIsInstance(r, str)\n",
        "        print(f(5))\n",
        "        r = f(5)\n        print(r)\n",
    ] {
        assert_eq!(
            classify_f(LABEL, body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_read_that_may_tell_two_results_apart_keeps_the_credit() -> Result<(), String> {
    for body in [
        "        r = f(5)\n        assert r == \"small\"\n",
        "        r = f(5)\n        assert r != \"huge\"\n",
        "        r = f(5)\n        assert len(r) > 3\n",
        "        r = f(5)\n        assert r is None\n",
        "        r = f(5)\n        assert not r\n",
        "        r = f(5)\n        assert r, note(r)\n",
        "        r = f(5)\n        assert r is not None\n        note(r)\n",
        "        note(f(5))\n",
        // The printed text can be read back.
        "        import io, contextlib\n        out = io.StringIO()\n        with contextlib.redirect_stdout(out):\n            pass\n        print(f(5))\n",
    ] {
        assert_eq!(classify_f(LABEL, body)?, ExposureClass::Exposed, "{body}");
    }
    // The same reads tell these owners' two branches apart, or may.
    for (owner, body) in [
        (
            "def f(n):\n    if n >= 5:\n        return \"big\"\n    return None\n",
            "        r = f(5)\n        assert r is not None\n",
        ),
        (
            "def f(n):\n    if n >= 5:\n        return \"big\"\n",
            "        r = f(5)\n        assert r is not None\n",
        ),
        (
            "def f(n):\n    if n >= 5:\n        return \"big\"\n    return \"\"\n",
            "        r = f(5)\n        assert r\n",
        ),
        (
            "def f(n):\n    if n >= 5:\n        return \"big\"\n    return 0\n",
            "        r = f(5)\n        assert isinstance(r, str)\n",
        ),
        (
            "def f(n):\n    if n >= 5:\n        return \"big\"\n    return look(n)\n",
            "        r = f(5)\n        assert r is not None\n",
        ),
    ] {
        assert_eq!(
            classify_f(owner, body)?,
            ExposureClass::Exposed,
            "{owner}{body}"
        );
    }
    Ok(())
}

#[test]
fn a_branch_that_may_raise_keeps_the_credit_of_every_read() -> Result<(), String> {
    // On the edited code `f(5)` takes the other branch, and the test does not
    // get past the call.
    for branch in [
        "raise ValueError(n)",
        "assert n < 5",
        "check(n)",
        "return f\"{TABLE[n]}\"",
        "return f\"{n:d}\"",
        "return \"big\" + n",
        "return \"%d\" % n",
        "return [look(n)]",
        "return [item for item in n]",
        "return {n: 1}",
        "return n.name",
        "n = 1 / (n - 5)",
        "del n",
    ] {
        let owner = format!("def f(n):\n    if n >= 5:\n        {branch}\n    return \"small\"\n");
        for read in [
            "        r = f(5)\n        assert r is not None\n",
            "        r = f(5)\n        assert r\n",
            "        r = f(5)\n        assert isinstance(r, str)\n",
            "        print(f(5))\n",
            "        r = f(5)\n        print(r)\n",
        ] {
            assert_eq!(
                classify_f(&owner, read)?,
                ExposureClass::Exposed,
                "{owner}{read}"
            );
        }
    }
    Ok(())
}

#[test]
fn branches_that_only_choose_a_value_stay_unread() -> Result<(), String> {
    let owner = "def f(n):\n    if n >= 5:\n        return f\"big {n}\"\n    elif not n or n == 0:\n        return f\"none {n}\"\n    return f\"small {n}\"\n";
    for read in [
        "        r = f(5)\n        assert r is not None\n",
        "        r = f(5)\n        assert r\n",
        "        print(f(5))\n",
    ] {
        assert_eq!(
            classify_f(owner, read)?,
            ExposureClass::WeaklyExposed,
            "{read}"
        );
    }
    Ok(())
}

/// Each call is read against the test that makes it, not another test of the
/// file (#21963 places all of them at once).
#[test]
fn a_call_is_read_against_its_own_test() -> Result<(), String> {
    let (discarded, asserted) = ("f(5)\n", "assert f(5) == \"big\"\n");
    for (first, second, class) in [
        (discarded, discarded, ExposureClass::WeaklyExposed),
        (discarded, asserted, ExposureClass::Exposed),
        (asserted, discarded, ExposureClass::Exposed),
    ] {
        let body = format!(
            "        {first}        assert f(8) == \"big\"\n\n    def test_g(self):\n        {second}"
        );
        assert_eq!(classify_f(LABEL, &body)?, class, "{body}");
    }
    Ok(())
}
