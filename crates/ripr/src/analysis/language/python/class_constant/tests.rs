#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #21909: module parametrize `CASES` and class constants as boundary inputs.

use super::super::classify::classify_change_with_source;
use super::super::module_constants::module_stable_names;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::parametrize::{ParametrizeScope, parametrize_cases};
use super::super::source_utils::SourceText;
use crate::domain::ExposureClass;
use rustpython_parser::ast::Stmt;
use std::path::Path;

const OK_OWNER: &str =
    "def ok(amount, limit):\n    return \"yes\" if amount >= limit else \"no\"\n";
const OLD_CMP: &str = "    return \"yes\" if amount > limit else \"no\"";
const NEW_CMP: &str = "    return \"yes\" if amount >= limit else \"no\"";

fn classify_ok(tests: &str) -> Result<crate::domain::Finding, String> {
    let file = Path::new("src/subject.py");
    let owners = extract_owners(file, OK_OWNER);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        2,
        NEW_CMP,
        Some(OLD_CMP),
        &owners,
        &tests,
        Some(OK_OWNER),
    )
    .ok_or_else(|| "behavioral fixture must produce a finding".to_string())
}

#[test]
fn module_parametrize_cases_on_the_boundary_read_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn module_parametrize_cases_off_the_boundary_stay_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (11, \"yes\"), (5, \"no\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn mutated_module_parametrize_cases_stay_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]
CASES.append((0, \"no\"))

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn rebound_module_parametrize_cases_stay_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]
CASES = [(5, \"no\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_constant_self_on_the_boundary_reads_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_constant_qualified_name_on_the_boundary_reads_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        assert ok(TestOk.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_constant_off_the_boundary_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 9

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn overridden_class_constant_in_the_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        self.LIMIT = 11
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn overridden_class_constant_in_setup_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def setup_method(self):
        self.LIMIT = 11

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

fn parametrize_rows(source: &str) -> Option<Vec<Vec<(String, String)>>> {
    let path = Path::new("tests/test_x.py");
    let text = SourceText::new(source);
    let module = super::super::source_facts::parse_module(path, source)?;
    let body = match module {
        rustpython_parser::ast::Mod::Module(module) => module.body,
        _ => return None,
    };
    let Stmt::FunctionDef(function) = body.iter().find(|stmt| {
        matches!(stmt, Stmt::FunctionDef(function) if function.name.as_str().starts_with("test"))
    })? else {
        return None;
    };
    let module_values = module_stable_names(&text, &body);
    let scope = ParametrizeScope {
        imports: &[],
        module_values: &module_values,
        class_names: &[],
        class_opaque: false,
        module_source: Some(&text),
        module_statements: Some(&body),
    };
    parametrize_cases(source, &function.decorator_list, scope).map(|cases| {
        cases
            .cases
            .into_iter()
            .map(|row| row.into_iter().collect())
            .collect()
    })
}

#[test]
fn parametrize_reads_a_stable_module_case_list() -> Result<(), String> {
    let source = "\
CASES = [(20, \"yes\"), (10, \"yes\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    pass
";
    let Some(rows) = parametrize_rows(source) else {
        return Err("expected case rows".to_string());
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0].1, "20");
    assert_eq!(rows[1][0].1, "10");
    Ok(())
}

#[test]
fn class_method_parametrize_module_cases_on_the_boundary_reads_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]

class TestOk:
    @pytest.mark.parametrize(\"amount, expect\", CASES)
    def test_ok(self, amount, expect):
        assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_body_non_literal_reassignment_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10
    LIMIT = LIMIT + 1

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_body_aug_assign_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10
    LIMIT += 1

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_body_unpacking_rebind_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10
    LIMIT, other = 11, 2

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn setup_class_cls_override_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    @classmethod
    def setup_class(cls):
        cls.LIMIT = 11

    def test_equal(self):
        assert ok(cls.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn qualified_class_name_override_in_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        TestOk.LIMIT = 11
        assert ok(TestOk.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn aliased_module_cases_list_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]
rows = CASES

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn subscript_assigned_module_cases_list_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]
CASES[0] = (0, \"no\")

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn module_cases_pop_via_getattr_before_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    getattr(CASES, \"pop\")()
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn module_cases_pop_in_comprehension_before_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

CASES = [(20, \"yes\"), (10, \"yes\"), (5, \"no\")]

@pytest.mark.parametrize(\"amount, expect\", CASES)
def test_ok(amount, expect):
    [CASES.pop() for _ in range(1)]
    assert ok(amount, 10) == expect
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn type_self_limit_override_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        type(self).LIMIT = 20
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn autouse_fixture_limit_override_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
import pytest
from src.subject import ok

class TestOk:
    LIMIT = 10

    @pytest.fixture(autouse=True)
    def _bump(self):
        self.LIMIT = 20

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn class_getattribute_hook_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def __getattribute__(self, name):
        return super().__getattribute__(name)

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn module_level_class_limit_rebind_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"

TestOk.LIMIT = 20
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn imported_base_class_setup_invalidates_constant() -> Result<(), String> {
    let tests = "\
from src.subject import ok
from base import Base

class TestOk(Base):
    LIMIT = 10

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn same_file_base_setup_method_invalidates_constant() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class Base:
    def setup_method(self):
        self.LIMIT = 20

class TestOk(Base):
    LIMIT = 10

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn unittest_test_case_constant_on_boundary_stays_exposed() -> Result<(), String> {
    let tests = "\
import unittest
from src.subject import ok

class TestOk(unittest.TestCase):
    LIMIT = 10

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn sibling_test_class_limit_store_stays_weakly_exposed() -> Result<(), String> {
    let tests = "\
from src.subject import ok

class TestOk:
    LIMIT = 10

    def test_other(self):
        TestOk.LIMIT = 20

    def test_equal(self):
        assert ok(self.LIMIT, 10) == \"yes\"
";
    let finding = classify_ok(tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}
