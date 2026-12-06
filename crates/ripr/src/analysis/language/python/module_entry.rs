//! Reach-only evidence for a literal stdlib run_module invocation (#17248).
use super::PythonTest;
use super::module_constants::ModuleBindingFacts;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start, test_body};
use rustpython_parser::ast::{CmpOp, Constant, Expr, Mod, Ranged, Stmt};
use std::path::Path;

fn literal(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(node) => match &node.value {
            Constant::Str(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}

/// Admit just the module's final guard and its sole direct call. In particular
/// a run of the module gives no relation to an arbitrary line in a function.
pub(super) fn entry_lines(file: &Path, source: &str) -> Option<[usize; 2]> {
    if !source.contains("__main__") {
        return None;
    }
    let Mod::Module(module) = parse_module_result(file, source).ok()? else {
        return None;
    };
    let (Stmt::If(guard), prefix) = module.body.split_last()? else {
        return None;
    };
    let Expr::Compare(condition) = guard.test.as_ref() else {
        return None;
    };
    let [right] = condition.comparators.as_slice() else {
        return None;
    };
    let [Stmt::Expr(statement)] = guard.body.as_slice() else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    if !matches!(condition.left.as_ref(), Expr::Name(name) if name.id.as_str() == "__name__")
        || condition.ops.as_slice() != [CmpOp::Eq]
        || literal(right) != Some("__main__")
        || !guard.orelse.is_empty()
        || !call.args.is_empty()
        || !call.keywords.is_empty()
        || !prefix.iter().all(|stmt| {
            matches!(stmt, Stmt::FunctionDef(f) if f.decorator_list.is_empty())
                || matches!(stmt, Stmt::Expr(e) if literal(&e.value).is_some())
        })
        || !prefix
            .iter()
            .any(|stmt| matches!(stmt, Stmt::FunctionDef(f) if f.name == callee.id))
        || super::admission::module_header_effects(source, prefix, &[])
    {
        return None;
    }
    let bindings = ModuleBindingFacts::of(source, prefix);
    if !bindings.unbound("__name__") || !bindings.bound_once(callee.id.as_str()) {
        return None;
    }
    let text = SourceText::new(source);
    Some([
        line_for_range_start(&text, guard.range),
        line_for_range_start(&text, call.range),
    ])
}

fn runner_target(statement: &Stmt) -> Option<&str> {
    let Stmt::Expr(statement) = statement else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let Expr::Attribute(attr) = call.func.as_ref() else {
        return None;
    };
    let ([module], [keyword]) = (call.args.as_slice(), call.keywords.as_slice()) else {
        return None;
    };
    (matches!(attr.value.as_ref(), Expr::Name(name) if name.id.as_str() == "runpy")
        && attr.attr.as_str() == "run_module"
        && keyword
            .arg
            .as_ref()
            .is_some_and(|arg| arg.as_str() == "run_name")
        && literal(&keyword.value) == Some("__main__"))
    .then(|| literal(module))
    .flatten()
}

fn imported(test: &PythonTest, module: &str, name: &str) -> bool {
    let binding = &test.constant_rebinding;
    !binding.rebinds(name)
        && !binding.assigns_attribute(name)
        && binding.module_bound.iter().any(|bound| bound == name)
        && test
            .imports
            .iter()
            .any(|i| i.source_module == module && i.imported == name && i.alias == name)
}

/// The runner is the first statement, or the first statement in the witness's
/// stdout capture. Do not search dead branches or nested function bodies.
pub(super) fn test_target(test: &PythonTest) -> Option<String> {
    let bindings = &test.constant_rebinding;
    if !test.body_text.contains("run_module")
        || !test.activation_controls.is_empty()
        || !test.decorators.is_empty()
        || !test.fixtures.is_empty()
        || bindings.module_opaque
        || bindings.implicit_reach
        || bindings.header_reach
        || bindings.fixture_substitution
        || bindings.assigns_attribute("run_module")
        || !imported(test, "", "runpy")
    {
        return None;
    }
    let body = test_body(test)?;
    if let Some(module) = runner_target(body.first()?) {
        return Some(module.to_owned());
    }
    let [Stmt::Assign(setup), Stmt::With(capture), ..] = body.as_slice() else {
        return None;
    };
    let [Expr::Name(stream)] = setup.targets.as_slice() else {
        return None;
    };
    let [context] = capture.items.as_slice() else {
        return None;
    };
    let Expr::Call(redirect) = &context.context_expr else {
        return None;
    };
    let [Expr::Name(arg)] = redirect.args.as_slice() else {
        return None;
    };
    // These native spans only admit the two known setup calls. No arbitrary
    // context manager can suppress or replace execution of the runner.
    let range = setup.value.range();
    if test
        .body_text
        .get(usize::from(range.start())..usize::from(range.end()))
        != Some("io.StringIO()")
        || !imported(test, "", "io")
        || bindings.assigns_attribute("StringIO")
        || !imported(test, "contextlib", "redirect_stdout")
        || !matches!(redirect.func.as_ref(), Expr::Name(n) if n.id.as_str() == "redirect_stdout")
        || context.optional_vars.is_some()
        || !redirect.keywords.is_empty()
        || arg.id != stream.id
    {
        return None;
    }
    runner_target(capture.body.first()?).map(str::to_owned)
}
