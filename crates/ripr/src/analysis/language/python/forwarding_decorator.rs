//! A decorator whose wrapper forwards the call unchanged (#9619).
//!
//! `@logged def double(x): ...` calls `double(4)` through
//! `inner(*args)`, which runs a side effect and then `return fn(*args)`. The
//! decorated function's return value reaches the caller untouched, so a test
//! that asserts on `double(4)` observes an edit to the body the same way it
//! would without the decorator. Everything else a decorator can do (change
//! the arguments, swallow or retry the call, return something else, replace
//! the function, be rebound or come from another module) keeps the
//! `decorator_indirection` limit.
//!
//! The recognizer is deliberately narrow and reads only the owner's own file:
//! the decorator is a bare name defined once at module scope as
//! `def NAME(fn): [@functools.wraps(fn)] def inner(*args[, **kwargs]): <side
//! effects>; return fn(*args[, **kwargs])` followed by `return inner`.

use super::PythonOwner;
use super::module_constants::ModuleBindingFacts;
use super::source_facts::parse_module_result;
use super::static_limits::{has_identifier_boundary, is_simple_python_identifier};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Whether `decorator` is a workspace-local forwarding wrapper defined in
/// `owner_source`. An unparsable file, an empty source or any unfamiliar shape
/// is not forwarding (fail closed).
pub(super) fn is_forwarding_decorator(
    decorator: &str,
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    is_forwarding_decorator_in(decorator, !owner.class_path.is_empty(), owner_source)
}

/// [`is_forwarding_decorator`] for a function defined inside a class body
/// (`in_class`) or at module scope, from the source alone. Owner extraction
/// asks it for every decorated function of a file, so a file mentioning no
/// `def NAME(` of the decorator never parses.
pub(super) fn is_forwarding_decorator_in(
    decorator: &str,
    in_class: bool,
    owner_source: &str,
) -> bool {
    // `owner.decorators` names `@logged(arg)` as `logged`; the call form runs
    // the decorator with other arguments, so only the bare spelling counts
    // (`owner.unplain_decorators` also holds every locally defined name, so it
    // cannot tell the two apart). A
    // method's class body may bind the name too, which this module-level read
    // cannot see.
    if owner_source.is_empty()
        || !is_simple_python_identifier(decorator)
        || in_class
        || !owner_source.contains(&format!("def {decorator}("))
        || decorated_by_call(owner_source, decorator)
    {
        return false;
    }
    thread_local! {
        static MEMO: std::cell::RefCell<std::collections::HashMap<(u64, String), bool>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        owner_source.hash(&mut hasher);
        (hasher.finish(), decorator.to_string())
    };
    if let Some(known) = MEMO.with(|memo| memo.borrow().get(&key).copied()) {
        return known;
    }
    let forwarding = forwarding_definition_in(decorator, owner_source);
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() > 256 {
            memo.clear();
        }
        memo.insert(key, forwarding);
    });
    forwarding
}

/// Whether a dotted decorator spelling (`cache`, `functools.cache`) still
/// names what its import bound: the leading name is bound exactly once at
/// module scope of `source` and nothing can rebind it, and no later segment
/// is assigned as an attribute anywhere in the module (`functools.cache =
/// fake`). An unparsable source fails closed. An import-only read must pass
/// this before it treats the decorator as the stdlib one.
pub(super) fn module_name_bound_once(name: &str, source: &str) -> bool {
    thread_local! {
        static MEMO: std::cell::RefCell<std::collections::HashMap<(u64, String), bool>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut hasher);
        (hasher.finish(), name.to_string())
    };
    if let Some(known) = MEMO.with(|memo| memo.borrow().get(&key).copied()) {
        return known;
    }
    let bound = match parse_module_result(Path::new("<owner>"), source) {
        Ok(Mod::Module(module)) => {
            let facts = ModuleBindingFacts::of(source, &module.body);
            let mut segments = name.split('.');
            segments
                .next()
                .is_some_and(|leading| facts.bound_once(leading))
                && segments.all(|segment| !facts.may_assign_attribute(segment))
        }
        _ => false,
    };
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.len() > 256 {
            memo.clear();
        }
        memo.insert(key, bound);
    });
    bound
}

pub(super) fn forwarding_definition_in(decorator: &str, owner_source: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), owner_source) else {
        return false;
    };
    let facts = ModuleBindingFacts::of(owner_source, &module.body);
    if !facts.bound_once(decorator) {
        return false;
    }
    let Some(definition) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == decorator => Some(function),
        _ => None,
    }) else {
        return false;
    };
    let plain_functools = module.body.iter().any(|stmt| match stmt {
        Stmt::Import(import) => import
            .names
            .iter()
            .any(|alias| alias.name.as_str() == "functools" && alias.asname.is_none()),
        _ => false,
    }) && facts.bound_once("functools");
    forwards_unchanged(definition, owner_source, plain_functools)
}

/// Whether any decorator line in the file mentions `decorator` other than as
/// the whole bare expression `@name` (so `@name(...)`, `@(name)(...)`,
/// `@name.attr` and `@wrap(name)` all count). File-wide and lexical on
/// purpose: it is fail-closed and costs only credit.
pub(super) fn decorated_by_call(source: &str, decorator: &str) -> bool {
    source.lines().any(|line| {
        let Some(expression) = line.trim_start().strip_prefix('@') else {
            return false;
        };
        let expression = expression.split('#').next().unwrap_or("").trim();
        expression != decorator && mentions(expression, decorator)
    })
}

fn forwards_unchanged(
    definition: &ast::StmtFunctionDef,
    source: &str,
    plain_functools: bool,
) -> bool {
    let args = &definition.args;
    let [parameter] = args.args.as_slice() else {
        return false;
    };
    if !definition.decorator_list.is_empty()
        || !args.posonlyargs.is_empty()
        || !args.kwonlyargs.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || parameter.default.is_some()
    {
        return false;
    }
    let function = parameter.def.arg.as_str();
    if function.is_empty() {
        return false;
    }
    let mut body: Vec<&Stmt> = definition.body.iter().collect();
    if matches!(
        body.first(),
        Some(Stmt::Expr(expr)) if matches!(expr.value.as_ref(), Expr::Constant(_))
    ) {
        body.remove(0);
    }
    let [Stmt::FunctionDef(inner), Stmt::Return(returned)] = body.as_slice() else {
        return false;
    };
    let returns_inner = matches!(
        returned.value.as_deref(),
        Some(Expr::Name(name)) if name.id.as_str() == inner.name.as_str()
    );
    returns_inner && inner_forwards(inner, function, source, plain_functools)
}

fn inner_forwards(
    inner: &ast::StmtFunctionDef,
    function: &str,
    source: &str,
    plain_functools: bool,
) -> bool {
    let args = &inner.args;
    if !args.posonlyargs.is_empty()
        || !args.args.is_empty()
        || !args.kwonlyargs.is_empty()
        || inner.returns.is_some()
    {
        return false;
    }
    let Some(vararg) = args.vararg.as_ref().map(|arg| arg.arg.as_str()) else {
        return false;
    };
    let kwarg = args.kwarg.as_ref().map(|arg| arg.arg.as_str());
    // A wrapper name or parameter spelled like the wrapped function shadows it,
    // so `fn(*args)` would not reach the decorated owner.
    if inner.name.as_str() == function || vararg == function || kwarg == Some(function) {
        return false;
    }
    // `functools.wraps(fn)` only copies metadata; any other decorator may
    // replace the call.
    let wraps_ok = match inner.decorator_list.as_slice() {
        [] => true,
        [decorator] => plain_functools && is_wraps_of(decorator, function),
        _ => false,
    };
    if !wraps_ok {
        return false;
    }
    let Some((last, effects)) = inner.body.split_last() else {
        return false;
    };
    if !is_forwarding_return(last, function, vararg, kwarg) {
        return false;
    }
    effects.iter().all(|stmt| {
        let Stmt::Expr(expr) = stmt else {
            return false;
        };
        if !matches!(expr.value.as_ref(), Expr::Call(_)) {
            return false;
        }
        let text = source
            .get(usize::from(stmt.range().start())..usize::from(stmt.range().end()))
            .unwrap_or("");
        // A side effect may name the wrapped function (`fn.__name__`) but
        // never call it, and never touches the forwarded arguments.
        !text.is_empty()
            && !mentions(text, vararg)
            && kwarg.is_none_or(|name| !mentions(text, name))
            && !mentions(text, "yield")
            && !mentions(text, "await")
            && !mentions_other_than_safe_attribute(text, function)
    })
}

fn is_wraps_of(decorator: &Expr, function: &str) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    let receiver_is_functools =
        matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "functools");
    receiver_is_functools
        && attribute.attr.as_str() == "wraps"
        && call.keywords.is_empty()
        && matches!(
            call.args.as_slice(),
            [Expr::Name(name)] if name.id.as_str() == function
        )
}

/// `return fn(*args)` / `return fn(*args, **kwargs)` and nothing else.
fn is_forwarding_return(stmt: &Stmt, function: &str, vararg: &str, kwarg: Option<&str>) -> bool {
    let Stmt::Return(returned) = stmt else {
        return false;
    };
    let Some(Expr::Call(call)) = returned.value.as_deref() else {
        return false;
    };
    let calls_function =
        matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == function);
    let spreads_args = matches!(
        call.args.as_slice(),
        [Expr::Starred(starred)]
            if matches!(starred.value.as_ref(), Expr::Name(name) if name.id.as_str() == vararg)
    );
    let spreads_kwargs = match (kwarg, call.keywords.as_slice()) {
        (None, []) => true,
        (Some(expected), [keyword]) => {
            keyword.arg.is_none()
                && matches!(&keyword.value, Expr::Name(name) if name.id.as_str() == expected)
        }
        _ => false,
    };
    calls_function && spreads_args && spreads_kwargs
}

fn mentions(text: &str, identifier: &str) -> bool {
    text.match_indices(identifier)
        .any(|(idx, _)| has_identifier_boundary(text, idx, identifier.len()))
}

/// Whether `identifier` appears other than as the receiver of a plain read of
/// a metadata attribute. `fn.__call__(0)`, `fn.cache_clear()` and chained
/// access run or reset the wrapped function.
fn mentions_other_than_safe_attribute(text: &str, identifier: &str) -> bool {
    const SAFE: [&str; 4] = [".__name__", ".__qualname__", ".__module__", ".__doc__"];
    text.match_indices(identifier).any(|(idx, _)| {
        if !has_identifier_boundary(text, idx, identifier.len()) {
            return false;
        }
        let rest = &text[idx + identifier.len()..];
        !SAFE.iter().any(|attribute| {
            rest.strip_prefix(attribute).is_some_and(|after| {
                !after.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
                    && !matches!(after.trim_start().chars().next(), Some('(' | '.'))
            })
        })
    })
}

#[cfg(test)]
mod tests;
