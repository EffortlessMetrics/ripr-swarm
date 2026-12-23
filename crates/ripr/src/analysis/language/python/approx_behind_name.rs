//! `pytest.approx(..., rel=` / `abs=...)` written behind a name (#17967).
//!
//! Rule 21 reads an explicit band from the assertion text. When the whole
//! `approx` call is bound to a local, a module constant, a parametrize row,
//! an import alias or a one-line helper, the band is still explicit but no
//! longer appears in the `assert` line; this pass finds it so the comparison
//! abstains or evaluates like an inline `approx`.

use super::approx_band::parse_expression;
use super::module_constants::{PythonModuleConstant, module_stable_names};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start, text_for_range};
use super::static_limits::approx_call_has_band;
use super::test_local_literal::{test_local_value, test_module_constant};
use super::value_helpers::PythonValueHelper;
use super::{PythonAssertion, PythonImport, PythonTest};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::path::Path;

/// Whether the selected assertion compares through an explicit `approx` band
/// that does not appear literally in its gate text.
pub(super) fn assertion_compares_through_explicit_approx_band(
    test: &PythonTest,
    assertion: &PythonAssertion,
) -> bool {
    if approx_call_has_band(&assertion.gate_text) {
        return false;
    }
    let Ok(expr) = parse_assertion_comparison(&assertion.gate_text) else {
        return false;
    };
    let Expr::Compare(compare) = expr else {
        return false;
    };
    let call_offset = owner_call_offset(test, assertion);
    compare
        .comparators
        .iter()
        .chain(std::iter::once(compare.left.as_ref()))
        .any(|side| resolve_bound_approx_source(side, test, call_offset).is_some())
}

/// Module-scope names bound once to an explicit `pytest.approx` band (#17967).
pub(super) fn module_approx_band_constants(
    source: &SourceText<'_>,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> Vec<PythonModuleConstant> {
    let stable = module_stable_names(source, statements);
    stable
        .values
        .into_iter()
        .filter_map(|binding| {
            let text = text_for_range(source, binding.value.range());
            let expr = parse_expression(text.trim())?;
            explicit_pytest_approx_call_module(&expr, imports).then(|| PythonModuleConstant {
                name: binding.name.to_string(),
                value: text.trim().to_string(),
                line: line_for_range_start(source, binding.value.range()),
            })
        })
        .collect()
}

/// Resolve a comparison operand to a `pytest.approx(...)` call with an
/// explicit band, for bounded band evaluation (#13723).
pub(super) fn resolve_explicit_pytest_approx_expression(
    expr: &Expr,
    test: &PythonTest,
    call_offset: usize,
) -> Option<Expr> {
    if let Expr::Call(call) = expr {
        if explicit_pytest_approx_call(expr, test) {
            return Some(expr.clone());
        }
        if let Some(name) = call.func.as_ref().name_id() {
            let source = helper_explicit_approx_source(name, call, test, call_offset)?;
            return parse_expression(&source)
                .filter(|parsed| explicit_pytest_approx_call(parsed, test));
        }
    }
    if let Expr::Name(_) = expr {
        let source = resolve_bound_approx_source(expr, test, call_offset)?;
        return parse_expression(&source)
            .filter(|parsed| explicit_pytest_approx_call(parsed, test));
    }
    None
}

fn resolve_bound_approx_source(
    side: &Expr,
    test: &PythonTest,
    call_offset: usize,
) -> Option<String> {
    match side {
        Expr::Name(name) => resolve_name_binding(test, name.id.as_str(), call_offset),
        Expr::Call(call) => {
            if explicit_pytest_approx_call(side, test) {
                return Some(format_approx_call(call));
            }
            let name = call.func.as_ref().name_id()?;
            helper_explicit_approx_source(name, call, test, call_offset)
        }
        _ => None,
    }
}

fn resolve_name_binding(test: &PythonTest, name: &str, call_offset: usize) -> Option<String> {
    if let Some(value) = test_module_constant(test, name) {
        return validated_approx_source(&value, test);
    }
    if let Some(value) = test_module_approx_band(test, name) {
        return validated_approx_source(&value, test);
    }
    if let Some(value) = test_local_approx_binding(test, name, call_offset) {
        return validated_approx_source(&value, test);
    }
    parametrize_binding(test, name)
}

fn test_local_approx_binding(test: &PythonTest, name: &str, call_offset: usize) -> Option<String> {
    test_local_value(test, name, call_offset, |text| {
        let expr = parse_expression(text)?;
        explicit_pytest_approx_call(&expr, test).then(|| text.to_string())
    })
}

fn test_module_approx_band(test: &PythonTest, name: &str) -> Option<String> {
    // Stable module-scope `WANT = pytest.approx(..., abs=)` is decided during
    // extraction (`module_approx_band_constants`); the test body must not bind
    // the name and must not rebind it locally.
    let rebinding = &test.constant_rebinding;
    if !super::static_limits::is_simple_python_identifier(name) || rebinding.rebinds(name) {
        return None;
    }
    if !super::test_local_literal::body_never_binds(test, name) {
        return None;
    }
    rebinding
        .module_approx_bands
        .iter()
        .find(|constant| constant.name == name)
        .map(|constant| constant.value.clone())
}

fn validated_approx_source(source: &str, test: &PythonTest) -> Option<String> {
    let expr = parse_expression(source.trim())?;
    explicit_pytest_approx_call(&expr, test).then(|| source.trim().to_string())
}

fn parametrize_binding(test: &PythonTest, name: &str) -> Option<String> {
    if !test.direct_parametrized.iter().any(|arg| arg == name) {
        return None;
    }
    let cases = test.parametrize.as_ref()?;
    if !cases.binds(name) {
        return None;
    }
    let values: Vec<&String> = cases.cases.iter().filter_map(|row| row.get(name)).collect();
    if values.is_empty() {
        return None;
    }
    if !values
        .iter()
        .all(|value| validated_approx_source(value, test).is_some())
    {
        return None;
    }
    let first = values[0].trim();
    if values.iter().any(|value| value.trim() != first) {
        return None;
    }
    Some(first.to_string())
}

/// Whether a recorded value helper's straight-line body returns an explicit
/// `pytest.approx` band (#17967). Used to narrow admission's local-name
/// heuristic without exempting unrelated value helpers.
pub(super) fn value_helper_returns_explicit_approx_band(
    helper: &PythonValueHelper,
    test: &PythonTest,
) -> bool {
    helper_return(helper)
        .is_some_and(|(_, return_expr)| explicit_pytest_approx_call(&return_expr, test))
}

fn helper_explicit_approx_source(
    helper: &str,
    call: &ast::ExprCall,
    test: &PythonTest,
    call_offset: usize,
) -> Option<String> {
    if test.constant_rebinding.rebinds(helper) {
        return None;
    }
    if test_local_value(test, helper, call_offset, |_| Some(String::new())).is_some() {
        return None;
    }
    let helper_def = test
        .value_helpers
        .iter()
        .find(|candidate| candidate.name == helper)?;
    expand_helper_approx(helper_def, call, test)
}

fn expand_helper_approx(
    helper: &PythonValueHelper,
    call: &ast::ExprCall,
    test: &PythonTest,
) -> Option<String> {
    let (_, return_expr) = helper_return(helper)?;
    if !explicit_pytest_approx_call(&return_expr, test) {
        return None;
    }
    let Expr::Call(approx_call) = &return_expr else {
        return None;
    };
    if call.args.len() != 1 || !call.keywords.is_empty() {
        return None;
    }
    let actual = scalar_argument_source(call.args.first()?)?;
    let callee = approx_callee_source(&approx_call.func)?;
    let mut parts = vec![actual];
    for argument in approx_call.args.iter().skip(1) {
        parts.push(scalar_argument_source(argument)?);
    }
    for keyword in &approx_call.keywords {
        let name = keyword.arg.as_ref()?.as_str();
        parts.push(format!(
            "{name}={}",
            scalar_argument_source(&keyword.value)?
        ));
    }
    let source = format!("{callee}({})", parts.join(", "));
    if explicit_pytest_approx_call(&return_expr, test) {
        return Some(source);
    }
    validated_approx_source(&source, test)
}

fn approx_callee_source(func: &Expr) -> Option<String> {
    match func {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            let root = approx_callee_source(attribute.value.as_ref())?;
            Some(format!("{root}.{}", attribute.attr))
        }
        _ => None,
    }
}

fn helper_return(helper: &PythonValueHelper) -> Option<(Vec<String>, Expr)> {
    let module = parse_module_result(Path::new("<helper>"), &helper.body_text).ok()?;
    let ast::Mod::Module(module) = module else {
        return None;
    };
    let (params, body) = if let Some(function) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) => Some(function),
        _ => None,
    }) {
        let params: Vec<String> = function
            .args
            .args
            .iter()
            .map(|arg| arg.def.arg.to_string())
            .collect();
        (params, function.body.as_slice())
    } else {
        let params: Vec<String> = helper
            .local_names
            .iter()
            .filter(|name| *name != "self")
            .take(1)
            .cloned()
            .collect();
        (params, module.body.as_slice())
    };
    if params.len() != 1 {
        return None;
    }
    let return_expr = body.iter().find_map(|stmt| match stmt {
        Stmt::Return(ret) => ret.value.clone(),
        _ => None,
    })?;
    let Expr::Call(call) = return_expr.as_ref() else {
        return None;
    };
    if !matches!(
        call.args.first(),
        Some(Expr::Name(arg)) if arg.id.as_str() == params[0]
    ) {
        return None;
    }
    Some((params, *return_expr))
}

fn scalar_argument_source(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(value) => Some(value.to_string()),
            ast::Constant::Float(value) => Some(value.to_string()),
            _ => None,
        },
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            scalar_argument_source(&unary.operand).map(|inner| format!("-{inner}"))
        }
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

fn parse_assertion_comparison(gate_text: &str) -> Result<Expr, ()> {
    let trimmed = gate_text.trim();
    let expr_text = trimmed.strip_prefix("assert").ok_or(())?.trim_start();
    parse_expression(expr_text).ok_or(())
}

fn owner_call_offset(test: &PythonTest, assertion: &PythonAssertion) -> usize {
    test.body_text
        .find(assertion.gate_text.trim())
        .unwrap_or(test.body_text.len())
}

fn explicit_pytest_approx_call(expr: &Expr, test: &PythonTest) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    super::approx_band::resolves_pytest_approx_callee(&call.func, test)
        && approx_call_has_band(&format_approx_call(call))
}

fn explicit_pytest_approx_call_module(expr: &Expr, imports: &[PythonImport]) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    resolves_pytest_approx_callee_module(&call.func, imports)
        && approx_call_has_band(&format_approx_call(call))
}

fn resolves_pytest_approx_callee_module(func: &Expr, imports: &[PythonImport]) -> bool {
    match func {
        Expr::Name(name) => {
            let alias = name.id.as_str();
            if alias == "approx" {
                return pytest_approx_import(imports, "approx", "pytest", "approx");
            }
            imports
                .iter()
                .rev()
                .find(|import| import.alias == alias)
                .is_some_and(|import| {
                    import.source_module == "pytest" && import.imported == "approx"
                })
        }
        Expr::Attribute(attribute) if attribute.attr.as_str() == "approx" => {
            if let Expr::Name(root) = attribute.value.as_ref() {
                let alias = root.id.as_str();
                if alias == "pytest" {
                    return pytest_approx_import(imports, "pytest", "", "pytest");
                }
                return imports
                    .iter()
                    .rev()
                    .find(|import| import.alias == alias)
                    .is_some_and(|import| {
                        import.imported == "pytest" && import.source_module.is_empty()
                    });
            }
            false
        }
        _ => false,
    }
}

fn pytest_approx_import(
    imports: &[PythonImport],
    alias: &str,
    source_module: &str,
    imported: &str,
) -> bool {
    imports
        .iter()
        .rev()
        .find(|import| import.alias == alias)
        .is_some_and(|import| import.source_module == source_module && import.imported == imported)
}

fn format_approx_call(call: &ast::ExprCall) -> String {
    let mut pieces = Vec::new();
    for argument in &call.args {
        if let Some(text) = scalar_argument_source(argument) {
            pieces.push(text);
        }
    }
    for keyword in &call.keywords {
        if let (Some(name), Some(value)) =
            (keyword.arg.as_ref(), scalar_argument_source(&keyword.value))
        {
            pieces.push(format!("{name}={value}"));
        }
    }
    format!("pytest.approx({})", pieces.join(", "))
}

trait NameId {
    fn name_id(&self) -> Option<&str>;
}

impl NameId for Expr {
    fn name_id(&self) -> Option<&str> {
        match self {
            Expr::Name(name) => Some(name.id.as_str()),
            _ => None,
        }
    }
}
