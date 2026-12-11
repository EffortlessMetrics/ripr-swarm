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
    let owner_path = Path::new(OWNER_PATH);
    let mut owners = extract_owners(owner_path, source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_parser.py"), tests_source);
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
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    assert!(
        finding
            .related_tests
            .iter()
            .all(|row| row.oracle.is_none() && row.oracle_strength == OracleStrength::Unknown),
        "same-class reach must not carry an oracle: {:?}",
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
    assert_eq!(finding.static_limit_kind, None, "{finding:?}");
}

fn assert_unrelated(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
}

const CALLS_PARSE: &str = "from pkg.parser import Parser\n\n\ndef test_parse():\n    parser = Parser('a')\n    assert parser.parse('x, y') == ['x', 'y']\n";

#[test]
fn given_test_calls_public_method_when_private_callee_changes_then_weakly_exposed_without_oracle()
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
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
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
fn given_test_constructs_class_when_helper_called_from_init_changes_then_weakly_exposed()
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
fn given_six_self_hops_when_innermost_method_changes_then_unrelated() -> Result<(), String> {
    let source = "class Chain:
    def run(self):
        return self._a()

    def _a(self):
        return self._b()

    def _b(self):
        return self._c()

    def _c(self):
        return self._d()

    def _d(self):
        return self._e()

    def _e(self):
        return self._f()

    def _f(self):
        return 42
";
    let tests =
        "from pkg.parser import Chain\n\n\ndef test_run():\n    assert Chain().run() == 42\n";

    let six = finding_at(source, tests, "return 42")?;
    assert_unrelated(&six);
    // Five hops (`run` -> `_a` ... -> `_e`) still relate.
    let five = finding_at(source, tests, "return self._f()")?;
    assert_eq!(five.class, ExposureClass::WeaklyExposed, "{five:?}");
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

fn assert_no_same_class_reach(finding: &Finding) {
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call:")),
        "{:?}",
        finding.evidence
    );
}

// #18340 review: a method name the class defines twice binds only its last
// definition, so neither definition is an edge.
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
fn given_intermediate_defined_twice_when_helper_changes_then_no_same_class_reach()
-> Result<(), String> {
    let finding = finding_at(DUPLICATE_MIDDLE_PY, CALLS_PARSE, "return text.split(',')")?;

    assert_no_same_class_reach(&finding);
    Ok(())
}

#[test]
fn given_intermediate_defined_once_when_helper_changes_then_related_control() -> Result<(), String>
{
    let source =
        DUPLICATE_MIDDLE_PY.replacen("    def _middle(self, text):\n        return 0\n\n", "", 1);

    let finding = finding_at(&source, CALLS_PARSE, "return text.split(',')")?;

    assert_related_through(&finding, "Parser.parse");
    Ok(())
}

// #18340 review: the caller must be called on a receiver bound to the class.
#[test]
fn given_caller_called_on_another_class_beside_a_class_mention_then_no_same_class_reach()
-> Result<(), String> {
    let tests = "from pkg.other import Other\nfrom pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser is not None\n    assert Other().parse('x') == 5\n";

    let finding = finding_with_extra_module(
        "src/pkg/other.py",
        "class Other:\n    def parse(self, text):\n        return 5\n",
        tests,
        "return self._strip(text.split(','))",
    )?;

    assert_no_same_class_reach(&finding);
    Ok(())
}

#[test]
fn given_caller_called_on_a_bound_or_inline_instance_then_related_controls() -> Result<(), String> {
    for tests in [
        "from pkg.parser import Parser\n\n\ndef test_parse():\n    assert Parser('a').parse('x, y') == ['x', 'y']\n",
        "from pkg.parser import Parser as P\n\n\ndef test_parse():\n    parser: P = P('a')\n    assert parser.parse('x, y') == ['x', 'y']\n",
        "from pkg import parser\n\n\ndef test_parse():\n    with parser.Parser('a') as made:\n        assert made.parse('x, y') == ['x', 'y']\n",
        "from pkg.parser import Parser\n\n\ndef test_parse():\n    result = (\n        Parser('a')\n        .parse('x, y')\n    )\n    assert result == ['x', 'y']\n",
    ] {
        let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;
        assert_related_through(&finding, "Parser.parse");
    }
    Ok(())
}

#[test]
fn given_receiver_also_bound_to_something_else_then_no_same_class_reach() -> Result<(), String> {
    // #18340 review: a parameter, a walrus, a comprehension target or a call
    // result in front of the name may hold another object.
    for body in [
        "    parser = Parser('a')\n    parser = other\n    assert parser.parse('x, y') == ['x', 'y']\n",
        "    parser = Parser('a')\n    if (parser := other):\n        assert parser.parse('x, y') == ['x', 'y']\n",
        "    parser = Parser('a')\n    assert [parser.parse('x') for parser in other]\n",
        "    Parser = other\n    assert Parser('a').parse('x, y') == ['x', 'y']\n",
        "    assert make().Parser('a').parse('x, y') == ['x', 'y']\n",
    ] {
        let tests =
            format!("from pkg.parser import Parser\n\n\ndef test_parse(other, make):\n{body}");
        let finding = finding_at(PARSER_PY, &tests, "return self._strip(text.split(','))")?;
        assert_no_same_class_reach(&finding);
    }
    let parameter = "from pkg.parser import Parser\n\n\ndef test_parse(parser):\n    if not parser:\n        parser = Parser('a')\n    assert parser.parse('x, y') == ['x', 'y']\n";
    let finding = finding_at(PARSER_PY, parameter, "return self._strip(text.split(','))")?;
    assert_no_same_class_reach(&finding);
    Ok(())
}

#[test]
fn given_helper_named_without_an_assignment_then_related_control() -> Result<(), String> {
    // The name alone (here in a comment) is no replacement; a test that reads
    // `p._split` relates to it directly instead.
    let tests = "from pkg.parser import Parser\n\n\ndef test_parse():\n    p = Parser('a')\n    # _split keeps its default\n    assert p.parse('x, y') == ['x', 'y']\n";

    let finding = finding_at(PARSER_PY, tests, "return self._strip(text.split(','))")?;

    assert_related_through(&finding, "Parser.parse");
    Ok(())
}
