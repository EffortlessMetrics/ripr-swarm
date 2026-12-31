//! Failures in the straight-line setup and eagerly evaluated arguments of a
//! direct owner call. Unknown values remain the responsibility of the usual
//! oracle and boundary readers.

use super::boundary::owner_call_names;
use super::no_behavior::{CallArgShape, analyze_call_args};
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest, expr_full_name};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Operator, Stmt};

pub(super) fn before_entry(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    test: &PythonTest,
) -> bool {
    if !test.body_text.contains(',') {
        return false;
    }
    let method = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    let names = owner_call_names(owner, test, method);
    let Ok(ast::Mod::Module(module)) = parse_module_result(&test.file, &test.body_text) else {
        return false;
    };
    let body = match module.body.as_slice() {
        [Stmt::FunctionDef(f)] => &f.body,
        [Stmt::AsyncFunctionDef(f)] => &f.body,
        _ => return false,
    };
    let name_fails = |name: &str, called: bool| {
        let scope = &test.constant_rebinding;
        let noncallable = called
            && !scope.names.iter().any(|n| n == name)
            && !scope.implicit_reach
            && !scope.assigns_attribute(name)
            && scope
                .noncallable_literals
                .binary_search_by(|n| n.as_str().cmp(name))
                .is_ok();
        !scope.opaque
            && !scope.module_opaque
            && (noncallable
                || (!scope.rebinds(name)
                    && !scope.module_bound.iter().any(|bound| bound == name)
                    && !builtin(name)))
    };
    let rejects = |call: &ast::ExprCall| {
        owner.owner_kind == Some(OwnerKind::Function)
            && owner.decorators.is_empty()
            && binding_mismatch(owner, call)
            && owner_source.is_some_and(|source| has_fixed_signature(owner, source))
    };
    let mut setup_failed = false;
    for statement in body {
        let value = match statement {
            Stmt::Assign(s) => s.value.as_ref(),
            Stmt::AnnAssign(s) => {
                let Some(value) = s.value.as_deref() else {
                    continue;
                };
                value
            }
            Stmt::Assert(s) => s.test.as_ref(),
            Stmt::Expr(s) => s.value.as_ref(),
            Stmt::Import(_) | Stmt::ImportFrom(_) | Stmt::Pass(_) => continue,
            // In a branch, a loop, a handler or deferred code, failure of a
            // syntactic call does not establish that the whole test fails.
            _ => break,
        };
        if failed_call(value, &names, method, setup_failed, &name_fails, &rejects) {
            return true;
        }
        setup_failed |= evaluation_fails(value, &name_fails);
    }
    false
}

fn failed_call(
    expr: &Expr,
    names: &[String],
    method: bool,
    setup_failed: bool,
    name_fails: &impl Fn(&str, bool) -> bool,
    rejects: &impl Fn(&ast::ExprCall) -> bool,
) -> bool {
    let child = |e: &Expr| failed_call(e, names, method, setup_failed, name_fails, rejects);
    match expr {
        Expr::Call(c) => {
            let owner = if method {
                matches!(c.func.as_ref(), Expr::Attribute(a) if names.iter().any(|n| n == a.attr.as_str()))
            } else {
                expr_full_name(&c.func).is_some_and(|name| names.contains(&name))
            };
            (owner
                && c.args.len() + c.keywords.len() > 1
                && (setup_failed
                    || rejects(c)
                    || c.args
                        .iter()
                        .chain(c.keywords.iter().map(|kw| &kw.value))
                        .any(|e| evaluation_fails(e, name_fails))))
                || child(&c.func)
                || c.args.iter().any(child)
                || c.keywords.iter().any(|kw| child(&kw.value))
        }
        Expr::Compare(c) => child(&c.left) || c.comparators.first().is_some_and(child),
        Expr::Attribute(a) => child(&a.value),
        Expr::Await(a) => child(&a.value),
        Expr::Subscript(s) => child(&s.value) || child(&s.slice),
        Expr::BinOp(b) => child(&b.left) || child(&b.right),
        Expr::UnaryOp(u) => child(&u.operand),
        _ => false,
    }
}

// The parameter inventory omits *args and **kwargs. Only a parsed, fixed
// signature can establish that a positional or keyword slot is invalid.
fn has_fixed_signature(owner: &PythonOwner, source: &str) -> bool {
    let Some(header) = source.lines().nth(owner.start_line.saturating_sub(1)) else {
        return false;
    };
    let stub = format!("{}\n    pass\n", header.trim_start());
    let Ok(ast::Mod::Module(m)) = parse_module_result(&owner.file, &stub) else {
        return false;
    };
    let args = match m.body.as_slice() {
        [Stmt::FunctionDef(f)] if f.name.as_str() == owner.name => &f.args,
        [Stmt::AsyncFunctionDef(f)] if f.name.as_str() == owner.name => &f.args,
        _ => return false,
    };
    args.vararg.is_none() && args.kwarg.is_none()
}

fn binding_mismatch(owner: &PythonOwner, call: &ast::ExprCall) -> bool {
    if call.args.iter().any(|a| matches!(a, Expr::Starred(_)))
        || call.keywords.iter().any(|k| k.arg.is_none())
    {
        return false;
    }
    binding_mismatch_from_shape(owner, 0, &call_arg_shape(call))
}

fn call_arg_shape(call: &ast::ExprCall) -> CallArgShape {
    CallArgShape {
        positional_count: call.args.len(),
        keywords: call
            .keywords
            .iter()
            .filter_map(|keyword| keyword.arg.as_ref().map(|name| name.to_string()))
            .collect(),
    }
}

/// Whether literal argument-list text would raise `TypeError` at call time for
/// a function with a fixed signature (no `*args` / `**kwargs`). Fails open when
/// the arglist shape is ambiguous or the signature is not fixed.
pub(super) fn literal_arglist_binding_mismatch(
    owner: &PythonOwner,
    owner_source: Option<&str>,
    skip: usize,
    arglist: &str,
) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    let Some(shape) = analyze_call_args(arglist) else {
        return false;
    };
    if !has_fixed_signature(owner, source) {
        return false;
    }
    binding_mismatch_from_shape(owner, skip, &shape)
}

fn binding_mismatch_from_shape(owner: &PythonOwner, skip: usize, shape: &CallArgShape) -> bool {
    let params: Vec<_> = owner.parameters.iter().skip(skip).collect();
    let positional = shape.positional_count;
    if positional > params.iter().filter(|p| !p.keyword_only).count() {
        return true;
    }
    if shape.keywords.iter().any(|name| {
        !params
            .iter()
            .skip(positional)
            .any(|p| !p.positional_only && p.name == *name)
    }) {
        return true;
    }
    if params
        .iter()
        .skip(positional)
        .any(|p| p.default.is_none() && !shape.keywords.iter().any(|name| name == &p.name))
    {
        return true;
    }
    shape.keywords.iter().any(|name| {
        params
            .iter()
            .enumerate()
            .any(|(index, param)| param.name == *name && index < positional && !param.keyword_only)
    })
}

pub(super) fn evaluation_fails(expr: &Expr, name_fails: &impl Fn(&str, bool) -> bool) -> bool {
    let fails = |e: &Expr| evaluation_fails(e, name_fails);
    match expr {
        Expr::Name(n) => name_fails(n.id.as_str(), false),
        Expr::Attribute(a) => fails(&a.value),
        Expr::BinOp(b) => {
            fails(&b.left)
                || fails(&b.right)
                || (matches!(b.op, Operator::Div | Operator::FloorDiv | Operator::Mod)
                    && literal_is_zero(&b.left).is_some()
                    && literal_is_zero(&b.right) == Some(true))
        }
        Expr::UnaryOp(u) => fails(&u.operand),
        Expr::List(l) => l.elts.iter().any(fails),
        Expr::Tuple(t) => t.elts.iter().any(fails),
        Expr::Set(s) => s.elts.iter().any(|e| unhashable(e) || fails(e)),
        Expr::Dict(d) => {
            d.keys.iter().flatten().any(|k| unhashable(k) || fails(k)) || d.values.iter().any(fails)
        }
        Expr::Call(c) => {
            let callee_fails = match c.func.as_ref() {
                Expr::Name(n) => name_fails(n.id.as_str(), true),
                other => fails(other),
            };
            callee_fails || c.args.iter().any(fails) || c.keywords.iter().any(|kw| fails(&kw.value))
        }
        _ => false,
    }
}

fn literal_is_zero(expr: &Expr) -> Option<bool> {
    let Expr::Constant(c) = expr else { return None };
    match &c.value {
        Constant::Int(i) => Some(i == &0.into()),
        Constant::Float(f) => Some(*f == 0.0),
        _ => None,
    }
}

fn unhashable(expr: &Expr) -> bool {
    match expr {
        Expr::List(_) | Expr::Set(_) | Expr::Dict(_) => true,
        Expr::Tuple(t) => t.elts.iter().any(unhashable),
        _ => false,
    }
}

// Python may supply these names even when there is no lexical binding.
pub(super) fn builtin(name: &str) -> bool {
    name.starts_with("__")
        || super::exception_variant::builtin_exception_parent(name).is_some()
        || BUILTINS.split_ascii_whitespace().any(|word| word == name)
}

const BUILTINS: &str = "
    BaseException Ellipsis NotImplemented ExceptionGroup EnvironmentError IOError WindowsError _
    abs aiter all anext any ascii bin bool breakpoint bytearray bytes callable chr classmethod
    compile complex copyright credits delattr dict dir divmod enumerate eval exec exit filter
    float format frozenset getattr globals hasattr hash help hex id input int isinstance
    issubclass iter len license list locals map max memoryview min next object oct open ord pow
    print property quit range repr reversed round set setattr slice sorted staticmethod str sum
    super tuple type vars zip
";
