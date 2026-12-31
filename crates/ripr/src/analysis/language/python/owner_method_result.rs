//! Owner-result observation for a method owner (#17883).
//!
//! `items = cache.expire(3)` followed by `self.assertEqual([(1, 1)],
//! list(items))` compares the value the owner returned, yet the assertion
//! spells neither the owner's name nor a changed token, so no name-based
//! credit branch reads it. This module recognizes that shape from the parsed
//! test body: an exact equality whose one operand is the result of a call of
//! the owner method on a receiver the test binds to the owner's class.
//!
//! A receiver is bound to the owner's class when it is
//!
//! - a construction of the class as the test imports it (`Cls(...)`), also
//!   through a subscripted generic alias (`Cls[int, str](...)`);
//! - a call of one of the class's own alternate constructors
//!   (`Cls.parse(...)`): a plain `@classmethod` whose every `return` is
//!   `cls(...)`, recorded at extraction as [`constructs_own_class`];
//! - a call of a module-level factory function of the class's own file
//!   (#18216): undecorated, the file's only binding of its name, whose every
//!   `return` constructs exactly this class and whose last statement is a
//!   `return` ([`returns_only_class`]), spelled as the test imports it;
//! - a local bound exactly once to one of the above;
//! - a receiver the existing binding rules already accept (a setup-hook path
//!   or a literal-instance fixture).
//!
//! A result local is a name whose every binding in the test is a plain
//! assignment of such an owner call, so any read of it reads an owner result
//! whichever assignment ran last.
//!
//! The credit reads the returned value only, so a changed line whose effect
//! is a write elsewhere (a `self` or module field, output, a call on a
//! parameter) gets none through it: the returned value need not depend on
//! that write (#18849).
//!
//! Everything else stays unread: any other factory function, a chained call on
//! another call's result, an attribute of the result, a dunder, coroutine or
//! decorated owner, and a test that rebinds or patches the method, in its
//! body or in a helper it calls (#19495).

use super::bool_oracle::count_bindings;
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::module_parse::parse_module_shared;
use super::owner_result_field::dedent;
use super::related_tests::{
    owner_class_locals, owner_method_bound_locals, owner_module_function_locals,
};
use super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, CmpOp, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Sole-argument wrappers that keep every element of the value they are
/// handed, in order and with repeats (or its rendering), so an exact
/// comparison on the wrapped value still compares the owner's result.
/// `set`, `frozenset` and `sorted` are not among them: they erase order or
/// multiplicity, so an edit that only reorders or repeats elements passes
/// the same comparison (#18849).
const RESULT_WRAPPERS: [&str; 3] = ["list", "tuple", "str"];

/// Whether a class-body function is an alternate constructor of its own
/// class, given that it is decorated with exactly `@classmethod`: not a
/// coroutine or generator (`may_yield`), and every `return` in its own scope
/// is `cls(...)` on its unrebound first parameter.
pub(super) fn constructs_own_class(
    args: &ast::Arguments,
    body: &[Stmt],
    is_async: bool,
    may_yield: bool,
) -> bool {
    if is_async || may_yield {
        return false;
    }
    let Some(cls) = args
        .posonlyargs
        .first()
        .or_else(|| args.args.first())
        .map(|arg| arg.def.arg.as_str())
    else {
        return false;
    };
    if count_bindings(body, cls) != 0 {
        return false;
    }
    let mut returns = 0usize;
    let mut constructing = 0usize;
    own_scope_returns(body, &mut |value| {
        returns += 1;
        if let Some(Expr::Call(call)) = value
            && matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == cls)
        {
            constructing += 1;
        }
    });
    returns > 0 && returns == constructing
}

/// Whether the changed `line` of `owner` can decide the value the owner
/// returns (#18849): a `return` with a value; an `if`, `elif` or `while`
/// header whose arms return a value or bind a name a `return` reads; or an
/// assignment whose every target is a plain name a `return` reads. A dead
/// local, a field or module write, and an arm that only acts elsewhere get
/// no credit through the owner's result. Fails closed when the owner or the
/// line cannot be found in `source`.
pub(super) fn changed_line_feeds_return(source: &str, owner: &PythonOwner, line: usize) -> bool {
    let Ok(module) = parse_module_shared(Path::new("<owner-return-flow>"), source) else {
        return false;
    };
    let Mod::Module(module) = module.as_ref() else {
        return false;
    };
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let line_of = |offset: rustpython_parser::text_size::TextSize| {
        line_starts.partition_point(|start| *start <= usize::from(offset))
    };
    let Some(body) = owner_function_body(&module.body, owner, line, &line_of) else {
        return false;
    };
    let mut returned = Vec::new();
    own_scope_returns(body, &mut |value| {
        if let Some(value) = value {
            walk_expr(value, &mut |expr| {
                if let Expr::Name(name) = expr {
                    returned.push(name.id.to_string());
                }
            });
        }
    });
    let feeds = |stmts: &[Stmt]| {
        let mut returns = false;
        own_scope_returns(stmts, &mut |value| returns |= value.is_some());
        returns || binds_returned_name(stmts, &returned)
    };
    let Some(stmt) = statement_at(body, line, &line_of) else {
        return false;
    };
    match stmt {
        Stmt::Return(ret) => ret.value.is_some(),
        Stmt::If(stmt) => {
            header_line(stmt.body.first(), line, &line_of)
                && (feeds(&stmt.body) || feeds(&stmt.orelse))
        }
        Stmt::While(stmt) => header_line(stmt.body.first(), line, &line_of) && feeds(&stmt.body),
        Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::AugAssign(_) => {
            binds_returned_name(std::slice::from_ref(stmt), &returned)
        }
        _ => false,
    }
}

/// The body of `owner` as `read` sees it, when `source` parses and holds the
/// function.
pub(super) fn with_owner_body<T>(
    source: &str,
    owner: &PythonOwner,
    read: impl FnOnce(&[Stmt]) -> T,
) -> Option<T> {
    let module = parse_module_shared(Path::new("<owner-return-flow>"), source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let line_of = |offset: rustpython_parser::text_size::TextSize| {
        line_starts.partition_point(|start| *start <= usize::from(offset))
    };
    owner_function_body(&module.body, owner, owner.start_line, &line_of).map(read)
}

/// The body of the innermost function named like `owner` whose span holds
/// `line`, searching classes and nested functions.
pub(super) fn owner_function_body<'a>(
    stmts: &'a [Stmt],
    owner: &PythonOwner,
    line: usize,
    line_of: &impl Fn(rustpython_parser::text_size::TextSize) -> usize,
) -> Option<&'a [Stmt]> {
    stmts.iter().find_map(|stmt| {
        let range = stmt.range();
        if line < line_of(range.start()) || line > line_of(range.end()) {
            return None;
        }
        let (name, body) = match stmt {
            Stmt::FunctionDef(function) => (Some(function.name.as_str()), &function.body),
            Stmt::AsyncFunctionDef(function) => (Some(function.name.as_str()), &function.body),
            Stmt::ClassDef(class) => (None, &class.body),
            _ => return None,
        };
        owner_function_body(body, owner, line, line_of)
            .or_else(|| (name == Some(owner.name.as_str())).then_some(body.as_slice()))
    })
}

/// The innermost statement of a function body (not entering nested
/// definitions) whose span holds `line`.
fn statement_at<'a>(
    body: &'a [Stmt],
    line: usize,
    line_of: &impl Fn(rustpython_parser::text_size::TextSize) -> usize,
) -> Option<&'a Stmt> {
    let stmt = body.iter().find(|stmt| {
        let range = stmt.range();
        line_of(range.start()) <= line && line <= line_of(range.end())
    })?;
    let inner: &[&[Stmt]] = match stmt {
        Stmt::If(stmt) => &[&stmt.body, &stmt.orelse],
        Stmt::While(stmt) => &[&stmt.body, &stmt.orelse],
        Stmt::For(stmt) => &[&stmt.body, &stmt.orelse],
        Stmt::AsyncFor(stmt) => &[&stmt.body, &stmt.orelse],
        Stmt::With(stmt) => &[&stmt.body],
        Stmt::AsyncWith(stmt) => &[&stmt.body],
        Stmt::Try(stmt) => &[&stmt.body, &stmt.orelse, &stmt.finalbody],
        _ => &[],
    };
    inner
        .iter()
        .find_map(|block| statement_at(block, line, line_of))
        .or(Some(stmt))
}

/// Whether `line` is a header line of a compound statement: before its
/// first body statement.
fn header_line(
    first: Option<&Stmt>,
    line: usize,
    line_of: &impl Fn(rustpython_parser::text_size::TextSize) -> usize,
) -> bool {
    first.is_some_and(|first| line < line_of(first.range().start()))
}

/// Whether any assignment in `stmts` (own scope) binds only plain names, at
/// least one of which a `return` reads.
fn binds_returned_name(stmts: &[Stmt], returned: &[String]) -> bool {
    let mut binds = false;
    visit_own_scope(stmts, &mut |stmt| {
        let targets: Vec<&Expr> = match stmt {
            Stmt::Assign(assign) => assign.targets.iter().collect(),
            Stmt::AnnAssign(assign) => vec![assign.target.as_ref()],
            Stmt::AugAssign(assign) => vec![assign.target.as_ref()],
            _ => return,
        };
        let names: Option<Vec<&str>> = targets
            .iter()
            .map(|target| match target {
                Expr::Name(name) => Some(name.id.as_str()),
                _ => None,
            })
            .collect();
        if names.is_some_and(|names| names.iter().any(|name| returned.iter().any(|r| r == name))) {
            binds = true;
        }
    });
    binds
}

/// Every statement of `stmts` and their nested blocks, not entering nested
/// function or class definitions.
fn visit_own_scope(stmts: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    for stmt in stmts {
        visit(stmt);
        let blocks: Vec<&[Stmt]> = match stmt {
            Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::AsyncFor(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::With(stmt) => vec![&stmt.body],
            Stmt::AsyncWith(stmt) => vec![&stmt.body],
            Stmt::Try(stmt) => {
                let mut blocks: Vec<&[Stmt]> = vec![&stmt.body, &stmt.orelse, &stmt.finalbody];
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    blocks.push(&handler.body);
                }
                blocks
            }
            Stmt::Match(stmt) => stmt.cases.iter().map(|case| case.body.as_slice()).collect(),
            _ => Vec::new(),
        };
        for block in blocks {
            visit_own_scope(block, visit);
        }
    }
}

/// For a plain module-level function: the one bare class name that every
/// `return` of its own scope constructs directly (`return Version(...)`), or
/// `None`. Fail-closed on everything else (#18216): a coroutine or generator,
/// a bare `return`, a return of any other expression (a local mutated after
/// construction, a cached or global instance, `Other(...)`, `cls.make(...)`),
/// two different class names, a body whose last statement is not a `return`
/// (a path that falls off the end hands back `None`), and a function that
/// binds the class name itself (parameter, local, nested definition, walrus).
pub(super) fn returns_only_class(
    args: &ast::Arguments,
    body: &[Stmt],
    is_async: bool,
    may_yield: bool,
    text: &str,
) -> Option<String> {
    if is_async || may_yield || text.contains(":=") {
        return None;
    }
    let mut class: Option<String> = None;
    let mut returns = 0usize;
    let mut constructing = 0usize;
    let mut consistent = true;
    own_scope_returns(body, &mut |value| {
        returns += 1;
        if let Some(Expr::Call(call)) = value
            && let Expr::Name(name) = call.func.as_ref()
        {
            constructing += 1;
            match &class {
                Some(seen) if seen != name.id.as_str() => consistent = false,
                Some(_) => {}
                None => class = Some(name.id.to_string()),
            }
        }
    });
    let class = class?;
    let binds_parameter = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == class);
    (consistent
        && returns == constructing
        && matches!(body.last(), Some(Stmt::Return(_)))
        && !binds_parameter
        && count_bindings(body, &class) == 0)
        .then_some(class)
}

/// Every `return` of a function body, not entering nested definitions.
pub(super) fn own_scope_returns(body: &[Stmt], out: &mut impl FnMut(Option<&Expr>)) {
    for stmt in body {
        match stmt {
            Stmt::Return(ret) => out(ret.value.as_deref()),
            Stmt::For(stmt) => {
                own_scope_returns(&stmt.body, out);
                own_scope_returns(&stmt.orelse, out);
            }
            Stmt::AsyncFor(stmt) => {
                own_scope_returns(&stmt.body, out);
                own_scope_returns(&stmt.orelse, out);
            }
            Stmt::While(stmt) => {
                own_scope_returns(&stmt.body, out);
                own_scope_returns(&stmt.orelse, out);
            }
            Stmt::If(stmt) => {
                own_scope_returns(&stmt.body, out);
                own_scope_returns(&stmt.orelse, out);
            }
            Stmt::With(stmt) => own_scope_returns(&stmt.body, out),
            Stmt::AsyncWith(stmt) => own_scope_returns(&stmt.body, out),
            Stmt::Try(stmt) => {
                own_scope_returns(&stmt.body, out);
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    own_scope_returns(&handler.body, out);
                }
                own_scope_returns(&stmt.orelse, out);
                own_scope_returns(&stmt.finalbody, out);
            }
            Stmt::TryStar(stmt) => {
                own_scope_returns(&stmt.body, out);
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    own_scope_returns(&handler.body, out);
                }
                own_scope_returns(&stmt.orelse, out);
                own_scope_returns(&stmt.finalbody, out);
            }
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    own_scope_returns(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// What one test binds of a method owner's results: built once per related
/// test, then asked per assertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MethodResultReads {
    method: String,
    /// Spellings of the owner's class in this test (`Cls`, `pkg.Cls`).
    class_locals: Vec<String>,
    /// Alternate constructors of the owner's class.
    factories: Vec<String>,
    /// Spellings of the module-level factory functions of the owner's class
    /// in this test (`make`, `mod.make`), #18216.
    function_factories: Vec<String>,
    /// Dotted receivers that hold an instance of the owner's class.
    instances: Vec<String>,
    /// Names whose every binding is an owner call's result.
    result_locals: Vec<String>,
    /// A class or static method may be called on the class itself.
    class_receiver: bool,
}

impl MethodResultReads {
    /// `None` when the owner or the test is outside the shapes this module
    /// reads; no assertion of the test is then credited through it.
    pub(super) fn of(
        test: &PythonTest,
        owner: &PythonOwner,
        class: &str,
        method: &str,
    ) -> Option<Self> {
        let class_receiver = match owner.owner_kind {
            Some(OwnerKind::Method) => false,
            Some(OwnerKind::ClassMethod) => true,
            _ => return None,
        };
        // A dunder runs through its protocol, a coroutine hands back an
        // awaitable, and any other decorator may replace the call.
        if method.len() < 2
            || (method.starts_with("__") && method.ends_with("__"))
            || owner
                .decorators
                .iter()
                .any(|name| !matches!(name.as_str(), "classmethod" | "staticmethod"))
        {
            return None;
        }
        let body_text = test.body_text.as_str();
        // The method named in a string is how a patch or `setattr` replaces
        // it; a walrus binds outside the statements counted below.
        if !body_text.is_ascii()
            || body_text.contains(":=")
            || [format!("{method}\""), format!("{method}'")]
                .iter()
                .any(|quoted| body_text.contains(quoted.as_str()))
            || test
                .decorators
                .iter()
                .any(|decorator| decorator.contains("patch"))
            // The bound-receiver guard's reading: also a keyword or call-form
            // write and a replacement inside a helper the test calls (#19495).
            || super::bound_receiver_guard::test_replaces_method(test, method)
            || super::bound_receiver_guard::setup_replaces_owner(test, owner)
        {
            return None;
        }
        let class_locals = owner_class_locals(test, owner, class);
        if class_locals.is_empty() {
            return None;
        }
        let source = dedent(body_text);
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
        else {
            return None;
        };
        let body: &[Stmt] = match module.body.as_slice() {
            [Stmt::FunctionDef(function)] => &function.body,
            [Stmt::AsyncFunctionDef(function)] => &function.body,
            _ => return None,
        };
        // An attribute write `recv.method = ...` counts as a binding too.
        if count_bindings(body, method) != 0 {
            return None;
        }
        let mut reads = Self {
            method: method.to_string(),
            class_locals,
            factories: owner.class_facts.instance_factories.as_ref().clone(),
            function_factories: owner
                .class_facts
                .module_factories
                .iter()
                .flat_map(|name| owner_module_function_locals(test, owner, name))
                .collect(),
            instances: owner_method_bound_locals(test, owner, class, method),
            result_locals: Vec::new(),
            class_receiver,
        };
        if reads
            .class_locals
            .iter()
            .any(|local| count_bindings(body, local) != 0)
        {
            return None;
        }
        let is_fixture = |name: &str| test.fixtures.iter().any(|fixture| fixture == name);
        // Locals bound exactly once, to an instance of the owner's class.
        let mut instance_locals = Vec::new();
        visit_statements(body, &mut |stmt| {
            if let Some((name, value)) = plain_assignment(stmt)
                && reads.is_instance(value)
                && count_bindings(body, name) == 1
                && !is_fixture(name)
                && !instance_locals.iter().any(|local| local == name)
            {
                instance_locals.push(name.to_string());
            }
        });
        reads.instances.extend(instance_locals);
        // Names bound only by assignments of an owner call's result.
        let mut assigned: Vec<(String, usize)> = Vec::new();
        visit_statements(body, &mut |stmt| {
            if let Some((name, value)) = plain_assignment(stmt)
                && reads.is_owner_call(peel(value))
            {
                match assigned.iter_mut().find(|(seen, _)| seen == name) {
                    Some((_, count)) => *count += 1,
                    None => assigned.push((name.to_string(), 1)),
                }
            }
        });
        reads.result_locals = assigned
            .into_iter()
            .filter(|(name, count)| {
                count_bindings(body, name) == *count
                    && !is_fixture(name)
                    && !reads.instances.iter().any(|instance| instance == name)
            })
            .map(|(name, _)| name)
            .collect();
        Some(reads)
    }

    /// Whether the assertion `text` is an exact equality with the owner's
    /// result as exactly one operand: an owner call on a bound receiver, or a
    /// result local, directly or under [`RESULT_WRAPPERS`]. The rest of the
    /// assertion must not name the method or a result local again, so the
    /// expected side is never the owner's own output.
    pub(super) fn observed_by(&self, text: &str) -> bool {
        let source = dedent(text);
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-assertion>"), &source)
        else {
            return false;
        };
        let [stmt] = module.body.as_slice() else {
            return false;
        };
        let Some((left, right)) = equality_operands(stmt) else {
            return false;
        };
        let observes = |operand: &Expr| {
            let operand = peel(operand);
            self.is_owner_call(operand)
                || matches!(operand, Expr::Name(name) if self.is_result_local(name.id.as_str()))
        };
        if observes(left) == observes(right) {
            return false;
        }
        let mut owner_reads = 0usize;
        visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| match expr {
            Expr::Name(name) if self.is_result_local(name.id.as_str()) => owner_reads += 1,
            Expr::Attribute(attribute) if attribute.attr.as_str() == self.method => {
                owner_reads += 1;
            }
            _ => {}
        });
        owner_reads == 1
    }

    fn is_result_local(&self, name: &str) -> bool {
        self.result_locals.iter().any(|local| local == name)
    }

    fn is_class(&self, expr: &Expr) -> bool {
        dotted(expr).is_some_and(|path| self.class_locals.contains(&path))
    }

    fn is_instance(&self, expr: &Expr) -> bool {
        if dotted(expr).is_some_and(|path| self.instances.contains(&path)) {
            return true;
        }
        let Expr::Call(call) = expr else {
            return false;
        };
        if dotted(call.func.as_ref()).is_some_and(|path| self.function_factories.contains(&path)) {
            return true;
        }
        match call.func.as_ref() {
            Expr::Subscript(subscript) => self.is_class(&subscript.value),
            Expr::Attribute(attribute) if !self.is_class(call.func.as_ref()) => {
                self.is_class(&attribute.value)
                    && self
                        .factories
                        .iter()
                        .any(|factory| factory == attribute.attr.as_str())
            }
            func => self.is_class(func),
        }
    }

    fn is_owner_call(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return false;
        };
        attribute.attr.as_str() == self.method
            && (self.is_instance(&attribute.value)
                || (self.class_receiver && self.is_class(&attribute.value)))
    }
}

/// `name = value` with one plain-name target.
fn plain_assignment(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let Stmt::Assign(assign) = stmt else {
        return None;
    };
    let [Expr::Name(target)] = assign.targets.as_slice() else {
        return None;
    };
    Some((target.id.as_str(), assign.value.as_ref()))
}

/// The two sides of `assert a == b` or of a two-operand `assert*Equal(a, b)`
/// call. A chained comparison or any other operator is not an exact
/// equality on one result.
fn equality_operands(stmt: &Stmt) -> Option<(&Expr, &Expr)> {
    match stmt {
        Stmt::Assert(assert) => {
            let Expr::Compare(compare) = assert.test.as_ref() else {
                return None;
            };
            let ([CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            Some((compare.left.as_ref(), right))
        }
        Stmt::Expr(expr) => {
            let Expr::Call(call) = expr.value.as_ref() else {
                return None;
            };
            let callee = match call.func.as_ref() {
                Expr::Attribute(attribute) => attribute.attr.as_str(),
                Expr::Name(name) => name.id.as_str(),
                _ => return None,
            };
            // Only order- and multiplicity-sensitive equalities: `assertCountEqual`,
            // `assertItemsEqual` and `assertSetEqual` pass a reorder-only or
            // repeat-only edit, as the dropped `set` wrappers did (#18849).
            let equality = ORDERED_EQUALITY_ASSERTIONS.contains(&callee);
            match call.args.as_slice() {
                [left, right, ..] if equality => Some((left, right)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// unittest equality assertions that compare order and repeats.
const ORDERED_EQUALITY_ASSERTIONS: [&str; 7] = [
    "assertEqual",
    "assertEquals",
    "assertListEqual",
    "assertTupleEqual",
    "assertSequenceEqual",
    "assertDictEqual",
    "assertMultiLineEqual",
];

/// `expr` without its sole-argument [`RESULT_WRAPPERS`] calls.
fn peel(mut expr: &Expr) -> &Expr {
    loop {
        let Expr::Call(call) = expr else {
            return expr;
        };
        let ([inner], [], Expr::Name(name)) = (
            call.args.as_slice(),
            call.keywords.as_slice(),
            call.func.as_ref(),
        ) else {
            return expr;
        };
        if !RESULT_WRAPPERS.contains(&name.id.as_str()) {
            return expr;
        }
        expr = inner;
    }
}

/// `a.b.c` for a name or attribute chain.
fn dotted(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            Some(format!("{}.{}", dotted(&attribute.value)?, attribute.attr))
        }
        _ => None,
    }
}
