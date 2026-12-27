//! Methods a class body defines or replaces in more than one place (#21803).
//!
//! `if tomli_w is not None: def to_toml(self): ...` binds a method like a
//! `def` written directly in the class. The owner walk only enumerated the
//! direct ones, so a changed line of the other kind fell to the class itself
//! and any test of any method of the class credited it. The same holds for a
//! `def` inside `with`, `match`, `for` or `while`.
//!
//! When another statement binds the name too, a test that calls it may run
//! that version. Such a definition is marked, and its findings abstain. One
//! case is readable: when every other version only raises, a test that needs a
//! result ran the version that works.
//!
//! Bindings run from top to bottom. A binding that always runs later replaces
//! the definition, and one that a later definition always overwrites is no
//! rival of it. `dump = decorator(dump)` wraps the method and replaces nothing.
//!
//! A `def` in a loop that also reads the function by name (`vars()[key] =
//! method`) and nested classes keep the class as their owner.

use super::module_constants::{visit_exprs_in_statements, walk_expr};
use rustpython_parser::ast::{self, Constant, Expr, ExprConstant, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// The methods of one class body that its blocks and rebindings touch.
#[derive(Default)]
pub(super) struct ConditionalMethods<'a> {
    /// `def` statements written inside a block, in source order.
    pub(super) nested: Vec<&'a Stmt>,
    /// Start offsets of the definitions, nested or direct, that another
    /// binding of the same name may replace.
    rivals: BTreeSet<usize>,
    /// Start offsets of the definitions that a later statement of the class
    /// body always replaces.
    replaced: BTreeSet<usize>,
    /// Start offsets of the definitions that some run of the class body skips.
    skippable: BTreeSet<usize>,
    /// The skippable ones whose name the other arm of the same `if` defines, so
    /// the finished class always has the method.
    always_named: BTreeSet<usize>,
}

impl ConditionalMethods<'_> {
    /// Whether another branch may supply the method instead of `definition`.
    pub(super) fn may_be_replaced(&self, definition: &Stmt) -> bool {
        self.rivals.contains(&usize::from(definition.start()))
    }

    /// Whether the finished class never holds `definition` under its name.
    pub(super) fn is_replaced(&self, definition: &Stmt) -> bool {
        self.replaced.contains(&usize::from(definition.start()))
    }

    /// Whether any of the three readings above and below holds.
    pub(super) fn marks(&self, definition: &Stmt) -> bool {
        self.may_be_replaced(definition)
            || self.is_replaced(definition)
            || self.may_be_skipped(definition)
    }

    /// Whether the class body may leave `definition` out.
    pub(super) fn may_be_skipped(&self, definition: &Stmt) -> bool {
        self.skippable.contains(&usize::from(definition.start()))
    }

    /// Whether the finished class may lack the name of `definition`, so that a
    /// base class or `__getattr__` answers for it.
    pub(super) fn may_be_absent(&self, definition: &Stmt) -> bool {
        self.may_be_skipped(definition)
            && !self.always_named.contains(&usize::from(definition.start()))
    }
}

/// One statement list of the class scope.
struct Branch<'a> {
    body: &'a [Stmt],
    parent: usize,
    /// The list this one runs with: itself for a branch that may not run, the
    /// parent's for a `with` body.
    scope: usize,
    looped: bool,
    /// Start of the `if` whose arm this is.
    arm_of: Option<usize>,
    /// The `else` of `if not TYPE_CHECKING`, which never runs.
    dead: bool,
}

/// What a binding puts under the name.
#[derive(Clone, Copy)]
enum Bound<'a> {
    Method {
        only_raises: bool,
        /// A decorator that may keep the function elsewhere (`@overload`,
        /// `@app.route(...)`).
        registered: bool,
    },
    Value(&'a Expr),
    /// An import, a loop target or a nested class.
    Other,
    /// `dump = None` or `del dump`, which no passing call of it survives.
    Nothing,
}

struct Binding<'a> {
    branch: usize,
    start: usize,
    bound: Bound<'a>,
}

/// Bindings by name and property part (`setter`, or empty for the name itself).
type Bindings<'a> = BTreeMap<(&'a str, &'a str), Vec<Binding<'a>>>;

/// `source` is the whole file, which may give `TYPE_CHECKING` a value of its own.
pub(super) fn conditional_methods<'a>(
    class_body: &'a [Stmt],
    source: &str,
) -> ConditionalMethods<'a> {
    let mut found = ConditionalMethods::default();
    let own_type_checking = class_body.iter().any(|stmt| {
        matches!(stmt, Stmt::Assign(assign)
            if assign.targets.iter().any(|target| is_name(target, "TYPE_CHECKING")))
    }) || rebinds_type_checking(source);
    let mut bindings: Bindings<'a> = Bindings::new();
    let mut read_names: Option<BTreeSet<String>> = None;
    let mut branches = vec![Branch {
        body: class_body,
        parent: 0,
        scope: 0,
        looped: false,
        arm_of: None,
        dead: false,
    }];
    let mut next = 0;
    while let Some(branch) = branches.get(next) {
        let (scope, looped, dead) = (branch.scope, branch.looped, branch.dead);
        let mut blocks: Vec<Branch<'a>> = Vec::new();
        let block = |body: &'a [Stmt]| Branch {
            body,
            parent: next,
            scope: usize::MAX,
            looped,
            arm_of: None,
            dead,
        };
        let always = |body: &'a [Stmt]| Branch {
            scope,
            ..block(body)
        };
        for stmt in branch.body {
            let start = usize::from(stmt.start());
            let mut bind = |name: &'a str, bound: Bound<'a>| {
                bindings.entry((name, "")).or_default().push(Binding {
                    branch: next,
                    start,
                    bound,
                });
            };
            match stmt {
                Stmt::FunctionDef(ast::StmtFunctionDef {
                    name,
                    decorator_list,
                    body,
                    ..
                })
                | Stmt::AsyncFunctionDef(ast::StmtAsyncFunctionDef {
                    name,
                    decorator_list,
                    body,
                    ..
                }) => {
                    if looped
                        && read_names
                            .get_or_insert_with(|| names_read(class_body))
                            .contains(name.as_str())
                    {
                        bind(name.as_str(), Bound::Other);
                        continue;
                    }
                    if next > 0 {
                        found.nested.push(stmt);
                    }
                    if scope > 0 {
                        found.skippable.insert(start);
                    }
                    let Some(part) = property_part(name.as_str(), decorator_list) else {
                        continue;
                    };
                    bindings
                        .entry((name.as_str(), part))
                        .or_default()
                        .push(Binding {
                            branch: next,
                            start,
                            bound: Bound::Method {
                                only_raises: only_raises(body),
                                registered: part.is_empty()
                                    && !decorator_list.iter().all(is_plain_decorator),
                            },
                        });
                }
                Stmt::Assign(assign) => {
                    for target in &assign.targets {
                        bind_target(target, Some(&assign.value), &mut bind);
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let Some(value) = &assign.value {
                        bind_target(&assign.target, Some(value), &mut bind);
                    }
                }
                Stmt::Delete(delete) => {
                    for target in &delete.targets {
                        if let Expr::Name(name) = target {
                            bind(name.id.as_str(), Bound::Nothing);
                        }
                    }
                }
                Stmt::ClassDef(class) => bind(class.name.as_str(), Bound::Other),
                Stmt::Import(ast::StmtImport { names, .. })
                | Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) => {
                    for alias in names {
                        let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                        bind(bound.as_str(), Bound::Other);
                    }
                }
                Stmt::If(conditional) => match type_checking(&conditional.test) {
                    Some(true) if !own_type_checking => blocks.push(always(&conditional.orelse)),
                    Some(false) if !own_type_checking => {
                        blocks.push(always(&conditional.body));
                        blocks.push(Branch {
                            dead: true,
                            ..block(&conditional.orelse)
                        });
                    }
                    _ => {
                        for arm in [&conditional.body, &conditional.orelse] {
                            blocks.push(Branch {
                                arm_of: Some(start),
                                ..block(arm)
                            });
                        }
                    }
                },
                Stmt::Try(ast::StmtTry {
                    body,
                    handlers,
                    orelse,
                    finalbody,
                    ..
                })
                | Stmt::TryStar(ast::StmtTryStar {
                    body,
                    handlers,
                    orelse,
                    finalbody,
                    ..
                }) => {
                    blocks.push(block(body));
                    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
                        blocks.push(block(&handler.body));
                    }
                    blocks.extend([block(orelse), block(finalbody)]);
                }
                Stmt::With(with) => {
                    for target in with.items.iter().filter_map(|i| i.optional_vars.as_ref()) {
                        bind_target(target, None, &mut bind);
                    }
                    blocks.push(always(&with.body));
                }
                Stmt::Match(choice) => {
                    blocks.extend(choice.cases.iter().map(|case| block(&case.body)));
                }
                Stmt::For(ast::StmtFor { body, orelse, .. })
                | Stmt::While(ast::StmtWhile { body, orelse, .. }) => {
                    if let Stmt::For(each) = stmt {
                        bind_target(&each.target, None, &mut bind);
                    }
                    blocks.push(Branch {
                        looped: true,
                        ..block(body)
                    });
                    blocks.push(block(orelse));
                }
                _ => {}
            }
        }
        for mut branch in blocks {
            if branch.scope == usize::MAX {
                branch.scope = branches.len();
            }
            branches.push(branch);
        }
        next += 1;
    }
    found.nested.sort_by_key(|stmt| stmt.start());
    for ((name, _), versions) in &bindings {
        if versions.len() > 1 {
            mark_versions(&mut found, name, versions, class_body, &branches);
        }
    }
    found
}

/// Marks each definition of one name that another binding may or does replace.
fn mark_versions(
    found: &mut ConditionalMethods<'_>,
    name: &str,
    versions: &[Binding<'_>],
    class_body: &[Stmt],
    branches: &[Branch<'_>],
) {
    let is_dead = |binding: &Binding<'_>| branches.get(binding.branch).is_some_and(|b| b.dead);
    // Whether `later` runs after `earlier` in every run that reaches `earlier`.
    let overwrites = |later: &Binding<'_>, earlier: &Binding<'_>| {
        later.start > earlier.start && runs_with(branches, later.branch, earlier.branch)
    };
    let holders = if versions.iter().any(|v| matches!(v.bound, Bound::Value(_))) {
        holders_of(name, class_body)
    } else {
        BTreeSet::new()
    };
    let arm_of = |binding: &Binding<'_>| branches.get(binding.branch).and_then(|b| b.arm_of);
    let deleted = versions
        .iter()
        .any(|version| matches!(version.bound, Bound::Nothing));
    for version in versions {
        let Bound::Method {
            only_raises: raises,
            registered,
        } = version.bound
        else {
            continue;
        };
        let (mut works, mut any) = (false, false);
        for other in versions {
            if other.start == version.start
                || is_dead(other)
                || overwrites(version, other)
                || matches!(other.bound, Bound::Value(value) if holds(value, &holders))
            {
                continue;
            }
            if !deleted
                && matches!(other.bound, Bound::Method { .. })
                && other.branch != version.branch
                && arm_of(version).is_some()
                && arm_of(other) == arm_of(version)
            {
                found.always_named.insert(version.start);
            }
            if overwrites(other, version) {
                // The function of `@overload def dump` or `@route(...) def
                // dump` is not reached through the name alone.
                if !(registered && matches!(other.bound, Bound::Method { .. })) {
                    found.replaced.insert(version.start);
                }
                continue;
            }
            match other.bound {
                Bound::Nothing => {
                    found.skippable.insert(version.start);
                }
                Bound::Method { only_raises, .. } => {
                    any = true;
                    works |= !only_raises;
                }
                Bound::Value(_) | Bound::Other => {
                    any = true;
                    works = true;
                }
            }
        }
        if works || (any && (raises || is_dead(version))) {
            found.rivals.insert(version.start);
        }
    }
}

/// Whether the list `outer` runs to its end whenever the list `inner` runs.
fn runs_with(branches: &[Branch<'_>], outer: usize, inner: usize) -> bool {
    let Some(outer) = branches.get(outer) else {
        return false;
    };
    let mut current = inner;
    while let Some(branch) = branches.get(current) {
        if branch.scope == outer.scope {
            return true;
        }
        if current == 0 {
            return false;
        }
        current = branch.parent;
    }
    false
}

/// Records the names an assignment target binds. `value` is absent for a loop
/// or `with` target.
fn bind_target<'a>(
    target: &'a Expr,
    value: Option<&'a Expr>,
    bind: &mut impl FnMut(&'a str, Bound<'a>),
) {
    match target {
        Expr::Name(name) => {
            let bound = match value {
                Some(value) if is_none(value) => Bound::Nothing,
                Some(value) => Bound::Value(value),
                None => Bound::Other,
            };
            bind(name.id.as_str(), bound);
        }
        Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
            let values = match value {
                Some(Expr::Tuple(tuple)) if tuple.elts.len() == elts.len() => Some(&tuple.elts),
                _ => None,
            };
            for (index, element) in elts.iter().enumerate() {
                let own = values.and_then(|values| values.get(index)).or(value);
                bind_target(element, own, bind);
            }
        }
        Expr::Starred(starred) => bind_target(&starred.value, value, bind),
        _ => {}
    }
}

/// `name` and the class attributes assigned from a value that reads it
/// (`_dump = dump`).
fn holders_of(name: &str, class_body: &[Stmt]) -> BTreeSet<String> {
    let mut holders = BTreeSet::from([name.to_string()]);
    for stmt in class_body {
        if let Stmt::Assign(assign) = stmt
            && reads_any(&assign.value, &holders)
        {
            for target in &assign.targets {
                if let Expr::Name(target) = target {
                    holders.insert(target.id.to_string());
                }
            }
        }
    }
    holders
}

/// Whether `value` is the method itself or a call that receives it.
fn holds(value: &Expr, holders: &BTreeSet<String>) -> bool {
    match value {
        Expr::Name(_) | Expr::Call(_) | Expr::Tuple(_) => reads_any(value, holders),
        Expr::Attribute(attribute) => holds(&attribute.value, holders),
        Expr::IfExp(choice) => holds(&choice.body, holders) && holds(&choice.orelse, holders),
        _ => false,
    }
}

fn reads_any(value: &Expr, names: &BTreeSet<String>) -> bool {
    let mut found = false;
    walk_expr(value, &mut |expr| {
        found |= matches!(expr, Expr::Name(name) if names.contains(name.id.as_str()));
    });
    found
}

fn names_read(class_body: &[Stmt]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    visit_exprs_in_statements(class_body, &mut |expr| {
        if let Expr::Name(name) = expr
            && matches!(name.ctx, ast::ExprContext::Load)
        {
            names.insert(name.id.to_string());
        }
    });
    names
}

/// The part of the property a definition supplies: `setter` for
/// `@size.setter`, empty for a definition of the name itself. `None` when a
/// decorator receives the earlier version in some other way.
fn property_part(name: &str, decorators: &[Expr]) -> Option<&'static str> {
    let own = BTreeSet::from([name.to_string()]);
    let Some(reading) = decorators.iter().find(|d| reads_any(d, &own)) else {
        return Some("");
    };
    match reading {
        Expr::Attribute(attribute) if is_name(&attribute.value, name) => {
            ["setter", "getter", "deleter"]
                .into_iter()
                .find(|part| *part == attribute.attr.as_str())
        }
        _ => None,
    }
}

/// Whether a call of `method` may run something else and still pass when the
/// class body leaves its `def` out: a class decorator or an assignment from
/// outside may supply the name, and so may a base class or `__getattr__` when
/// the finished class can lack it (`absent`, #21803).
///
/// The reading is by text and stays on the safe side. A base in the same file
/// is ruled out only when it has no bases of its own and nothing else in the
/// file defines `method`.
pub(super) fn another_source_may_supply(
    class: &ast::StmtClassDef,
    method: &str,
    absent: bool,
    source: &str,
) -> bool {
    let quiet_decorator = |decorator: &Expr| {
        let named = match decorator {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        match named {
            Expr::Name(name) => matches!(name.id.as_str(), "dataclass" | "final"),
            Expr::Attribute(attribute) => {
                matches!(attribute.attr.as_str(), "dataclass" | "final")
            }
            _ => false,
        }
    };
    let assigned = format!("{}.{method}", class.name);
    let patched = |line: &str| {
        line.trim_start()
            .strip_prefix(assigned.as_str())
            .is_some_and(|rest| {
                let rest = rest.trim_start();
                rest.starts_with(':') || (rest.starts_with('=') && !rest.starts_with("=="))
            })
    };
    if !class.keywords.is_empty()
        || !class.decorator_list.iter().all(quiet_decorator)
        || source.contains(&format!("setattr({}", class.name))
        || source.lines().any(patched)
    {
        return true;
    }
    if !absent {
        return false;
    }
    if source.contains("def __getattr") {
        return true;
    }
    let definitions = source.matches(&format!("def {method}(")).count();
    !class.bases.iter().all(|base| {
        let Expr::Name(base) = base else {
            return false;
        };
        let name = base.id.as_str();
        match name {
            "object" | "ABC" => !method.starts_with("__"),
            "dict" | "list" => {
                !method.starts_with("__") && !BUILTIN_CONTAINER_METHODS.contains(&method)
            }
            _ => {
                definitions == 1
                    && source.lines().any(|line| {
                        line.strip_prefix("class ")
                            .and_then(|rest| rest.strip_prefix(name))
                            .is_some_and(|rest| {
                                rest.starts_with(':') || rest.starts_with("(object):")
                            })
                    })
            }
        }
    })
}

/// The methods `dict` and `list` give a subclass, dunders apart.
const BUILTIN_CONTAINER_METHODS: [&str; 19] = [
    "append",
    "clear",
    "copy",
    "count",
    "extend",
    "fromkeys",
    "get",
    "index",
    "insert",
    "items",
    "keys",
    "pop",
    "popitem",
    "remove",
    "reverse",
    "setdefault",
    "sort",
    "update",
    "values",
];

fn is_plain_decorator(decorator: &Expr) -> bool {
    ["staticmethod", "classmethod", "property"]
        .iter()
        .any(|plain| is_name(decorator, plain))
}

/// A body that runs straight to a `raise`: an optional docstring, then
/// assignments (`msg = "..."`). A `yield` makes a generator, which returns.
fn only_raises(body: &[Stmt]) -> bool {
    let Some((Stmt::Raise(_), before)) = body.split_last() else {
        return false;
    };
    let mut yields = false;
    visit_exprs_in_statements(body, &mut |expr| {
        yields |= matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_));
    });
    !yields
        && before.iter().all(|stmt| match stmt {
            Stmt::Expr(docstring) => matches!(docstring.value.as_ref(), Expr::Constant(_)),
            Stmt::Assign(_) | Stmt::AnnAssign(_) => true,
            _ => false,
        })
}

fn is_none(value: &Expr) -> bool {
    matches!(
        value,
        Expr::Constant(ExprConstant {
            value: Constant::None,
            ..
        })
    )
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(found) if found.id.as_str() == name)
}

/// Whether a line of the file gives the name another value than `False`:
/// `TYPE_CHECKING = True`, `from flags import DEBUG as TYPE_CHECKING`.
fn rebinds_type_checking(source: &str) -> bool {
    source.lines().map(str::trim).any(|line| {
        line.contains(" as TYPE_CHECKING")
            || line.strip_prefix("TYPE_CHECKING").is_some_and(|rest| {
                let rest = rest.trim_start();
                let annotated = rest.starts_with(':');
                rest.split_once('=').is_some_and(|(before, value)| {
                    (annotated || before.is_empty())
                        && !value.starts_with('=')
                        && value.split('#').next().unwrap_or_default().trim() != "False"
                })
            })
    })
}

/// `Some(true)` for `TYPE_CHECKING` or `typing.TYPE_CHECKING`, whose block
/// never runs, and `Some(false)` for its `not`, whose block always runs.
fn type_checking(test: &Expr) -> Option<bool> {
    match test {
        Expr::Name(_) => is_name(test, "TYPE_CHECKING").then_some(true),
        Expr::Attribute(attribute) => (attribute.attr.as_str() == "TYPE_CHECKING").then_some(true),
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
            type_checking(&unary.operand).map(|positive| !positive)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
