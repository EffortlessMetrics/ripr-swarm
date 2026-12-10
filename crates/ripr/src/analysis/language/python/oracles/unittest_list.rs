//! Bounded #7312 support. Broader unittest inheritance, helpers, messages and
//! multi-statement methods stay unknown; this is static shape evidence only.
use super::super::admission::PythonAssertionAdmission;
use super::super::related_tests::owner_module_callees;
use super::super::{PythonImport, PythonOwner, PythonTest};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::Path;

/// The import root of a class whose only base is the directly imported stock
/// `unittest.TestCase`, so a caller can check that exact binding is unchanged.
fn stock_testcase_root(
    class: &ast::StmtClassDef,
    imports: &[PythonImport],
) -> Option<&'static str> {
    if class.bases.len() != 1 || !class.keywords.is_empty() || !class.decorator_list.is_empty() {
        return None;
    }
    let (root, source_module) = match class.bases.first()? {
        Expr::Attribute(attr)
            if attr.attr.as_str() == "TestCase"
                && matches!(attr.value.as_ref(), Expr::Name(name) if name.id.as_str() == "unittest") =>
        {
            ("unittest", "")
        }
        Expr::Name(name) if name.id.as_str() == "TestCase" => ("TestCase", "unittest"),
        _ => return None,
    };
    imports
        .iter()
        .any(|import| {
            import.source_module == source_module && import.imported == root && import.alias == root
        })
        .then_some(root)
}

pub(in crate::analysis::language::python) fn eligible_class_root(
    class: &ast::StmtClassDef,
    imports: &[PythonImport],
) -> Option<&'static str> {
    let root = stock_testcase_root(class, imports)?;
    class
        .body
        .iter()
        .all(|statement| match statement {
            // Reject setup/teardown, overrides, descriptors and dynamic hooks, as
            // assertListEqual delegates through assertSequenceEqual and fail.
            Stmt::FunctionDef(function) => function.name.as_str().starts_with("test"),
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(constant)
            if matches!(constant.value, ast::Constant::Str(_))),
            _ => false,
        })
        .then_some(root)
}

/// Names whose class-level definition can replace the bound `assertAlmostEqual`,
/// change what its failure raises, or intercept how a test method's outcome
/// reaches the runner.
const ALMOST_REPLACERS: &[&str] = &[
    "assertAlmostEqual",
    "fail",
    "failureException",
    "run",
    "debug",
    "__call__",
    "__class__",
    "__getattr__",
    "__getattribute__",
    "__init_subclass__",
    "__new__",
    "_callTestMethod",
];

/// RIPR-SPEC-0238 rule 12 (#7567): unlike `assertListEqual`, the bound
/// `assertAlmostEqual` compares its operands itself, so setup and teardown
/// hooks, helper methods and plain class attributes leave it unchanged. The
/// class still needs the stock TestCase base, and no statement of the class
/// may rebind the assertion, its failure path or the runner entry points,
/// whether as a class-level name or as an attribute assigned inside a method.
/// `setattr` and `__dict__` writes are opaque, so their presence withholds.
pub(in crate::analysis::language::python) fn almost_class_root(
    class: &ast::StmtClassDef,
    imports: &[PythonImport],
    class_text: &str,
) -> Option<&'static str> {
    let root = stock_testcase_root(class, imports)?;
    if class_text.contains("setattr") || class_text.contains("__dict__") {
        return None;
    }
    let replaces = |name: &str| ALMOST_REPLACERS.contains(&name);
    let name_target =
        |target: &Expr| matches!(target, Expr::Name(name) if !replaces(name.id.as_str()));
    let method_keeps = |name: &str, body: &[Stmt]| {
        !replaces(name)
            && !super::super::module_constants::assigned_attribute_names(body)
                .iter()
                .any(|attribute| replaces(attribute))
    };
    class
        .body
        .iter()
        .all(|statement| match statement {
            Stmt::FunctionDef(function) => method_keeps(function.name.as_str(), &function.body),
            Stmt::AsyncFunctionDef(function) => {
                method_keeps(function.name.as_str(), &function.body)
            }
            Stmt::Assign(assign) => assign.targets.iter().all(name_target),
            Stmt::AnnAssign(assign) => name_target(&assign.target),
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
            Stmt::Pass(_) => true,
            _ => false,
        })
        .then_some(root)
}

pub(in crate::analysis::language::python) fn eligible_method(
    args: &ast::Arguments,
    decorators: &[Expr],
) -> bool {
    decorators.is_empty()
        && args.posonlyargs.is_empty()
        && args.args.len() == 1
        && args
            .args
            .first()
            .is_some_and(|arg| arg.def.arg.as_str() == "self")
        && args.kwonlyargs.is_empty()
        && args.vararg.is_none()
        && args.kwarg.is_none()
}

pub(in crate::analysis::language::python) fn literal_call(call: &ast::ExprCall) -> bool {
    matches!(call.func.as_ref(), Expr::Attribute(attr)
        if attr.attr.as_str() == "assertListEqual"
            && matches!(attr.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self"))
        && call.keywords.is_empty()
        && call.args.len() == 2
        && matches!(call.args.first(), Some(Expr::Call(owner_call))
            if owner_call.args.is_empty() && owner_call.keywords.is_empty()
                && static_callee(&owner_call.func))
        && matches!(call.args.get(1), Some(Expr::List(list))
            if list.elts.iter().all(|element| matches!(element, Expr::Constant(_))))
}

// A derived call compares another result, even if evaluating its callee calls
// the owner: `labels().fixed_list()` and `labels()()` do not observe its return.
fn static_callee(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => static_callee(&attribute.value),
        _ => false,
    }
}

pub(in crate::analysis::language::python) fn literal_text(text: &str) -> bool {
    literal_callee(text).is_some()
}

// Reuse the admitted AST operand, so whitespace and grouping parentheses do
// not change owner identity. literal_call rejects derived calls before the
// generic name extractor (which also accepts Call nodes) is consulted.
fn literal_callee(text: &str) -> Option<String> {
    if !text.contains("assertListEqual") {
        return None;
    }
    let Ok(Mod::Module(module)) =
        super::super::source_facts::parse_module_result(Path::new("<unittest-list-oracle>"), text)
    else {
        return None;
    };
    let [Stmt::Expr(expr)] = module.body.as_slice() else {
        return None;
    };
    let Expr::Call(call) = expr.value.as_ref() else {
        return None;
    };
    if !literal_call(call) {
        return None;
    }
    let Some(Expr::Call(owner_call)) = call.args.first() else {
        return None;
    };
    super::super::expr_full_name(&owner_call.func)
}

/// Whole-list equality only discriminates a value change, not a different
/// spelling or a Python-equal scalar (for example `1` and `True`). Keep mixed
/// scalar types and nonliteral elements uncredited instead of approximating
/// Python's numeric coercion rules.
pub(in crate::analysis::language::python) fn literal_change_discriminated(
    before: Option<&str>,
    after: &str,
) -> bool {
    let Some((old, new)) = before.and_then(literal_return).zip(literal_return(after)) else {
        return false;
    };
    old.len() != new.len()
        || old.iter().zip(&new).any(|(old, new)| {
            std::mem::discriminant(old) == std::mem::discriminant(new) && old != new
        })
}

fn literal_return(line: &str) -> Option<Vec<ast::Constant>> {
    let expression = line.trim().strip_prefix("return ")?.trim();
    let Mod::Module(module) = super::super::source_facts::parse_module_result(
        Path::new("<unittest-list-return>"),
        expression,
    )
    .ok()?
    else {
        return None;
    };
    let [Stmt::Expr(statement)] = module.body.as_slice() else {
        return None;
    };
    let Expr::List(list) = statement.value.as_ref() else {
        return None;
    };
    list.elts
        .iter()
        .map(|element| match element {
            Expr::Constant(constant) => Some(constant.value.clone()),
            _ => None,
        })
        .collect()
}

pub(in crate::analysis::language::python) fn withhold_modified_oracles(tests: &mut [PythonTest]) {
    for test in tests {
        let bindings = &test.constant_rebinding;
        if bindings.opaque
            || bindings.rebinds("unittest")
            || bindings.rebinds("TestCase")
            || [
                "TestCase",
                "assertListEqual",
                "assertSequenceEqual",
                "fail",
                "__getattribute__",
                "__getattr__",
            ]
            .iter()
            .any(|name| bindings.assigns_attribute(name))
        {
            for assertion in &mut test.assertions {
                if literal_text(&assertion.text) {
                    assertion.oracle_kind = OracleKind::Unknown;
                    assertion.oracle_strength = OracleStrength::Unknown;
                    assertion.oracle_shape = super::super::PythonOracleShape::UnknownCustomHelper;
                }
            }
            if test.assertions.iter().all(|assertion| {
                assertion.oracle_shape == super::super::PythonOracleShape::UnknownCustomHelper
            }) && !test.assertions.is_empty()
            {
                test.assertion_admission = PythonAssertionAdmission::Unresolved;
            }
        }
    }
}

/// A newly supported list assertion must compare this owner's result in this
/// row. Literal coincidence, a neighboring row and a nested wrapper cannot
/// grant the changed-sink-token fallback. Reuse existing call/import authority.
pub(in crate::analysis::language::python) fn observes_owner(
    text: &str,
    test: Option<&PythonTest>,
    owner: &PythonOwner,
) -> bool {
    calls_owner(text, test, owner).unwrap_or(true)
}

/// None is a different oracle shape; false is a list operand without established
/// owner identity. Relation and per-assertion alignment consume the same fact.
pub(in crate::analysis::language::python) fn calls_owner(
    text: &str,
    test: Option<&PythonTest>,
    owner: &PythonOwner,
) -> Option<bool> {
    let asserted_callee = literal_callee(text)?;
    if matches!(
        owner.owner_kind,
        Some(crate::domain::OwnerKind::Method | crate::domain::OwnerKind::ClassMethod)
    ) {
        return Some(false);
    }
    Some(test.is_some_and(|test| {
        let bindings = &test.constant_rebinding;
        !bindings.assigns_attribute(&owner.name)
            && owner_module_callees(test, owner).iter().any(|callee| {
                !bindings.rebinds(callee.split('.').next().unwrap_or(callee))
                    && *callee == asserted_callee
            })
    }))
}
