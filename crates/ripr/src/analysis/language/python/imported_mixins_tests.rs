#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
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
        (
            "assignment expression in a value",
            "\n    flag = (test_expire_at_deadline := None)\n",
        ),
        (
            "assignment expression in a default",
            "\n    def helper(self, flag=(test_expire_at_deadline := None)):\n        pass\n",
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
    let exported = BTreeMap::from([(
        mixin_file.to_path_buf(),
        imported_mixins::ExportedMixins {
            tests: mixin_facts.exported_mixin_tests,
            overriding: mixin_facts.overriding_mixins,
        },
    )]);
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

const SIZES_PY: &str =
    "def size(value):\n    if value == 1:\n        return \"one Byte\"\n    return f\"{value}B\"\n";
const SIZE_MIXIN: &str = "from pkg.sizes import size\n\n\nclass SizeMixin:\n    def test_one(self):\n        self.assertEqual(size(1), \"1 Byte\")\n";
const SIZE_CONSUMER: &str = "import unittest\n\nfrom . import SizeMixin\n\n\nclass SizeTest(unittest.TestCase, SizeMixin):\n    pass\n";

/// The finding for `return "one Byte"` with the mixin in `tests/__init__.py`
/// and `extra` holding its consumer.
fn analyze_size(label: &str, extra: &[(&str, &str)]) -> Result<Finding, String> {
    let mut files = vec![
        ("pkg/__init__.py", ""),
        ("pkg/sizes.py", SIZES_PY),
        ("tests/__init__.py", SIZE_MIXIN),
    ];
    files.extend_from_slice(extra);
    analyze_one_line(label, &files, "pkg/sizes.py", 3)
}

/// The mixin's exact assertion notices the change only when a runner collects
/// the consumer's module. `tests/size_cases.py` matches neither unittest's
/// `test*.py` nor pytest's default `python_files`, so `SizeTest` never runs;
/// a `python_files` option that names the module makes it run.
#[test]
fn a_consumer_in_a_module_no_runner_collects_earns_no_credit() -> Result<(), String> {
    const CASES_INI: &str = "[pytest]\npython_files = *_cases.py\n";
    let collected: [(&str, Vec<(&str, &str)>); 5] = [
        ("test prefix", vec![("tests/test_sizes.py", SIZE_CONSUMER)]),
        ("test suffix", vec![("tests/sizes_test.py", SIZE_CONSUMER)]),
        ("unittest name", vec![("tests/tests.py", SIZE_CONSUMER)]),
        (
            "python_files names it",
            vec![
                ("tests/size_cases.py", SIZE_CONSUMER),
                ("pytest.ini", CASES_INI),
            ],
        ),
        (
            "one of two consumers runs",
            vec![
                ("tests/size_cases.py", SIZE_CONSUMER),
                ("tests/test_sizes.py", SIZE_CONSUMER),
            ],
        ),
    ];
    for (label, files) in collected {
        let finding = analyze_size(
            &format!("mixin-collected-{}", label.replace(' ', "-")),
            &files,
        )?;
        if finding.class != ExposureClass::Exposed {
            return Err(format!(
                "{label}: the inherited assertion runs, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    let uncollected: [(&str, Vec<(&str, &str)>); 5] = [
        ("plain module", vec![("tests/size_cases.py", SIZE_CONSUMER)]),
        (
            "name no runner imports",
            vec![("tests/test-sizes.py", SIZE_CONSUMER)],
        ),
        (
            "config without python_files",
            vec![
                ("tests/size_cases.py", SIZE_CONSUMER),
                ("pytest.ini", "[pytest]\ntestpaths = tests\n"),
            ],
        ),
        (
            "python_files on another name",
            vec![
                ("tests/size_cases.py", SIZE_CONSUMER),
                ("pytest.ini", "[pytest]\npython_files = check_*.py\n"),
            ],
        ),
        (
            "an inner config drops the option",
            vec![
                ("tests/size_cases.py", SIZE_CONSUMER),
                ("pytest.ini", CASES_INI),
                ("tests/pytest.ini", "[pytest]\n"),
            ],
        ),
    ];
    for (label, files) in uncollected {
        let finding = analyze_size(
            &format!("mixin-uncollected-{}", label.replace(' ', "-")),
            &files,
        )?;
        if finding.class == ExposureClass::Exposed {
            return Err(format!(
                "{label}: no runner collects SizeTest, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// A conftest filter reads an inherited test under the module that collects
/// it, and by the marks of both its classes and of its written body.
#[test]
fn a_conftest_item_filter_reads_an_inherited_test_where_it_is_collected() -> Result<(), String> {
    const SLOW: &str = "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if 'slow' not in i.keywords]\n";
    let by_name = |name: &str| {
        format!(
            "def pytest_collection_modifyitems(items):\n    items[:] = [i for i in items if i.path.name != '{name}']\n"
        )
    };
    let marked = |source: &str, before: &str| {
        let at = source.find(before).unwrap_or(source.len());
        let indent = before.len() - before.trim_start().len();
        format!(
            "import pytest\n{}{}@pytest.mark.slow\n{}",
            &source[..at],
            " ".repeat(indent),
            &source[at..]
        )
    };
    let mixin_method = marked(SIZE_MIXIN, "    def test_");
    let mixin_class = marked(SIZE_MIXIN, "class ");
    let consumer_class = marked(SIZE_CONSUMER, "class ");
    let other = format!(
        "{SIZE_CONSUMER}\n\nimport pytest\n\n\n@pytest.mark.slow\nclass Other:\n    pass\n"
    );
    let rows = [
        ("no mark", SLOW.to_string(), SIZE_MIXIN, SIZE_CONSUMER, true),
        ("other class", SLOW.to_string(), SIZE_MIXIN, &other, true),
        (
            "mixin method",
            SLOW.to_string(),
            &mixin_method,
            SIZE_CONSUMER,
            false,
        ),
        (
            "mixin class",
            SLOW.to_string(),
            &mixin_class,
            SIZE_CONSUMER,
            false,
        ),
        (
            "consumer class",
            SLOW.to_string(),
            SIZE_MIXIN,
            &consumer_class,
            false,
        ),
        (
            "consumer file",
            by_name("test_sizes.py"),
            SIZE_MIXIN,
            SIZE_CONSUMER,
            false,
        ),
        (
            "mixin file",
            by_name("__init__.py"),
            SIZE_MIXIN,
            SIZE_CONSUMER,
            true,
        ),
    ];
    for (label, conftest, mixin, consumer, credited) in rows {
        let finding = analyze_size(
            &format!("mixin-filter-{}", label.replace(' ', "-")),
            &[
                ("tests/__init__.py", mixin),
                ("tests/conftest.py", &conftest),
                ("tests/test_sizes.py", consumer),
            ],
        )?;
        if (finding.class == ExposureClass::Exposed) != credited {
            return Err(format!(
                "{label}: expected credit {credited}, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// Controls the consumer's module spells without a class decorator call: a
/// class-body `pytestmark`, a mark bound to a module name, and a base that is
/// only named `TestCase` (#17880), so no runner collects the class.
#[test]
fn a_skipped_or_plain_consumer_earns_no_credit() -> Result<(), String> {
    let cases = [
        (
            "class pytestmark",
            SIZE_CONSUMER
                .replace("import unittest\n", "import unittest\n\nimport pytest\n")
                .replace("    pass\n", "    pytestmark = pytest.mark.skip\n"),
        ),
        (
            "named mark",
            SIZE_CONSUMER.replace(
                "class SizeTest",
                "slow = unittest.skip(\"slow\")\n\n\n@slow\nclass SizeTest",
            ),
        ),
        (
            "plain TestCase",
            SIZE_CONSUMER
                .replace("import unittest\n", "class TestCase:\n    pass\n")
                .replace("unittest.TestCase", "TestCase"),
        ),
    ];
    for (label, consumer) in cases {
        let finding = analyze_size(
            &format!("mixin-consumer-{}", label.replace(' ', "-")),
            &[("tests/test_sizes.py", &consumer)],
        )?;
        if finding.class == ExposureClass::Exposed {
            return Err(format!(
                "{label}: SizeTest never runs, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// Neither side of the join is the test body's own class, so a class that
/// replaces the assertion, a hook that skips, or a statement that swaps the
/// class or its member is read where it is written. Each row's real run
/// passes before and after the change.
#[test]
fn a_consumer_or_mixin_that_may_change_the_run_earns_no_credit() -> Result<(), String> {
    let body = |text: &str| SIZE_CONSUMER.replace("    pass\n", text);
    let mixin_first = SIZE_CONSUMER.replace(
        "unittest.TestCase, SizeMixin",
        "SizeMixin, unittest.TestCase",
    );
    let rows: Vec<(&str, String, String)> = vec![
        (
            "consumer assertEqual",
            SIZE_MIXIN.to_string(),
            body("    def assertEqual(self, *args):\n        pass\n"),
        ),
        (
            "consumer setUp skip",
            SIZE_MIXIN.to_string(),
            body("    def setUp(self):\n        self.skipTest(\"no\")\n"),
        ),
        (
            "consumer run",
            SIZE_MIXIN.to_string(),
            body("    def run(self, result=None):\n        return result\n"),
        ),
        (
            "consumer setUp patches the owner",
            SIZE_MIXIN.to_string(),
            body(
                "    def setUp(self):\n        import tests\n        tests.size = lambda value: \"1 Byte\"\n",
            ),
        ),
        (
            "member removed after the class",
            SIZE_MIXIN.to_string(),
            format!("{SIZE_CONSUMER}\n\nSizeTest.test_one = None\n"),
        ),
        (
            "setUpModule raises",
            SIZE_MIXIN.to_string(),
            format!(
                "{SIZE_CONSUMER}\n\ndef setUpModule():\n    raise unittest.SkipTest(\"no\")\n"
            ),
        ),
        (
            "class decorator",
            SIZE_MIXIN.to_string(),
            SIZE_CONSUMER.replace(
                "class SizeTest",
                "def off(case):\n    return None\n\n\n@off\nclass SizeTest",
            ),
        ),
        (
            "mixin assertEqual",
            format!("{SIZE_MIXIN}\n    def assertEqual(self, *args):\n        pass\n"),
            mixin_first.clone(),
        ),
        (
            "mixin parent assertEqual",
            SIZE_MIXIN.replace(
                "class SizeMixin:",
                "class Quiet:\n    def assertEqual(self, *args):\n        pass\n\n\nclass SizeMixin(Quiet):",
            ),
            mixin_first.clone(),
        ),
        (
            "mixin member removed after the class",
            format!("{SIZE_MIXIN}\n\nSizeMixin.test_one = None\n"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "consumer attribute runs the owner",
            SIZE_MIXIN.replace("\"1 Byte\"", "self.want"),
            body("    want = size(1)\n").replace("from . import", "from pkg.sizes import size\n\nfrom . import"),
        ),
        (
            "consumer setUp runs the owner",
            SIZE_MIXIN.replace("\"1 Byte\"", "self.want"),
            body("    def setUp(self):\n        self.want = size(1)\n")
                .replace("from . import", "from pkg.sizes import size\n\nfrom . import"),
        ),
        (
            "consumer method runs the owner",
            SIZE_MIXIN.replace("\"1 Byte\"", "self.want()"),
            body("    def want(self):\n        return size(1)\n")
                .replace("from . import", "from pkg.sizes import size\n\nfrom . import"),
        ),
        (
            "mixin attribute runs the owner",
            SIZE_MIXIN
                .replace("\"1 Byte\"", "self.want")
                .replace("    def test_one", "    want = size(1)\n\n    def test_one"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "second base from another module",
            SIZE_MIXIN.to_string(),
            mixin_first
                .replace("SizeMixin\n\n", "SizeMixin\nfrom .quiet import Quiet\n\n")
                .replace("(SizeMixin, ", "(SizeMixin, Quiet, "),
        ),
    ];
    for (label, mixin, consumer) in rows {
        let finding = analyze_one_line(
            &format!("mixin-run-{}", label.replace(' ', "-")),
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sizes.py", SIZES_PY),
                ("tests/__init__.py", &mixin),
                (
                    "tests/quiet.py",
                    "class Quiet:\n    def assertEqual(self, *args):\n        pass\n",
                ),
                ("tests/test_sizes.py", &consumer),
            ],
            "pkg/sizes.py",
            3,
        )?;
        // The relation stays; only its credit is withheld.
        if finding.class == ExposureClass::Exposed
            || !finding
                .related_tests
                .iter()
                .any(|test| test.name == "test_one")
        {
            return Err(format!(
                "{label}: expected an uncredited relation, got {:?} with {:?}",
                finding.class,
                related(&finding)
            ));
        }
    }
    Ok(())
}

/// A consumer module that puts a stand-in for the owner in the mixin's module
/// earns no credit, as when test and stand-in share one file: the inherited
/// test then passes on any edit. The patch may be started in a value the hook
/// stores, so where the hook stores it does not matter.
#[test]
fn a_consumer_module_that_patches_the_owner_earns_no_credit() -> Result<(), String> {
    const PATCH: &str = "patch(\"tests.size\", return_value=\"1 Byte\").start()";
    let importing = |text: &str| {
        text.replace(
            "import unittest\n",
            "import unittest\nfrom unittest.mock import patch\n",
        )
    };
    let body = |text: String| importing(&SIZE_CONSUMER.replace("    pass\n", &text));
    let before = |text: String| {
        importing(SIZE_CONSUMER).replace("\n\nclass ", &format!("\n{text}\n\nclass "))
    };
    let mixin_hook = format!(
        "from unittest.mock import patch\n{SIZE_MIXIN}\n    def setUp(self):\n        self.p = {PATCH}\n"
    );
    let rows: Vec<(&str, String, String)> = vec![
        (
            "setUp attribute",
            SIZE_MIXIN.to_string(),
            body(format!("    def setUp(self):\n        self.p = {PATCH}\n")),
        ),
        (
            "setUp local",
            SIZE_MIXIN.to_string(),
            body(format!("    def setUp(self):\n        started = {PATCH}\n")),
        ),
        (
            "setUpClass attribute",
            SIZE_MIXIN.to_string(),
            body(format!(
                "    @classmethod\n    def setUpClass(cls):\n        cls.p = {PATCH}\n"
            )),
        ),
        (
            "setUpModule local",
            SIZE_MIXIN.to_string(),
            before(format!("\ndef setUpModule():\n    p = {PATCH}\n")),
        ),
        (
            "module statement",
            SIZE_MIXIN.to_string(),
            before(format!("{PATCH}\n")),
        ),
        (
            "module assignment",
            SIZE_MIXIN.to_string(),
            before(format!("started = {PATCH}\n")),
        ),
        (
            "module attribute write",
            SIZE_MIXIN.to_string(),
            before("import tests\ntests.size = lambda value: \"1 Byte\"\n".to_string()),
        ),
        (
            "local base setUp",
            SIZE_MIXIN.to_string(),
            importing(SIZE_CONSUMER).replace(
                "class SizeTest(unittest.TestCase, ",
                &format!("class Base(unittest.TestCase):\n    def setUp(self):\n        self.p = {PATCH}\n\n\nclass SizeTest(Base, "),
            ),
        ),
        (
            "mixin setUp",
            mixin_hook,
            SIZE_CONSUMER.replace("unittest.TestCase, SizeMixin", "SizeMixin, unittest.TestCase"),
        ),
    ];
    let read = |label: &str, mixin: &str, consumer: &str| {
        analyze_one_line(
            &format!("mixin-patch-{}", label.replace(' ', "-")),
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sizes.py", SIZES_PY),
                ("tests/__init__.py", mixin),
                ("tests/test_sizes.py", consumer),
            ],
            "pkg/sizes.py",
            3,
        )
    };
    for (label, mixin, consumer) in rows {
        let finding = read(label, &mixin, &consumer)?;
        if finding.class != ExposureClass::StaticUnknown {
            return Err(format!(
                "{label}: the stand-in answers, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    // An object the hook builds replaces nothing.
    let object = read(
        "object",
        SIZE_MIXIN,
        &body("    def setUp(self):\n        self.box = dict(size=1)\n".to_string()),
    )?;
    if object.class != ExposureClass::Exposed {
        return Err(format!(
            "a stored object keeps the credit, got {:?}: {:?}",
            object.class, object.evidence
        ));
    }
    Ok(())
}

/// Shapes that stop the inherited test, or make it compare the changed code
/// with itself, without a plain `def` or `self.want` in sight. The real runs
/// of each row notice nothing.
#[test]
fn a_mark_hook_or_expectation_written_another_way_earns_no_credit() -> Result<(), String> {
    const OFF: &str = "def off():\n    raise unittest.SkipTest(\"no\")\n";
    let marked = |mark: &str| {
        format!(
            "import unittest\n{}",
            SIZE_MIXIN.replace("class SizeMixin", &format!("{mark}\nclass SizeMixin"))
        )
    };
    let member = |text: &str| SIZE_CONSUMER.replace("    pass\n", text);
    let module = |text: &str| SIZE_CONSUMER.replace("\n\nclass ", &format!("\n{text}\n\nclass "));
    let assertion = "        self.assertEqual(size(1), \"1 Byte\")";
    let rows: Vec<(&str, String, String)> = vec![
        (
            "mixin skip",
            marked("@unittest.skip(\"no\")"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "mixin skipIf",
            marked("@unittest.skipIf(True, \"no\")"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "mixin skipUnless",
            marked("@unittest.skipUnless(False, \"no\")"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "mixin expectedFailure",
            marked("@unittest.expectedFailure"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "mixin parent skip",
            marked("@unittest.skip(\"no\")\nclass Off:\n    pass\n\n")
                .replace("class SizeMixin:", "class SizeMixin(Off):"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "spaced member",
            SIZE_MIXIN.replace("\"1 Byte\"", "self .want"),
            member("    want = size(1)\n").replace(
                "import unittest\n",
                "import unittest\nfrom pkg.sizes import size\n",
            ),
        ),
        (
            "local expectation",
            SIZE_MIXIN.replace(
                assertion,
                "        want = size(1)\n        self.assertEqual(size(1), want)",
            ),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "imported setUpModule",
            SIZE_MIXIN.to_string(),
            module("from .hooks import off as setUpModule\n"),
        ),
        (
            "assigned setUpModule",
            SIZE_MIXIN.to_string(),
            module(&format!("\n{OFF}\n\nsetUpModule = off\n")),
        ),
        (
            "nested setUpModule",
            SIZE_MIXIN.to_string(),
            module("if True:\n    def setUpModule():\n        raise unittest.SkipTest(\"no\")\n"),
        ),
        (
            "decorated setUpModule",
            SIZE_MIXIN.to_string(),
            module("\n@unittest.skip(\"no\")\ndef setUpModule():\n    pass\n"),
        ),
        (
            "decorated setUp",
            SIZE_MIXIN.to_string(),
            member("    @unittest.skip(\"no\")\n    def setUp(self):\n        self.n = 1\n"),
        ),
        (
            "skip in a stored value",
            SIZE_MIXIN.to_string(),
            member("    def setUp(self):\n        self.n = self.skipTest(\"no\")\n"),
        ),
        (
            "skip in a parent call",
            SIZE_MIXIN.to_string(),
            member("    def setUp(self):\n        super().setUp(*[self.skipTest(\"no\")])\n"),
        ),
        (
            "skip in a super argument",
            SIZE_MIXIN.to_string(),
            member("    def setUp(self):\n        super(self.skipTest(\"no\"), self).setUp()\n"),
        ),
    ];
    let read = |label: &str, mixin: &str, consumer: &str| {
        analyze_one_line(
            &format!("mixin-written-{}", label.replace(' ', "-")),
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sizes.py", SIZES_PY),
                ("tests/__init__.py", mixin),
                ("tests/hooks.py", &format!("import unittest\n\n\n{OFF}")),
                ("tests/test_sizes.py", consumer),
            ],
            "pkg/sizes.py",
            3,
        )
    };
    for (label, mixin, consumer) in rows {
        let finding = read(label, &mixin, &consumer)?;
        if finding.class == ExposureClass::Exposed || related(&finding).is_empty() {
            return Err(format!(
                "{label}: the related test notices nothing, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    // An inert mark, a literal local and a literal member keep the credit.
    let controls = [
        (
            "inert mark",
            marked("@unittest.skipIf(False, \"no\")"),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "literal local",
            SIZE_MIXIN.replace(
                assertion,
                "        want = \"1 Byte\"\n        self.assertEqual(size(1), want)",
            ),
            SIZE_CONSUMER.to_string(),
        ),
        // The other class's `test_one` compares the changed code with itself,
        // but no runner collects that class.
        (
            "literal local beside another self comparison",
            format!(
                "{}\n\n{}",
                SIZE_MIXIN.replace(
                    assertion,
                    "        want = \"1 Byte\"\n        self.assertEqual(size(1), want)",
                ),
                SIZE_MIXIN
                    .replace(
                        assertion,
                        "        want = size(1)\n        self.assertEqual(size(1), want)",
                    )
                    .replace("class SizeMixin", "class Unused")
                    .replace("from pkg.sizes import size\n", "")
            ),
            SIZE_CONSUMER.to_string(),
        ),
        (
            "literal member",
            SIZE_MIXIN.replace("\"1 Byte\"", "self .want"),
            member("    want = \"1 Byte\"\n"),
        ),
        (
            "classmethod hook",
            SIZE_MIXIN.to_string(),
            member("    @classmethod\n    def setUpClass(cls):\n        cls.n = 1\n"),
        ),
    ];
    for (label, mixin, consumer) in controls {
        let finding = read(label, &mixin, &consumer)?;
        if finding.class != ExposureClass::Exposed {
            return Err(format!(
                "{label}: the assertion still answers, got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// A module that exists but that ripr did not read still makes the import
/// ambiguous: Python loads the package `tests/target/`, a directory ripr
/// skips, and not `tests/target.py`.
#[test]
fn an_unread_second_module_makes_the_mixin_import_ambiguous() -> Result<(), String> {
    let consumer = SIZE_CONSUMER.replace("from . import", "from .target import");
    let package = SIZE_MIXIN.replace("\"1 Byte\"", "size(1)");
    let mut files = vec![
        ("pkg/__init__.py", ""),
        ("pkg/sizes.py", SIZES_PY),
        ("tests/__init__.py", ""),
        ("tests/target.py", SIZE_MIXIN),
        ("tests/test_sizes.py", consumer.as_str()),
    ];
    let one = analyze_one_line("mixin-one-module", &files, "pkg/sizes.py", 3)?;
    if one.class != ExposureClass::Exposed {
        return Err(format!("one module names the mixin, got {:?}", one.class));
    }
    files.push(("tests/target/__init__.py", &package));
    let two = analyze_one_line("mixin-two-modules", &files, "pkg/sizes.py", 3)?;
    if !related(&two).is_empty() || two.class == ExposureClass::Exposed {
        return Err(format!(
            "the package wins the import, got {:?}: {:?}",
            two.class,
            related(&two)
        ));
    }
    Ok(())
}

/// Hooks that only store values, a parent call, teardown, helpers and a
/// `unittest.main()` guard leave the inherited assertion in place.
#[test]
fn ordinary_consumer_members_keep_the_inherited_credit() -> Result<(), String> {
    let consumer = format!(
        "{}\n\nif __name__ == \"__main__\":\n    unittest.main()\n",
        SIZE_CONSUMER.replace(
            "    pass\n",
            "    kind = 3\n\n    def setUp(self):\n        super().setUp()\n        self.seen = dict()\n\n    def build(self):\n        return 1\n\n    def tearDown(self):\n        print(self.seen)\n",
        )
    );
    // A literal the consumer supplies is as fixed as one in the assertion.
    let literal = analyze_one_line(
        "mixin-literal-consumer-attribute",
        &[
            ("pkg/__init__.py", ""),
            ("pkg/sizes.py", SIZES_PY),
            (
                "tests/__init__.py",
                &SIZE_MIXIN.replace("\"1 Byte\"", "self.want"),
            ),
            (
                "tests/test_sizes.py",
                &SIZE_CONSUMER.replace("    pass\n", "    want = \"1 Byte\"\n"),
            ),
        ],
        "pkg/sizes.py",
        3,
    )?;
    if literal.class != ExposureClass::Exposed {
        return Err(format!(
            "a literal attribute pins the result, got {:?}: {:?}",
            literal.class, literal.evidence
        ));
    }
    let finding = analyze_size(
        "mixin-ordinary-consumer",
        &[("tests/test_sizes.py", &consumer)],
    )?;
    if finding.class != ExposureClass::Exposed {
        return Err(format!(
            "the inherited assertion runs, got {:?}: {:?}",
            finding.class, finding.evidence
        ));
    }
    Ok(())
}

/// cachetools writes `class CacheTest(unittest.TestCase, CacheTestMixin)` and
/// types the mixin's assertions with a `Protocol` parent. `TestCase` comes
/// first in the method resolution order, so the parent's `assertEqual` stub
/// and the mixin's own `setUp` never run and the credit stands.
#[test]
fn a_mixin_after_testcase_cannot_override_the_runner() -> Result<(), String> {
    let mixin = SIZE_MIXIN.replace(
        "class SizeMixin:\n",
        "class Asserts(Protocol):\n    def assertEqual(self, first, second): ...\n\n\nclass SizeMixin(Asserts):\n    def setUp(self):\n        self.skipTest(\"no\")\n\n",
    );
    let mixin = format!("from typing import Protocol\n\n{mixin}");
    let first = SIZE_CONSUMER.replace(
        "unittest.TestCase, SizeMixin",
        "SizeMixin, unittest.TestCase",
    );
    for (label, consumer, exposed) in [
        ("case first", SIZE_CONSUMER, true),
        ("mixin first", first.as_str(), false),
    ] {
        let finding = analyze_one_line(
            &format!("mixin-order-{}", label.replace(' ', "-")),
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sizes.py", SIZES_PY),
                ("tests/__init__.py", &mixin),
                ("tests/test_sizes.py", consumer),
            ],
            "pkg/sizes.py",
            3,
        )?;
        if (finding.class == ExposureClass::Exposed) != exposed {
            return Err(format!(
                "{label}: got {:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// A setup skip controls an inherited test where the runner collects it
/// (#17964): the consumer's module and conftest skip it, the module that
/// writes the body does not.
#[test]
fn a_setup_skip_controls_an_inherited_test_from_the_collecting_module() -> Result<(), String> {
    const SKIP: &str = "import pytest\n\n\n@pytest.fixture(autouse=True)\ndef gate():\n    pytest.skip(\"no\")\n\n\n";
    const SETUP: &str = "import pytest\n\n\ndef setup_module():\n    pytest.skip(\"no\")\n\n\n";
    let consumer = SIZE_CONSUMER.replace("from . import", "from .mixins import");
    for (label, mixin, collecting, conftest, runs) in [
        ("plain", "", "", None, true),
        ("fixture beside the body", SKIP, "", None, true),
        ("hook beside the body", SETUP, "", None, true),
        ("fixture in the consumer", "", SKIP, None, false),
        ("hook in the consumer", "", SETUP, None, false),
        ("conftest", "", "", Some("tests/conftest.py"), false),
    ] {
        let mixin = format!("{mixin}{SIZE_MIXIN}");
        let collecting = format!("{collecting}{consumer}");
        let mut files = vec![
            ("pkg/__init__.py", ""),
            ("pkg/sizes.py", SIZES_PY),
            ("tests/__init__.py", ""),
            ("tests/mixins.py", mixin.as_str()),
            ("tests/test_sizes.py", collecting.as_str()),
        ];
        files.extend(conftest.map(|path| (path, SKIP)));
        let finding = analyze_one_line(
            &format!("mixin-setup-skip-{}", label.replace(' ', "-")),
            &files,
            "pkg/sizes.py",
            3,
        )?;
        let want = if runs {
            ExposureClass::Exposed
        } else {
            ExposureClass::StaticUnknown
        };
        if finding.class != want {
            return Err(format!(
                "{label}: got {:?}, want {want:?}: {:?}",
                finding.class, finding.evidence
            ));
        }
    }
    Ok(())
}

/// The class that inherits the test may define `check` again, so the test
/// keeps that call; a function of the mixin's module is the one that runs, and
/// a subclass in the mixin's own file inherits the helper with the test
/// (#21506).
#[test]
fn an_inherited_test_keeps_the_helper_calls_its_consumer_may_replace() {
    let mixin = "import unittest\nfrom src.cache import f\n\n\ndef same(size, want):\n    assert f(size) == want\n\n\nclass Checks:\n    def check(self, size, want):\n        self.assertEqual(f(size), want)\n\n    def test_total(self):\n        self.check(0, 5)\n        same(1, 6)\n\n\nclass TestHere(Checks, unittest.TestCase):\n    pass\n";
    let facts = extract_source_facts(Path::new("tests/__init__.py"), mixin);
    let bodies = |tests: &[PythonTest]| -> Vec<(String, bool, bool)> {
        tests
            .iter()
            .map(|test| {
                let reads = |text: &str| test.body_text.contains(text);
                (
                    test.qualified_name.clone(),
                    reads("self.assertEqual(f(0), 5)"),
                    reads("assert f(1) == 6"),
                )
            })
            .collect()
    };
    assert_eq!(
        bodies(&facts.exported_mixin_tests),
        [("Checks.test_total".to_string(), false, true)]
    );
    assert_eq!(
        bodies(&facts.tests),
        [("TestHere.test_total".to_string(), true, true)]
    );
}

/// The inherited test keeps `self.check(...)` where its file, read for its own
/// tests, holds the helper's longer statements. The local below that call is
/// still found, so `f(5) == f(5)` earns nothing.
#[test]
fn a_local_below_a_kept_helper_call_is_read_for_the_inherited_test() -> Result<(), String> {
    let consumer = "import unittest\nfrom tests.base_test import Checks\n\n\nclass TestC(Checks, unittest.TestCase):\n    pass\n";
    for (want, exposed) in [("f(5)", false), ("7", true)] {
        let mixin = format!(
            "from pkg.core import f\n\n\nclass Checks:\n    def check(self, value, other):\n        self.assertIsInstance(value, int, \"a message that makes this statement long\")\n        self.assertIsInstance(other, int, \"a message that makes this statement long\")\n\n    def test_total(self):\n        self.check(1, 2)\n        want = {want}\n        self.assertEqual(f(5), want)\n"
        );
        let finding = analyze_one_line(
            "inherited-local-below-helper",
            &[
                ("pkg/__init__.py", ""),
                ("pkg/core.py", "def f(n):\n    return n + 2\n"),
                ("tests/__init__.py", ""),
                ("tests/base_test.py", &mixin),
                ("tests/test_c.py", consumer),
            ],
            "pkg/core.py",
            2,
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{want}: {:?}",
            finding.class
        );
    }
    Ok(())
}
