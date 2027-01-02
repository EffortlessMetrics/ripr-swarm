#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::classify::classify_change;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::related_tests::apply_class_facts;
use crate::domain::StopReason;
use std::path::Path;

const TABLE_SOURCE: &str = r#"
class Table:
    def __init__(self):
        self.columns = [1, 2]

    def __rich_console__(self, console, options):
        return self._calculate_column_widths()

    def _calculate_column_widths(self):
        return self._get_padding_width(0)

    def _get_padding_width(self, column_index):
        if column_index == len(self.columns) - 1:
            return 0
        return 1
"#;

pub(super) fn classify_owner(
    source: &str,
    tests: &str,
    owner_file: &str,
    test_file: &str,
    line_text: &str,
) -> Result<Finding, String> {
    let file = Path::new(owner_file);
    let line = source
        .lines()
        .position(|line| line == line_text)
        .ok_or_else(|| format!("fixture source must contain the changed line: {line_text}"))?
        + 1;
    let mut owners = extract_owners(file, source);
    // The production path fills class facts before classification.
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new(test_file), tests);
    classify_change(file, line, line_text, &owners, &tests)
        .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

fn padding_finding(tests: &str) -> Result<Finding, String> {
    classify_owner(
        TABLE_SOURCE,
        tests,
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == len(self.columns) - 1:",
    )
}

fn assert_named_limitation(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(
        finding
            .stop_reasons
            .contains(&StopReason::TransitiveReachUnresolved)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == PYTHON_TRANSITIVE_REACH_MESSAGE)
    );
    assert!(
        finding
            .missing
            .iter()
            .all(|line| !line.contains("ripr found no Python test that references")),
        "witnessed limitation must not claim no tests were found: {:?}",
        finding.missing
    );
}

fn assert_silent(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(finding.static_limit_kind, None);
    assert!(
        !finding
            .stop_reasons
            .contains(&StopReason::TransitiveReachUnresolved)
    );
}

#[test]
fn construction_plus_self_path_names_limitation() -> Result<(), String> {
    let finding = padding_finding(
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
    )?;
    assert_named_limitation(&finding);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("entry `Table`")),
        "construction witness should name the class: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn import_alias_construction_names_limitation() -> Result<(), String> {
    let finding = padding_finding(
        "from src.table import Table as T\n\ndef test_print_table():\n    table = T()\n    assert table is not None\n",
    )?;
    assert_named_limitation(&finding);
    Ok(())
}

#[test]
fn module_import_construction_names_limitation() -> Result<(), String> {
    let finding = padding_finding(
        "import src.table as table\n\ndef test_print_table():\n    value = table.Table()\n    assert value is not None\n",
    )?;
    assert_named_limitation(&finding);
    Ok(())
}

/// #14035: `import table; table.Table()` witnesses the owner's class only
/// while `table` identifies the owner's module for the test. A test-local
/// `table.py` ahead on `sys.path` (#13706) or a rival project's
/// `src/table.py` (#4566) answers the import instead.
#[test]
fn shadowed_module_import_construction_names_no_limitation() -> Result<(), String> {
    let finding = |workspace_files: &[&str], test_file: &str| -> Result<Finding, String> {
        let file = Path::new("svc/a/src/table.py");
        let line_text = "        if column_index == len(self.columns) - 1:";
        let line = TABLE_SOURCE
            .lines()
            .position(|line| line == line_text)
            .ok_or("fixture source must contain the changed line")?
            + 1;
        let mut owners = extract_owners(file, TABLE_SOURCE);
        apply_class_facts(&mut owners);
        let files = workspace_files
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        crate::analysis::language::python::related_tests::apply_src_module_ambiguity(
            &mut owners,
            files.iter().filter(|file| {
                !crate::analysis::language::python::source_utils::is_test_file(file)
            }),
        );
        crate::analysis::language::python::related_tests::apply_test_local_shadows(
            &mut owners,
            files.iter(),
        );
        let tests = extract_tests(
            Path::new(test_file),
            "import table\n\ndef test_print_table():\n    value = table.Table()\n    assert value is not None\n",
        );
        classify_change(file, line, line_text, &owners, &tests)
            .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
    };
    let owner = "svc/a/src/table.py";
    let test = "svc/a/tests/test_table.py";
    // Unshadowed control: the module import names the limitation.
    assert_named_limitation(&finding(&[owner, test], test)?);
    // A test-local helper module of the same name shadows `table`.
    assert_silent(&finding(&[owner, "svc/a/tests/table.py", test], test)?);
    // A rival project's `table` answers the import in that project's tests.
    let rival_test = "svc/b/tests/test_table.py";
    assert_named_limitation(&finding(&[owner, rival_test], rival_test)?);
    assert_silent(&finding(
        &[owner, "svc/b/src/table.py", rival_test],
        rival_test,
    )?);
    Ok(())
}

#[test]
fn bound_method_alias_inside_class_is_an_edge() -> Result<(), String> {
    let source = r#"
class Table:
    def render(self):
        helper = self._get_padding_width
        return helper(0)

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_named_limitation(&finding);
    Ok(())
}

#[test]
fn classmethod_cls_call_is_an_edge() -> Result<(), String> {
    let source = r#"
class Factory:
    @classmethod
    def create(cls):
        return cls.build()

    @classmethod
    def build(cls):
        if True:
            return 1
        return 0
"#;
    let finding = classify_owner(
        source,
        "from src.factory import Factory\n\ndef test_create():\n    obj = Factory.create()\n    assert obj == 1\n",
        "src/factory.py",
        "tests/test_factory.py",
        "        if True:",
    )?;
    // The `cls.` edge relates the test that calls `Factory.create` through
    // the same-class caller relation (#18332), so the limitation does not
    // attach.
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call: Factory.create calls")),
        "classmethod call should be the caller, not mere construction: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn import_without_construct_or_call_stays_silent() -> Result<(), String> {
    let finding = padding_finding(
        "from src.table import Table\n\ndef test_placeholder():\n    assert True\n",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn same_named_other_module_class_stays_silent() -> Result<(), String> {
    let finding = padding_finding(
        "from other.models import Table\n\ndef test_other():\n    table = Table()\n    assert table is not None\n",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn construction_without_self_path_stays_silent() -> Result<(), String> {
    let source = r#"
class Table:
    def public(self):
        return 1

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn getattr_and_foreign_receiver_are_not_edges() -> Result<(), String> {
    let source = r#"
class Table:
    def render(self, other):
        getattr(self, "_get_padding_width")(0)
        other._get_padding_width(0)
        return 1

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn nested_inner_function_self_call_is_not_an_edge() -> Result<(), String> {
    let source = r#"
class Table:
    def render(self):
        def inner():
            return self._get_padding_width(0)
        return inner()

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn lambda_self_call_is_not_an_edge() -> Result<(), String> {
    let source = r#"
class Table:
    def render(self):
        helper = lambda: self._get_padding_width(0)
        return helper()

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn depth_eight_relates_and_depth_nine_stays_silent() -> Result<(), String> {
    let chain = |hops: usize| {
        let mut body = String::from(
            "class Box:\n    @classmethod\n    def m0(cls):\n        return cls.m1()\n",
        );
        for index in 1..hops {
            body.push_str(&format!(
                "    @classmethod\n    def m{index}(cls):\n        return cls.m{}()\n",
                index + 1
            ));
        }
        body.push_str(&format!(
            "    @classmethod\n    def m{hops}(cls):\n        if True:\n            return 1\n        return 0\n"
        ));
        body
    };
    // Call the classmethod entry without constructing `Box(`, so the depth
    // bound is measured from `m0` rather than from a shorter suffix.
    let tests = "from src.box import Box\n\ndef test_box():\n    assert Box.m0() == 1\n";
    let depth_eight = classify_owner(
        &chain(8),
        tests,
        "src/box.py",
        "tests/test_box.py",
        "        if True:",
    )?;
    // Eight `cls.` hops relate the test through `Box.m0` (#18332, bound #18366).
    assert_eq!(
        depth_eight.class,
        ExposureClass::StaticUnknown,
        "{depth_eight:?}"
    );
    assert!(
        depth_eight
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call: Box.m0 calls")),
        "{:?}",
        depth_eight.evidence
    );

    let depth_nine = classify_owner(
        &chain(9),
        tests,
        "src/box.py",
        "tests/test_box.py",
        "        if True:",
    )?;
    assert_silent(&depth_nine);
    Ok(())
}

#[test]
fn direct_owner_call_stays_related_not_this_limitation() -> Result<(), String> {
    let finding = classify_owner(
        TABLE_SOURCE,
        "from src.table import Table\n\ndef test_padding():\n    table = Table()\n    assert table._get_padding_width(0) == 1\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == len(self.columns) - 1:",
    )?;
    assert!(!finding.related_tests.is_empty());
    assert_ne!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

#[test]
fn cross_module_function_facade_without_class_construction_stays_silent() -> Result<(), String> {
    let source = r#"
class PreparedRequest:
    def prepare_body(self, data):
        if data:
            return data
        return None
"#;
    let finding = classify_owner(
        source,
        "import requests\n\ndef test_post():\n    requests.post(\"https://example.test\", data=b\"x\")\n",
        "src/models.py",
        "tests/test_requests.py",
        "        if data:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn no_tests_stay_silent() -> Result<(), String> {
    let finding = padding_finding("")?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn staticmethod_does_not_contribute_self_edges() -> Result<(), String> {
    let source = r#"
class Table:
    @staticmethod
    def render():
        return Table()._get_padding_width(0)

    def _get_padding_width(self, column_index):
        if column_index == 0:
            return 0
        return 1
"#;
    let finding = classify_owner(
        source,
        "from src.table import Table\n\ndef test_print_table():\n    table = Table()\n    assert table is not None\n",
        "src/table.py",
        "tests/test_table.py",
        "        if column_index == 0:",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn wire_message_uses_may_language_and_not_coverage() {
    assert!(PYTHON_TRANSITIVE_REACH_MESSAGE.contains("may"));
    assert!(PYTHON_TRANSITIVE_REACH_MESSAGE.contains("not a coverage assessment"));
    assert!(!PYTHON_TRANSITIVE_REACH_MESSAGE.contains("covers"));
    assert!(!PYTHON_TRANSITIVE_REACH_MESSAGE.contains("tested"));
    assert!(!PYTHON_TRANSITIVE_REACH_MESSAGE.contains("reaches the change"));
}

const FACTORY_SOURCE: &str = r#"
def make_safe(parse_float):
    if parse_float is float:
        return float

    def safe(x):
        v = parse_float(x)
        if isinstance(v, (dict, list)):
            raise ValueError("parse_float must not return dicts or lists")
        return v

    return safe
"#;

fn returned_closure_finding(tests: &str) -> Result<Finding, String> {
    classify_owner(
        FACTORY_SOURCE,
        tests,
        "src/floats.py",
        "tests/test_floats.py",
        "        if isinstance(v, (dict, list)):",
    )
}

/// #17437: a nested function its enclosing function only returns runs when
/// the test calls that return value, which no static edge follows. A test
/// related to the factory names the limitation instead of "add a test".
#[test]
fn returned_closure_names_the_enclosing_factory_limitation() -> Result<(), String> {
    let finding = returned_closure_finding(
        "from src.floats import make_safe\n\ndef test_rejects_list():\n    with pytest.raises(ValueError):\n        make_safe(lambda s: [])(\"0.1\")\n",
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == PYTHON_ENCLOSING_FACTORY_MESSAGE)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("entry `make_safe`")
                && line.contains("a function value the enclosing function may return or pass on")),
        "the unresolved edge names the factory: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.ends_with("analysis/python-enclosing-factory-reach"))
    );
    assert!(
        finding.missing.iter().all(|line| !line.starts_with(
            crate::analysis::language::python::classify::NO_PYTHON_TEST_REFERENCE_PREFIX
        )),
        "{:?}",
        finding.missing
    );
    // The human limitation section reads its cause and next step from this
    // line, so the recovery names the returned function, not a class instance.
    let (cause, next) = crate::domain::PYTHON_ENCLOSING_FACTORY_LIMIT;
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.starts_with(cause) && line.ends_with(next)),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn returned_closure_without_a_factory_test_keeps_plain_no_static_path() -> Result<(), String> {
    // No test relates to `make_safe`, so nothing may reach `safe`.
    assert_silent(&returned_closure_finding(
        "from src.other import parse\n\ndef test_parse():\n    assert parse(\"1\") == 1\n",
    )?);
    Ok(())
}

const CALLBACK_SOURCE: &str = r#"
import re

def _render(value, pattern):
    def repl(match):
        if match.group(0) == "%d":
            return "%02d" % value
        return match.group(0)

    return re.sub("%d|%%", repl, pattern)

def render(value, pattern):
    return _render(value, pattern)
"#;

fn callback_finding(tests: &str) -> Result<Finding, String> {
    classify_owner(
        CALLBACK_SOURCE,
        tests,
        "src/render.py",
        "tests/test_render.py",
        "            return \"%02d\" % value",
    )
}

fn assert_enclosing_factory_limit(finding: &Finding, entry: &str) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == PYTHON_ENCLOSING_FACTORY_MESSAGE),
        "{:?}",
        finding.evidence
    );
    let edge = format!("entry `{entry}`");
    assert!(
        finding.evidence.iter().any(|line| line.contains(&edge)
            && line.contains("a function value the enclosing function may return or pass on")),
        "the unresolved edge names `{entry}`: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.ends_with("analysis/python-enclosing-factory-reach"))
    );
}

/// #17437, isodate `_strfduration.repl`: the enclosing function passes the
/// nested function to `re.sub` as a callback, and tests reach the enclosing
/// function only through its same-module caller.
#[test]
fn callback_nested_function_reached_through_a_caller_names_the_limitation() -> Result<(), String> {
    let finding = callback_finding(
        "from src.render import render\n\ndef test_render():\n    assert render(3, \"%d\") == \"03\"\n",
    )?;
    assert_enclosing_factory_limit(&finding, "render");
    Ok(())
}

#[test]
fn callback_nested_function_with_a_direct_test_of_its_parent_names_the_limitation()
-> Result<(), String> {
    let finding = callback_finding(
        "from src.render import _render\n\ndef test_render():\n    assert _render(3, \"%d\") == \"03\"\n",
    )?;
    assert_enclosing_factory_limit(&finding, "_render");
    Ok(())
}

#[test]
fn callback_nested_function_with_no_test_of_its_callers_stays_silent() -> Result<(), String> {
    assert_silent(&callback_finding(
        "from src.other import parse\n\ndef test_parse():\n    assert parse(\"1\") == 1\n",
    )?);
    Ok(())
}

const DECORATOR_SOURCE: &str = r#"
def cached(cache):
    def decorator(func):
        def wrapper(*args):
            if args in cache:
                return cache[args]
            value = func(*args)
            cache[args] = value
            return value

        return wrapper

    return decorator
"#;

fn decorator_finding(tests: &str) -> Result<Finding, String> {
    classify_owner(
        DECORATOR_SOURCE,
        tests,
        "src/deco.py",
        "tests/test_deco.py",
        "            cache[args] = value",
    )
}

/// #17437, cachetools `cached.decorator.wrapper`: the changed wrapper is two
/// functions deep, and tests relate only to the outer factory.
#[test]
fn decorator_wrapper_two_deep_names_the_outer_factory() -> Result<(), String> {
    let finding = decorator_finding(
        "from src.deco import cached\n\ndef test_cached():\n    store = {}\n    double = cached(store)(lambda x: x * 2)\n    assert double(2) == 4\n    assert store == {(2,): 4}\n",
    )?;
    assert_enclosing_factory_limit(&finding, "cached");
    Ok(())
}

#[test]
fn decorator_wrapper_without_a_factory_test_stays_silent() -> Result<(), String> {
    assert_silent(&decorator_finding(
        "from src.other import parse\n\ndef test_parse():\n    assert parse(\"1\") == 1\n",
    )?);
    Ok(())
}

/// A nested function inside a method: tests reach the method on an instance.
#[test]
fn nested_function_in_a_tested_method_names_the_limitation() -> Result<(), String> {
    let source = r#"
import re

class Escaper:
    def escape(self, text):
        def repl(match):
            return "\\" + match.group(0)

        return re.sub("[.]", repl, text)
"#;
    let finding = classify_owner(
        source,
        "from src.escaper import Escaper\n\ndef test_escape():\n    assert Escaper().escape(\"a.b\") == \"a\\\\.b\"\n",
        "src/escaper.py",
        "tests/test_escaper.py",
        "            return \"\\\\\" + match.group(0)",
    )?;
    assert_enclosing_factory_limit(&finding, "escape");
    Ok(())
}

/// The earliest test by file, line and name is the witness, and the rest are
/// counted.
#[test]
fn callback_witness_is_the_earliest_test_and_counts_the_others() -> Result<(), String> {
    let finding = callback_finding(
        "from src.render import _render\n\ndef test_b():\n    assert _render(3, \"%d\") == \"03\"\n\ndef test_a():\n    assert _render(4, \"%d\") == \"04\"\n",
    )?;
    assert_enclosing_factory_limit(&finding, "_render");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("test `test_b`") && line.contains("tests/test_render.py:3")),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("1 other test")),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

/// A nested function its parent calls relates through that call (#12141) and
/// never takes this route.
#[test]
fn nested_function_called_by_its_parent_keeps_its_related_test() -> Result<(), String> {
    let source = r#"
def outer(value):
    def inner(x):
        return x + 1

    return inner(value)
"#;
    let finding = classify_owner(
        source,
        "from src.calc import outer\n\ndef test_outer():\n    assert outer(1) == 2\n",
        "src/calc.py",
        "tests/test_calc.py",
        "        return x + 1",
    )?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert!(!finding.related_tests.is_empty());
    assert_eq!(finding.static_limit_kind, None);
    Ok(())
}

fn nested_chain_source(depth: usize) -> String {
    // `f0` encloses `f1` ... encloses `f{depth}`; each returns the next.
    let mut source = String::new();
    for level in 0..=depth {
        let indent = "    ".repeat(level);
        source.push_str(&format!("{indent}def f{level}(x):\n"));
    }
    let indent = "    ".repeat(depth + 1);
    source.push_str(&format!("{indent}return x + 1\n"));
    for level in (0..depth).rev() {
        let indent = "    ".repeat(level + 1);
        source.push_str(&format!("\n{indent}return f{}\n", level + 1));
    }
    source
}

fn nested_chain_finding(depth: usize) -> Result<Finding, String> {
    let source = nested_chain_source(depth);
    let line = format!("{}return x + 1", "    ".repeat(depth + 1));
    classify_owner(
        &source,
        "from src.chain import f0\n\ndef test_chain():\n    assert f0(1) is not None\n",
        "src/chain.py",
        "tests/test_chain.py",
        &line,
    )
}

/// The climb stops after `MAX_ENCLOSING_FUNCTIONS` enclosing functions.
#[test]
fn enclosing_function_climb_is_bounded() -> Result<(), String> {
    assert_enclosing_factory_limit(&nested_chain_finding(MAX_ENCLOSING_FUNCTIONS)?, "f0");
    assert_silent(&nested_chain_finding(MAX_ENCLOSING_FUNCTIONS + 1)?);
    Ok(())
}

/// A test that only mentions the factory (`callable(make_safe)`) is related
/// by file-stem proximity, which is not a call.
#[test]
fn factory_mentioned_without_a_call_stays_silent() -> Result<(), String> {
    assert_silent(&returned_closure_finding(
        "from src.floats import make_safe\n\ndef test_is_callable():\n    assert callable(make_safe)\n",
    )?);
    Ok(())
}

/// An unconditionally skipped test never runs the factory.
#[test]
fn skipped_factory_test_stays_silent() -> Result<(), String> {
    assert_silent(&returned_closure_finding(
        "import pytest\n\nfrom src.floats import make_safe\n\n@pytest.mark.skip\ndef test_rejects_list():\n    with pytest.raises(ValueError):\n        make_safe(lambda s: [])(\"0.1\")\n",
    )?);
    Ok(())
}

/// A same-named method on a class the test does not import is not the
/// enclosing method.
#[test]
fn same_named_method_of_another_class_stays_silent() -> Result<(), String> {
    let source = r#"
import re

class Escaper:
    def escape(self, text):
        def repl(match):
            return "\\" + match.group(0)

        return re.sub("[.]", repl, text)
"#;
    let finding = classify_owner(
        source,
        "from src.other import Quoter\n\ndef test_escape():\n    assert Quoter().escape(\"a.b\") == \"a.b\"\n",
        "src/escaper.py",
        "tests/test_escaper.py",
        "            return \"\\\\\" + match.group(0)",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn limitation_detail_names_edges_route_and_non_claim() {
    let witness = PythonTransitiveWitness {
        test_name: "test_print_table".to_string(),
        test_file: PathBuf::from("tests/test_table.py"),
        test_line: 4,
        entry_symbol: "Table".to_string(),
        other_test_count: 0,
    };
    let detail = limitation_detail_lines(&witness, "_get_padding_width", WitnessRoute::SameClass);
    assert_eq!(
        detail[0],
        "limitation_last_established_edge: test `test_print_table` (tests/test_table.py:4) -> entry `Table`"
    );
    assert_eq!(
        detail[1],
        "limitation_first_unresolved_edge: entry `Table` -> owner `_get_padding_width` through a bounded same-class Python method path"
    );
    assert_eq!(
        detail[2],
        "limitation_analyzer_route: analysis/python-same-class-transitive-reach"
    );
    assert!(detail[3].starts_with("limitation_non_claim: "));
    assert!(detail[3].contains("cannot confirm or deny"));
}

#[test]
fn extract_same_class_callees_from_control_flow_and_skips_staticmethod() {
    let owners = extract_owners(
        Path::new("src/table.py"),
        r#"
class Table:
    def render(self):
        if True:
            return self._calculate_column_widths()
        return 0

    def _calculate_column_widths(self):
        return self._get_padding_width(0)

    @staticmethod
    def normalize(width):
        return self._get_padding_width(width)
"#,
    );
    assert_eq!(
        owners
            .iter()
            .find(|owner| owner.name == "render")
            .map(|owner| &owner.same_class_callees),
        Some(&vec!["_calculate_column_widths".to_string()])
    );
    assert_eq!(
        owners
            .iter()
            .find(|owner| owner.name == "_calculate_column_widths")
            .map(|owner| &owner.same_class_callees),
        Some(&vec!["_get_padding_width".to_string()])
    );
    assert_eq!(
        owners
            .iter()
            .find(|owner| owner.name == "normalize")
            .map(|owner| owner.same_class_callees.is_empty()),
        Some(true)
    );
}

// #18171: a function used as a value by a reached same-module function.

const CONV_SOURCE: &str = r#"from functools import partial


def percentage(text):
    return float(text[:-1]) / 100.0


def scaled(text, factor):
    return int(text) * factor


CONVERTERS = {"pct": percentage}


def convert(kind, text):
    if kind == "x10":
        fn = partial(scaled, factor=10)
    else:
        fn = CONVERTERS[kind]
    return fn(text)
"#;

const CONV_TESTS: &str = "from pkg.conv import convert\n\n\ndef test_convert_pct():\n    assert convert(\"pct\", \"50%\") == 0.5\n\n\ndef test_convert_scaled():\n    assert convert(\"x10\", \"3\") == 30\n";

fn conv_finding(source: &str, tests: &str, line_text: &str) -> Result<Finding, String> {
    classify_owner(
        source,
        tests,
        "pkg/conv.py",
        "tests/test_conv.py",
        line_text,
    )
}

fn assert_value_reference_limitation(finding: &Finding, referrer: &str) {
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    assert!(
        finding
            .stop_reasons
            .contains(&StopReason::TransitiveReachUnresolved)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == PYTHON_VALUE_REFERENCE_MESSAGE)
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains(&format!("`{referrer}` -> owner"))),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding.missing.iter().all(|line| !line.starts_with(
            crate::analysis::language::python::classify::NO_PYTHON_TEST_REFERENCE_PREFIX
        )),
        "{:?}",
        finding.missing
    );
}

#[test]
fn partial_argument_of_a_reached_function_names_limitation() -> Result<(), String> {
    let finding = conv_finding(CONV_SOURCE, CONV_TESTS, "    return int(text) * factor")?;
    assert_value_reference_limitation(&finding, "convert");
    Ok(())
}

#[test]
fn dispatch_table_read_by_a_reached_function_names_limitation() -> Result<(), String> {
    let finding = conv_finding(
        CONV_SOURCE,
        CONV_TESTS,
        "    return float(text[:-1]) / 100.0",
    )?;
    assert_value_reference_limitation(&finding, "convert");
    Ok(())
}

/// #21667: `parse` runs a method of an object it builds in place, and the
/// method that holds `convert` as a value is that method or one it calls.
const CONV_CLASS_SOURCE: &str = "from functools import partial


def convert(x, scale):
    return x * scale


class Parser:
    def run(self, x, scale):
        return self.inner(x, scale)

    def inner(self, x, scale):
        fn = partial(convert, scale=scale)
        return fn(x)

    def spare(self):
        return 0


def parse(x, scale):
    return Parser().run(x, scale)
";
const CONV_CLASS_TESTS: &str =
    "from pkg.conv import parse\n\n\ndef test_parse():\n    assert parse(3, 2) == 6\n";

#[test]
fn a_method_reached_through_an_object_built_in_place_names_the_value_reference()
-> Result<(), String> {
    let line = "    return x * scale";
    let finding = conv_finding(CONV_CLASS_SOURCE, CONV_CLASS_TESTS, line)?;
    assert_value_reference_limitation(&finding, "Parser.inner");

    let direct = CONV_CLASS_SOURCE.replace("Parser().run(", "Parser().inner(");
    assert_ne!(direct, CONV_CLASS_SOURCE);
    let finding = conv_finding(&direct, CONV_CLASS_TESTS, line)?;
    assert_value_reference_limitation(&finding, "Parser.inner");
    Ok(())
}

#[test]
fn a_method_the_built_objects_call_does_not_reach_stays_silent() -> Result<(), String> {
    let line = "    return x * scale";
    for (written, replacement) in [
        // The called method never calls the one that holds the value.
        ("Parser().run(x, scale)", "Parser().spare()"),
        ("return self.inner(x, scale)", "return x + scale"),
        // The object is of another class.
        (
            "def parse(x, scale):\n    return Parser()",
            "class Other:\n    def run(self, x, scale):\n        return x\n\n\ndef parse(x, scale):\n    return Other()",
        ),
    ] {
        let source = CONV_CLASS_SOURCE.replace(written, replacement);
        assert_ne!(source, CONV_CLASS_SOURCE, "the fixture edit must apply");
        assert_silent(&conv_finding(&source, CONV_CLASS_TESTS, line)?);
    }
    Ok(())
}

#[test]
fn value_reference_in_an_unreached_function_stays_silent() -> Result<(), String> {
    let finding = conv_finding(
        CONV_SOURCE,
        "from pkg.conv import scaled\n\n\ndef test_unrelated():\n    assert scaled(\"1\", 2) == 2\n",
        "    return float(text[:-1]) / 100.0",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn table_no_reached_function_reads_stays_silent() -> Result<(), String> {
    let source = CONV_SOURCE.replace("fn = CONVERTERS[kind]", "fn = scaled");
    let finding = conv_finding(&source, CONV_TESTS, "    return float(text[:-1]) / 100.0")?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn local_binding_or_parameter_shadowing_the_name_stays_silent() -> Result<(), String> {
    let local = CONV_SOURCE.replace(
        "        fn = CONVERTERS[kind]\n",
        "        percentage = len\n        fn = CONVERTERS[kind]\n",
    );
    let line = "    return float(text[:-1]) / 100.0";
    let local = conv_finding(
        &local.replace("{\"pct\": percentage}", "{\"pct\": len}"),
        CONV_TESTS,
        line,
    )?;
    assert_silent(&local);
    let parameter = "def percentage(text):\n    return float(text[:-1]) / 100.0\n\n\ndef convert(kind, text, percentage=None):\n    fn = partial(percentage, factor=10)\n    return fn(text)\n";
    let parameter = conv_finding(
        &format!("from functools import partial\n\n\n{parameter}"),
        CONV_TESTS,
        line,
    )?;
    assert_silent(&parameter);
    Ok(())
}

#[test]
fn attribute_comment_and_string_mentions_stay_silent() -> Result<(), String> {
    let source = "def percentage(text):\n    return float(text[:-1]) / 100.0\n\n\ndef convert(kind, text):\n    # percentage is not used here\n    note = \"percentage\"\n    return text.percentage + len(note)\n";
    let finding = conv_finding(
        source,
        "from pkg.conv import convert\n\n\ndef test_convert():\n    assert convert(\"a\", \"b\") == 1\n",
        "    return float(text[:-1]) / 100.0",
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn a_direct_call_is_not_a_value_reference() -> Result<(), String> {
    let source = "def percentage(text):\n    return float(text[:-1]) / 100.0\n\n\ndef convert(text):\n    return 1 + percentage(text)\n";
    let owners = extract_owners(Path::new("pkg/conv.py"), source);
    assert_eq!(
        owners
            .iter()
            .find(|owner| owner.name == "convert")
            .map(|owner| owner.value_refs.clone()),
        Some(Vec::new())
    );
    Ok(())
}

/// `pkg/m.py` holding `target` and one `holder` a test calls; the edit is to
/// `target`'s body. Returns the finding for that edit.
fn holder_finding(holder: &str) -> Result<Finding, String> {
    let source = format!("def target(x):\n    return x + 2\n\n\n{holder}");
    classify_owner(
        &source,
        "from pkg.m import holder\n\n\ndef test_holder():\n    assert holder([1]) == 5\n",
        "pkg/m.py",
        "tests/test_m.py",
        "    return x + 2",
    )
}

#[test]
fn names_that_cannot_run_the_owner_stay_silent() -> Result<(), String> {
    for (label, holder) in [
        (
            "unused alias",
            "def holder():\n    fn = target\n    return 5\n",
        ),
        (
            "attribute base",
            "def holder():\n    return target.__name__\n",
        ),
        (
            "is comparison",
            "def holder(cb):\n    return cb is target\n",
        ),
        (
            "lambda parameter",
            "def holder(v):\n    f = lambda target: target * 2\n    return f(v)\n",
        ),
        (
            "comprehension target",
            "def holder(items):\n    return [target for target in items]\n",
        ),
    ] {
        let finding = holder_finding(holder)?;
        assert!(
            finding.static_limit_kind.is_none(),
            "{label}: {:?}",
            finding.evidence
        );
        assert_silent(&finding);
    }
    Ok(())
}

#[test]
fn escaping_positions_name_the_limitation() -> Result<(), String> {
    for holder in [
        "def holder(v):\n    return {\"k\": target}[\"k\"](v)\n",
        "def holder(v):\n    return register(target)\n",
        "def holder(v):\n    return call(cb=target)\n",
        "def holder(v):\n    return target\n",
        "def holder(v):\n    return [target, 1]\n",
        "def holder(v):\n    fn = target\n    return [fn, 1]\n",
        "def holder(v):\n    return (lambda: target)()(v)\n",
    ] {
        let finding = holder_finding(holder)?;
        assert_value_reference_limitation(&finding, "holder");
    }
    Ok(())
}

/// #19035: an alias the holder binds and then calls is followed by the
/// caller walk like a bare call, so the test is related (reach-only) and no
/// value-reference limitation is needed.
#[test]
fn an_alias_the_holder_calls_relates_the_test() -> Result<(), String> {
    let finding = holder_finding("def holder(v):\n    fn = target\n    return fn(v)\n")?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(finding.related_tests[0].name, "test_holder");
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    );
    Ok(())
}

#[test]
fn same_named_function_in_another_module_is_not_the_owner() -> Result<(), String> {
    // The reached `convert` lives in `pkg/other.py`; its value reference to its
    // own `percentage` says nothing about `pkg/conv.py::percentage`.
    let file = Path::new("pkg/conv.py");
    let source = "def percentage(text):\n    return float(text[:-1]) / 100.0\n";
    let other = "def percentage(text):\n    return 1\n\n\ndef convert(text):\n    fn = percentage\n    return fn(text)\n";
    let mut owners = extract_owners(file, source);
    owners.extend(extract_owners(Path::new("pkg/other.py"), other));
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("tests/test_other.py"),
        "from pkg.other import convert\n\n\ndef test_convert():\n    assert convert(\"1\") == 1\n",
    );
    let line_text = "    return float(text[:-1]) / 100.0";
    let finding = classify_change(file, 2, line_text, &owners, &tests)
        .ok_or_else(|| "fixture must produce a finding".to_string())?;
    assert_silent(&finding);
    Ok(())
}

// #19922: cross-module dispatch tables whose lambdas call a helper the test
// reaches only through the facade module.

const TZ_SOURCE: &str = r#"def tz_format(offset, style):
    if style == "%h":
        return "%+03d" % offset
    return "%+03d:00" % offset
"#;

fn tz_strf_sources(strf: &str) -> Result<Vec<PythonOwner>, String> {
    let mut owners = extract_owners(Path::new("src/tz.py"), TZ_SOURCE);
    owners.extend(extract_owners(Path::new("src/strf.py"), strf));
    apply_class_facts(&mut owners);
    Ok(owners)
}

fn isodate_style_finding(strf: &str, tests: &str) -> Result<Finding, String> {
    let owners = tz_strf_sources(strf)?;
    let tests = extract_tests(Path::new("tests/test_strf.py"), tests);
    let line_text = "        return \"%+03d\" % offset";
    classify_change(Path::new("src/tz.py"), 3, line_text, &owners, &tests)
        .ok_or_else(|| "isodate-style fixture must produce a finding".to_string())
}

const STRF_SOURCE: &str = "from src.tz import tz_format\n\n\nSTRF_MAP = {\n    \"%h\": lambda offset: tz_format(offset, \"%h\"),\n    \"%Z\": lambda offset: tz_format(offset, \"%Z\"),\n}\n\n\ndef strftime(offset, directive):\n    return STRF_MAP[directive](offset)\n";

const STRF_TESTS: &str = "from src.strf import strftime\n\n\ndef test_hour_offset():\n    assert strftime(2, \"%h\") == \"+02\"\n";

#[test]
fn cross_module_dispatch_table_lambda_call_names_limitation() -> Result<(), String> {
    let finding = isodate_style_finding(STRF_SOURCE, STRF_TESTS)?;
    assert_value_reference_limitation(&finding, "strftime");
    Ok(())
}

#[test]
fn cross_module_dispatch_table_aliased_import_names_limitation() -> Result<(), String> {
    let strf = STRF_SOURCE
        .replace(
            "from src.tz import tz_format",
            "from src.tz import tz_format as fmt",
        )
        .replace("tz_format(", "fmt(");
    let finding = isodate_style_finding(&strf, STRF_TESTS)?;
    assert_value_reference_limitation(&finding, "strftime");
    Ok(())
}

#[test]
fn cross_module_table_unread_by_reached_function_stays_silent() -> Result<(), String> {
    let strf = STRF_SOURCE.replace("    return STRF_MAP[directive](offset)", "    return 0");
    let finding = isodate_style_finding(&strf, STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_dispatch_table_beside_a_star_import_stays_silent() -> Result<(), String> {
    // The star import may bind `tz_format` or `STRF_MAP` again (#21238).
    let finding = isodate_style_finding(&format!("from os import *\n{STRF_SOURCE}"), STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_dispatch_table_only_in_unreached_function_stays_silent() -> Result<(), String> {
    let strf = STRF_SOURCE.replace(
        "def strftime(offset, directive):\n    return STRF_MAP[directive](offset)",
        "def unused(offset, directive):\n    return STRF_MAP[directive](offset)\n\n\ndef strftime(offset, directive):\n    return 0",
    );
    let finding = isodate_style_finding(&strf, STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_table_string_mention_of_owner_stays_silent() -> Result<(), String> {
    let strf = "from src.tz import tz_format\n\n\nSTRF_MAP = {\"%h\": \"tz_format\"}\n\n\ndef strftime(offset, directive):\n    return STRF_MAP[directive]\n";
    let finding = isodate_style_finding(strf, STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_precomputed_table_value_stays_silent() -> Result<(), String> {
    let strf = STRF_SOURCE
        .replace(
            "lambda offset: tz_format(offset, \"%h\")",
            "tz_format(2, \"%h\")",
        )
        .replace(
            "lambda offset: tz_format(offset, \"%Z\")",
            "tz_format(2, \"%Z\")",
        );
    let finding = isodate_style_finding(&strf, STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_dispatch_table_lambda_parameter_shadow_stays_silent() -> Result<(), String> {
    let strf = "from src.tz import tz_format\n\n\nSTRF_MAP = {\n    \"%h\": lambda tz_format, value: tz_format(value),\n}\n\n\ndef strftime(offset, directive):\n    return STRF_MAP[directive](str, offset)\n";
    let finding = isodate_style_finding(strf, STRF_TESTS)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_callable_only_reference_stays_silent() -> Result<(), String> {
    let tests = "from src.strf import strftime\n\n\ndef test_hour_offset():\n    assert callable(strftime)\n";
    let finding = isodate_style_finding(STRF_SOURCE, tests)?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn cross_module_same_named_helper_in_another_module_stays_silent() -> Result<(), String> {
    let other_tz = "def tz_format(offset, style):\n    return offset\n\n\ndef convert(offset):\n    fn = tz_format\n    return fn(offset)\n";
    let mut owners = extract_owners(Path::new("src/tz.py"), TZ_SOURCE);
    owners.extend(extract_owners(Path::new("pkg/other.py"), other_tz));
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("tests/test_other.py"),
        "from pkg.other import convert\n\n\ndef test_convert():\n    assert convert(2) == 2\n",
    );
    let line_text = "        return \"%+03d\" % offset";
    let finding = classify_change(Path::new("src/tz.py"), 3, line_text, &owners, &tests)
        .ok_or_else(|| "fixture must produce a finding".to_string())?;
    assert_silent(&finding);
    Ok(())
}

const SETUP_TABLE_TESTS: &str = "import unittest\nfrom src.table import Table\n\n\nclass TestTable(unittest.TestCase):\n    def setUp(self):\n        self.table = Table()\n\n    def test_render(self):\n        self.assertEqual(self.table.__rich_console__(None, None), 1)\n";

/// #18160: a unittest `setUp` that builds the owner's class constructs it for
/// the test, as `table = Table()` in the body does (jmespath's
/// `self.parser = parser.Parser()`). The witness keeps the smallest entry
/// name, so the class (`Table` sorts before `__rich_console__`) is named.
#[test]
fn setup_hook_construction_and_attribute_call_names_limitation() -> Result<(), String> {
    let finding = padding_finding(SETUP_TABLE_TESTS)?;
    assert_named_limitation(&finding);
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("entry `Table`")),
        "the setUp construction should be the entry: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn setup_hook_module_qualified_construction_names_limitation() -> Result<(), String> {
    let finding = padding_finding(
        "import unittest\nimport src.table as table\n\n\nclass TestTable(unittest.TestCase):\n    def setUp(self):\n        self.subject = table.Table()\n\n    def test_render(self):\n        self.assertEqual(self.subject.__rich_console__(None, None), 1)\n",
    )?;
    assert_named_limitation(&finding);
    Ok(())
}

#[test]
fn setup_hook_same_named_other_module_class_stays_silent() -> Result<(), String> {
    let finding = padding_finding(&SETUP_TABLE_TESTS.replace(
        "from src.table import Table",
        "from other.models import Table",
    ))?;
    assert_silent(&finding);
    Ok(())
}

/// pytest never runs `setUp` on a plain class, so it constructs nothing there.
#[test]
fn setup_hook_pytest_does_not_run_stays_silent() -> Result<(), String> {
    let finding = padding_finding(
        &SETUP_TABLE_TESTS.replace("class TestTable(unittest.TestCase):", "class TestTable:"),
    )?;
    assert_silent(&finding);
    Ok(())
}

#[test]
fn setup_hook_attribute_rebound_in_body_stays_silent() -> Result<(), String> {
    let finding = padding_finding(&SETUP_TABLE_TESTS.replace(
        "    def test_render(self):\n",
        "    def test_render(self):\n        self.table = object()\n",
    ))?;
    assert_silent(&finding);
    Ok(())
}

/// #18160: `from src import table`, then `table.Table()`, names the owner's
/// class through a submodule receiver, as the direct-reach rule reads it.
#[test]
fn submodule_receiver_construction_names_limitation() -> Result<(), String> {
    let finding = padding_finding(
        "from src import table\n\ndef test_print_table():\n    value = table.Table()\n    assert value is not None\n",
    )?;
    assert_named_limitation(&finding);
    let in_setup = padding_finding(
        "import unittest\nfrom src import table\n\n\nclass TestTable(unittest.TestCase):\n    def setUp(self):\n        self.subject = table.Table()\n\n    def test_render(self):\n        self.assertEqual(self.subject.__rich_console__(None, None), 1)\n",
    )?;
    assert_named_limitation(&in_setup);
    Ok(())
}

#[test]
fn same_class_callees_follow_a_local_bound_to_the_receivers_class() {
    // #17472 (python-semver): `cls = type(self)` then `cls._helper(..)` calls a
    // same-class staticmethod; so does `kind = self.__class__`. A local bound
    // to anything else (`other = type(value)`) is not the class.
    let owners = extract_owners(
        Path::new("src/version.py"),
        r#"
class Version:
    @staticmethod
    def _increment(token):
        return token + ".1"

    @classmethod
    def _parse(cls, text):
        return cls()

    def bump(self, token):
        cls = type(self)
        return cls(cls._increment(token))

    def again(self, text):
        kind = self.__class__
        return kind._parse(text)

    def unrelated(self, value):
        other = type(value)
        return other._increment(value)
"#,
    );
    let callees = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| owner.same_class_callees.clone())
    };
    assert_eq!(callees("bump"), Some(vec!["_increment".to_string()]));
    assert_eq!(callees("again"), Some(vec!["_parse".to_string()]));
    assert_eq!(callees("unrelated"), Some(Vec::new()));
}

#[test]
fn classmethod_type_of_cls_names_the_metaclass_not_the_class() {
    // #17472 review: in a `@classmethod`, `type(cls)` and `cls.__class__` are
    // the metaclass. When the class and its metaclass both define `helper`,
    // `meta.helper()` calls the metaclass's, so the class's `helper` is not a
    // same-class callee. The plain `cls.helper()` call still is.
    let owners = extract_owners(
        Path::new("src/version.py"),
        r#"
class Meta(type):
    def helper(cls):
        return "meta"

class Version(metaclass=Meta):
    @staticmethod
    def helper():
        return "class"

    @classmethod
    def through_type(cls):
        meta = type(cls)
        return meta.helper()

    @classmethod
    def through_dunder(cls):
        meta = cls.__class__
        return meta.helper()

    @classmethod
    def direct(cls):
        return cls.helper()
"#,
    );
    let callees = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| owner.same_class_callees.clone())
    };
    assert_eq!(callees("through_type"), Some(Vec::new()));
    assert_eq!(callees("through_dunder"), Some(Vec::new()));
    assert_eq!(callees("direct"), Some(vec!["helper".to_string()]));
}

#[test]
fn staticmethod_reached_through_a_type_self_alias_names_limitation() -> Result<(), String> {
    // #17472: the changed staticmethod is reached from `bump` through
    // `cls = type(self)`, and the test constructs the class.
    let source = r#"
class Version:
    def __init__(self, prerelease=None):
        self.prerelease = prerelease

    @staticmethod
    def _increment(token, prerelease):
        if prerelease is None:
            return token + ".2"
        return prerelease + ".1"

    def bump(self, token="rc"):
        cls = type(self)
        return cls(cls._increment(token, self.prerelease))
"#;
    let finding = classify_owner(
        source,
        "from src.version import Version\n\ndef test_bump():\n    assert Version().bump().prerelease == \"rc.1\"\n",
        "src/version.py",
        "tests/test_version.py",
        "            return token + \".2\"",
    )?;
    // The name predates RIPR-SPEC-0201 slice 2, which now relates the test
    // through the same-class caller `bump` as a reach-only
    // `helper_owner_call` row, so the limitation no longer attaches; the row
    // carries no oracle credit (fixture
    // `python_staticmethod_type_self_alias_names_limitation`).
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call: Version.bump calls _increment")),
        "the caller should be the same-class method `bump`: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn iterated_dispatch_tables_name_the_value_reference() -> Result<(), String> {
    for body in [
        "for f in TABLE:\n        f(v)",
        "return [f(v) for f in TABLE]",
        "return next(f(v) for f in TABLE)",
        // Only the first iterable resolves in the outer scope.
        "return [TABLE(v) for TABLE in TABLE]",
    ] {
        let holder = format!("TABLE = [target]\n\ndef holder(v):\n    {body}\n");
        assert_value_reference_limitation(&holder_finding(&holder)?, "holder");
    }
    Ok(())
}

#[test]
fn stored_callbacks_and_defaults_name_the_value_reference() -> Result<(), String> {
    for holder in [
        "def holder(v):\n    t = {}\n    t['k'] = target\n    return t['k'](v)\n",
        "def holder(obj):\n    obj.handler = target\n    return obj.handler(1)\n",
        "def holder(self):\n    self.fn: object = target\n    return self.fn(1)\n",
        "def holder(obj):\n    setattr(obj, 'h', target)\n    return obj.h(1)\n",
        "def holder(v, f=target):\n    return f(v)\n",
        "def holder(v, *, f=target):\n    return f(v)\n",
        "def holder(v, target=target):\n    return target(v)\n",
        "def holder(v, f=target):\n    target = len\n    return f(v)\n",
    ] {
        assert_value_reference_limitation(&holder_finding(holder)?, "holder");
    }
    Ok(())
}

#[test]
fn literal_setattr_disclosure_preserves_namespace_guards() -> Result<(), String> {
    for holder in [
        "def holder(obj):\n    setattr(obj, obj.key, target)\n",
        "def holder(obj):\n    setattr(obj, 'target', target)\n",
        "def holder(obj):\n    setattr(obj, 'h', target)\n    exec(obj.code)\n",
        "def holder(obj):\n    setattr(obj, 'h', target)\n    setattr(obj, obj.key, target)\n",
        "target = len\n\ndef holder(obj):\n    setattr(obj, 'h', target)\n",
        "def holder(obj, target):\n    setattr(obj, 'h', target)\n",
        "from other import *\n\ndef holder(obj):\n    setattr(obj, 'h', target)\n",
    ] {
        assert_silent(&holder_finding(holder)?);
    }
    Ok(())
}

#[test]
fn called_alias_chains_and_conditional_callees_name_the_value_reference() -> Result<(), String> {
    for holder in [
        "def holder(v):\n    a = target\n    b = a\n    return b(v)\n",
        "def holder(v):\n    a = target\n    b = a\n    a = b\n    return b(v)\n",
        "def holder(v):\n    a = target\n    b = a\n    return b\n",
        "def holder(v):\n    return (f := target)(v)\n",
        "def holder(v):\n    if (f := target):\n        return f(v)\n",
        "def holder(v):\n    return (target if v else None)(v)\n",
    ] {
        assert_value_reference_limitation(&holder_finding(holder)?, "holder");
    }
    Ok(())
}

#[test]
fn shadowed_aliases_and_unused_chains_stay_silent() -> Result<(), String> {
    for holder in [
        "def holder(v):\n    a = target\n    b = a\n    return v\n",
        "def holder(v):\n    a = target\n    return [a for a in v]\n",
        "def holder(v):\n    if (f := target):\n        return v\n",
        "def holder(v, target):\n    v.fn = target\n",
        "def holder(v):\n    target[1] = v\n",
        "def holder(v):\n    target.values = v\n",
        "TABLE = [target]\n\ndef holder(TABLE):\n    return [f(1) for f in TABLE]\n",
        "TABLE = [target]\n\ndef holder(v):\n    return [f(1) for TABLE in v for f in TABLE]\n",
    ] {
        assert_silent(&holder_finding(holder)?);
    }
    // A `lambda` parameter or comprehension target of the alias's name takes
    // the call, so neither the call reader nor the value reader sees a reach.
    for holder in [
        "def holder(v):\n    a = target\n    return (lambda a: a(v))(len)\n",
        "def holder(v):\n    a = target\n    return [a(v) for a in v]\n",
    ] {
        let owners = extract_owners(
            Path::new("pkg/m.py"),
            &format!("def target(x):\n    return x + 2\n\n\n{holder}"),
        );
        let read = owners
            .iter()
            .find(|owner| owner.name == "holder")
            .ok_or("expected the holder owner")?;
        assert!(
            !read.value_refs.iter().any(|name| name == "target"),
            "{holder}: {:?}",
            read.value_refs
        );
        assert!(read.alias_callees.is_empty(), "{holder}");
        assert_silent(&holder_finding(holder)?);
    }
    Ok(())
}

fn bound_method_finding(body: &str, tests: &str) -> Result<Finding, String> {
    let source = format!(
        "def apply(fn, v):\n    return fn(v)\n\n\nclass Codec:\n    def __init__(self, m):\n        self.m = m\n\n    def _revive(self, v):\n        return self.m == v\n\n{body}"
    );
    conv_finding(&source, tests, "        return self.m == v")
}

const CODEC_TEST: &str = "from pkg.conv import Codec\n\n\ndef test_codec():\n    assert Codec(\"a\").run(\"a\") is True\n";

/// #21718: `self._revive` handed on as a value may be run by whatever holds it.
#[test]
fn a_method_handed_on_as_a_value_names_limitation() -> Result<(), String> {
    for body in [
        "    def run(self, v):\n        return apply(self._revive, v)\n",
        "    def run(self, v):\n        return json.loads(v, object_hook=self._revive)\n",
        "    def run(self, v):\n        hook = self._revive\n        return apply(hook, v)\n",
        "    def run(this, v):\n        return apply(this._revive, v)\n",
        "    def run(self, v):\n        return self._table()[\"a\"](v)\n\n    def _table(self):\n        return {\"a\": self._revive}\n",
        "    def run(self, v):\n        return apply(self._first, v)\n\n    def _first(self, v):\n        return self._revive(v)\n",
    ] {
        let finding = bound_method_finding(body, CODEC_TEST)?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::PythonTransitiveReachUnresolved),
            "{body}"
        );
        assert_named_limitation(&finding);
    }
    Ok(())
}

#[test]
fn an_attribute_that_hands_no_method_on_stays_silent() -> Result<(), String> {
    for body in [
        "    def run(self, v):\n        return self._revive is None\n",
        "    def run(self, v):\n        self._revive\n        return v\n",
        "    def run(self, v):\n        return apply(v._revive, v)\n",
        "    def run(self, v):\n        self = v\n        return apply(self._revive, v)\n",
        "    def run(self, v):\n        return (lambda self: apply(self._revive, v))(v)\n",
        "    def run(self, v):\n        # self._revive\n        return apply(\"self._revive\", v)\n",
        "    @staticmethod\n    def run(v):\n        return apply(v._revive, v)\n",
    ] {
        let finding = bound_method_finding(body, CODEC_TEST)?;
        assert_eq!(finding.static_limit_kind, None, "{body}");
        assert_silent(&finding);
    }
    // No test builds the class.
    assert_silent(&bound_method_finding(
        "    def run(self, v):\n        return apply(self._revive, v)\n",
        "from pkg.conv import apply\n\n\ndef test_apply():\n    assert apply(len, \"a\") == 1\n",
    )?);
    Ok(())
}
