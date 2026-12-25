//! Same-class receiver-call facts for Python method owners.
//!
//! Collects `self.helper(` / `cls.helper(` and bound-method aliases
//! (`fn = self.helper` then `fn(`), also through a local bound to the
//! receiver's class (`cls = type(self)` then `cls.helper(`, #17472; instance
//! methods only, since `type(cls)` in a classmethod is the metaclass). Nested
//! functions and classes are not walked. `super()` and non-receiver attributes
//! are ignored.
//!
//! A name dispatch `getattr(self, "_visit_%s" % kind)` (also `"_visit_" +
//! kind`, `f"_visit_{kind}"` and `"_visit_{}".format(kind)`) whose result the
//! body calls, directly or through a local, is kept as a [`DispatchPattern`]:
//! the literal text around the one formatted slot. The bound-method default of
//! such a call (`getattr(self, .., self._error)`) is a callee. Every other
//! `getattr` is ignored (#18358, RIPR-SPEC-0201).

use rustpython_parser::ast::{self, Expr, Stmt};

/// Receiver used for same-class calls. `None` for `@staticmethod` and
/// free functions, which have no `self`/`cls` graph.
pub(super) fn method_receiver_name<'a>(
    parameters: &'a [super::PythonParameter],
    decorators: &[String],
) -> Option<&'a str> {
    if decorators
        .iter()
        .any(|decorator| decorator.ends_with("staticmethod"))
    {
        return None;
    }
    parameters.first().map(|parameter| parameter.name.as_str())
}

/// Whether a method's receiver is an instance: not a `@classmethod` (or a
/// `@staticmethod`, which has no receiver). For a classmethod, `type(cls)` is
/// the metaclass, not the class (#17472).
pub(super) fn receiver_is_instance(decorators: &[String]) -> bool {
    !decorators
        .iter()
        .any(|decorator| decorator.ends_with("classmethod") || decorator.ends_with("staticmethod"))
}

/// A same-class method-name dispatch: `getattr(self, prefix + x + suffix)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct DispatchPattern {
    pub(crate) prefix: String,
    pub(crate) suffix: String,
    /// The bound-method default, `getattr(self, .., self.m)`.
    pub(crate) default: Option<String>,
}

impl DispatchPattern {
    /// Whether the dispatch may return the method `name`: it is the default,
    /// or has the literal prefix and suffix with something between them. A
    /// `__name` is mangled by Python, so a built string never finds it.
    pub(crate) fn matches(&self, name: &str) -> bool {
        self.default.as_deref() == Some(name)
            || name.len() > self.prefix.len() + self.suffix.len()
                && !name.starts_with("__")
                && name.starts_with(&self.prefix)
                && name.ends_with(&self.suffix)
    }
}

/// Fewest ASCII letters or digits the literal prefix and suffix of a name
/// dispatch carry together: a bare `_` or `x_` fits too many methods.
const MIN_DISPATCH_LITERAL_CHARS: usize = 3;

/// What one receiver call may run.
#[derive(Clone)]
enum Callee {
    Method(String),
    Dispatch(DispatchPattern),
}

pub(super) fn same_class_callees_from_body(
    body: &[Stmt],
    receiver: Option<&str>,
    receiver_is_instance: bool,
) -> (Vec<String>, Vec<DispatchPattern>) {
    let Some(receiver) = receiver else {
        return (Vec::new(), Vec::new());
    };
    let mut aliases = Vec::new();
    collect_bound_method_aliases(body, receiver, &mut aliases);
    let mut callees = Vec::new();
    collect_receiver_calls(body, receiver, &aliases, &mut callees);
    // #17472: `cls = type(self)` or `cls = self.__class__` names the class, so
    // `cls._helper(..)` is a same-class call too (python-semver
    // `bump_prerelease` -> `_increment_prerelease`). Only a top-level
    // assignment of the method body is read. These facts only name a "may"
    // limitation, never credit. Only an instance receiver names its class
    // this way: for a `@classmethod`, `type(cls)` and `cls.__class__` are the
    // metaclass, whose methods are not the class's.
    let class_aliases = if receiver_is_instance {
        class_receiver_aliases(body, receiver)
    } else {
        Vec::new()
    };
    for class_alias in class_aliases {
        let mut alias_methods = Vec::new();
        collect_bound_method_aliases(body, &class_alias, &mut alias_methods);
        collect_receiver_calls(body, &class_alias, &alias_methods, &mut callees);
    }
    let mut methods = Vec::new();
    let mut patterns = Vec::new();
    for callee in callees {
        match callee {
            Callee::Method(method) => methods.push(method),
            Callee::Dispatch(pattern) => patterns.push(pattern),
        }
    }
    methods.sort();
    methods.dedup();
    patterns.sort();
    patterns.dedup();
    (methods, patterns)
}

/// What `getattr(receiver, <one-slot name>[, default])` may return. None for
/// any other expression. The default stays part of the dispatch, so whatever
/// refuses the dispatch refuses it too.
fn getattr_dispatch(expr: &Expr, receiver: &str) -> Option<Callee> {
    let Expr::Call(call) = expr else {
        return None;
    };
    if !matches!(call.func.as_ref(), Expr::Name(func) if func.id.as_str() == "getattr")
        || !call.keywords.is_empty()
    {
        return None;
    }
    let (target, name, default) = match call.args.as_slice() {
        [target, name] => (target, name, None),
        [target, name, default] => (target, name, Some(default)),
        _ => return None,
    };
    if !matches!(target, Expr::Name(target) if target.id.as_str() == receiver) {
        return None;
    }
    let mut pattern = dispatch_pattern(name)?;
    pattern.default = default.and_then(|default| receiver_attribute_name(default, receiver));
    Some(Callee::Dispatch(pattern))
}

fn dispatch_pattern(name: &Expr) -> Option<DispatchPattern> {
    let (prefix, suffix) = one_slot_name(name)?;
    let literal_chars = prefix
        .chars()
        .chain(suffix.chars())
        .filter(char::is_ascii_alphanumeric)
        .count();
    // A second slot or an escape left in either part (`%s`, `{`) fits no
    // method name, so it needs no check of its own.
    (!prefix.is_empty() && literal_chars >= MIN_DISPATCH_LITERAL_CHARS).then_some(DispatchPattern {
        prefix,
        suffix,
        default: None,
    })
}

fn string_constant(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => Some(text.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// The literal text before and after the one dynamic slot of a method-name
/// expression, or `None` when the expression is not a one-slot name.
fn one_slot_name(expr: &Expr) -> Option<(String, String)> {
    match expr {
        // "prefix" + kind
        Expr::BinOp(binop) if matches!(binop.op, ast::Operator::Add) => {
            if string_constant(&binop.right).is_some() {
                return None;
            }
            Some((string_constant(&binop.left)?.to_string(), String::new()))
        }
        // "prefix%ssuffix" % kind
        Expr::BinOp(binop) if matches!(binop.op, ast::Operator::Mod) => {
            // Two values for one `%s` raise before any lookup.
            if matches!(binop.right.as_ref(), Expr::Tuple(tuple) if tuple.elts.len() != 1) {
                return None;
            }
            split_one_slot(string_constant(&binop.left)?, "%s")
        }
        // f"prefix{kind}suffix". A conversion or format spec may change the
        // text of the slot (`!r` adds quotes).
        Expr::JoinedStr(joined) => {
            let mut prefix = String::new();
            let mut suffix = String::new();
            let mut slots = 0usize;
            for value in &joined.values {
                if let Some(text) = string_constant(value) {
                    if slots == 0 {
                        prefix.push_str(text);
                    } else {
                        suffix.push_str(text);
                    }
                } else if matches!(value, Expr::FormattedValue(slot)
                    if slot.format_spec.is_none() && slot.conversion == ast::ConversionFlag::None)
                {
                    slots += 1;
                } else {
                    return None;
                }
            }
            (slots == 1).then_some((prefix, suffix))
        }
        // "prefix{}suffix".format(kind)
        Expr::Call(call) => {
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            if attribute.attr.as_str() != "format"
                || call.args.len() != 1
                || !call.keywords.is_empty()
            {
                return None;
            }
            split_one_slot(string_constant(&attribute.value)?, "{}")
        }
        _ => None,
    }
}

fn split_one_slot(template: &str, slot: &str) -> Option<(String, String)> {
    let (prefix, suffix) = template.split_once(slot)?;
    Some((prefix.to_string(), suffix.to_string()))
}

/// Local names a top-level statement binds to the receiver's class:
/// `name = type(receiver)` or `name = receiver.__class__` (#17472).
fn class_receiver_aliases(body: &[Stmt], receiver: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    for stmt in body {
        let (target, value) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Name(target)] => (target, assign.value.as_ref()),
                _ => continue,
            },
            Stmt::AnnAssign(assign) if assign.simple => {
                match (assign.target.as_ref(), assign.value.as_deref()) {
                    (Expr::Name(target), Some(value)) => (target, value),
                    _ => continue,
                }
            }
            _ => continue,
        };
        let names_class = match value {
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Name(func) if func.id.as_str() == "type")
                    && call.keywords.is_empty()
                    && matches!(call.args.as_slice(), [Expr::Name(arg)] if arg.id.as_str() == receiver)
            }
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == "__class__"
                    && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver)
            }
            _ => false,
        };
        let name = target.id.as_str();
        if names_class && name != receiver && !aliases.iter().any(|alias| alias == name) {
            aliases.push(name.to_string());
        }
    }
    aliases
}

fn collect_bound_method_aliases(
    body: &[Stmt],
    receiver: &str,
    aliases: &mut Vec<(String, Callee)>,
) {
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Assign(assign) => {
                if let [Expr::Name(target)] = assign.targets.as_slice() {
                    push_alias(target.id.as_str(), &assign.value, receiver, aliases);
                }
            }
            Stmt::AnnAssign(assign) if assign.simple => {
                if let Expr::Name(target) = assign.target.as_ref()
                    && let Some(value) = assign.value.as_deref()
                {
                    push_alias(target.id.as_str(), value, receiver, aliases);
                }
            }
            Stmt::If(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases)
            }
            Stmt::For(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases)
            }
            Stmt::AsyncFor(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases)
            }
            Stmt::While(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases)
            }
            Stmt::With(stmt) => collect_bound_method_aliases(&stmt.body, receiver, aliases),
            Stmt::AsyncWith(stmt) => collect_bound_method_aliases(&stmt.body, receiver, aliases),
            Stmt::Try(stmt) => collect_aliases_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                aliases,
            ),
            Stmt::TryStar(stmt) => collect_aliases_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                aliases,
            ),
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    collect_bound_method_aliases(&case.body, receiver, aliases);
                }
            }
            _ => {}
        }
    }
}

/// Records what `name = value` lets a later `name(` call run.
fn push_alias(name: &str, value: &Expr, receiver: &str, aliases: &mut Vec<(String, Callee)>) {
    let bound = getattr_dispatch(value, receiver)
        .or_else(|| receiver_attribute_name(value, receiver).map(Callee::Method));
    aliases.extend(bound.map(|callee| (name.to_string(), callee)));
}

fn collect_aliases_in_branches(
    branches: &[&[Stmt]],
    receiver: &str,
    aliases: &mut Vec<(String, Callee)>,
) {
    for body in branches {
        collect_bound_method_aliases(body, receiver, aliases);
    }
}

fn collect_aliases_in_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    receiver: &str,
    aliases: &mut Vec<(String, Callee)>,
) {
    collect_bound_method_aliases(body, receiver, aliases);
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_bound_method_aliases(&handler.body, receiver, aliases);
    }
    collect_bound_method_aliases(orelse, receiver, aliases);
    collect_bound_method_aliases(finalbody, receiver, aliases);
}

fn collect_receiver_calls(
    body: &[Stmt],
    receiver: &str,
    aliases: &[(String, Callee)],
    callees: &mut Vec<Callee>,
) {
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::If(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, aliases, callees);
                collect_calls_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases, callees);
            }
            Stmt::For(stmt) => {
                collect_calls_from_expr(&stmt.iter, receiver, aliases, callees);
                collect_calls_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases, callees);
            }
            Stmt::AsyncFor(stmt) => {
                collect_calls_from_expr(&stmt.iter, receiver, aliases, callees);
                collect_calls_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases, callees);
            }
            Stmt::While(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, aliases, callees);
                collect_calls_in_branches(&[&stmt.body, &stmt.orelse], receiver, aliases, callees);
            }
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    collect_calls_from_expr(&item.context_expr, receiver, aliases, callees);
                }
                collect_receiver_calls(&stmt.body, receiver, aliases, callees);
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    collect_calls_from_expr(&item.context_expr, receiver, aliases, callees);
                }
                collect_receiver_calls(&stmt.body, receiver, aliases, callees);
            }
            Stmt::Try(stmt) => collect_calls_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                aliases,
                callees,
            ),
            Stmt::TryStar(stmt) => collect_calls_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                aliases,
                callees,
            ),
            Stmt::Match(stmt) => {
                collect_calls_from_expr(&stmt.subject, receiver, aliases, callees);
                for case in &stmt.cases {
                    collect_receiver_calls(&case.body, receiver, aliases, callees);
                }
            }
            Stmt::Assign(stmt) => collect_calls_from_expr(&stmt.value, receiver, aliases, callees),
            Stmt::AnnAssign(stmt) => {
                if let Some(value) = stmt.value.as_deref() {
                    collect_calls_from_expr(value, receiver, aliases, callees);
                }
            }
            Stmt::AugAssign(stmt) => {
                collect_calls_from_expr(&stmt.value, receiver, aliases, callees);
            }
            Stmt::Return(stmt) => {
                if let Some(value) = stmt.value.as_deref() {
                    collect_calls_from_expr(value, receiver, aliases, callees);
                }
            }
            Stmt::Expr(stmt) => collect_calls_from_expr(&stmt.value, receiver, aliases, callees),
            Stmt::Raise(stmt) => {
                if let Some(exc) = stmt.exc.as_deref() {
                    collect_calls_from_expr(exc, receiver, aliases, callees);
                }
            }
            Stmt::Assert(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, aliases, callees);
                if let Some(msg) = stmt.msg.as_deref() {
                    collect_calls_from_expr(msg, receiver, aliases, callees);
                }
            }
            _ => {}
        }
    }
}

fn collect_calls_in_branches(
    branches: &[&[Stmt]],
    receiver: &str,
    aliases: &[(String, Callee)],
    callees: &mut Vec<Callee>,
) {
    for body in branches {
        collect_receiver_calls(body, receiver, aliases, callees);
    }
}

fn collect_calls_in_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    receiver: &str,
    aliases: &[(String, Callee)],
    callees: &mut Vec<Callee>,
) {
    collect_receiver_calls(body, receiver, aliases, callees);
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_receiver_calls(&handler.body, receiver, aliases, callees);
    }
    collect_receiver_calls(orelse, receiver, aliases, callees);
    collect_receiver_calls(finalbody, receiver, aliases, callees);
}

fn collect_calls_from_expr(
    expr: &Expr,
    receiver: &str,
    aliases: &[(String, Callee)],
    callees: &mut Vec<Callee>,
) {
    match expr {
        Expr::Call(call) => {
            if let Some(method) = receiver_attribute_name(call.func.as_ref(), receiver) {
                callees.push(Callee::Method(method));
            } else if let Expr::Name(name) = call.func.as_ref() {
                for (alias, callee) in aliases {
                    if alias == name.id.as_str() {
                        callees.push(callee.clone());
                    }
                }
            } else {
                // `getattr(self, "_do_%s" % kind)(..)`.
                callees.extend(getattr_dispatch(&call.func, receiver));
            }
            collect_calls_from_expr(call.func.as_ref(), receiver, aliases, callees);
            for arg in &call.args {
                collect_calls_from_expr(arg, receiver, aliases, callees);
            }
            for keyword in &call.keywords {
                collect_calls_from_expr(&keyword.value, receiver, aliases, callees);
            }
        }
        Expr::Attribute(attribute) => {
            collect_calls_from_expr(&attribute.value, receiver, aliases, callees);
        }
        Expr::UnaryOp(unary) => collect_calls_from_expr(&unary.operand, receiver, aliases, callees),
        Expr::BinOp(binop) => {
            collect_calls_from_expr(&binop.left, receiver, aliases, callees);
            collect_calls_from_expr(&binop.right, receiver, aliases, callees);
        }
        Expr::BoolOp(boolop) => {
            for value in &boolop.values {
                collect_calls_from_expr(value, receiver, aliases, callees);
            }
        }
        Expr::Compare(compare) => {
            collect_calls_from_expr(&compare.left, receiver, aliases, callees);
            for comparator in &compare.comparators {
                collect_calls_from_expr(comparator, receiver, aliases, callees);
            }
        }
        Expr::IfExp(ifexp) => {
            collect_calls_from_expr(&ifexp.test, receiver, aliases, callees);
            collect_calls_from_expr(&ifexp.body, receiver, aliases, callees);
            collect_calls_from_expr(&ifexp.orelse, receiver, aliases, callees);
        }
        Expr::List(list) => {
            for elt in &list.elts {
                collect_calls_from_expr(elt, receiver, aliases, callees);
            }
        }
        Expr::Tuple(tuple) => {
            for elt in &tuple.elts {
                collect_calls_from_expr(elt, receiver, aliases, callees);
            }
        }
        Expr::Set(set) => {
            for elt in &set.elts {
                collect_calls_from_expr(elt, receiver, aliases, callees);
            }
        }
        Expr::Dict(dict) => {
            for key in dict.keys.iter().flatten() {
                collect_calls_from_expr(key, receiver, aliases, callees);
            }
            for value in &dict.values {
                collect_calls_from_expr(value, receiver, aliases, callees);
            }
        }
        Expr::Subscript(sub) => {
            collect_calls_from_expr(&sub.value, receiver, aliases, callees);
            collect_calls_from_expr(&sub.slice, receiver, aliases, callees);
        }
        Expr::Starred(starred) => {
            collect_calls_from_expr(&starred.value, receiver, aliases, callees)
        }
        Expr::Await(await_expr) => {
            collect_calls_from_expr(&await_expr.value, receiver, aliases, callees);
        }
        Expr::Yield(yield_expr) => {
            if let Some(value) = yield_expr.value.as_deref() {
                collect_calls_from_expr(value, receiver, aliases, callees);
            }
        }
        Expr::YieldFrom(yield_expr) => {
            collect_calls_from_expr(&yield_expr.value, receiver, aliases, callees);
        }
        Expr::ListComp(comp) => collect_calls_from_expr(&comp.elt, receiver, aliases, callees),
        Expr::SetComp(comp) => collect_calls_from_expr(&comp.elt, receiver, aliases, callees),
        Expr::GeneratorExp(comp) => collect_calls_from_expr(&comp.elt, receiver, aliases, callees),
        Expr::DictComp(comp) => {
            collect_calls_from_expr(&comp.key, receiver, aliases, callees);
            collect_calls_from_expr(&comp.value, receiver, aliases, callees);
        }
        // Nested functions are skipped at the statement level; lambdas are the
        // expression equivalent and must not contribute `self.` edges.
        Expr::Lambda(_) => {}
        Expr::NamedExpr(named) => collect_calls_from_expr(&named.value, receiver, aliases, callees),
        Expr::FormattedValue(formatted) => {
            collect_calls_from_expr(&formatted.value, receiver, aliases, callees);
        }
        Expr::JoinedStr(joined) => {
            for value in &joined.values {
                collect_calls_from_expr(value, receiver, aliases, callees);
            }
        }
        _ => {}
    }
}

fn receiver_attribute_name(expr: &Expr, receiver: &str) -> Option<String> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    let Expr::Name(name) = attribute.value.as_ref() else {
        return None;
    };
    (name.id.as_str() == receiver).then(|| attribute.attr.to_string())
}
