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

pub(super) mod nested_class;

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
/// dispatch carry together: a bare `_` or `x_` fits too many methods. Two
/// admits the standard `do_` and `on_` handler prefixes (#21643).
const MIN_DISPATCH_LITERAL_CHARS: usize = 2;

/// What one receiver call may run.
/// A local bound to something the body may call: its name, what it may run
/// and the source offset where the binding ends.
type Alias = (String, Callee, usize);

/// A local bound once to a one-slot method name (`name = "visit_" + kind`):
/// its name, the literal prefix and suffix, and the source offset where the
/// binding ends (#21643).
type NameSlot = (String, (String, String), usize);

#[derive(Clone)]
enum Callee {
    Method(String),
    Dispatch(DispatchPattern),
}

pub(super) fn same_class_callees_from_body(
    body: &[Stmt],
    receiver: Option<&str>,
    receiver_is_instance: bool,
    parameter_names: &[&str],
) -> (Vec<String>, Vec<DispatchPattern>) {
    let Some(receiver) = receiver else {
        return (Vec::new(), Vec::new());
    };
    let slots = name_slots(body, receiver, parameter_names);
    let slots = slots.as_slice();
    let mut aliases = Vec::new();
    collect_bound_method_aliases(body, receiver, slots, &mut aliases);
    retain_sole_dispatch_aliases(&mut aliases, body, parameter_names, receiver, slots);
    let mut callees = Vec::new();
    collect_receiver_calls(body, receiver, slots, &aliases, &mut callees);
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
        collect_bound_method_aliases(body, &class_alias, slots, &mut alias_methods);
        retain_sole_dispatch_aliases(
            &mut alias_methods,
            body,
            parameter_names,
            &class_alias,
            slots,
        );
        let mut through_class = Vec::new();
        collect_receiver_calls(
            body,
            &class_alias,
            slots,
            &alias_methods,
            &mut through_class,
        );
        // A class local bound more than once may name another class when the
        // lookup runs, so a dispatch through it is not read.
        if !super::module_constants::scope_binds_once(body, &class_alias)
            || parameter_names.contains(&class_alias.as_str())
            || walrus_targets(body).contains(&class_alias)
        {
            through_class.retain(|callee| !matches!(callee, Callee::Dispatch(_)));
        }
        callees.extend(through_class);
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

/// #18358 review: a local holds a dispatch lookup only when that assignment
/// is the one binding of its name in the method. A parameter, a second
/// assignment, a loop or `with` target of the same name may hold something
/// else when the call runs, and a prefix relates every fitting method, so the
/// lookup is dropped instead of guessed.
///
/// #21643: the lookup also stays when every other binding of the name is a
/// fallback to a method of the same receiver, in one of the two written
/// shapes [`dispatch_with_fallbacks`] reads.
fn retain_sole_dispatch_aliases(
    aliases: &mut Vec<Alias>,
    body: &[Stmt],
    parameter_names: &[&str],
    receiver: &str,
    slots: &[NameSlot],
) {
    let walrus_targets = walrus_targets(body);
    let test_lookups = branch_test_lookups(body, receiver, slots);
    aliases.retain(|(name, callee, _)| {
        if !matches!(callee, Callee::Dispatch(_)) {
            return true;
        }
        if parameter_names.contains(&name.as_str()) {
            return false;
        }
        let walruses = walrus_targets.iter().filter(|bound| *bound == name).count();
        if walruses == 0 {
            return super::module_constants::scope_binds_once(body, name)
                || dispatch_with_fallbacks(body, name, receiver, slots);
        }
        // #21643: `if (led := getattr(self, ..)) is not None:` is the one
        // binding of the name, by the one walrus that names it.
        // The scope walk does not enumerate walrus targets: counted here.
        walruses == 1
            && test_lookups.iter().filter(|bound| *bound == name).count() == 1
            && super::module_constants::scope_binding_count_beside_walruses(body, name) == Some(0)
    });
}

/// The lookup a branch test binds: `name := getattr(receiver, ..)` as the
/// whole test of an `if`, or compared there with `is None` / `is not None`.
fn branch_test_lookup(test: &Expr) -> Option<(&str, &Expr)> {
    let named = match test {
        Expr::NamedExpr(named) => named,
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::Is | ast::CmpOp::IsNot])
                && matches!(compare.comparators.as_slice(), [Expr::Constant(constant)]
                    if matches!(constant.value, ast::Constant::None)) =>
        {
            match compare.left.as_ref() {
                Expr::NamedExpr(named) => named,
                _ => return None,
            }
        }
        _ => return None,
    };
    match named.target.as_ref() {
        Expr::Name(target) => Some((target.id.as_str(), named.value.as_ref())),
        _ => None,
    }
}

/// The names bound by a [`branch_test_lookup`] of a dispatch in the method's
/// own statements, once per occurrence.
fn branch_test_lookups(body: &[Stmt], receiver: &str, slots: &[NameSlot]) -> Vec<String> {
    let mut names = Vec::new();
    super::module_constants::visit_statements_while(body, &mut |stmt| {
        if let Stmt::If(branch) = stmt
            && let Some((name, value)) = branch_test_lookup(&branch.test)
            && matches!(
                getattr_dispatch(value, receiver, slots),
                Some(Callee::Dispatch(_))
            )
        {
            names.push(name.to_string());
        }
        !matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        )
    });
    names
}

/// The value of `name = value` when `stmt` is that plain assignment.
fn assigned_to<'a>(stmt: &'a Stmt, name: &str) -> Option<&'a Expr> {
    match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [Expr::Name(target)] if target.id.as_str() == name => Some(assign.value.as_ref()),
            _ => None,
        },
        _ => None,
    }
}

/// `name is None` or `not name`: the test under which a fallback is bound.
fn tests_name_is_missing(test: &Expr, name: &str) -> bool {
    let names = |expr: &Expr| matches!(expr, Expr::Name(found) if found.id.as_str() == name);
    match test {
        Expr::UnaryOp(unary) => matches!(unary.op, ast::UnaryOp::Not) && names(&unary.operand),
        Expr::Compare(compare) => {
            names(&compare.left)
                && matches!(compare.ops.as_slice(), [ast::CmpOp::Is])
                && matches!(compare.comparators.as_slice(), [Expr::Constant(constant)]
                    if matches!(constant.value, ast::Constant::None))
        }
        _ => false,
    }
}

/// Whether `name` holds a dispatch lookup with only same-receiver fallbacks
/// (#21643): one top-level `name = getattr(receiver, ..)`, and every other
/// binding of the name in the method is `name = receiver.method` written
/// directly under a later top-level `if name is None:` / `if not name:`, or
/// the lookup is the statement of a top-level `try` whose handlers bind the
/// fallback. Any other binding of the name, anywhere, refuses.
fn dispatch_with_fallbacks(body: &[Stmt], name: &str, receiver: &str, slots: &[NameSlot]) -> bool {
    let Some(total) = super::module_constants::scope_binding_count(body, name) else {
        return false;
    };
    let is_fallback = |stmt: &Stmt| {
        assigned_to(stmt, name)
            .is_some_and(|value| receiver_attribute_name(value, receiver).is_some())
    };
    let is_lookup = |stmt: &Stmt| {
        assigned_to(stmt, name)
            .is_some_and(|value| getattr_dispatch(value, receiver, slots).is_some())
    };
    let mut lookup_seen = false;
    let mut read = 0usize;
    for stmt in body {
        match stmt {
            Stmt::If(branch) if lookup_seen && tests_name_is_missing(&branch.test, name) => {
                read += branch.body.iter().filter(|stmt| is_fallback(stmt)).count();
            }
            Stmt::Try(attempt) if !lookup_seen => {
                if attempt.body.iter().filter(|stmt| is_lookup(stmt)).count() == 1 {
                    lookup_seen = true;
                    read += 1;
                    for handler in &attempt.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        read += handler.body.iter().filter(|stmt| is_fallback(stmt)).count();
                    }
                }
            }
            _ if is_lookup(stmt) => {
                if lookup_seen {
                    return false;
                }
                lookup_seen = true;
                read += 1;
            }
            _ => {}
        }
    }
    lookup_seen && read == total
}

/// Locals bound exactly once, by a plain assignment, to a one-slot method
/// name. A parameter, a walrus target, the receiver or a second binding of
/// the name is not read: the name may then hold another string at the lookup.
fn name_slots(body: &[Stmt], receiver: &str, parameter_names: &[&str]) -> Vec<NameSlot> {
    use rustpython_parser::ast::Ranged;
    let mut slots = Vec::new();
    // A nested function or class binds its own names: not this scope's.
    super::module_constants::visit_statements_while(body, &mut |stmt| {
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(target)] = assign.targets.as_slice()
            && let Some(pattern) = dispatch_pattern(&assign.value)
        {
            slots.push((
                target.id.to_string(),
                (pattern.prefix, pattern.suffix),
                usize::from(assign.value.range().end()),
            ));
        }
        !matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        )
    });
    let walrus_targets = walrus_targets(body);
    let comprehension_targets = comprehension_targets(body);
    slots.retain(|(name, _, _)| {
        name != receiver
            && !parameter_names.contains(&name.as_str())
            && !walrus_targets.contains(name)
            && !comprehension_targets.contains(name)
            && super::module_constants::scope_binds_once(body, name)
    });
    slots
}

/// Every name a comprehension anywhere in `body` binds as a target: inside
/// that comprehension the name is the target, not the method's local.
fn comprehension_targets(body: &[Stmt]) -> Vec<String> {
    let mut targets = Vec::new();
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        super::module_constants::walk_expr(expr, &mut |inner| {
            let generators = match inner {
                Expr::ListComp(comp) => &comp.generators,
                Expr::SetComp(comp) => &comp.generators,
                Expr::DictComp(comp) => &comp.generators,
                Expr::GeneratorExp(comp) => &comp.generators,
                _ => return,
            };
            for generator in generators {
                super::module_constants::walk_expr(&generator.target, &mut |target| {
                    if let Expr::Name(name) = target {
                        targets.push(name.id.to_string());
                    }
                });
            }
        });
    });
    targets
}

/// Every name a walrus binds anywhere in `body`. `scope_binds_once` counts a
/// walrus only where it is a statement or a branch test; one inside any other
/// expression, a lambda default included, rebinds the name as well.
fn walrus_targets(body: &[Stmt]) -> Vec<String> {
    let mut targets = Vec::new();
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        collect_walrus_target(expr, &mut targets);
    });
    // The shared walk does not enter an `except` clause's type expression.
    super::module_constants::visit_statements(body, &mut |stmt| {
        let handlers = match stmt {
            Stmt::Try(attempt) => &attempt.handlers,
            Stmt::TryStar(attempt) => &attempt.handlers,
            _ => return,
        };
        for ast::ExceptHandler::ExceptHandler(handler) in handlers {
            if let Some(kind) = handler.type_.as_deref() {
                super::module_constants::walk_expr(kind, &mut |expr| {
                    collect_walrus_target(expr, &mut targets);
                });
            }
        }
    });
    targets
}

/// Whether a walrus anywhere in `body` binds `name`, read from the syntax
/// tree: a line break or a comment between the name and `:=` hides it from a
/// text scan.
pub(super) fn walrus_binds(body: &[Stmt], name: &str) -> bool {
    walrus_targets(body).iter().any(|bound| bound == name)
}

fn collect_walrus_target(expr: &Expr, targets: &mut Vec<String>) {
    match expr {
        Expr::NamedExpr(named) => {
            if let Expr::Name(target) = named.target.as_ref() {
                targets.push(target.id.to_string());
            }
        }
        // The shared walk enters a lambda's body, not its defaults.
        Expr::Lambda(lambda) => {
            super::module_constants::walk_arguments(&lambda.args, &mut |default| {
                collect_walrus_target(default, targets);
            });
        }
        _ => {}
    }
}

/// What `getattr(receiver, <one-slot name>[, default])` may return. None for
/// any other expression. The default stays part of the dispatch, so whatever
/// refuses the dispatch refuses it too.
fn getattr_dispatch(expr: &Expr, receiver: &str, slots: &[NameSlot]) -> Option<Callee> {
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
    let mut pattern = match name {
        // `name = "visit_" + kind` above the lookup (#21643).
        Expr::Name(local) => slots
            .iter()
            .find(|(slot, _, bound_at)| {
                slot == local.id.as_str() && usize::from(call.range.start()) >= *bound_at
            })
            .map(|(_, (prefix, suffix), _)| DispatchPattern {
                prefix: prefix.clone(),
                suffix: suffix.clone(),
                default: None,
            })?,
        _ => dispatch_pattern(name)?,
    };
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
            // A constant slot names one method, not every method of the prefix.
            if string_constant(&binop.right).is_some() {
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
                    if slot.format_spec.is_none()
                        && slot.conversion == ast::ConversionFlag::None
                        && string_constant(&slot.value).is_none())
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

/// Sorted names the body calls as `super().name(...)` or
/// `super(Class, self).name(...)` (#21252). A call in a nested function counts,
/// as the reading feeds a reach-only relation.
pub(super) fn super_callees_from_body(body: &[Stmt]) -> Vec<String> {
    let mut callees = Vec::new();
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Expr::Attribute(attribute) = call.func.as_ref()
            && let Expr::Call(parent) = attribute.value.as_ref()
            && matches!(parent.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super")
        {
            callees.push(attribute.attr.to_string());
        }
    });
    callees.sort();
    callees.dedup();
    callees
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
    slots: &[NameSlot],
    aliases: &mut Vec<Alias>,
) {
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Assign(assign) => {
                if let [Expr::Name(target)] = assign.targets.as_slice() {
                    push_alias(target.id.as_str(), &assign.value, receiver, slots, aliases);
                }
            }
            Stmt::AnnAssign(assign) if assign.simple => {
                if let Expr::Name(target) = assign.target.as_ref()
                    && let Some(value) = assign.value.as_deref()
                {
                    push_alias(target.id.as_str(), value, receiver, slots, aliases);
                }
            }
            Stmt::If(stmt) => {
                if let Some((name, value)) = branch_test_lookup(&stmt.test)
                    && matches!(
                        getattr_dispatch(value, receiver, slots),
                        Some(Callee::Dispatch(_))
                    )
                {
                    push_alias(name, value, receiver, slots, aliases);
                }
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, slots, aliases)
            }
            Stmt::For(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, slots, aliases)
            }
            Stmt::AsyncFor(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, slots, aliases)
            }
            Stmt::While(stmt) => {
                collect_aliases_in_branches(&[&stmt.body, &stmt.orelse], receiver, slots, aliases)
            }
            Stmt::With(stmt) => collect_bound_method_aliases(&stmt.body, receiver, slots, aliases),
            Stmt::AsyncWith(stmt) => {
                collect_bound_method_aliases(&stmt.body, receiver, slots, aliases)
            }
            Stmt::Try(stmt) => collect_aliases_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                slots,
                aliases,
            ),
            Stmt::TryStar(stmt) => collect_aliases_in_try(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                receiver,
                slots,
                aliases,
            ),
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    collect_bound_method_aliases(&case.body, receiver, slots, aliases);
                }
            }
            _ => {}
        }
    }
}

/// Records what `name = value` lets a later `name(` call run.
fn push_alias(
    name: &str,
    value: &Expr,
    receiver: &str,
    slots: &[NameSlot],
    aliases: &mut Vec<Alias>,
) {
    use rustpython_parser::ast::Ranged;
    let bound_at = usize::from(value.range().end());
    let read = |operand: &Expr| {
        getattr_dispatch(operand, receiver, slots)
            .or_else(|| receiver_attribute_name(operand, receiver).map(Callee::Method))
    };
    let Expr::BoolOp(boolop) = value else {
        aliases.extend(read(value).map(|callee| (name.to_string(), callee, bound_at)));
        return;
    };
    if !matches!(boolop.op, ast::BoolOp::Or) {
        return;
    }
    // `getattr(self, .., None) or self.generic`: Python evaluates the operands
    // in order and stops at the first truthy one. A bound method is truthy and
    // a lookup returns a method, raises or returns its default, so only a
    // lookup whose default is the literal `None` lets a later operand bind.
    // An operand this cannot read may be truthy too, so one anywhere leaves
    // the whole value unread.
    let mut bound = Vec::new();
    for operand in &boolop.values {
        let Some(callee) = read(operand) else {
            return;
        };
        let is_last = matches!(callee, Callee::Method(_))
            || matches!(operand, Expr::Call(call) if !call.args.get(2).is_some_and(
                |default| matches!(default, Expr::Constant(constant) if constant.value.is_none())
            ));
        bound.push((name.to_string(), callee, bound_at));
        if is_last {
            break;
        }
    }
    aliases.extend(bound);
}

/// The aliases a comprehension's element can still see: a comprehension
/// target of the same name shadows the method's local inside it.
fn aliases_outside_targets(generators: &[ast::Comprehension], aliases: &[Alias]) -> Vec<Alias> {
    let mut targets = Vec::new();
    for generator in generators {
        super::module_constants::walk_expr(&generator.target, &mut |expr| {
            if let Expr::Name(name) = expr {
                targets.push(name.id.to_string());
            }
        });
    }
    aliases
        .iter()
        .filter(|(name, _, _)| !targets.contains(name))
        .cloned()
        .collect()
}

fn collect_aliases_in_branches(
    branches: &[&[Stmt]],
    receiver: &str,
    slots: &[NameSlot],
    aliases: &mut Vec<Alias>,
) {
    for body in branches {
        collect_bound_method_aliases(body, receiver, slots, aliases);
    }
}

fn collect_aliases_in_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    receiver: &str,
    slots: &[NameSlot],
    aliases: &mut Vec<Alias>,
) {
    collect_bound_method_aliases(body, receiver, slots, aliases);
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_bound_method_aliases(&handler.body, receiver, slots, aliases);
    }
    collect_bound_method_aliases(orelse, receiver, slots, aliases);
    collect_bound_method_aliases(finalbody, receiver, slots, aliases);
}

fn collect_receiver_calls(
    body: &[Stmt],
    receiver: &str,
    slots: &[NameSlot],
    aliases: &[Alias],
    callees: &mut Vec<Callee>,
) {
    for stmt in body {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::If(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, slots, aliases, callees);
                collect_calls_in_branches(
                    &[&stmt.body, &stmt.orelse],
                    receiver,
                    slots,
                    aliases,
                    callees,
                );
            }
            Stmt::For(stmt) => {
                collect_calls_from_expr(&stmt.iter, receiver, slots, aliases, callees);
                collect_calls_in_branches(
                    &[&stmt.body, &stmt.orelse],
                    receiver,
                    slots,
                    aliases,
                    callees,
                );
            }
            Stmt::AsyncFor(stmt) => {
                collect_calls_from_expr(&stmt.iter, receiver, slots, aliases, callees);
                collect_calls_in_branches(
                    &[&stmt.body, &stmt.orelse],
                    receiver,
                    slots,
                    aliases,
                    callees,
                );
            }
            Stmt::While(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, slots, aliases, callees);
                collect_calls_in_branches(
                    &[&stmt.body, &stmt.orelse],
                    receiver,
                    slots,
                    aliases,
                    callees,
                );
            }
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    collect_calls_from_expr(&item.context_expr, receiver, slots, aliases, callees);
                }
                collect_receiver_calls(&stmt.body, receiver, slots, aliases, callees);
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    collect_calls_from_expr(&item.context_expr, receiver, slots, aliases, callees);
                }
                collect_receiver_calls(&stmt.body, receiver, slots, aliases, callees);
            }
            Stmt::Try(stmt) => collect_calls_in_try(
                &stmt.body,
                &stmt.handlers,
                [&stmt.orelse, &stmt.finalbody],
                receiver,
                slots,
                aliases,
                callees,
            ),
            Stmt::TryStar(stmt) => collect_calls_in_try(
                &stmt.body,
                &stmt.handlers,
                [&stmt.orelse, &stmt.finalbody],
                receiver,
                slots,
                aliases,
                callees,
            ),
            Stmt::Match(stmt) => {
                collect_calls_from_expr(&stmt.subject, receiver, slots, aliases, callees);
                for case in &stmt.cases {
                    collect_receiver_calls(&case.body, receiver, slots, aliases, callees);
                }
            }
            Stmt::Assign(stmt) => {
                collect_calls_from_expr(&stmt.value, receiver, slots, aliases, callees)
            }
            Stmt::AnnAssign(stmt) => {
                if let Some(value) = stmt.value.as_deref() {
                    collect_calls_from_expr(value, receiver, slots, aliases, callees);
                }
            }
            Stmt::AugAssign(stmt) => {
                collect_calls_from_expr(&stmt.value, receiver, slots, aliases, callees);
            }
            Stmt::Return(stmt) => {
                if let Some(value) = stmt.value.as_deref() {
                    collect_calls_from_expr(value, receiver, slots, aliases, callees);
                }
            }
            Stmt::Expr(stmt) => {
                collect_calls_from_expr(&stmt.value, receiver, slots, aliases, callees)
            }
            Stmt::Raise(stmt) => {
                if let Some(exc) = stmt.exc.as_deref() {
                    collect_calls_from_expr(exc, receiver, slots, aliases, callees);
                }
            }
            Stmt::Assert(stmt) => {
                collect_calls_from_expr(&stmt.test, receiver, slots, aliases, callees);
                if let Some(msg) = stmt.msg.as_deref() {
                    collect_calls_from_expr(msg, receiver, slots, aliases, callees);
                }
            }
            _ => {}
        }
    }
}

fn collect_calls_in_branches(
    branches: &[&[Stmt]],
    receiver: &str,
    slots: &[NameSlot],
    aliases: &[Alias],
    callees: &mut Vec<Callee>,
) {
    for body in branches {
        collect_receiver_calls(body, receiver, slots, aliases, callees);
    }
}

fn collect_calls_in_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    tails: [&[Stmt]; 2],
    receiver: &str,
    slots: &[NameSlot],
    aliases: &[Alias],
    callees: &mut Vec<Callee>,
) {
    collect_receiver_calls(body, receiver, slots, aliases, callees);
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_receiver_calls(&handler.body, receiver, slots, aliases, callees);
    }
    for tail in tails {
        collect_receiver_calls(tail, receiver, slots, aliases, callees);
    }
}

fn collect_calls_from_expr(
    expr: &Expr,
    receiver: &str,
    slots: &[NameSlot],
    aliases: &[Alias],
    callees: &mut Vec<Callee>,
) {
    match expr {
        Expr::Call(call) => {
            if let Some(method) = receiver_attribute_name(call.func.as_ref(), receiver) {
                callees.push(Callee::Method(method));
            } else if let Expr::Name(name) = call.func.as_ref() {
                for (alias, callee, bound_at) in aliases {
                    // A dispatch lookup counts only for a call written after
                    // it; a bound-method alias keeps its earlier reading.
                    let after_binding = !matches!(callee, Callee::Dispatch(_))
                        || usize::from(call.range.start()) >= *bound_at;
                    if alias == name.id.as_str() && after_binding {
                        callees.push(callee.clone());
                    }
                }
            } else {
                // `getattr(self, "_do_%s" % kind)(..)`.
                callees.extend(getattr_dispatch(&call.func, receiver, slots));
            }
            collect_calls_from_expr(call.func.as_ref(), receiver, slots, aliases, callees);
            for arg in &call.args {
                collect_calls_from_expr(arg, receiver, slots, aliases, callees);
            }
            for keyword in &call.keywords {
                collect_calls_from_expr(&keyword.value, receiver, slots, aliases, callees);
            }
        }
        Expr::Attribute(attribute) => {
            collect_calls_from_expr(&attribute.value, receiver, slots, aliases, callees);
        }
        Expr::UnaryOp(unary) => {
            collect_calls_from_expr(&unary.operand, receiver, slots, aliases, callees)
        }
        Expr::BinOp(binop) => {
            collect_calls_from_expr(&binop.left, receiver, slots, aliases, callees);
            collect_calls_from_expr(&binop.right, receiver, slots, aliases, callees);
        }
        Expr::BoolOp(boolop) => {
            for value in &boolop.values {
                collect_calls_from_expr(value, receiver, slots, aliases, callees);
            }
        }
        Expr::Compare(compare) => {
            collect_calls_from_expr(&compare.left, receiver, slots, aliases, callees);
            for comparator in &compare.comparators {
                collect_calls_from_expr(comparator, receiver, slots, aliases, callees);
            }
        }
        Expr::IfExp(ifexp) => {
            collect_calls_from_expr(&ifexp.test, receiver, slots, aliases, callees);
            collect_calls_from_expr(&ifexp.body, receiver, slots, aliases, callees);
            collect_calls_from_expr(&ifexp.orelse, receiver, slots, aliases, callees);
        }
        Expr::List(list) => {
            for elt in &list.elts {
                collect_calls_from_expr(elt, receiver, slots, aliases, callees);
            }
        }
        Expr::Tuple(tuple) => {
            for elt in &tuple.elts {
                collect_calls_from_expr(elt, receiver, slots, aliases, callees);
            }
        }
        Expr::Set(set) => {
            for elt in &set.elts {
                collect_calls_from_expr(elt, receiver, slots, aliases, callees);
            }
        }
        Expr::Dict(dict) => {
            for key in dict.keys.iter().flatten() {
                collect_calls_from_expr(key, receiver, slots, aliases, callees);
            }
            for value in &dict.values {
                collect_calls_from_expr(value, receiver, slots, aliases, callees);
            }
        }
        Expr::Subscript(sub) => {
            collect_calls_from_expr(&sub.value, receiver, slots, aliases, callees);
            collect_calls_from_expr(&sub.slice, receiver, slots, aliases, callees);
        }
        Expr::Starred(starred) => {
            collect_calls_from_expr(&starred.value, receiver, slots, aliases, callees)
        }
        Expr::Await(await_expr) => {
            collect_calls_from_expr(&await_expr.value, receiver, slots, aliases, callees);
        }
        Expr::Yield(yield_expr) => {
            if let Some(value) = yield_expr.value.as_deref() {
                collect_calls_from_expr(value, receiver, slots, aliases, callees);
            }
        }
        Expr::YieldFrom(yield_expr) => {
            collect_calls_from_expr(&yield_expr.value, receiver, slots, aliases, callees);
        }
        Expr::ListComp(comp) => {
            let aliases = aliases_outside_targets(&comp.generators, aliases);
            collect_calls_from_expr(&comp.elt, receiver, slots, &aliases, callees);
        }
        Expr::SetComp(comp) => {
            let aliases = aliases_outside_targets(&comp.generators, aliases);
            collect_calls_from_expr(&comp.elt, receiver, slots, &aliases, callees);
        }
        Expr::GeneratorExp(comp) => {
            let aliases = aliases_outside_targets(&comp.generators, aliases);
            collect_calls_from_expr(&comp.elt, receiver, slots, &aliases, callees);
        }
        Expr::DictComp(comp) => {
            let aliases = aliases_outside_targets(&comp.generators, aliases);
            collect_calls_from_expr(&comp.key, receiver, slots, &aliases, callees);
            collect_calls_from_expr(&comp.value, receiver, slots, &aliases, callees);
        }
        // Nested functions are skipped at the statement level; lambdas are the
        // expression equivalent and must not contribute `self.` edges.
        Expr::Lambda(_) => {}
        Expr::NamedExpr(named) => {
            collect_calls_from_expr(&named.value, receiver, slots, aliases, callees)
        }
        Expr::FormattedValue(formatted) => {
            collect_calls_from_expr(&formatted.value, receiver, slots, aliases, callees);
        }
        Expr::JoinedStr(joined) => {
            for value in &joined.values {
                collect_calls_from_expr(value, receiver, slots, aliases, callees);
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
