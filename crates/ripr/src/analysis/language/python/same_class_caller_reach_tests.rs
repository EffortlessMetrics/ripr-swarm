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

#[test]
fn given_getattr_dispatch_when_helper_changes_then_unrelated() -> Result<(), String> {
    let source = "class Parser:
    def parse(self, kind):
        return getattr(self, '_parse_' + kind)()

    def _parse_csv(self):
        return 1
";
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser().parse('csv') == 1\n";

    let finding = finding_at(source, tests, "return 1")?;

    assert_unrelated(&finding);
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
