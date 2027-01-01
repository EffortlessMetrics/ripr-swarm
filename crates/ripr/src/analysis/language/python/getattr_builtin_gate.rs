//! Whether `getattr` in a module is the builtin, for the same-class name
//! dispatch reading (#18358, #21643).
//!
//! The module-binding reading treats any dynamic namespace writer in the file
//! as able to replace any name. A write on a method's own object
//! (`setattr(self, key, value)`, `self.__dict__.update(..)`) reaches that
//! object's namespace, not the module's or the builtins', so those forms are
//! set aside before the reading runs. Every other writer still switches the
//! dispatch reading off for the file.

use super::module_constants::{
    ModuleBindingFacts, mentions_identifier, scope_binding_count, visit_exprs_in_statements,
    visit_statement_exprs, visit_statements, visit_statements_while, walk_expr,
};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};

/// The writer names a receiver form may spell.
const RECEIVER_WRITERS: [&str; 4] = ["setattr", "delattr", "vars", "locals"];

/// Names through which a module can hold the builtins or itself as a value.
const MODULE_HANDLES: [&str; 6] = [
    "builtins",
    "__builtins__",
    "__import__",
    "import_module",
    "modules",
    "__self__",
];

pub(super) fn getattr_is_the_builtin(source: &str, statements: &[Stmt]) -> bool {
    if ModuleBindingFacts::of(source, statements).unbound("getattr") {
        return true;
    }
    // A method can be handed the builtins module in place of an instance
    // (`Walker.configure(builtins, ..)`), and a function-level import or def
    // can make a writer name something else: a module that names the
    // builtins, imports by name, or binds a writer name at any depth is read
    // as before.
    if MODULE_HANDLES
        .iter()
        .any(|name| mentions_identifier(source, name))
        || binds_a_writer_name(statements)
    {
        return false;
    }
    let spans = receiver_write_spans(statements);
    if spans.is_empty() {
        return false;
    }
    let mut masked = source.as_bytes().to_vec();
    for (start, end) in spans {
        let Some(span) = masked.get_mut(start..end) else {
            return false;
        };
        if !span
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            return false;
        }
        span.fill(b'_');
    }
    let Ok(masked) = String::from_utf8(masked) else {
        return false;
    };
    // The set-aside calls must be the builtins themselves.
    let original = ModuleBindingFacts::of(source, statements);
    let facts = ModuleBindingFacts::of(&masked, statements);
    facts.unbound("getattr")
        && original.never_replaces(source, "getattr")
        && !assigns_a_namespace(statements)
        && RECEIVER_WRITERS
            .iter()
            .all(|writer| !original.binds_or_rebinds(writer))
}

/// Whether a statement at any depth replaces an object's whole namespace
/// (`x.__dict__ = other`). A write into one (`self.__dict__[key] = value`)
/// stays on that object.
fn assigns_a_namespace(statements: &[Stmt]) -> bool {
    fn names_dict(target: &Expr) -> bool {
        match target {
            Expr::Attribute(attribute) => attribute.attr.as_str() == "__dict__",
            Expr::Tuple(tuple) => tuple.elts.iter().any(names_dict),
            Expr::List(list) => list.elts.iter().any(names_dict),
            Expr::Starred(starred) => names_dict(&starred.value),
            _ => false,
        }
    }
    let mut assigned = false;
    visit_statements(statements, &mut |stmt| {
        assigned |= match stmt {
            Stmt::Assign(assign) => assign.targets.iter().any(names_dict),
            Stmt::AugAssign(assign) => names_dict(&assign.target),
            Stmt::AnnAssign(assign) => names_dict(&assign.target),
            Stmt::For(stmt) => names_dict(&stmt.target),
            Stmt::AsyncFor(stmt) => names_dict(&stmt.target),
            Stmt::With(stmt) => stmt
                .items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(names_dict)),
            Stmt::AsyncWith(stmt) => stmt
                .items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(names_dict)),
            _ => false,
        };
    });
    assigned
}

/// Whether a def, class or import at any depth binds a writer name.
fn binds_a_writer_name(statements: &[Stmt]) -> bool {
    let is_writer = |name: &str| RECEIVER_WRITERS.contains(&name);
    let mut bound = false;
    visit_statements(statements, &mut |stmt| {
        bound |= match stmt {
            Stmt::FunctionDef(function) => is_writer(function.name.as_str()),
            Stmt::AsyncFunctionDef(function) => is_writer(function.name.as_str()),
            Stmt::ClassDef(class) => is_writer(class.name.as_str()),
            Stmt::Import(import) => import
                .names
                .iter()
                .any(|alias| is_writer(alias.asname.as_ref().unwrap_or(&alias.name).as_str())),
            Stmt::ImportFrom(import) => import.names.iter().any(|alias| {
                alias.name.as_str() == "*"
                    || is_writer(alias.asname.as_ref().unwrap_or(&alias.name).as_str())
            }),
            _ => false,
        };
    });
    bound
}

/// Byte spans of the writer names in receiver forms: inside a method written
/// directly in a class body, on that method's first parameter.
fn receiver_write_spans(statements: &[Stmt]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    visit_statements(statements, &mut |stmt| {
        let Stmt::ClassDef(class) = stmt else {
            return;
        };
        for member in &class.body {
            let (args, body, decorators) = match member {
                Stmt::FunctionDef(function) => {
                    (&function.args, &function.body, &function.decorator_list)
                }
                Stmt::AsyncFunctionDef(function) => {
                    (&function.args, &function.body, &function.decorator_list)
                }
                _ => continue,
            };
            // A decorator can change what the first parameter receives
            // (`staticmethod`), so only an undecorated method is read.
            if !decorators.is_empty() {
                continue;
            }
            let Some(receiver) = args.posonlyargs.iter().chain(&args.args).next() else {
                continue;
            };
            let receiver = receiver.def.arg.as_str();
            if receiver_stays_the_parameter(args, body, receiver) {
                collect_receiver_writes(body, receiver, &mut spans);
            }
        }
    });
    spans
}

/// Whether `receiver` names the method's first parameter everywhere in its
/// own scope: no other parameter, binding, walrus, comprehension target or
/// lambda parameter of that name anywhere in the method.
fn receiver_stays_the_parameter(args: &ast::Arguments, body: &[Stmt], receiver: &str) -> bool {
    let named = |arg: &ast::Arg| arg.arg.as_str() == receiver;
    let parameters = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter(|arg| named(&arg.def))
        .count()
        + usize::from(args.vararg.as_deref().is_some_and(named))
        + usize::from(args.kwarg.as_deref().is_some_and(named));
    if parameters != 1 || scope_binding_count(body, receiver) != Some(0) {
        return false;
    }
    // A nested function can rebind the receiver through `nonlocal`.
    let mut declared = false;
    visit_statements(body, &mut |stmt| {
        declared |= match stmt {
            Stmt::Nonlocal(names) => names.names.iter().any(|name| name.as_str() == receiver),
            Stmt::Global(names) => names.names.iter().any(|name| name.as_str() == receiver),
            _ => false,
        };
    });
    if declared {
        return false;
    }
    let shadowed = std::cell::Cell::new(false);
    let see_target = |target: &Expr| {
        walk_expr(target, &mut |inner| {
            if matches!(inner, Expr::Name(name) if name.id.as_str() == receiver) {
                shadowed.set(true);
            }
        });
    };
    visit_exprs_in_statements(body, &mut |expr| {
        walk_expr(expr, &mut |inner| match inner {
            Expr::NamedExpr(named) => see_target(&named.target),
            Expr::ListComp(comp) => comp.generators.iter().for_each(|g| see_target(&g.target)),
            Expr::SetComp(comp) => comp.generators.iter().for_each(|g| see_target(&g.target)),
            Expr::DictComp(comp) => comp.generators.iter().for_each(|g| see_target(&g.target)),
            Expr::GeneratorExp(comp) => {
                comp.generators.iter().for_each(|g| see_target(&g.target));
            }
            Expr::Lambda(lambda) => {
                let args = &lambda.args;
                if args
                    .posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
                    .map(|arg| &arg.def)
                    .chain(args.vararg.as_deref())
                    .chain(args.kwarg.as_deref())
                    .any(named)
                {
                    shadowed.set(true);
                }
            }
            _ => {}
        });
    });
    !shadowed.get()
}

/// The receiver forms in the method's own statements; a nested function or
/// class is another scope and is not read.
fn collect_receiver_writes(body: &[Stmt], receiver: &str, spans: &mut Vec<(usize, usize)>) {
    let is_receiver =
        |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == receiver);
    visit_statements_while(body, &mut |stmt| {
        if matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        ) {
            return false;
        }
        visit_statement_exprs(stmt, &mut |expr| {
            walk_expr(expr, &mut |inner| match inner {
                Expr::Call(call) if call.keywords.is_empty() => {
                    let Expr::Name(func) = call.func.as_ref() else {
                        return;
                    };
                    let reads = match func.id.as_str() {
                        "setattr" | "delattr" => call.args.first().is_some_and(is_receiver),
                        "vars" => matches!(call.args.as_slice(), [only] if is_receiver(only)),
                        "locals" => call.args.is_empty(),
                        _ => false,
                    };
                    if reads {
                        spans.push((func.range.start().into(), func.range.end().into()));
                    }
                }
                Expr::Attribute(attribute)
                    if attribute.attr.as_str() == "__dict__" && is_receiver(&attribute.value) =>
                {
                    let end: usize = attribute.range().end().into();
                    spans.push((end.saturating_sub("__dict__".len()), end));
                }
                _ => {}
            });
        });
        true
    });
}
