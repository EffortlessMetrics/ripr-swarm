//! Tests a `TestCase` subclass inherits from a mixin in a sibling test module
//! (#17852, #6650), established end to end through `analyze_diff` on
//! cachetools-shaped workspaces: `tests/__init__.py` defines
//! `CacheTestMixin` and `tests/test_cache.py` writes
//! `class CacheTest(unittest.TestCase, CacheTestMixin)`.

use super::reexport_tests::analyze_one_line;
use super::source_facts::extract_source_facts;
use super::*;

const CACHE_PY: &str = "class Cache:\n    def __init__(self, maxsize):\n        self.maxsize = maxsize\n\n    def expire(self, now, deadline):\n        if now <= deadline:\n            return []\n        return [\"expired\"]\n\n\nclass Other:\n    def expire(self, now, deadline):\n        return []\n";
/// Line 6 of [`CACHE_PY`], the changed `if now <= deadline:`.
const CHANGED_LINE: usize = 6;
const MIXIN: &str = "class CacheTestMixin:\n    def test_expire_at_deadline(self):\n        cache = self.Cache(maxsize=1)\n        self.assertEqual([\"expired\"], cache.expire(3, 3))\n";
const CONSUMER: &str = "import unittest\n\nfrom pkg.cache import Cache\n\nfrom . import CacheTestMixin\n\n\nclass CacheTest(unittest.TestCase, CacheTestMixin):\n    Cache = Cache\n";
/// A same-name `expire` on another class: it cannot notice the change.
const DECOY: &str = "import unittest\n\nfrom pkg.cache import Other\n\n\nclass OtherTest(unittest.TestCase):\n    def test_other_expire(self):\n        self.assertEqual([], Other().expire(1, 2))\n";
const INHERITED_SELECTOR: &str = "tests.test_cache.CacheTest.test_expire_at_deadline";

fn analyze(label: &str, files: &[(&str, &str)]) -> Result<Finding, String> {
    let mut all = vec![("pkg/__init__.py", ""), ("pkg/cache.py", CACHE_PY)];
    all.extend_from_slice(files);
    analyze_one_line(label, &all, "pkg/cache.py", CHANGED_LINE)
}

fn related(finding: &Finding) -> Vec<(String, String, usize)> {
    finding
        .related_tests
        .iter()
        .map(|test| (test.name.clone(), normalized_path(&test.file), test.line))
        .collect()
}

fn mixin_row() -> (String, String, usize) {
    (
        "test_expire_at_deadline".to_string(),
        "tests/__init__.py".to_string(),
        2,
    )
}

fn expect_no_inherited_test(label: &str, finding: &Finding) -> Result<(), String> {
    if related(finding).contains(&mixin_row())
        || finding
            .evidence
            .iter()
            .any(|line| line.contains(INHERITED_SELECTOR))
    {
        return Err(format!(
            "{label}: the mixin test must not relate, got {:?}; evidence: {:?}",
            related(finding),
            finding.evidence
        ));
    }
    Ok(())
}

#[test]
fn a_mixin_in_the_test_package_init_relates_its_test_under_the_consumer_selector()
-> Result<(), String> {
    let finding = analyze(
        "imported-mixin",
        &[
            ("tests/__init__.py", MIXIN),
            ("tests/test_cache.py", CONSUMER),
        ],
    )?;
    // Before #17852 the mixin's test was never read: `no_static_path`.
    if finding.class == ExposureClass::NoStaticPath || related(&finding) != [mixin_row()] {
        return Err(format!(
            "expected the inherited test at its written location, got {:?} with {:?}",
            finding.class,
            related(&finding)
        ));
    }
    // The runner selects it through the consumer's module, not `tests`.
    let command = finding
        .evidence
        .iter()
        .find(|line| line.starts_with("test_verify_command: "))
        .ok_or_else(|| format!("no verify command: {:?}", finding.evidence))?;
    if !command.contains(INHERITED_SELECTOR) {
        return Err(format!("verify command names the wrong module: {command}"));
    }
    Ok(())
}

#[test]
fn a_submodule_mixin_relates_like_the_package_one() -> Result<(), String> {
    let consumer = CONSUMER.replace("from . import", "from .mixins import");
    let finding = analyze(
        "imported-mixin-submodule",
        &[
            ("tests/__init__.py", ""),
            ("tests/mixins.py", MIXIN),
            ("tests/test_cache.py", &consumer),
        ],
    )?;
    let row = (
        "test_expire_at_deadline".to_string(),
        "tests/mixins.py".to_string(),
        2,
    );
    if related(&finding) != [row] {
        return Err(format!(
            "expected the submodule mixin test, got {:?}",
            related(&finding)
        ));
    }
    Ok(())
}

/// #6650: with only a same-name call on another class besides the inherited
/// test, the repair placement must not fall through to that call. The
/// inherited test ranks first; it is edited in one module and run through
/// another, so no single-file placement is offered.
#[test]
fn a_same_name_decoy_never_takes_the_repair_placement_from_the_inherited_test() -> Result<(), String>
{
    let decoy_only = analyze(
        "imported-mixin-decoy-baseline",
        &[
            ("tests/__init__.py", ""),
            ("tests/test_cache.py", "import unittest\n"),
            ("tests/test_other.py", DECOY),
        ],
    )?;
    let finding = analyze(
        "imported-mixin-decoy",
        &[
            ("tests/__init__.py", MIXIN),
            ("tests/test_cache.py", CONSUMER),
            ("tests/test_other.py", DECOY),
        ],
    )?;
    let rows = related(&finding);
    let placements = |finding: &Finding| {
        finding
            .evidence
            .iter()
            .filter(|line| line.starts_with("suggested_test_file: "))
            .count()
    };
    // The decoy alone still relates by its call name, so the control is the
    // inherited test's presence, not the decoy's absence.
    if !related(&decoy_only)
        .iter()
        .any(|(name, _, _)| name == "test_other_expire")
    {
        return Err(format!(
            "decoy baseline lost its relation: {:?}",
            related(&decoy_only)
        ));
    }
    if rows.first() != Some(&mixin_row()) || placements(&finding) != 0 {
        return Err(format!(
            "expected the inherited test first and no placement, got {rows:?}; evidence: {:?}",
            finding.evidence
        ));
    }
    Ok(())
}

#[test]
fn a_member_the_consumer_defines_is_not_inherited() -> Result<(), String> {
    let consumer = format!("{CONSUMER}\n    def test_expire_at_deadline(self):\n        pass\n");
    let finding = analyze(
        "imported-mixin-override",
        &[
            ("tests/__init__.py", MIXIN),
            ("tests/test_cache.py", &consumer),
        ],
    )?;
    expect_no_inherited_test("consumer override", &finding)
}

/// `test_x, flag = None, False` in the consumer binds the member as surely
/// as a bare assignment: unittest's loader then finds no `test_x` method.
/// A body statement whose bindings this read does not model (here a `for`)
/// leaves the member unknown, so nothing is inherited either.
#[test]
fn a_member_the_consumer_binds_by_unpacking_or_in_an_unread_statement_is_not_inherited()
-> Result<(), String> {
    for (label, body) in [
        (
            "tuple target",
            "\n    test_expire_at_deadline, flag = None, False\n",
        ),
        (
            "starred list target",
            "\n    [*test_expire_at_deadline] = []\n",
        ),
        (
            "unread loop binding",
            "\n    for test_expire_at_deadline in ():\n        pass\n",
        ),
    ] {
        let consumer = format!("{CONSUMER}{body}");
        let finding = analyze(
            &format!("imported-mixin-{}", label.replace(' ', "-")),
            &[
                ("tests/__init__.py", MIXIN),
                ("tests/test_cache.py", &consumer),
            ],
        )?;
        expect_no_inherited_test(label, &finding)?;
    }
    Ok(())
}

#[test]
fn unresolvable_or_rebound_mixin_bases_are_not_read() -> Result<(), String> {
    let cases: Vec<(&str, Vec<(&str, String)>)> = vec![
        // The consumer module rebinds the base name after importing it.
        (
            "rebound base",
            vec![
                ("tests/__init__.py", MIXIN.to_string()),
                (
                    "tests/test_cache.py",
                    CONSUMER.replace(
                        "from . import CacheTestMixin\n",
                        "from . import CacheTestMixin\nCacheTestMixin = object\n",
                    ),
                ),
            ],
        ),
        // The mixin module binds the class name twice.
        (
            "redefined mixin",
            vec![
                (
                    "tests/__init__.py",
                    format!("{MIXIN}\n\nCacheTestMixin = object\n"),
                ),
                ("tests/test_cache.py", CONSUMER.to_string()),
            ],
        ),
        // A module in another directory has its own conftest chain.
        (
            "other directory",
            vec![
                ("tests/__init__.py", String::new()),
                ("tests/support/__init__.py", String::new()),
                ("tests/support/mixins.py", MIXIN.to_string()),
                (
                    "tests/test_cache.py",
                    CONSUMER.replace("from . import", "from .support.mixins import"),
                ),
            ],
        ),
        // Both a module file and a package could supply the name.
        (
            "ambiguous module",
            vec![
                ("tests/__init__.py", String::new()),
                ("tests/mixins.py", MIXIN.to_string()),
                ("tests/mixins/__init__.py", MIXIN.to_string()),
                (
                    "tests/test_cache.py",
                    CONSUMER.replace("from . import", "from .mixins import"),
                ),
            ],
        ),
        // A class unittest does not collect runs nothing it inherits.
        (
            "uncollected consumer",
            vec![
                ("tests/__init__.py", MIXIN.to_string()),
                (
                    "tests/test_cache.py",
                    CONSUMER.replace("(unittest.TestCase, CacheTestMixin)", "(CacheTestMixin)"),
                ),
            ],
        ),
        // An opaque base before the mixin may define the member first.
        (
            "opaque earlier base",
            vec![
                ("tests/__init__.py", MIXIN.to_string()),
                (
                    "tests/test_cache.py",
                    CONSUMER
                        .replace(
                            "import unittest\n",
                            "import unittest\n\nfrom other import Base\n",
                        )
                        .replace(
                            "(unittest.TestCase, CacheTestMixin)",
                            "(unittest.TestCase, Base, CacheTestMixin)",
                        ),
                ),
            ],
        ),
    ];
    for (label, files) in cases {
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, contents)| (*path, contents.as_str()))
            .collect();
        let finding = analyze(
            &format!("imported-mixin-{}", label.replace(' ', "-")),
            &files,
        )?;
        expect_no_inherited_test(label, &finding)?;
    }
    Ok(())
}

/// The runner applies the consumer's class and module controls to every test
/// it collects from the class; the inherited copy carries them.
#[test]
fn the_consumer_class_controls_ride_on_the_inherited_test() -> Result<(), String> {
    let consumer = CONSUMER.replace(
        "class CacheTest(",
        "@unittest.skip(\"slow\")\nclass CacheTest(",
    );
    let mixin_file = Path::new("tests/__init__.py");
    let consumer_file = Path::new("tests/test_cache.py");
    let mixin_facts = extract_source_facts(mixin_file, MIXIN);
    let consumer_facts = extract_source_facts(consumer_file, &consumer);
    if !mixin_facts.tests.is_empty() || mixin_facts.exported_mixin_tests.len() != 1 {
        return Err(format!(
            "the mixin module must export one test and collect none: {:?} / {:?}",
            mixin_facts.tests, mixin_facts.exported_mixin_tests
        ));
    }
    let mut tests = Vec::new();
    let exported = BTreeMap::from([(mixin_file.to_path_buf(), mixin_facts.exported_mixin_tests)]);
    imported_mixins::attach_imported_mixin_tests(
        &mut tests,
        &[(
            consumer_file.to_path_buf(),
            consumer_facts.imported_mixin_uses,
        )],
        &exported,
        |path| path == mixin_file,
    );
    let [test] = tests.as_slice() else {
        return Err(format!("expected one inherited test, got {tests:?}"));
    };
    if test.qualified_name != "CacheTest.test_expire_at_deadline"
        || test.file != mixin_file
        || test.collected_from.as_deref() != Some(consumer_file)
        || test.activation_controls.is_empty()
    {
        return Err(format!(
            "inherited test lost its identity or controls: {test:?}"
        ));
    }
    Ok(())
}
