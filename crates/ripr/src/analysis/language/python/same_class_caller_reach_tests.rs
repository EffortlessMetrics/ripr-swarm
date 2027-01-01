//! A method reached only through `self.` calls from another method of its
//! class relates the tests that call that method (or construct the class, for
//! `__init__`) through the weak `helper_owner_call` relation (RIPR-SPEC-0201
//! slice 2, #18332). parse: `Parser.__init__` calls `self._generate_expression()`,
//! which calls `self._handle_field(field)`. The relation is reach only: it never
//! earns an oracle or `exposed`.

use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::apply_class_facts;
use super::*;
use std::path::Path;

const OWNER_PATH: &str = "src/pkg/parser.py";

const PARSER_PY: &str = "class Parser:
    def __init__(self, fmt):
        self.fmt = fmt
        self._compile()

    def _compile(self):
        self.width = len(self.fmt) + 1

    def parse(self, text):
        return self._split(text)

    def _split(self, text):
        return self._strip(text.split(','))

    def _strip(self, parts):
        return [part.strip() for part in parts]
";

fn finding_at(source: &str, tests_source: &str, needle: &str) -> Result<Finding, String> {
    finding_at_in("tests/test_parser.py", source, tests_source, needle)
}

/// [`finding_at`] with the test module at `tests_path`, so a neutral name
/// (`tests/test_behavior.py`) keeps the same-stem relation out of the reading.
fn finding_at_in(
    tests_path: &str,
    source: &str,
    tests_source: &str,
    needle: &str,
) -> Result<Finding, String> {
    let owner_path = Path::new(OWNER_PATH);
    let mut owners = extract_owners(owner_path, source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new(tests_path), tests_source);
    // A fixture that collects no test would read as an honest unknown.
    assert_eq!(tests.len(), 1, "fixture must collect exactly one test");
    let matches: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim() == needle)
        .collect();
    assert_eq!(matches.len(), 1, "fixture must contain `{needle}` once");
    let (index, line) = matches[0];
    classify_change(owner_path, index + 1, line, &owners, &tests)
        .ok_or_else(|| format!("expected a finding for `{needle}`"))
}

fn assert_related_through(finding: &Finding, caller: &str) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    assert!(
        finding
            .related_tests
            .iter()
            // #18699: a helper-only row may show the caller-side assertion,
            // but it is never graded against the changed helper.
            .all(|row| row.oracle_strength == OracleStrength::Unknown
                && (row.oracle.is_none()
                    || row.miss == Some(crate::domain::RelatedTestMiss::ObservationUnconfirmed))),
        "same-class reach must not carry a graded oracle: {:?}",
        finding.related_tests
    );
    let prefix = format!("helper_owner_call: {caller} calls");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with(&prefix)),
        "expected `{prefix}`: {:?}",
        finding.evidence
    );
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved),
        "{finding:?}"
    );
}

fn assert_unrelated(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
}

/// `from unittest import mock` cannot replace a method unless the body spells
/// `mock.patch`, so naming another caller beside it keeps the reach. A `patch`
/// helper under another name still withholds it (#21329).
#[test]
fn given_a_plain_mock_import_when_the_body_names_another_caller_then_the_reach_stays()
-> Result<(), String> {
    let body = "from src.pkg.parser import Parser\n\n\ndef test_parse():\n    parser = Parser('a')\n    parser._split('x')\n    assert parser.parse('x, y') == ['x', 'y']\n";
    let needle = "return [part.strip() for part in parts]";
    for import in [
        "from unittest import mock\n",
        "import unittest.mock\n",
        "from unittest.mock import MagicMock, patch\n",
    ] {
        let finding = finding_at(PARSER_PY, &format!("{import}{body}"), needle)?;
        assert_eq!(finding.related_tests.len(), 1, "{import}{finding:?}");
    }
    let renamed = format!("from unittest.mock import patch as swap\n{body}");
    assert_unrelated(&finding_at_in(
        "tests/test_behavior.py",
        PARSER_PY,
        &renamed,
        needle,
    )?);
    Ok(())
}

/// A linear `run` -> `_a` -> ... chain with `hops` `self.` steps from `run`
/// to the innermost method, which returns `42`.
fn self_hop_chain_source(hops: usize) -> String {
    let mut source = String::from(
        "class Chain:\n    def run(self):\n        return self._a()\n\n    def _a(self):\n",
    );
    const NAMES: [&str; 8] = ["_b", "_c", "_d", "_e", "_f", "_g", "_h", "_i"];
    for index in 0..hops.saturating_sub(1) {
        let Some(next) = NAMES.get(index) else {
            break;
        };
        source.push_str(&format!(
            "        return self.{next}()\n\n    def {next}(self):\n"
        ));
    }
    source.push_str("        return 42\n");
    source
}

const CHAIN_TESTS: &str =
    "from pkg.parser import Chain\n\n\ndef test_run():\n    assert Chain().run() == 42\n";

const CALLS_PARSE: &str = "from pkg.parser import Parser\n\n\ndef test_parse():\n    parser = Parser('a')\n    assert parser.parse('x, y') == ['x', 'y']\n";

#[test]
fn given_test_calls_public_method_when_private_callee_changes_then_reached_without_a_gap_without_oracle()
-> Result<(), String> {
    let finding = finding_at(
        PARSER_PY,
        CALLS_PARSE,
        "return self._strip(text.split(','))",
    )?;

    assert_related_through(&finding, "Parser.parse");
    Ok(())
}

#[test]
fn given_two_self_hops_when_innermost_method_changes_then_related_through_the_entry()
-> Result<(), String> {
    let finding = finding_at(
        PARSER_PY,
        CALLS_PARSE,
        "return [part.strip() for part in parts]",
    )?;

    // `parse` -> `_split` -> `_strip`; the test calls `parse`, so the nearest
    // caller the test relates to names the path.
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call: Parser.parse calls")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_test_constructs_class_when_helper_called_from_init_changes_then_reached_without_a_gap()
-> Result<(), String> {
    let tests = "from pkg.parser import Parser\n\n\ndef test_width():\n    parser = Parser('ab')\n    assert parser.width == 3\n";

    let finding = finding_at(PARSER_PY, tests, "self.width = len(self.fmt) + 1")?;

    assert_related_through(&finding, "Parser.__init__");
    Ok(())
}

#[test]
fn given_same_named_class_from_another_module_when_helper_changes_then_unrelated()
-> Result<(), String> {
    let tests = "from other.parser import Parser\n\n\ndef test_parse():\n    parser = Parser('a')\n    assert parser.parse('x, y') == ['x', 'y']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_test_only_imports_class_when_helper_changes_then_unrelated() -> Result<(), String> {
    let tests = "from pkg.parser import Parser\n\n\ndef test_name():\n    assert Parser.__name__ == 'Parser'\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_subclass_in_file_overrides_helper_when_base_helper_changes_then_unrelated()
-> Result<(), String> {
    // A `CsvParser` receiver runs `CsvParser._split`, so a call of `parse`
    // is not shown to reach `Parser._split`.
    let source = format!(
        "{PARSER_PY}\n\nclass CsvParser(Parser):\n    def _split(self, text):\n        return text.split(';')\n"
    );

    let finding = finding_at(&source, CALLS_PARSE, "return self._strip(text.split(','))")?;

    assert_unrelated(&finding);
    Ok(())
}

const STRIP: &str = "return [part.strip() for part in parts]";

/// `PARSER_PY` below `header`, and a class `AsyncParser` with a `_strip` of its
/// own.
fn with_twin(header: &str, twin_bases: &str) -> String {
    format!(
        "{header}\n{PARSER_PY}\nclass AsyncParser{twin_bases}:\n    def _strip(self, parts):\n        return parts\n"
    )
}

#[test]
fn given_an_unrelated_class_with_the_same_method_when_the_helper_changes_then_reached_without_a_gap()
-> Result<(), String> {
    for (header, bases) in [
        ("", ""),
        ("import abc", "(abc.ABC)"),
        (
            "from pkg.base import Base\nfrom typing import Generic, TypeVar\nT = TypeVar('T')",
            "(Base, Generic[T])",
        ),
        ("class Shared:\n    pass\n", "(Shared)"),
    ] {
        let finding = finding_at(&with_twin(header, bases), CALLS_PARSE, STRIP)?;
        assert_related_through(&finding, "Parser.parse");
    }
    Ok(())
}

#[test]
fn given_a_class_that_may_descend_from_the_owners_when_the_helper_changes_then_unrelated()
-> Result<(), String> {
    for (bases, footer) in [
        ("(Parser)", ""),
        ("(Middle)", "class Middle(Parser):\n    pass\n"),
        ("(Alias)", "Alias = Parser\n"),
        ("(choose())", ""),
        ("(*BASES)", ""),
    ] {
        let source = with_twin("", bases) + footer;
        let finding = finding_at(&source, CALLS_PARSE, STRIP)?;
        assert!(finding.related_tests.is_empty(), "{bases}: {finding:?}");
    }
    Ok(())
}

const PARAMETER_PY: &str = "class Parameter:
    def __init__(self, decls):
        self.name = self._parse(decls)

    def _parse(self, decls):
        raise NotImplementedError

    def label(self):
        return self._hint()


class Option(Parameter):
    def __init__(self, decls, prompt=None):
        super().__init__(decls)
        self.prompt = prompt

    def _parse(self, decls):
        return decls[0].lstrip('-')

    def _hint(self):
        return 'option ' + self.name
";

#[test]
fn given_a_base_class_calls_the_method_when_it_changes_then_the_subclass_test_relates()
-> Result<(), String> {
    let builds = "from pkg.parser import Option\n\n\ndef test_name():\n    assert Option(['--shout']).name == 'shout'\n";
    let finding = finding_at(PARAMETER_PY, builds, "return decls[0].lstrip('-')")?;
    assert_related_through(&finding, "Option.__init__");

    let calls = "from pkg.parser import Option\n\n\ndef test_label():\n    option = Option(['--shout'])\n    assert option.label() == 'option shout'\n";
    let finding = finding_at(PARAMETER_PY, calls, "return 'option ' + self.name")?;
    assert_related_through(&finding, "Option.label");
    Ok(())
}

#[test]
fn given_the_subclass_does_not_run_the_base_method_when_its_method_changes_then_unrelated()
-> Result<(), String> {
    let calls = "from pkg.parser import Option\n\n\ndef test_label():\n    option = Option(['--shout'])\n    assert option.label() == 'shout'\n";
    let hint = "return 'option ' + self.name";
    for (label, source) in [
        (
            "overridden without super",
            format!("{PARAMETER_PY}\n    def label(self):\n        return self.name\n"),
        ),
        (
            "two bases define the caller",
            PARAMETER_PY.replace(
                "class Option(Parameter):",
                "class Labelled:\n    def label(self):\n        return 'x'\n\n\nclass Option(Labelled, Parameter):",
            ),
        ),
        (
            "a base that cannot be read",
            PARAMETER_PY.replace("class Option(Parameter):", "class Option(Parameter, mixin()):"),
        ),
        (
            "a subclass may override the method",
            format!(
                "{PARAMETER_PY}\n\nclass Flag(Option):\n    def _hint(self):\n        return 'flag'\n"
            ),
        ),
    ] {
        let finding = finding_at(&source, calls, hint)?;
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    let other = "from pkg.parser import Parameter\n\n\ndef test_label():\n    assert Parameter(['--shout']).label() == 'shout'\n";
    let finding = finding_at(PARAMETER_PY, other, hint)?;
    assert!(finding.related_tests.is_empty(), "base only: {finding:?}");
    Ok(())
}

const FIELD_PY: &str = "class Field:
    def __init__(self, validate=None):
        self.validators = self._normalize(validate)

    def _normalize(self, processors):
        return [processors] if processors else []

    def describe(self):
        return self._hint()

    def _hint(self):
        return 'field ' + str(len(self.validators))


class String(Field):
    pass


class Text(String):
    kind = 'text'
";

/// marshmallow's tests build `fields.String(validate=...)`; `Field.__init__`
/// calls the changed method and no test names `Field` (#22647).
#[test]
fn given_a_test_builds_an_inheriting_class_when_the_base_method_changes_then_it_relates()
-> Result<(), String> {
    for class in ["String", "Text"] {
        let builds = format!(
            "from pkg.parser import {class}\n\n\ndef test_validators():\n    assert {class}(len).validators == [len]\n"
        );
        let finding = finding_at(
            FIELD_PY,
            &builds,
            "return [processors] if processors else []",
        )?;
        assert_related_through(&finding, &format!("{class}.__init__"));
        let calls = format!(
            "from pkg import parser\n\n\ndef test_describe():\n    field = parser.{class}()\n    assert field.describe() == 'field 0'\n"
        );
        let finding = finding_at(
            FIELD_PY,
            &calls,
            "return 'field ' + str(len(self.validators))",
        )?;
        assert_related_through(&finding, &format!("{class}.describe"));
    }
    Ok(())
}

#[test]
fn given_the_inheriting_class_does_not_run_the_base_method_then_unrelated() -> Result<(), String> {
    let calls = "from pkg.parser import String\n\n\ndef test_describe():\n    field = String()\n    assert field.describe() == 'field 0'\n";
    let hint = "return 'field ' + str(len(self.validators))";
    let with = |old: &str, new: &str| {
        assert_eq!(FIELD_PY.matches(old).count(), 1, "{old}");
        FIELD_PY.replace(old, new)
    };
    for (label, source, tests) in [
        (
            "the class defines the method itself",
            with(
                "class String(Field):\n    pass",
                "class String(Field):\n    def _hint(self):\n        return 'field 0'",
            ),
            calls.to_string(),
        ),
        (
            "the class defines the caller itself",
            with(
                "class String(Field):\n    pass",
                "class String(Field):\n    def describe(self):\n        return 'field 0'",
            ),
            calls.to_string(),
        ),
        (
            "its bases cannot be read",
            with("class String(Field):", "class String(Field, mixin()):"),
            calls.to_string(),
        ),
        (
            "it is no subclass",
            with("class String(Field):", "class String(Other):"),
            calls.to_string(),
        ),
        (
            "the test calls nothing that leads there",
            FIELD_PY.to_string(),
            calls.replace("field.describe()", "field.name()"),
        ),
        (
            "the test replaces the method",
            FIELD_PY.to_string(),
            calls.replace(
                "    assert",
                "    field._hint = lambda: 'field 0'\n    assert",
            ),
        ),
        (
            "the class is another module's",
            FIELD_PY.to_string(),
            calls.replace("from pkg.parser import", "from other.fields import"),
        ),
    ] {
        let finding = finding_at(&source, &tests, hint)?;
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    Ok(())
}

const CACHE_PY: &str = "class Wrapper:
    def __init__(self, func, size):
        self.func = func
        self.size = size

    def cache_info(self):
        return (self.size, self._state())

    def _state(self):
        return 0


class Decorator:
    def __init__(self, size):
        self.size = size

    def __call__(self, func):
        return Wrapper(func, self.size)


def cached(func=None, size=8):
    if func is None:
        return Decorator(size)
    return Decorator(size)(func)


def unrelated():
    return 1
";

/// anyio's `@lru_cache` hands the test an object whose class it never names
/// (#22647).
#[test]
fn given_the_module_builds_the_object_when_its_helper_changes_then_the_test_relates()
-> Result<(), String> {
    for used in [
        "    @cached\n    def double(x):\n        return x * 2\n",
        "    @cached(size=8)\n    def double(x):\n        return x * 2\n",
        "    double = cached(len)\n",
    ] {
        let tests = format!(
            "from pkg.parser import cached\n\n\ndef test_info():\n{used}    assert double.cache_info() == (8, 0)\n"
        );
        let finding = finding_at(CACHE_PY, &tests, "return 0")?;
        assert_related_through(&finding, "Wrapper.cache_info");
    }
    Ok(())
}

#[test]
fn given_nothing_shows_that_the_test_holds_the_object_then_unrelated() -> Result<(), String> {
    let tests = "from pkg.parser import cached, unrelated\n\n\ndef test_info():\n    double = cached(len)\n    assert double.cache_info() == (8, 0)\n";
    for (label, source, tests) in [
        (
            "the function it uses builds nothing",
            CACHE_PY.to_string(),
            tests.replace("double = cached(len)", "double = unrelated()"),
        ),
        (
            "no method that leads there is called",
            CACHE_PY.to_string(),
            tests.replace("double.cache_info() == (8, 0)", "double.size == 8"),
        ),
        (
            "nothing is checked",
            CACHE_PY.to_string(),
            tests.replace(
                "    assert double.cache_info() == (8, 0)",
                "    double.cache_info()",
            ),
        ),
        (
            "the test replaces the helper",
            CACHE_PY.to_string(),
            tests.replace("    assert", "    double._state = lambda: 0\n    assert"),
        ),
        (
            "the function is another module's",
            CACHE_PY.to_string(),
            tests.replace("from pkg.parser", "from other.cache"),
        ),
        (
            "the module never builds the class",
            CACHE_PY.replace("return Wrapper(func, self.size)", "return func"),
            tests.to_string(),
        ),
    ] {
        let finding = finding_at(&source, &tests, "return 0")?;
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    Ok(())
}

#[test]
fn given_prefixed_getattr_dispatch_when_dispatched_helper_changes_then_related()
-> Result<(), String> {
    let source = "class Parser:
    def parse(self, kind):
        return getattr(self, '_parse_' + kind)()

    def _parse_csv(self):
        return 1
";
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser().parse('csv') == 1\n";

    let finding = finding_at(source, tests, "return 1")?;

    assert_related_through(&finding, "Parser.parse");
    Ok(())
}

#[test]
fn given_call_only_inside_nested_function_when_helper_changes_then_unrelated() -> Result<(), String>
{
    let source = "class Parser:
    def parse(self, text):
        def later():
            return self._split(text)
        return later

    def _split(self, text):
        return text.split(',')
";
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser().parse('x') is not None\n";

    let finding = finding_at(source, tests, "return text.split(',')")?;

    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_nine_self_hops_when_innermost_method_changes_then_unrelated() -> Result<(), String> {
    let source = self_hop_chain_source(9);
    let deepest = finding_at(&source, CHAIN_TESTS, "return 42")?;
    assert_unrelated(&deepest);
    // Eight hops (`run` -> `_a` ... -> `_h`) still relate through the entry.
    let at_eight = finding_at(&source, CHAIN_TESTS, "return self._i()")?;
    assert_related_through(&at_eight, "Chain.run");
    Ok(())
}

#[test]
fn given_six_seven_and_eight_self_hops_when_owner_changes_then_reached_without_a_gap()
-> Result<(), String> {
    for hops in [6usize, 7, 8] {
        let source = self_hop_chain_source(hops);
        let finding = finding_at(&source, CHAIN_TESTS, "return 42")?;
        assert_related_through(&finding, "Chain.run");
    }
    Ok(())
}

#[test]
fn given_mutual_same_class_calls_when_leaf_changes_then_reached_without_a_gap() -> Result<(), String>
{
    let source = "class Loop:
    def run(self):
        return self.a()

    def a(self):
        return self.b()

    def b(self):
        return self.a() if False else self.leaf()

    def leaf(self):
        return 1
";
    let tests = "from pkg.parser import Loop\n\n\ndef test_run():\n    assert Loop().run() == 1\n";
    let finding = finding_at(source, tests, "return 1")?;
    assert_related_through(&finding, "Loop.run");
    Ok(())
}

#[test]
fn given_test_calls_the_helper_itself_when_it_changes_then_direct_relation_kept()
-> Result<(), String> {
    let tests = "from pkg.parser import Parser\n\n\ndef test_split():\n    parser = Parser('a')\n    assert parser._split('x, y') == ['x', 'y']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "a direct call keeps its own relation: {:?}",
        finding.evidence
    );
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    Ok(())
}

fn finding_with_extra_module(
    extra_path: &str,
    extra_source: &str,
    tests_source: &str,
    needle: &str,
) -> Result<Finding, String> {
    let owner_path = Path::new(OWNER_PATH);
    let mut owners = extract_owners(owner_path, PARSER_PY);
    owners.extend(extract_owners(Path::new(extra_path), extra_source));
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_parser.py"), tests_source);
    assert_eq!(tests.len(), 1, "fixture must collect exactly one test");
    let index = PARSER_PY
        .lines()
        .position(|line| line.trim() == needle)
        .ok_or_else(|| format!("fixture must contain `{needle}`"))?;
    classify_change(owner_path, index + 1, needle, &owners, &tests)
        .ok_or_else(|| format!("expected a finding for `{needle}`"))
}

#[test]
fn given_test_uses_subclass_from_another_file_that_overrides_helper_then_unrelated()
-> Result<(), String> {
    // #18332 review: `CsvParser().parse` runs `CsvParser._split`, not
    // `Parser._split`, so the subclass the test names withholds the reach.
    let tests = "from pkg.parser import Parser\nfrom pkg.csv import CsvParser\n\n\ndef test_parse():\n    assert CsvParser('a').parse('x;y') == ['x', 'y']\n    assert Parser is not None\n";

    let finding = finding_with_extra_module(
        "src/pkg/csv.py",
        "from pkg.parser import Parser\n\n\nclass CsvParser(Parser):\n    def _split(self, text):\n        return text.split(';')\n",
        tests,
        "return self._strip(text.split(','))",
    )?;

    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_test_patches_the_helper_when_it_changes_then_unrelated() -> Result<(), String> {
    let tests = "from unittest import mock\nfrom pkg.parser import Parser\n\n\ndef test_parse():\n    with mock.patch.object(Parser, '_split', return_value=['x']):\n        assert Parser('a').parse('x') == ['x']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_namesake_caller_on_another_class_when_helper_changes_then_unrelated() -> Result<(), String>
{
    // #18332 review: `Other().parse` shares the caller's name only.
    let tests =
        "from pkg.other import Other\n\n\ndef test_parse():\n    assert Other().parse('x') == 5\n";

    let finding = finding_with_extra_module(
        "src/pkg/other.py",
        "class Other:\n    def parse(self, text):\n        return 5\n",
        tests,
        "return self._strip(text.split(','))",
    )?;

    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_test_assigns_over_the_helper_when_it_changes_then_unrelated() -> Result<(), String> {
    // #18332 review: `Parser._split = ...` replaces the method the call runs.
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    Parser._split = lambda self, text: ['x']\n    assert Parser('a').parse('x') == ['x']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    // A direct same-stem heuristic may still name the test; the same-class
    // caller route must not.
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_subclass_defined_in_the_test_overrides_helper_then_unrelated() -> Result<(), String> {
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    class Sub(Parser):\n        def _split(self, text):\n            return ['x']\n\n    assert Sub('a').parse('x') == ['x']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_test_decorator_patches_the_helper_when_it_changes_then_no_same_class_reach()
-> Result<(), String> {
    let tests = "from unittest import mock\nfrom pkg.parser import Parser\n\n\n@mock.patch.object(Parser, '_strip', return_value=['x'])\ndef test_parse(strip):\n    assert Parser('a').parse('x') == ['x']\n";

    let finding = finding_at(PARSER_PY, tests, "return [part.strip() for part in parts]")?;

    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn given_test_names_an_overriding_subclass_beside_the_owner_class_then_no_same_class_reach()
-> Result<(), String> {
    // The call is on a `Parser` receiver, so only the namesake guard withholds
    // the reach: the test also runs `CsvParser`, whose `_split` overrides it.
    let tests = "from pkg.parser import Parser\nfrom pkg.csv import CsvParser\n\n\ndef test_parse():\n    assert Parser('a').parse('x, y') == ['x', 'y']\n    assert CsvParser('a') is not None\n";

    let finding = finding_with_extra_module(
        "src/pkg/csv.py",
        "from pkg.parser import Parser\n\n\nclass CsvParser(Parser):\n    def _split(self, text):\n        return text.split(';')\n",
        tests,
        "return self._strip(text.split(','))",
    )?;

    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

fn has_helper_row(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line.starts_with("helper_owner_call:"))
}

const DUPLICATE_MIDDLE_PY: &str = "class Parser:
    def parse(self, text):
        return self._middle(text)

    def _middle(self, text):
        return self._split(text)

    def _middle(self, text):
        return 0

    def _split(self, text):
        return text.split(',')
";

#[test]
fn given_intermediate_method_defined_twice_when_helper_changes_then_no_same_class_reach()
-> Result<(), String> {
    // #18375 review: the later `_middle` binds the name and never calls
    // `_split`, so the earlier definition's edge is no path from `parse`.
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser().parse('x') == 0\n";

    let duplicate = finding_at(DUPLICATE_MIDDLE_PY, tests, "return text.split(',')")?;
    assert!(!has_helper_row(&duplicate), "{:?}", duplicate.evidence);

    // Control: with `_middle` defined once, the same test relates through `parse`.
    let unique =
        DUPLICATE_MIDDLE_PY.replace("    def _middle(self, text):\n        return 0\n\n", "");
    assert_ne!(
        unique, DUPLICATE_MIDDLE_PY,
        "control must drop the second `_middle`"
    );
    let finding = finding_at(&unique, tests, "return text.split(',')")?;
    assert_related_through(&finding, "Parser.parse");
    Ok(())
}

#[test]
fn given_caller_called_on_another_class_beside_owner_class_reference_then_no_same_class_reach()
-> Result<(), String> {
    // #18375 review (RIPR-SPEC-0201 item 3): `Other().parse` is a namesake
    // call; the separate `Parser` reference binds no receiver of the call.
    let other = "class Other:\n    def parse(self, text):\n        return 5\n";
    let foreign = "from pkg.parser import Parser\nfrom pkg.other import Other\n\n\ndef test_parse():\n    assert Other().parse('x') == 5\n    assert Parser is not None\n";
    let finding = finding_with_extra_module(
        "src/pkg/other.py",
        other,
        foreign,
        "return self._strip(text.split(','))",
    )?;
    assert!(!has_helper_row(&finding), "{:?}", finding.evidence);

    // A local bound to `Other` is no receiver of the class either, even when
    // the test also builds a `Parser`.
    let foreign_local = "from pkg.parser import Parser\nfrom pkg.other import Other\n\n\ndef test_parse():\n    parser = Parser('a')\n    other = Other()\n    assert other.parse('x') == 5\n    assert parser is not None\n";
    let finding = finding_with_extra_module(
        "src/pkg/other.py",
        other,
        foreign_local,
        "return self._strip(text.split(','))",
    )?;
    assert!(!has_helper_row(&finding), "{:?}", finding.evidence);

    // Controls: an inline instance and a bound local of `Parser` relate.
    let inline = "from pkg.parser import Parser\nfrom pkg.other import Other\n\n\ndef test_parse():\n    assert Parser('a').parse('x, y') == ['x', 'y']\n    assert Other is not None\n";
    let finding = finding_with_extra_module(
        "src/pkg/other.py",
        other,
        inline,
        "return self._strip(text.split(','))",
    )?;
    assert_related_through(&finding, "Parser.parse");
    let bound = finding_at(
        PARSER_PY,
        CALLS_PARSE,
        "return self._strip(text.split(','))",
    )?;
    assert_related_through(&bound, "Parser.parse");
    Ok(())
}

#[test]
fn given_test_replaces_helper_through_annotated_or_tuple_target_then_no_same_class_reach()
-> Result<(), String> {
    // #18375 review: every assignment-target form replaces the method. The
    // neutral module and test names keep a same-stem relation, which would
    // hide the helper rows, out of the reading.
    for replacement in [
        "    parser._strip = lambda parts: ['x']\n",
        "    parser._strip: object = lambda parts: ['x']\n",
        "    parser._strip, unused = (lambda parts: ['x']), 1\n",
    ] {
        let tests = format!(
            "from pkg.parser import Parser\n\n\ndef test_run():\n    parser = Parser('a')\n{replacement}    assert parser.parse('x') == ['x']\n"
        );
        let finding = finding_at_in(
            "tests/test_behavior.py",
            PARSER_PY,
            &tests,
            "return [part.strip() for part in parts]",
        )?;
        assert!(
            !has_helper_row(&finding),
            "{replacement}: {:?}",
            finding.evidence
        );
    }
    // Control: a test that only names the method in a comment keeps the reach.
    let tests = "from pkg.parser import Parser\n\n\ndef test_run():\n    parser = Parser('a')\n    # parse runs _strip\n    assert parser.parse('x') == ['x']\n";
    let finding = finding_at_in(
        "tests/test_behavior.py",
        PARSER_PY,
        tests,
        "return [part.strip() for part in parts]",
    )?;
    assert_related_through(&finding, "Parser.parse");
    Ok(())
}

const GAUGE_PY: &str = "class Gauge:
    def __init__(self, limit):
        self.limit = limit
        self.output = 0

    def _clamp(self, value):
        if value > self.limit:
            return self.limit
        return value

    def _store(self, value):
        self.output = self.limit

    def _reset(self, value):
        self.output = value

    def show(self, value):
        self._store(value)
        self._reset(value)
        return str(self._clamp(value))
";

/// The related test names, in row order, for a change to the `needle` line of
/// [`GAUGE_PY`].
fn gauge_row_names(tests_source: &str, needle: &str) -> Result<Vec<String>, String> {
    let owner_path = Path::new("src/pkg/gauge.py");
    let mut owners = extract_owners(owner_path, GAUGE_PY);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_gauge.py"), tests_source);
    assert_eq!(tests.len(), 2, "fixture must collect exactly two tests");
    let index = GAUGE_PY
        .lines()
        .position(|line| line.trim() == needle)
        .ok_or_else(|| format!("fixture must contain `{needle}`"))?;
    let line = GAUGE_PY.lines().nth(index).unwrap_or_default();
    let finding = classify_change(owner_path, index + 1, line, &owners, &tests)
        .ok_or_else(|| format!("expected a finding for `{needle}`"))?;
    assert!(has_helper_row(&finding), "{:?}", finding.evidence);
    Ok(finding
        .related_tests
        .iter()
        .map(|row| row.name.clone())
        .collect())
}

#[test]
fn given_keyword_call_before_attribute_setter_when_helper_changes_then_setter_row_first()
-> Result<(), String> {
    // #18375 review: `show(value=2)` passes the changed parameter by keyword
    // to the caller, which the #15292 keyword preference ranks ahead of a
    // positional call. The helper rows keep the attribute preference first.
    let tests = "from pkg.gauge import Gauge\n\n\ndef test_show_small():\n    gauge = Gauge(10)\n    assert gauge.show(value=2) == '2'\n\n\ndef test_show_with_limit():\n    gauge = Gauge(3)\n    gauge.limit = 4\n    assert gauge.show(9) == '4'\n";
    assert_eq!(
        gauge_row_names(tests, "if value > self.limit:")?,
        vec!["test_show_with_limit", "test_show_small"]
    );
    // Control: when neither test names `limit`, the keyword test leads.
    let tests = "from pkg.gauge import Gauge\n\n\ndef test_show_plain():\n    gauge = Gauge(3)\n    assert gauge.show(9) == '3'\n\n\ndef test_show_small():\n    gauge = Gauge(10)\n    assert gauge.show(value=2) == '2'\n";
    assert_eq!(
        gauge_row_names(tests, "if value > self.limit:")?,
        vec!["test_show_small", "test_show_plain"]
    );
    Ok(())
}

#[test]
fn given_changed_line_stores_one_attribute_and_reads_another_then_reader_row_first()
-> Result<(), String> {
    // #18375 review: `self.output = self.limit` reads `limit` only, so the
    // test naming `output` (the store target) does not lead.
    let tests = "from pkg.gauge import Gauge\n\n\ndef test_show_output():\n    gauge = Gauge(10)\n    assert gauge.show(2) == '2'\n    assert gauge.output == 10\n\n\ndef test_show_with_limit():\n    gauge = Gauge(3)\n    gauge.limit = 4\n    assert gauge.show(9) == '4'\n";
    assert_eq!(
        gauge_row_names(tests, "self.output = self.limit")?,
        vec!["test_show_with_limit", "test_show_output"]
    );
    // A line that only stores gives no preference: the caller scan's order
    // (by name) stays, so the test naming the stored `output` does not move
    // ahead of `test_a_limit`.
    let tests = "from pkg.gauge import Gauge\n\n\ndef test_a_limit():\n    gauge = Gauge(3)\n    gauge.limit = 4\n    assert gauge.show(9) == '4'\n\n\ndef test_show_output():\n    gauge = Gauge(10)\n    assert gauge.show(2) == '2'\n    assert gauge.output == 2\n";
    assert_eq!(
        gauge_row_names(tests, "self.output = value")?,
        vec!["test_a_limit", "test_show_output"]
    );
    Ok(())
}

/// Runs `body` as a test that imports `Parser`, against a change to the
/// `_split` helper that only `Parser.parse` calls.
fn finding_for_receiver_body(parameters: &str, body: &str) -> Result<Finding, String> {
    let tests = format!("from pkg.parser import Parser\n\n\ndef test_parse({parameters}):\n{body}");
    finding_at(PARSER_PY, &tests, "return self._strip(text.split(','))")
}

#[test]
fn given_receiver_also_bound_to_something_else_then_no_same_class_reach() -> Result<(), String> {
    // #18340 review: `parser` may hold another object when `parse` runs, so the
    // construction beside it names no receiver of the call.
    for (parameters, body) in [
        (
            "other",
            "    parser = Parser('a')\n    parser = other\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    if (parser := other):\n        assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    assert [parser.parse('x') for parser in other]\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    run = lambda parser: parser.parse('x')\n    assert run(other) == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    for parser in other:\n        assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    parser, _ = other\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    with other() as parser:\n        assert parser.parse('x') == ['x']\n",
        ),
        // `Parser.__enter__` may return another object.
        (
            "",
            "    with Parser('a') as parser:\n        assert parser.parse('x') == ['x']\n",
        ),
        (
            "go",
            "    parser = Parser('a')\n    try:\n        go()\n    except Exception as parser:\n        assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    match other:\n        case [parser]:\n            assert parser.parse('x') == ['x']\n",
        ),
        (
            "",
            "    parser = Parser('a')\n    from other import parser\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "",
            "    parser = Parser('a')\n    class parser:\n        parse = staticmethod(lambda text: [text])\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    def run(parser):\n        return parser.parse('x')\n    assert run(other) == ['x']\n",
        ),
        (
            "parser",
            "    if not parser:\n        parser = Parser('a')\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "other",
            "    Parser = other\n    assert Parser('a').parse('x') == ['x']\n",
        ),
        ("Parser", "    assert Parser('a').parse('x') == ['x']\n"),
        (
            "make",
            "    assert make().Parser('a').parse('x') == ['x']\n",
        ),
        (
            "make",
            "    parser = Parser('a')\n    assert make().parser.parse('x') == ['x']\n",
        ),
    ] {
        let finding = finding_for_receiver_body(parameters, body)?;
        assert!(
            !has_helper_row(&finding),
            "({parameters})\n{body}{:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn given_receiver_only_ever_built_from_the_class_then_same_class_reach() -> Result<(), String> {
    for (parameters, body) in [
        (
            "",
            "    result = (\n        Parser('a')\n        .parse('x')\n    )\n    assert result == ['x']\n",
        ),
        (
            "",
            "    parser = Parser('a')\n    result = (\n        parser\n        .parse('x')\n    )\n    assert result == ['x']\n",
        ),
        (
            "",
            "    parser: Parser = Parser('a')\n    assert parser.parse('x') == ['x']\n",
        ),
        (
            "",
            "    parser = Parser('a')\n    assert parser.parse('x') == ['x']\n    parser = Parser('b')\n    assert parser.parse('y') == ['y']\n",
        ),
        (
            "",
            "    if (parser := Parser('a')):\n        assert parser.parse('x') == ['x']\n",
        ),
        (
            "texts",
            "    parser = Parser('a')\n    assert [parser.parse(text) for text in texts]\n",
        ),
        (
            "other",
            "    parser = Parser('a')\n    text, _ = other, parser\n    assert parser.parse(text) == ['x']\n",
        ),
    ] {
        let finding = finding_for_receiver_body(parameters, body)?;
        assert_related_through(&finding, "Parser.parse");
    }
    Ok(())
}

// Name dispatch (#18358): jmespath's Pratt parser reaches every
// `_token_led_*` / `_token_nud_*` method only through `getattr(self, ..)`.

/// A parser whose `parse` runs `body` and whose `_led_dot` is the change.
fn dispatch_source(body: &str) -> String {
    format!(
        "class Parser:
    def parse(self, text):
{body}
    def _led_dot(self, value):
        return value + 'l'
"
    )
}

/// The finding for `_led_dot` when `parse` runs `body`.
fn dispatched_finding(source: &str) -> Result<Finding, String> {
    finding_at(source, CALLS_PARSE, "return value + 'l'")
}

#[test]
fn given_called_name_dispatch_in_each_spelling_when_the_method_changes_then_related()
-> Result<(), String> {
    for body in [
        "        return getattr(self, '_led_%s' % text)(text)\n",
        "        return getattr(self, '_led_%s' % (text,))(text)\n",
        "        return getattr(self, '_led_' + text)(text)\n",
        "        return getattr(self, f'_led_{text}')(text)\n",
        "        return getattr(self, '_led_{}'.format(text))(text)\n",
        "        return getattr(self, '_%s_dot' % text)(text)\n",
        "        led = getattr(self, '_led_%s' % text, None)\n        if led is None:\n            return None\n        else:\n            return led(text)\n",
        "        led: object = getattr(self, '_led_%s' % text)\n        return led(text)\n",
        "        cls = type(self)\n        return getattr(cls, '_led_%s' % text)(self, text)\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_related_through(&finding, "Parser.parse");
    }
    Ok(())
}

#[test]
fn given_getattr_that_does_not_name_a_called_prefixed_method_then_unrelated() -> Result<(), String>
{
    for body in [
        // Another object, or no literal name part.
        "        return getattr(text, '_led_%s' % text)(text)\n",
        "        return getattr(self.other, '_led_%s' % text)(text)\n",
        "        return getattr(self, text)(text)\n",
        "        return getattr(self, '%s' % text)(text)\n",
        "        return getattr(self, '%s_dot' % text)(text)\n",
        "        return getattr(self, '_' + text)(text)\n",
        "        return getattr(self, '_l%s' % text)(text)\n",
        "        return getattr(self, text + '_dot')(text)\n",
        "        return getattr(self, '_led_' + 'dot_x')(text)\n",
        "        return getattr(self, self.prefix + text)(text)\n",
        // More than one slot, or a slot whose text ripr cannot keep.
        "        return getattr(self, '_led_%s%s' % (text, text))(text)\n",
        "        return getattr(self, '_led_%s' % (text, text))(text)\n",
        "        return getattr(self, '_led_%%s' % text)(text)\n",
        "        return getattr(self, '_led_%d' % text)(text)\n",
        "        return getattr(self, '_led_{0}'.format(text))(text)\n",
        "        return getattr(self, '_led_{kind}'.format(kind=text))(text)\n",
        "        return getattr(self, '_led_{}'.format(text, kind=text))(text)\n",
        "        return getattr(self, '_led_{}{}'.format(text))(text)\n",
        "        return getattr(self, '_led_{{}}'.format(text))(text)\n",
        "        return getattr(self, f'_led_{text!r}')(text)\n",
        "        return getattr(self, f'_led_{text:>8}')(text)\n",
        "        return getattr(self, f'_led_{text}{text}')(text)\n",
        "        return getattr(self, b'_led_%s' % text)(text)\n",
        // Another prefix.
        "        return getattr(self, '_nud_%s' % text)(text)\n",
        // The local may hold something else when it is called (#18358
        // review): rebound, called before the lookup, a loop or
        // comprehension target, or a parameter.
        "        led = getattr(self, '_led_%s' % text)\n        led = str.upper\n        return led(text)\n",
        "        led = str.upper\n        out = led(text)\n        led = getattr(self, '_led_%s' % text)\n        return out\n",
        "        led = getattr(self, '_led_%s' % text)\n        return [led(text) for led in [str.upper]][0]\n",
        "        led = getattr(self, '_led_%s' % text)\n        for led in [str.upper]:\n            return led(text)\n",
        "        if not text:\n            text = getattr(self, '_led_%s' % text)\n        return text('x')\n",
        "        led = getattr(self, '_led_%s' % text)\n        with open(text) as led:\n            return led(text)\n",
        "        try:\n            out = led(text)\n        except NameError:\n            out = None\n        led = getattr(self, '_led_%s' % text)\n        return out\n",
        "        led = getattr(self, '_led_%s' % text)\n        other = (led := str)\n        return led(text)\n",
        "        led = getattr(self, '_led_%s' % text)\n        return (led := str) and led(text)\n",
        "        led = getattr(self, '_led_%s' % text)\n        return {led(text) for led in [str.upper]}\n",
        "        led = getattr(self, '_led_%s' % text)\n        return list(led(text) for led in [str.upper])\n",
        "        led = getattr(self, '_led_%s' % text)\n        return {led(text): 1 for led in [str.upper]}\n",
        // A walrus in a lambda default, a walrus on the class local, and a
        // constant in the slot (one method, not the prefix).
        "        led = getattr(self, '_led_%s' % text)\n        other = lambda a=(led := str): a\n        return led(text)\n",
        "        cls = type(self)\n        other = (cls := Other)\n        return getattr(cls, '_led_%s' % text)(self, text)\n",
        "        cls = type(self)\n        return (cls := Other) and getattr(cls, '_led_%s' % text)(self, text)\n",
        "        return getattr(self, '_led_%s' % 'other')(text)\n",
        "        return getattr(self, f\"_led_{'other'}\")(text)\n",
        // The same through a class local, and a class local bound twice.
        "        cls = type(self)\n        led = getattr(cls, '_led_%s' % text)\n        led = str.upper\n        return led(text)\n",
        "        cls = type(self)\n        cls = Other\n        return getattr(cls, '_led_%s' % text)(self, text)\n",
        // The result is never called, so the method never runs.
        "        return getattr(self, '_led_%s' % text, None) is None\n",
        "        led = getattr(self, '_led_%s' % text)\n        return led\n",
        "        return getattr(self, '_led_%s' % text).__name__\n",
        // Only a nested function or lambda looks the name up.
        "        def later():\n            return getattr(self, '_led_%s' % text)(text)\n        return later\n",
        "        return lambda: getattr(self, '_led_%s' % text)(text)\n",
        // Not the builtin `getattr`.
        "        getattr = self.lookup\n        return getattr(self, '_led_%s' % text)(text)\n",
        "        from pkg.compat import getattr\n        return getattr(self, '_led_%s' % text)(text)\n",
        "        def getattr(obj, name):\n            return str\n        return getattr(self, '_led_%s' % text)(text)\n",
        "        for getattr in text:\n            pass\n        return getattr(self, '_led_%s' % text)(text)\n",
        "        return (getattr := str) and getattr(self, '_led_%s' % text)(text)\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{body}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{body}: {finding:?}");
    }
    Ok(())
}

/// #21643: the dispatch forms visitor and command classes write. The name
/// sits in a local bound once, or the lookup has a fallback to another method
/// of the same receiver.
#[test]
fn given_name_local_or_same_receiver_fallback_when_the_method_changes_then_related()
-> Result<(), String> {
    for body in [
        "        name = '_led_' + text\n        return getattr(self, name)(text)\n",
        "        name = '_led_%s' % text\n        led = getattr(self, name, self.generic)\n        return led(text)\n",
        "        name = f'_led_{text}'\n        if hasattr(self, name):\n            return getattr(self, name)(text)\n        return None\n",
        "        led = getattr(self, '_led_' + text, None)\n        if led is None:\n            led = self.generic\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if not led:\n            led = self.generic\n        return led(text)\n",
        "        try:\n            led = getattr(self, '_led_' + text)\n        except AttributeError:\n            led = self.generic\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None) or self.generic\n        return led(text)\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_related_through(&finding, "Parser.parse");
    }
    // The standard two-letter handler prefixes.
    let source = dispatch_source("        return getattr(self, 'do_' + text)(text)\n")
        .replace("def _led_dot(", "def do_dot(");
    assert_related_through(&dispatched_finding(&source)?, "Parser.parse");
    Ok(())
}

/// #21643: a name local or a lookup local that may hold something else when
/// the lookup or the call runs stays unread.
#[test]
fn given_a_lookup_bound_by_a_branch_test_walrus_when_the_method_changes_then_related()
-> Result<(), String> {
    for body in [
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return led(text)\n        return text\n",
        "        if led := getattr(self, '_led_' + text, None):\n            return led(text)\n        return text\n",
        // A direct lookup beside an unrelated walrus in the method.
        "        if (size := len(text)) > 3:\n            return text[:size]\n        return getattr(self, '_led_' + text)(text)\n",
        "        if (led := getattr(self, '_led_' + text, None)) is None:\n            return text\n        return led(text)\n",
        "        if text:\n            return text\n        elif (led := getattr(self, '_led_' + text, None)) is not None:\n            return led(text)\n        return text\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_related_through(&finding, "Parser.parse");
    }
    Ok(())
}

#[test]
fn given_a_walrus_lookup_outside_the_branch_test_shape_then_unrelated() -> Result<(), String> {
    for body in [
        // The name is bound again: an assignment, a second walrus, a loop.
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            led = str.upper\n            return led(text)\n        return text\n",
        "        led = str.upper\n        if (led := getattr(self, '_led_' + text, None)) is not None:\n            pass\n        return led(text)\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return [led(text) for item in text if (led := str.upper)]\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return (led := str.upper)(text)\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            for led in [str.upper]:\n                return led(text)\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return text\n        elif (led := getattr(self, 'gen' + text, None)) is not None:\n            return led(text)\n        return text\n",
        // The walrus is not the test, or binds a parameter.
        "        if text and (led := getattr(self, '_led_' + text, None)):\n            return led(text)\n        return text\n",
        "        if ((led := getattr(self, '_led_' + text, None)), str.upper)[1]:\n            return text\n        return text\n",
        "        while (led := getattr(self, '_led_' + text, None)) is not None:\n            return led(text)\n        return text\n",
        "        if (text := getattr(self, '_led_' + text, None)) is not None:\n            return text('dot')\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) == text:\n            return led(text)\n        return text\n",
        // The call is written before the walrus, or the result is not called.
        "        out = led(text) if text else None\n        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return out\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return led\n        return text\n",
        // A walrus in the method rebinds `getattr` itself.
        "        if (getattr := text.startswith) is not None:\n            return text\n        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return led(text)\n        return text\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return led(text)\n        return [text for item in text if (getattr := item)]\n",
        "        if (getattr\n                := text.startswith):\n            return text\n        return getattr(self, '_led_' + text)(text)\n",
        // A walrus rebinds the receiver.
        "        if (self := text) is not None:\n            pass\n        return getattr(self, '_led_' + text)(text)\n",
        // A second walrus of the name hides in an `except` type.
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            try:\n                raise ValueError\n            except (led := Exception):\n                return led(text)\n        return text\n",
        // Compared with something other than `None`, or chained.
        "        if (led := getattr(self, '_led_' + text, None)) == None:\n            return text\n        return led(text)\n",
        "        if (led := getattr(self, '_led_' + text, None)) is not None is not True:\n            return led(text)\n        return text\n",
        // A `match` may bind the name.
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            match text:\n                case led:\n                    pass\n            return led(text)\n        return text\n",
        // The walrus sits in a nested function.
        "        def inner():\n            if (led := getattr(self, '_led_' + text, None)) is not None:\n                return led\n        led = inner()\n        return text\n",
        // The walrus binds a plain method, not a lookup; a second walrus of the name rebinds it.
        "        if (led := getattr(self, '_led_' + text, None)) is not None:\n            return text\n        if (led := self.generic) is not None:\n            return led(text)\n        return text\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{body}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn given_name_local_or_fallback_outside_the_read_shapes_then_unrelated() -> Result<(), String> {
    for body in [
        // The name local is bound twice, after the lookup, by a loop, is a
        // parameter, or is rebound by a walrus.
        "        name = '_led_' + text\n        name = 'upper'\n        return getattr(self, name)(text)\n",
        "        if text:\n            name = '_led_' + text\n        else:\n            name = 'other'\n        return getattr(self, name)(text)\n",
        "        out = getattr(self, name)(text) if text else None\n        name = '_led_' + text\n        return out\n",
        "        name = '_led_' + text\n        for name in ['other']:\n            pass\n        return getattr(self, name)(text)\n",
        "        text = '_led_' + text\n        return getattr(self, text)(text)\n",
        "        name = '_led_' + text\n        return (name := 'other') and getattr(self, name)(text)\n",
        // The name local holds no one-slot name.
        "        name = text\n        return getattr(self, name)(text)\n",
        "        name = '_led_' + 'other'\n        return getattr(self, name)(text)\n",
        // The second binding is not a fallback under `is None` / `not`.
        "        led = getattr(self, '_led_' + text, None)\n        led = self.generic\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if text:\n            led = self.generic\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if led is None:\n            led = str.upper\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if led is None:\n            led = self.generic\n        led = str.upper\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if led is None:\n            led = self.generic\n        for led in [str.upper]:\n            pass\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None)\n        if led is not None:\n            led = self.generic\n        return led(text)\n",
        "        if led is None:\n            led = self.generic\n        led = getattr(self, '_led_' + text, None)\n        return text\n",
        // A handler that binds something else, or a lookup bound twice.
        "        try:\n            led = getattr(self, '_led_' + text)\n        except AttributeError:\n            led = str.upper\n        return led(text)\n",
        "        try:\n            led = getattr(self, '_led_' + text)\n            led = str.upper\n        except AttributeError:\n            led = self.generic\n        return led(text)\n",
        "        try:\n            led = getattr(self, '_led_' + text)\n        except AttributeError:\n            led = self.generic\n        finally:\n            led = str.upper\n        return led(text)\n",
        // The `or` operand is never called.
        "        led = getattr(self, '_led_' + text, None) or self.generic\n        return led\n",
        "        led = self.generic or getattr(self, '_led_' + text)\n        return led(text)\n",
        "        led = str.upper or getattr(self, '_led_' + text, None)\n        return led(text)\n",
        "        led = getattr(self, 'gen' + text) or getattr(self, '_led_' + text)\n        return led(text)\n",
        "        led = getattr(self, 'gen' + text, self.generic) or getattr(self, '_led_' + text)\n        return led(text)\n",
        "        led = getattr(self, 'gen' + text, lambda value: value) or getattr(self, '_led_' + text)\n        return led(text)\n",
        "        led = getattr(self, '_led_' + text, None) and self.generic\n        return led(text)\n",
        // The one-slot name belongs to a nested scope or a comprehension target
        // shadows the local.
        "        def label():\n            name = '_led_' + text\n            return name\n        name = 'generic'\n        return getattr(self, name)(text)\n",
        "        class Meta:\n            name = '_led_' + text\n        name = 'generic'\n        return getattr(self, name)(text)\n",
        "        name = '_led_' + text\n        return [getattr(self, name)(text) for name in ('generic',)][0]\n",
        // Two lookups bind the local, or the fallback is not at the top level.
        "        led = getattr(self, '_led_' + text, None)\n        led = getattr(self, 'gen' + text, None)\n        if led is None:\n            led = self.generic\n        return led(text)\n",
        "        try:\n            led = getattr(self, 'gen' + text)\n            led = getattr(self, '_led_' + text)\n        except AttributeError:\n            led = self.generic\n        return led(text)\n",
        "        led = getattr(self, 'gen' + text, None)\n        try:\n            led = getattr(self, '_led_' + text)\n        except AttributeError:\n            led = self.generic\n        return led(text)\n",
        "        if led is None:\n            led = self.generic\n        led = getattr(self, '_led_' + text, None)\n        return led(text)\n",
        // A `match` may bind the local: its bindings are not counted.
        "        led = getattr(self, '_led_' + text, None)\n        if led is None:\n            led = self.generic\n        match text:\n            case led:\n                pass\n        return led(text)\n",
        // One literal character is still too little.
        "        return getattr(self, '_l' + text)(text)\n",
    ] {
        let finding = dispatched_finding(&dispatch_source(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{body}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{body}: {finding:?}");
    }
    Ok(())
}

const CALLED_DISPATCH: &str = "        return getattr(self, '_led_%s' % text)(text)\n";

#[test]
fn given_getattr_rebound_by_the_module_or_a_parameter_then_no_dispatch_edge() -> Result<(), String>
{
    let base = dispatch_source(CALLED_DISPATCH);
    for source in [
        format!("def getattr(obj, name):\n    return str\n\n{base}"),
        format!("from pkg.compat import getattr\n\n{base}"),
        format!("from pkg.compat import *\n\n{base}"),
        format!("{base}\n\ngetattr = None\n"),
        format!("def install():\n    global getattr\n    getattr = None\n\n{base}"),
        base.replace(
            "def parse(self, text):",
            "def parse(self, text, getattr=None):",
        ),
    ] {
        assert_unrelated(&dispatched_finding(&source)?);
    }
    Ok(())
}

#[test]
fn given_writes_on_the_method_receiver_then_the_dispatch_edge_stays() -> Result<(), String> {
    let base = dispatch_source(CALLED_DISPATCH);
    for method in [
        "    def configure(self, **options):\n        for key, value in options.items():\n            setattr(self, key, value)\n",
        "    def configure(self, **options):\n        self.__dict__.update(options)\n",
        "    def configure(self, **options):\n        vars(self).update(options)\n",
        "    def forget(self, name):\n        delattr(self, name)\n",
        "    def store(self, key, value):\n        self.__dict__[key] = value\n        del self.__dict__[key]\n",
        "    def describe(self, text):\n        return '{text}'.format(**locals())\n",
        "    async def configure(this, key, value):\n        if key:\n            setattr(this, key, value)\n        return this.__dict__\n",
    ] {
        let source = format!("{base}\n{method}");
        assert_related_through(&dispatched_finding(&source)?, "Parser.parse");
    }
    Ok(())
}

#[test]
fn given_a_dynamic_write_off_the_method_receiver_then_no_dispatch_edge() -> Result<(), String> {
    let base = dispatch_source(CALLED_DISPATCH);
    let mut sources = vec![
        // Writers that can reach the module or the builtins.
        format!(
            "import builtins\n\n{base}\n\ndef install():\n    setattr(builtins, 'get' + 'attr', str)\n"
        ),
        format!("{base}\n\ndef install(name):\n    globals()[name] = str\n"),
        format!("{base}\n\ndef fill(target, name):\n    setattr(target, name, 3)\n"),
        format!("{base}\n\ndef lookup(name):\n    return vars()[name]\n"),
        format!("import sys\n\n{base}\n\ndef loaded(name):\n    return name in sys.modules\n"),
        format!("import builtins\n\n{base}\n\ndef install():\n    builtins.getattr = str\n"),
        // The method can be handed a module in place of an instance.
        format!(
            "import builtins\n\n{base}\n    def configure(self, key, value):\n        setattr(self, key, value)\n\n\nParser.configure(builtins, 'size', 3)\n"
        ),
        format!(
            "import importlib\n\n{base}\n    def configure(self, key, value):\n        setattr(self, key, value)\n\n\nParser.configure(importlib.import_module('os'), 'size', 3)\n"
        ),
        format!(
            "{base}\n    def configure(self, key, value):\n        setattr(self, key, value)\n\n\nNAMES = ['getattr']\n"
        ),
        // The receiver form with a writer name the module rebinds.
        format!(
            "from pkg.compat import setattr\n\n{base}\n    def configure(self, key, value):\n        setattr(self, key, value)\n"
        ),
        format!(
            "vars = globals\n\n{base}\n    def configure(self, options):\n        vars(self).update(options)\n"
        ),
    ];
    for method in [
        // Not the receiver, or no longer the parameter.
        "    def configure(self, other, key):\n        setattr(other, key, 1)\n",
        "    def configure(self, other):\n        other.__dict__.update(a=1)\n",
        "    def configure(self, other):\n        vars(other).update(a=1)\n",
        "    def configure(self):\n        vars().update(a=1)\n",
        "    def configure(self, key):\n        import builtins as self\n        setattr(self, key, str)\n",
        "    def configure(self, key, table):\n        for self in table:\n            setattr(self, key, str)\n",
        "    def configure(self, key, table):\n        return [setattr(self, key, str) for self in table]\n",
        "    def configure(self, key, table):\n        return (lambda self: setattr(self, key, str))(table)\n",
        "    def configure(self, key, table):\n        if (self := table):\n            setattr(self, key, str)\n",
        "    def configure(self, key):\n        def swap(target):\n            nonlocal self\n            self = target\n        swap(key)\n        setattr(self, key, str)\n",
        "    def configure(self, key, table):\n        self.__dict__ = table\n        setattr(self, key, str)\n",
        "    def configure(self, key, table):\n        self.__dict__, key = table, None\n        setattr(self, key, str)\n",
        "    def configure(self, key, table):\n        self.__dict__ |= table\n        setattr(self, key, str)\n",
        // A writer name bound inside a function is not the builtin.
        "    def configure(self, key):\n        from pkg.compat import setattr\n        setattr(self, key, str)\n",
        "    def configure(self, key):\n        def delattr(target, name):\n            return None\n        delattr(self, key)\n",
        // A nested scope, a decorated method and a keyword call are not read.
        "    def configure(self, key):\n        def inner(self):\n            setattr(self, key, str)\n        return inner\n",
        "    @staticmethod\n    def configure(target, key):\n        setattr(target, key, str)\n",
        "    def configure(self, key):\n        setattr(self, key, value=str)\n",
        "    def configure(*self):\n        setattr(self, 'key', str)\n",
    ] {
        sources.push(format!("{base}\n{method}"));
    }
    for source in sources {
        assert_unrelated(&dispatched_finding(&source)?);
    }
    Ok(())
}

#[test]
fn given_a_class_that_answers_lookups_itself_then_no_dispatch_edge() -> Result<(), String> {
    let base = dispatch_source(CALLED_DISPATCH);
    let own = format!("{base}\n    def __getattribute__(self, name):\n        return str\n");
    let inherited = format!(
        "class Base:\n    def __getattribute__(self, name):\n        return str\n\n\n{}",
        base.replace("class Parser:", "class Parser(Base):")
    );
    for source in [own, inherited] {
        assert_unrelated(&dispatched_finding(&source)?);
    }
    // `__getattr__` runs only for a name the lookup does not find.
    let missing = format!("{base}\n    def __getattr__(self, name):\n        return str\n");
    assert_related_through(&dispatched_finding(&missing)?, "Parser.parse");
    Ok(())
}

#[test]
fn given_dispatch_when_a_subclass_overrides_or_another_class_holds_the_method_then_unrelated()
-> Result<(), String> {
    let base = dispatch_source(CALLED_DISPATCH);
    let overridden = format!(
        "{base}\n\nclass Loud(Parser):\n    def _led_dot(self, value):\n        return value + 'L'\n"
    );
    assert_unrelated(&dispatched_finding(&overridden)?);

    let elsewhere = "class Parser:
    def parse(self, text):
        return getattr(self, '_led_%s' % text)(text)


class Printer:
    def _led_dot(self, value):
        return value + 'l'
";
    assert_unrelated(&dispatched_finding(elsewhere)?);
    Ok(())
}

#[test]
fn given_dispatch_when_the_name_is_the_bare_prefix_or_mangled_or_unreached_then_unrelated()
-> Result<(), String> {
    let bare = dispatch_source(CALLED_DISPATCH).replace("def _led_dot(", "def _led_(");
    assert_unrelated(&dispatched_finding(&bare)?);

    let mangled = dispatch_source("        return getattr(self, '__led_%s' % text)(text)\n")
        .replace("def _led_dot(", "def __led_dot(");
    assert_unrelated(&dispatched_finding(&mangled)?);

    // The test calls `parse`; nothing it calls reaches `orphan`, the only
    // dispatcher.
    let unreached = "class Parser:
    def parse(self, text):
        return text

    def orphan(self, text):
        return getattr(self, '_led_%s' % text)(text)

    def _led_dot(self, value):
        return value + 'l'
";
    assert_unrelated(&dispatched_finding(unreached)?);
    Ok(())
}

#[test]
fn given_bound_method_default_of_a_called_dispatch_when_it_changes_then_related()
-> Result<(), String> {
    let called = "class Parser:
    def parse(self, text):
        nud = getattr(self, '_nud_%s' % text, self._error)
        return nud(text)

    def _error(self, value):
        return value + 'e'
";
    let finding = finding_at(called, CALLS_PARSE, "return value + 'e'")?;
    assert_related_through(&finding, "Parser.parse");

    let shadowed = format!("def getattr(obj, name, default):\n    return str\n\n\n{called}");
    let finding = finding_at(&shadowed, CALLS_PARSE, "return value + 'e'")?;
    assert_unrelated(&finding);

    let uncalled = called.replace("return nud(text)", "return nud");
    let finding = finding_at(&uncalled, CALLS_PARSE, "return value + 'e'")?;
    assert_unrelated(&finding);
    Ok(())
}

#[test]
fn given_private_method_behind_a_dispatched_handler_when_it_changes_then_related()
-> Result<(), String> {
    let source = "class Parser:
    def parse(self, text):
        return getattr(self, '_led_%s' % text)(text)

    def _led_dot(self, value):
        return self._finish(value)

    def _finish(self, value):
        return value + 'f'
";
    let finding = finding_at(source, CALLS_PARSE, "return value + 'f'")?;

    assert_related_through(&finding, "Parser.parse");
    Ok(())
}
