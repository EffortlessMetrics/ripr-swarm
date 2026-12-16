#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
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

fn classify_owner(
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
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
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
fn depth_five_relates_and_depth_six_stays_silent() -> Result<(), String> {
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
    let depth_five = classify_owner(
        &chain(5),
        tests,
        "src/box.py",
        "tests/test_box.py",
        "        if True:",
    )?;
    // Five `cls.` hops relate the test through `Box.m0` (#18332).
    assert_eq!(
        depth_five.class,
        ExposureClass::WeaklyExposed,
        "{depth_five:?}"
    );
    assert!(
        depth_five
            .evidence
            .iter()
            .any(|line| line.starts_with("helper_owner_call: Box.m0 calls")),
        "{:?}",
        depth_five.evidence
    );

    let depth_six = classify_owner(
        &chain(6),
        tests,
        "src/box.py",
        "tests/test_box.py",
        "        if True:",
    )?;
    assert_silent(&depth_six);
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

#[test]
fn limitation_detail_names_edges_route_and_non_claim() {
    let witness = PythonTransitiveWitness {
        test_name: "test_print_table".to_string(),
        test_file: PathBuf::from("tests/test_table.py"),
        test_line: 4,
        entry_symbol: "Table".to_string(),
        other_test_count: 0,
    };
    let detail = limitation_detail_lines(&witness, "_get_padding_width");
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
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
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
