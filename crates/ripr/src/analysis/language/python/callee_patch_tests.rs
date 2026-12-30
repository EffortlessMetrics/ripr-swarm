#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Patches around the changed owner (`callee_patch.rs`, #13632): a literal
//! stand-in for a callee the edit neither names nor feeds, and a patched owner
//! that no test runs. Also (`callee_patch.rs`, #13633): a non-mock related test
//! is credited independently of mock-patched siblings; the mock-only set keeps
//! its limit.

use super::classify::classify_change_with_source;
use super::fixtures_tests::workspace;
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const SOURCE: &str = "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n    base = amount * 2\n    return base * rate_for(region)\n";

const BASE_OLD: &str = "    base = amount * 2";
const BASE_NEW: &str = "    base = amount * 3";

/// The finding for the change of `line` (1-based) from `before` to `after`
/// in `SOURCE`-shaped `source`, under `tests`.
fn classify(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, source);
    let extracted = extract_tests(Path::new("tests/test_subject.py"), tests);
    assert!(!extracted.is_empty(), "tests must parse: {tests}");
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &extracted,
        Some(source),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

fn caller_test(patch: &str, expected: &str) -> String {
    format!(
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    {patch}\n    assert tax_for(10, \"x\") == {expected}\n"
    )
}

const PATCH_RATE: &str = "monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)";

/// Positive control (#13632): the callee is replaced by a nonzero literal, the
/// edit sits on a line that neither names nor feeds it, and the exact
/// assertion reads the edit.
#[test]
fn a_literal_stand_in_for_a_callee_the_edit_does_not_feed_keeps_the_credit() -> Result<(), String> {
    let finding = classify(
        &SOURCE.replace(BASE_OLD, BASE_NEW),
        &caller_test(PATCH_RATE, "60"),
        6,
        BASE_OLD,
        BASE_NEW,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Negative controls: every way the edit can hide behind the stand-in, or the
/// stand-in can stop being a plain literal, keeps `mocked_module`.
#[test]
fn an_edit_that_can_hide_behind_the_stand_in_keeps_the_limit() -> Result<(), String> {
    let source = SOURCE.replace(BASE_OLD, BASE_NEW);
    let cases: Vec<(String, String, &str, &str)> = vec![
        // The edit is the patched call's argument.
        (
            SOURCE.replace(
                "    return base * rate_for(region)",
                "    return base * rate_for(region.upper())",
            ),
            caller_test(PATCH_RATE, "40"),
            "    return base * rate_for(region)",
            "    return base * rate_for(region.upper())",
        ),
        // The edit binds a name the patched call receives.
        (
            "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n    key = region + \"b\"\n    return amount * rate_for(key)\n".to_string(),
            caller_test(PATCH_RATE, "20"),
            "    key = region + \"a\"",
            "    key = region + \"b\"",
        ),
        // The stand-in is zero, which absorbs a product.
        (
            source.clone(),
            caller_test("monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 0)", "0"),
            BASE_OLD,
            BASE_NEW,
        ),
        // The patch targets another module, or a non-literal stand-in.
        (
            source.clone(),
            caller_test("monkeypatch.setattr(\"other.rate_for\", lambda r: 2)", "60"),
            BASE_OLD,
            BASE_NEW,
        ),
        (
            source.clone(),
            caller_test("monkeypatch.setattr(\"src.subject.rate_for\", lambda r: other(r))", "60"),
            BASE_OLD,
            BASE_NEW,
        ),
        // The patch replaces the owner itself.
        (
            source.clone(),
            caller_test("monkeypatch.setattr(\"src.subject.tax_for\", lambda a, r: 60)", "60"),
            BASE_OLD,
            BASE_NEW,
        ),
        // A second patch is not a literal stand-in.
        (
            source.clone(),
            caller_test(
                &format!("{PATCH_RATE}\n    monkeypatch.setattr(\"src.subject.rate_for\", print)"),
                "60",
            ),
            BASE_OLD,
            BASE_NEW,
        ),
        // The edit calls something that may reach the patched name.
        (
            source.replace(BASE_NEW, "    base = helper(amount)"),
            caller_test(PATCH_RATE, "60"),
            BASE_OLD,
            "    base = helper(amount)",
        ),
        // The pytest fixture is rebound before it patches.
        (
            source.clone(),
            caller_test(&format!("monkeypatch = Fake()\n    {PATCH_RATE}"), "60"),
            BASE_OLD,
            BASE_NEW,
        ),
    ];
    for (changed_source, tests, before, after) in cases {
        let line = changed_source
            .lines()
            .position(|text| text == after)
            .map(|index| index + 1)
            .ok_or_else(|| format!("changed line {after} in {changed_source}"))?;
        let finding = classify(&changed_source, &tests, line, before, after)?;
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{tests}\n{finding:?}"
        );
    }
    Ok(())
}

/// The change inside the patched function (#13632): every related test
/// replaces it, so none runs the changed code. Reached, unrevealed, and never
/// credited from the stand-in.
#[test]
fn a_change_inside_the_patched_callee_reads_reached_but_unrevealed() -> Result<(), String> {
    let source = "def rate_for(region):\n    return 3\n\n\ndef tax_for(amount, region):\n    return amount * rate_for(region)\n";
    let finding = classify(
        source,
        &caller_test(PATCH_RATE, "20"),
        2,
        "    return 1",
        "    return 3",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{finding:?}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|text| text.contains("replaces `rate_for`")),
        "{finding:?}"
    );
    // A patch of some other name still reads as an ordinary heuristic link.
    let other = caller_test(
        "monkeypatch.setattr(\"src.subject.unrelated\", lambda r: 2)",
        "20",
    );
    let finding = classify(source, &other, 2, "    return 1", "    return 3")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // A patch under another module does not replace this owner.
    let foreign = caller_test("monkeypatch.setattr(\"other.rate_for\", lambda r: 2)", "20");
    let finding = classify(source, &foreign, 2, "    return 1", "    return 3")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // A patch applied after the assertion, or a `with` patch whose scope ends
    // before it, did not replace the owner when the assertion ran it.
    let late = [
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    assert tax_for(10, \"x\") == 30\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n",
        "from unittest import mock\n\nfrom src.subject import tax_for\n\n\ndef test_tax_for():\n    with mock.patch(\"src.subject.rate_for\", return_value=2):\n        pass\n    assert tax_for(10, \"x\") == 30\n",
        // The call runs before the patch; the assertion only reads its result.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    result = tax_for(10, \"x\")\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n    assert result == 30\n",
        // A parenthesized `with` whose scope ends before the call.
        "from unittest import mock\n\nfrom src.subject import tax_for\n\n\ndef test_tax_for():\n    with (\n        mock.patch(\"src.subject.rate_for\", return_value=2),\n    ):\n        pass\n    assert tax_for(10, \"x\") == 30\n",
        // The patch is undone before the call.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n    monkeypatch.undo()\n    assert tax_for(10, \"x\") == 30\n",
        // A header comment ending in `:` must not hide a late nested patch.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):  # noqa: D103\n    assert tax_for(10, \"x\") == 30\n    if True:\n        monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n",
        // A `#` inside a header string must not hide a late nested patch.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch, marker=\"#\"):\n    assert tax_for(10, \"x\") == 30\n    if True:\n        monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n",
        // A triple-quoted header default can shift the colon scan.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch, doc=\"\"\"a\"b)\"\"\"):\n    assert tax_for(10, \"x\") == 30\n    if True:\n        monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n",
        // A second patch of the owner may restore it.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n    monkeypatch.setattr(\"src.subject.rate_for\", ORIGINAL)\n    assert tax_for(10, \"x\") == 30\n",
        // Only a comment names the patch.
        "from src.subject import tax_for\n\n\ndef test_tax_for(monkeypatch):\n    # monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n    assert tax_for(10, \"x\") == 30\n",
    ];
    for tests in late {
        let finding = classify(source, tests, 2, "    return 1", "    return 3")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{tests}\n{finding:?}"
        );
    }
    Ok(())
}

/// Negative control (#13632): a test that patches the owner and asserts the
/// stand-in's value is never a discriminator for the owner's change.
#[test]
fn a_patched_owner_asserted_through_its_stand_in_is_not_credited() -> Result<(), String> {
    let source = "def rate_for(region):\n    return 3\n";
    let tests = "from src.subject import rate_for\n\n\ndef test_rate_for(monkeypatch):\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: 2)\n    assert rate_for(\"x\") == 2\n";
    let finding = classify(source, tests, 2, "    return 1", "    return 3")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    Ok(())
}

const OWNER: &str =
    "def tax_for(amount, region):\n    return amount * 3\n    return rate_for(region)\n";
const MOCK_TEST: &str = "def test_tax_for_with_mock(monkeypatch):\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: other(r))\n    assert tax_for(10, \"x\") == 30\n";
const PLAIN_TEST: &str = "def test_tax_for_plain():\n    assert tax_for(10, \"x\") == 30\n";

fn sibling_class(tests: &[&str]) -> Result<ExposureClass, String> {
    let joined = format!(
        "from unittest import mock\n\nfrom src.subject import tax_for\n\n\n{}",
        tests.join("\n\n")
    );
    classify(
        OWNER,
        &joined,
        2,
        "    return amount * 2",
        "    return amount * 3",
    )
    .map(|finding| finding.class)
}

/// Issue #13633: a non-mock exact test is credited independently of a
/// mock-patched sibling; the mock-only set keeps its limit.
#[test]
fn a_non_mock_test_is_credited_beside_a_mock_patched_sibling() -> Result<(), String> {
    assert_eq!(
        sibling_class(&[MOCK_TEST, PLAIN_TEST])?,
        ExposureClass::Exposed
    );
    assert_eq!(
        sibling_class(&[PLAIN_TEST, MOCK_TEST])?,
        ExposureClass::Exposed
    );
    // `mock.patch` as a context manager, around the owner itself.
    let patched_owner = "def test_tax_for_with_patch():\n    with mock.patch(\"src.subject.tax_for\", return_value=30):\n        assert tax_for(10, \"x\") == 30\n";
    assert_eq!(
        sibling_class(&[patched_owner, PLAIN_TEST])?,
        ExposureClass::Exposed
    );
    Ok(())
}

const DEMO_NEW: &str = "def words(n):\n    return 'small' if n <= 10 else 'big'\n";
const DEMO_OLD_LINE: &str = "    return 'small' if n < 10 else 'big'";
const DEMO_NEW_LINE: &str = "    return 'small' if n <= 10 else 'big'";

fn words_finding(files: &[(&str, &str)]) -> Result<Finding, String> {
    let (owners, tests) = workspace(files);
    classify_change_with_source(
        Path::new("demo.py"),
        2,
        DEMO_NEW_LINE,
        Some(DEMO_OLD_LINE),
        &owners,
        &tests,
        Some(DEMO_NEW),
    )
    .ok_or_else(|| "expected finding for `words`".to_string())
}

/// Issue #22187 reproducer: a top-level `conftest.py` attribute store reaches
/// tests in other folders for a full pytest run, so the substituting sibling
/// must not be set aside when a plain exact test exists elsewhere.
#[test]
fn a_conftest_top_level_store_is_not_set_aside_across_folders() -> Result<(), String> {
    let finding = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/b/conftest.py",
            "import demo\n\ndemo.words = lambda n: 'small'\n",
        ),
        (
            "tests/b/test_y.py",
            "import demo\n\n\ndef test_words_in_b():\n    assert demo.words(3) == 'small'\n",
        ),
        (
            "tests/a/test_x.py",
            "import demo\n\n\ndef test_words_in_a():\n    assert demo.words(10) == 'small'\n",
        ),
    ])?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "must not credit the other-folder test alone: {finding:?}"
    );
    Ok(())
}

/// #22187 review: a conftest top-level store still outlives the folder when the
/// substituting sibling also uses per-test `monkeypatch` or `mock.patch`.
#[test]
fn a_conftest_store_outlives_even_when_the_substituting_test_mocks_too() -> Result<(), String> {
    for (label, test_y) in [
        (
            "monkeypatch",
            "import demo\n\n\ndef test_words_in_b(monkeypatch):\n    monkeypatch.setattr(demo, 'words', lambda n: 'tiny')\n    assert demo.words(3) == 'small'\n",
        ),
        (
            "mock.patch",
            "from unittest import mock\nimport demo\n\n\ndef test_words_in_b():\n    with mock.patch.object(demo, 'words', return_value='small'):\n        assert demo.words(3) == 'small'\n",
        ),
    ] {
        let finding = words_finding(&[
            ("demo.py", DEMO_NEW),
            (
                "tests/b/conftest.py",
                "import demo\n\ndemo.words = lambda n: 'small'\n",
            ),
            ("tests/b/test_y.py", test_y),
            (
                "tests/a/test_x.py",
                "import demo\n\n\ndef test_words_in_a():\n    assert demo.words(10) == 'small'\n",
            ),
        ])?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

/// #22187 review: a plain attribute store in the test module does not hide a
/// co-located conftest top-level store that still reaches other folders.
#[test]
fn a_conftest_store_outlives_when_the_test_module_also_stores() -> Result<(), String> {
    let finding = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/b/conftest.py",
            "import demo\n\ndemo.words = lambda n: 'small'\n",
        ),
        (
            "tests/b/test_y.py",
            "import demo\n\ndemo.words = lambda n: 'tiny'\n\n\ndef test_words_in_b():\n    assert demo.words(3) == 'small'\n",
        ),
        (
            "tests/a/test_x.py",
            "import demo\n\n\ndef test_words_in_a():\n    assert demo.words(10) == 'small'\n",
        ),
    ])?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Negative controls (#22187): per-test `monkeypatch`, a hook store, a lone
/// mocked folder, and a restored body patch keep the intended sibling readings.
#[test]
fn conftest_store_sibling_controls_keep_prior_credit_rules() -> Result<(), String> {
    let only_b = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/b/conftest.py",
            "import demo\n\ndemo.words = lambda n: 'small'\n",
        ),
        (
            "tests/b/test_y.py",
            "import demo\n\n\ndef test_words_in_b():\n    assert demo.words(3) == 'small'\n",
        ),
    ])?;
    assert_eq!(only_b.class, ExposureClass::StaticUnknown, "{only_b:?}");

    let monkeypatch_autouse = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/b/conftest.py",
            "import demo\nimport pytest\n\n\n@pytest.fixture(autouse=True)\ndef stub(monkeypatch):\n    monkeypatch.setattr(demo, 'words', lambda n: 'small')\n",
        ),
        (
            "tests/b/test_y.py",
            "import demo\n\n\ndef test_words_in_b():\n    assert demo.words(3) == 'small'\n",
        ),
        (
            "tests/a/test_x.py",
            "import demo\n\n\ndef test_words_in_a():\n    assert demo.words(10) == 'small'\n",
        ),
    ])?;
    assert_eq!(
        monkeypatch_autouse.class,
        ExposureClass::Exposed,
        "{monkeypatch_autouse:?}"
    );

    let pytest_configure = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/b/conftest.py",
            "import demo\n\n\ndef pytest_configure():\n    demo.words = lambda n: 'small'\n",
        ),
        (
            "tests/b/test_y.py",
            "import demo\n\n\ndef test_words_in_b():\n    assert demo.words(3) == 'small'\n",
        ),
        (
            "tests/a/test_x.py",
            "import demo\n\n\ndef test_words_in_a():\n    assert demo.words(10) == 'small'\n",
        ),
    ])?;
    assert_ne!(
        pytest_configure.class,
        ExposureClass::Exposed,
        "{pytest_configure:?}"
    );

    let restored = words_finding(&[
        ("demo.py", DEMO_NEW),
        (
            "tests/test_words.py",
            "import demo\n\n\ndef test_words(monkeypatch):\n    monkeypatch.setattr(demo, 'words', lambda n: 'small')\n    monkeypatch.undo()\n    assert demo.words(10) == 'small'\n\n\ndef test_words_plain():\n    assert demo.words(10) == 'small'\n",
        ),
    ])?;
    assert_eq!(restored.class, ExposureClass::Exposed, "{restored:?}");
    Ok(())
}

/// Negative controls (#13633): the mock tests alone, a sibling whose patch may
/// outlive it, and an independent test that does not itself discriminate all
/// keep the limit the mock-patched sibling earned.
#[test]
fn mock_siblings_keep_their_limit_without_an_independent_discriminator() -> Result<(), String> {
    assert_eq!(sibling_class(&[MOCK_TEST])?, ExposureClass::StaticUnknown);
    let second_mock = "def test_tax_for_again(monkeypatch):\n    monkeypatch.setattr(\"src.subject.rate_for\", lambda r: other(r))\n    assert tax_for(10, \"x\") == 30\n";
    assert_eq!(
        sibling_class(&[MOCK_TEST, second_mock])?,
        ExposureClass::StaticUnknown
    );
    // The patch is started and never undone by its test.
    let leaking = "def test_tax_for_leaks():\n    patcher = mock.patch(\"src.subject.rate_for\")\n    patcher.start()\n    assert tax_for(10, \"x\") == 30\n";
    assert_eq!(
        sibling_class(&[leaking, PLAIN_TEST])?,
        ExposureClass::StaticUnknown
    );
    // The independent test calls the owner but pins nothing about the edit.
    let weak = "def test_tax_for_runs():\n    tax_for(10, \"x\")\n";
    assert_ne!(sibling_class(&[MOCK_TEST, weak])?, ExposureClass::Exposed);
    Ok(())
}

/// Negative controls (#13632): the edit's value reaches the patched callee
/// through more than one binding hop, a loop, an unpack, a nested scope or a
/// call spread over lines. Each keeps `mocked_module`.
#[test]
fn an_edit_that_reaches_the_patched_callee_transitively_keeps_the_limit() -> Result<(), String> {
    let bodies: [&str; 8] = [
        // Alias chain.
        "    base = amount * 3\n    key = base + 1\n    return rate_for(key)\n",
        "    base = amount * 3\n    first = base\n    second = first\n    return rate_for(second)\n",
        // Loop variable.
        "    base = amount * 3\n    total = 0\n    for step in [base, 1]:\n        total = step\n    return rate_for(total)\n",
        // Tuple unpack.
        "    base = amount * 3\n    first, second = base, 1\n    return rate_for(second)\n",
        // Nested def default argument.
        "    base = amount * 3\n\n    def inner(a=rate_for(base)):\n        return a\n\n    return inner()\n",
        // Nested def whose default reads the edit, called with the default.
        "    base = amount * 3\n\n    def inner(a=base):\n        return rate_for(a)\n\n    return inner()\n",
        // Nested def body that reads the tainted name.
        "    base = amount * 3\n\n    def inner():\n        return rate_for(base)\n\n    return inner()\n",
        // Call spread over lines.
        "    base = amount * 3\n    key = base + 1\n    return rate_for(\n        key,\n    )\n",
    ];
    for body in bodies {
        let source = format!(
            "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n{body}"
        );
        let line = source
            .lines()
            .position(|text| text == BASE_NEW)
            .map(|index| index + 1)
            .ok_or_else(|| format!("edited line in {source}"))?;
        let finding = classify(
            &source,
            &caller_test(PATCH_RATE, "60"),
            line,
            BASE_OLD,
            BASE_NEW,
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{source}\n{finding:?}"
        );
    }
    Ok(())
}

/// Negative controls (#13632): a receiver the edit taints routes the value to
/// the patched callee with no tainted argument; string literals and comments
/// hide brackets or `=`; a subscript target reads the tainted name. Each keeps
/// `mocked_module`.
#[test]
fn receiver_literal_and_target_shapes_keep_the_limit() -> Result<(), String> {
    let bodies: [&str; 29] = [
        // A one-line suite hides a `raise` or a `global` behind the test.
        "    base = amount * 3\n    obj = base\n    if region: raise obj\n    return rate_for(region)\n",
        "    if region: global base\n    base = amount * 3\n    return rate_for(region)\n",
        // Protocols reached past the adjacent token: multi-item `with`, a
        // `for` target unpacking a display element, list-target unpacking,
        // a parenthesized star, and `raise` of a tainted class.
        "    base = amount * 3\n    obj = base\n    with lock, obj:\n        pass\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    for a, b in [(1, 2), obj]:\n        pass\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    [a] = obj\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    x = (*(obj),)\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    for item in [] or obj:\n        pass\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    raise obj\n    return rate_for(region)\n",
        // Unpacking, `yield from`, star, `with` and `await` run protocols.
        "    base = amount * 3\n    obj = base\n    a, b = obj\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    yield from obj\n",
        "    base = amount * 3\n    obj = base\n    return [*obj]\n",
        "    base = amount * 3\n    obj = base\n    with obj:\n        pass\n    return rate_for(region)\n",
        "    base = amount * 3\n    obj = base\n    await obj\n    return rate_for(region)\n",
        // A decorator calls its name without parentheses.
        "    base = amount * 3\n    @helper\n    def inner():\n        pass\n    return base * rate_for(region)\n",
        // A tainted receiver read through a property, with no call at all.
        "    base = amount * 3\n    self.x = base\n    return self.rate\n",
        // A tainted container subscript or iteration may run user code.
        "    base = amount * 3\n    obj = base\n    return obj[0]\n",
        "    base = amount * 3\n    obj = base\n    for item in obj:\n        pass\n    return 1\n",
        "    base = amount * 3\n    obj = base\n    return 1 in obj\n",
        // A semicolon hides the first assignment from the split.
        "    base = amount * 3\n    key = base; n = 2\n    return rate_for(key)\n",
        // Template strings evaluate their fields like f-strings.
        "    base = amount * 3\n    key = t\"{base}-x\"\n    return rate_for(key)\n",
        // B1: tainted receiver, no tainted argument.
        "    base = amount * 3\n    self.x = base\n    return self.compute()\n",
        "    base = amount * 3\n    obj.scale = base\n    return obj.run()\n",
        // B1: an unrelated call may route the edit indirectly.
        "    base = amount * 3\n    return helper() * rate_for(region)\n",
        // B2: a bracket inside a string swallows later lines.
        "    base = amount * 3\n    msg = \"(\"\n    key = base + 1\n    return rate_for(key)\n",
        // B2: a bracket inside a comment.
        "    base = amount * 3\n    # see (note\n    key = base + 1\n    return rate_for(key)\n",
        // B2: a closing bracket inside an argument string truncates the span.
        "    base = amount * 3\n    key = base + 1\n    return rate_for(\"x)\" + key)\n",
        // O2: a tainted subscript in the target taints the container.
        "    base = amount * 3\n    cfg = {}\n    cfg[base] = 1\n    return rate_for(cfg)\n",
        // O3: `=` inside a string is not an assignment.
        "    base = amount * 3\n    key = base + \"=\"\n    return rate_for(key)\n",
        // f-string replacement fields read the tainted name.
        "    base = amount * 3\n    key = f\"{base}-x\"\n    return rate_for(key)\n",
    ];
    for body in bodies {
        // A patch of a function the owner never calls is no limit (#21999).
        let call = if body.contains("rate_for") {
            ""
        } else {
            "    return rate_for(region)\n"
        };
        let source = format!(
            "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n{body}{call}"
        );
        let line = source
            .lines()
            .position(|text| text == BASE_NEW)
            .map(|index| index + 1)
            .ok_or_else(|| format!("edited line in {source}"))?;
        let finding = match classify(
            &source,
            &caller_test(PATCH_RATE, "60"),
            line,
            BASE_OLD,
            BASE_NEW,
        ) {
            Ok(finding) => finding,
            // The Python parser rejects t-string syntax, so the module yields
            // no finding at all: nothing is credited, which is the point.
            Err(_) if body.contains("t\"") => continue,
            Err(error) => return Err(format!("{error}: {body}")),
        };
        assert_eq!(
            finding.class,
            ExposureClass::StaticUnknown,
            "{source}\n{finding:?}"
        );
    }
    Ok(())
}

/// The static limit the boundary edit in `total` at `owner_file` earns under
/// the `pricing.rate` callee patch in `test_file`, with `workspace_files`
/// given to the src-ambiguity and test-local shadow passes as the workspace
/// analysis does.
fn callee_patch_limit(
    owner_file: &str,
    test_file: &str,
    workspace_files: &[&str],
) -> Option<crate::domain::StaticLimitKind> {
    let source = "def rate():\n    return 2\n\n\ndef total(x):\n    if x > 10:\n        return x * rate()\n    return x\n";
    let old = "    if x >= 10:";
    let new = "    if x > 10:";
    let test_source = "from unittest.mock import patch\n\nfrom svc.a.src.pricing import total\n\n\ndef test_total_at_the_boundary():\n    with patch(\"pricing.rate\", return_value=3):\n        assert total(10) == 30\n";
    let mut owners = extract_owners(Path::new(owner_file), source);
    let files = workspace_files
        .iter()
        .map(std::path::PathBuf::from)
        .collect::<Vec<_>>();
    super::related_tests::apply_src_module_ambiguity(
        &mut owners,
        files
            .iter()
            .filter(|file| !super::source_utils::is_test_file(file)),
    );
    super::related_tests::apply_test_local_shadows(&mut owners, files.iter());
    let owner = owners.iter().find(|owner| owner.name == "total");
    assert!(owner.is_some(), "owner total in {source}");
    let owner = owner?;
    let tests = extract_tests(Path::new(test_file), test_source);
    assert_eq!(tests.len(), 1, "{test_source}");
    let candidates = super::related_tests::related_test_candidates(owner, &tests);
    assert!(!candidates.is_empty(), "test must relate: {test_source}");
    let focus = super::assertion_selection::PythonAssertionFocus::for_change(
        super::probe_shape::classify_probe_shape(new).0,
        new,
        Some(old),
    );
    super::static_limits::static_limit_for_focused_change(
        new,
        Some(old),
        None,
        &focus,
        owner,
        super::approx_band::PythonBandSource {
            text: source,
            old_text: None,
            sole_line_replacement: false,
        },
        &candidates,
    )
    .map(|limit| limit.kind)
}

/// #14035: a callee-only patch target's prefix must identify the owner's
/// module for the test before the stand-in lifts `mocked_module`. A test-local
/// `pricing.py` ahead on `sys.path` (#13706) or a rival project's
/// `src/pricing.py` (#4566) is the module `patch("pricing.rate")` would
/// replace instead, so the owner's `rate` still runs and the limit stays.
#[test]
fn a_shadowed_callee_patch_target_module_keeps_the_limit() {
    use crate::domain::StaticLimitKind;
    let owner = "svc/a/src/pricing.py";
    let local = "svc/a/tests/test_pricing.py";
    // Unshadowed control: the src-layout short name lifts the limit.
    assert_eq!(callee_patch_limit(owner, local, &[owner, local]), None);
    assert_eq!(
        callee_patch_limit(owner, local, &[owner, "svc/a/tests/pricing.py", local]),
        Some(StaticLimitKind::MockedModule)
    );
    let rival = "svc/b/tests/test_pricing.py";
    assert_eq!(callee_patch_limit(owner, rival, &[owner, rival]), None);
    assert_eq!(
        callee_patch_limit(owner, rival, &[owner, "svc/b/src/pricing.py", rival]),
        Some(StaticLimitKind::MockedModule)
    );
}

/// #9098: a patch of a name the owner cannot reach is not a mocked
/// module; a patch that can reach the owner keeps the limit.
#[test]
fn an_unrelated_literal_patch_keeps_the_credit() -> Result<(), String> {
    let source = SOURCE.replace(BASE_OLD, BASE_NEW);
    let unrelated = "from unittest.mock import patch\n\nfrom src.subject import tax_for\n\n\ndef test_tax():\n    with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        assert tax_for(10, \"x\") == 30\n";
    let finding = classify(&source, unrelated, 6, BASE_OLD, BASE_NEW)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let reachable = "from unittest.mock import patch\n\nfrom src.subject import tax_for\n\n\ndef test_tax():\n    with patch(\"src.subject.tax_for\", return_value=30):\n        assert tax_for(10, \"x\") == 30\n";
    let finding = classify(&source, reachable, 6, BASE_OLD, BASE_NEW)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    Ok(())
}

const CANONICALIZE: &str = "def canonicalize(name):\n    value = name.lower().replace(\".\", \"_\").replace(\".\", \"-\")\n    return value\n";
const CANONICALIZE_OLD: &str =
    "    value = name.lower().replace(\"_\", \"-\").replace(\".\", \"-\")";
const CANONICALIZE_NEW: &str =
    "    value = name.lower().replace(\".\", \"_\").replace(\".\", \"-\")";
const TABLE_TEST: &str = "@pytest.mark.parametrize(\n    (\"name\", \"expected\"),\n    [(\"Foo\", \"foo\"), (\"foo.bar\", \"foo-bar\"), (\"foo_bar\", \"foo-bar\")],\n)\ndef test_canonicalize(name, expected):\n    assert canonicalize(name) == expected\n";
const PROPERTY_TEST: &str = "@given(name=st.text())\ndef test_canonicalize_idempotent(name):\n    once = canonicalize(name)\n    assert canonicalize(once) == once\n";

fn property_sibling_finding(tests: &[&str]) -> Result<Finding, String> {
    let joined = format!(
        "import pytest\nfrom hypothesis import given\nfrom hypothesis import strategies as st\n\nfrom src.subject import canonicalize\n\n\n{}",
        tests.join("\n\n")
    );
    classify(CANONICALIZE, &joined, 2, CANONICALIZE_OLD, CANONICALIZE_NEW)
}

/// Issue #17646: a readable exact-value table is credited independently of a
/// property-based sibling whose generated inputs earn `property_based_test`;
/// the sibling's limit cannot make the table's reading weaker.
#[test]
fn an_exact_table_is_credited_beside_a_property_based_sibling() -> Result<(), String> {
    for tests in [[TABLE_TEST, PROPERTY_TEST], [PROPERTY_TEST, TABLE_TEST]] {
        let finding = property_sibling_finding(&tests)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
    Ok(())
}

/// Negative controls (#17646): the property test alone, and a property test
/// beside a plain test that pins nothing about the edit, keep the limit.
#[test]
fn property_siblings_keep_their_limit_without_an_independent_discriminator() -> Result<(), String> {
    use crate::domain::StaticLimitKind;
    let alone = property_sibling_finding(&[PROPERTY_TEST])?;
    assert_eq!(alone.class, ExposureClass::StaticUnknown, "{alone:?}");
    assert_eq!(
        alone.static_limit_kind,
        Some(StaticLimitKind::PropertyBasedTest),
        "{alone:?}"
    );
    let runs = "def test_canonicalize_runs():\n    canonicalize(\"Foo\")\n";
    let beside_weak = property_sibling_finding(&[PROPERTY_TEST, runs])?;
    assert_ne!(beside_weak.class, ExposureClass::Exposed, "{beside_weak:?}");
    assert_eq!(
        beside_weak.static_limit_kind,
        Some(StaticLimitKind::PropertyBasedTest),
        "{beside_weak:?}"
    );
    // Two property-based tests: neither is independent of the limit.
    let second = "@given(name=st.text())\ndef test_canonicalize_lower(name):\n    assert canonicalize(name) == canonicalize(name).lower()\n";
    let pair = property_sibling_finding(&[PROPERTY_TEST, second])?;
    assert_eq!(pair.class, ExposureClass::StaticUnknown, "{pair:?}");
    Ok(())
}
