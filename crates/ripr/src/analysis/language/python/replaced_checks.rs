//! Whether a test's class replaces the method that checks its assertion or
//! hands its failure to the runner (#20122).
//!
//! `self.assertEqual(size(1), "1 Byte")` is an exact check only while
//! `assertEqual` is `TestCase`'s own. A class that defines `assertEqual`,
//! `fail` or `run` itself, or inherits one from a base before `TestCase`,
//! decides what the check does. A replacement keeps the test's credit when it
//! provably hands the same values on (`super().assertEqual(first, second)`,
//! `super().run(result)`); any other one takes an activation control.
//!
//! Named limits: a member bound under an `if` in the class body, a class
//! defined inside another class or function, `setattr`, and a base outside the
//! module keep the prior reading. So do `self.assertEqual = ...` or
//! `self.fail = ...` in a method, `failureException = unittest.SkipTest`,
//! `__getattribute__`, and a `run` that patches the changed function around
//! `super().run(result)`. Setup hooks that skip are #17964. A test
//! inherited from another module is read by `mixin_run_hooks.rs`.

use super::admission::UNITTEST_MEMBERS;
use super::expr_full_name;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::owners_tests::names_unittest_case_base;
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::HashMap;

/// What the runner calls to run the test body and record its failure.
const RUN_MEMBERS: [&str; 3] = ["__call__", "_callTestMethod", "run"];
/// What `TestCase`'s own assertions call to fail.
const FAILURE_MEMBERS: [&str; 3] = ["_baseAssertEqual", "_getAssertEqualityFunc", "fail"];
/// What `assertEqual` calls for two values of one built-in type.
const TYPED_EQUALITY: [&str; 6] = [
    "assertDictEqual",
    "assertListEqual",
    "assertMultiLineEqual",
    "assertSequenceEqual",
    "assertSetEqual",
    "assertTupleEqual",
];

/// What the tests of one class share. A class can hold thousands of tests, so
/// its body is read once for all of them.
pub(super) struct TestClass<'a> {
    /// The class and its local bases before `TestCase`, in method resolution
    /// order.
    classes: Vec<&'a ast::StmtClassDef>,
    /// The first `def` of each name along `classes`.
    methods: HashMap<&'a str, &'a ast::StmtFunctionDef>,
    /// The members asked for so far, and whether each is replaced.
    replaced: HashMap<&'static str, bool>,
}

impl<'a> TestClass<'a> {
    pub(super) fn new(classes: Vec<&'a ast::StmtClassDef>) -> Self {
        let mut methods = HashMap::new();
        for stmt in classes.iter().flat_map(|class| &class.body) {
            if let Stmt::FunctionDef(function) = stmt {
                methods.entry(function.name.as_str()).or_insert(function);
            }
        }
        Self {
            classes,
            methods,
            replaced: HashMap::new(),
        }
    }

    fn replaces(&mut self, statements: &[Stmt], name: &'static str) -> bool {
        let classes = &self.classes;
        *self
            .replaced
            .entry(name)
            .or_insert_with(|| replaced(classes, name) || assigned_after(classes, statements, name))
    }
}

/// Whether a member the test depends on is replaced by something that may
/// not check it. `unittest` is whether the unittest machinery runs the test,
/// `asserts` whether its own body holds an assertion. A test that checks
/// nothing has no credit to withhold.
pub(super) fn may_replace_the_check(
    class: &mut TestClass<'_>,
    statements: &[Stmt],
    source: &str,
    test_body: &str,
    unittest: bool,
    asserts: bool,
) -> bool {
    let read = members_read(class, source, test_body);
    let reads = |name: &str| read.iter().any(|member| member == name);
    let checks = read.iter().any(|member| member.starts_with("assert"));
    if !asserts && !checks && !reads("fail") {
        return false;
    }
    let depends_on = |name: &str| {
        reads(name)
            || (unittest
                && (RUN_MEMBERS.contains(&name)
                    || (checks && FAILURE_MEMBERS.contains(&name))
                    || (reads("assertEqual") && TYPED_EQUALITY.contains(&name))))
    };
    UNITTEST_MEMBERS
        .iter()
        .copied()
        .chain(std::iter::once("__call__"))
        .filter(|name| {
            name.starts_with("assert")
                || RUN_MEMBERS.contains(name)
                || FAILURE_MEMBERS.contains(name)
        })
        .filter(|name| depends_on(name))
        .any(|name| class.replaces(statements, name))
}

/// The members the test body reads through `self`, followed through the
/// methods of `class` it calls that way.
fn members_read(class: &TestClass<'_>, source: &str, test_body: &str) -> Vec<String> {
    let mut read = self_members(test_body);
    let mut next = 0;
    while next < read.len() {
        let method = class
            .methods
            .get(read[next].as_str())
            .and_then(|function| source.get(std::ops::Range::<usize>::from(function.range)));
        for member in method.map(self_members).unwrap_or_default() {
            if !read.contains(&member) {
                read.push(member);
            }
        }
        next += 1;
    }
    read
}

fn self_members(text: &str) -> Vec<String> {
    let mut members: Vec<String> = text
        .match_indices("self.")
        .filter_map(|(at, prefix)| {
            text[at + prefix.len()..]
                .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
        .collect();
    members.sort();
    members.dedup();
    members
}

/// How one definition of a member treats what it is given.
enum Definition {
    /// `super()`: the next class in the method resolution order decides.
    HandsOn,
    /// `TestCase`'s own member, or an equal check of its own.
    Checks,
    /// Anything else.
    Unread,
}

/// Whether the first definitions of `name` along `classes` end somewhere
/// other than `TestCase`'s own.
fn replaced(classes: &[&ast::StmtClassDef], name: &str) -> bool {
    for class in classes {
        let definition = class.body.iter().rev().find_map(|stmt| match stmt {
            Stmt::FunctionDef(function) if function.name.as_str() == name => {
                Some(read_definition(function, name))
            }
            Stmt::AsyncFunctionDef(function) if function.name.as_str() == name => {
                Some(Definition::Unread)
            }
            Stmt::ClassDef(nested) if nested.name.as_str() == name => Some(Definition::Unread),
            Stmt::Assign(assign) if assign.targets.iter().any(|target| binds(target, name)) => {
                Some(Definition::Unread)
            }
            Stmt::AnnAssign(assign) if assign.value.is_some() && binds(&assign.target, name) => {
                Some(Definition::Unread)
            }
            _ => None,
        });
        match definition {
            None | Some(Definition::HandsOn) => {}
            Some(Definition::Checks) => return false,
            Some(Definition::Unread) => return true,
        }
    }
    false
}

fn binds(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Name(bound) => bound.id.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| binds(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| binds(elt, name)),
        Expr::Starred(starred) => binds(&starred.value, name),
        _ => false,
    }
}

/// `SizeTest.assertEqual = ...` at module level, for the test's class or one
/// of the bases it runs through.
fn assigned_after(classes: &[&ast::StmtClassDef], statements: &[Stmt], name: &str) -> bool {
    let writes = |target: &Expr| {
        matches!(target, Expr::Attribute(attribute)
        if attribute.attr.as_str() == name
            && matches!(attribute.value.as_ref(), Expr::Name(class)
                if classes.iter().any(|known| known.name.as_str() == class.id.as_str())))
    };
    statements.iter().any(|stmt| match stmt {
        Stmt::Assign(assign) => assign.targets.iter().any(writes),
        Stmt::AnnAssign(assign) => assign.value.is_some() && writes(&assign.target),
        _ => false,
    })
}

/// How many leading arguments decide what a member checks or runs.
fn deciding_arguments(name: &str) -> usize {
    match name {
        "fail" => 0,
        "run" | "__call__" | "_callTestMethod" | "assertTrue" | "assertFalse" | "assertIsNone"
        | "assertIsNotNone" | "assertRaises" | "assertWarns" | "assertLogs" | "assertNoLogs" => 1,
        _ => 2,
    }
}

fn read_definition(function: &ast::StmtFunctionDef, name: &str) -> Definition {
    // A generator's body does not run when the test calls it.
    let mut yields = false;
    visit_exprs_in_statements(&function.body, &mut |expr| {
        yields |= matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_));
    });
    if yields || !function.decorator_list.is_empty() {
        return Definition::Unread;
    }
    let mut parameters: Vec<&str> = function
        .args
        .posonlyargs
        .iter()
        .chain(&function.args.args)
        .map(|arg| arg.def.arg.as_str())
        .collect();
    if parameters.is_empty() {
        return Definition::Unread;
    }
    let receiver = parameters.remove(0);
    let given = Given {
        name,
        receiver,
        parameters,
        rest: function.args.vararg.as_ref().map(|arg| arg.arg.as_str()),
    };
    given.read(&function.body).unwrap_or(Definition::Unread)
}

/// The arguments a replacement receives.
struct Given<'a> {
    name: &'a str,
    receiver: &'a str,
    parameters: Vec<&'a str>,
    rest: Option<&'a str>,
}

impl Given<'_> {
    /// The first statement of `body` that always hands the arguments on, or
    /// None when one before it may return, or rebind an argument.
    fn read(&self, body: &[Stmt]) -> Option<Definition> {
        for stmt in body {
            let handed_on = match stmt {
                Stmt::Expr(expr) => self.hands_on(&expr.value),
                Stmt::Assign(assign) => self.hands_on(&assign.value),
                Stmt::Return(returned) => {
                    return returned
                        .value
                        .as_deref()
                        .and_then(|value| self.hands_on(value));
                }
                Stmt::Assert(assert) => self.asserts_equal(&assert.test),
                Stmt::Raise(raise) if self.name == "fail" && self.fails(raise) => {
                    Some(Definition::Checks)
                }
                Stmt::If(guard) if self.raises_when_unequal(guard) => Some(Definition::Checks),
                // A `with` block may swallow an assertion's error, but the
                // runner has recorded the failure by the time `run` returns.
                Stmt::With(with) if matches!(self.name, "run" | "__call__") => {
                    self.read(&with.body)
                }
                Stmt::Try(guarded)
                    if guarded.handlers.is_empty() && !leaves(&guarded.finalbody) =>
                {
                    self.read(&guarded.body)
                }
                _ => None,
            };
            if handed_on.is_some() {
                return handed_on;
            }
            if self.may_leave_or_rebind(stmt) {
                return None;
            }
        }
        None
    }

    fn hands_on(&self, value: &Expr) -> Option<Definition> {
        let Expr::Call(call) = value else {
            return None;
        };
        let Expr::Attribute(method) = call.func.as_ref() else {
            return None;
        };
        if method.attr.as_str() != self.name {
            return None;
        }
        let through_super = matches!(method.value.as_ref(), Expr::Call(parent)
            if matches!(parent.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super"));
        if through_super {
            return self
                .passes_them_all(&call.args, &call.keywords)
                .then_some(Definition::HandsOn);
        }
        let on_the_case =
            expr_full_name(&method.value).is_some_and(|name| names_unittest_case_base(&name));
        let (receiver, args) = call.args.split_first()?;
        (on_the_case
            && matches!(receiver, Expr::Name(name) if name.id.as_str() == self.receiver)
            && self.passes_them_all(args, &call.keywords))
        .then_some(Definition::Checks)
    }

    /// Whether the deciding arguments are the ones this method received, each
    /// passed once.
    fn passes_them_all(&self, args: &[Expr], keywords: &[ast::Keyword]) -> bool {
        let deciding = deciding_arguments(self.name);
        let received = &self.parameters[..self.parameters.len().min(deciding)];
        let mut passed: Vec<&str> = Vec::new();
        for arg in args {
            if passed.len() == deciding {
                return true;
            }
            match arg {
                Expr::Name(name)
                    if received.contains(&name.id.as_str())
                        && !passed.contains(&name.id.as_str()) =>
                {
                    passed.push(name.id.as_str());
                }
                Expr::Starred(starred) => {
                    return passed.len() == received.len()
                        && self.parameters.len() == received.len()
                        && matches!(starred.value.as_ref(), Expr::Name(name)
                            if Some(name.id.as_str()) == self.rest);
                }
                _ => return false,
            }
        }
        for keyword in keywords {
            if let (Some(arg), Expr::Name(name)) = (&keyword.arg, &keyword.value)
                && arg.as_str() == name.id.as_str()
                && received.contains(&arg.as_str())
                && !passed.contains(&arg.as_str())
            {
                passed.push(name.id.as_str());
            }
        }
        passed.len() == deciding
    }

    /// `raise AssertionError(msg)` or `raise self.failureException(msg)`.
    fn fails(&self, raise: &ast::StmtRaise) -> bool {
        let raised = match raise.exc.as_deref() {
            Some(Expr::Call(call)) => expr_full_name(&call.func),
            Some(other) => expr_full_name(other),
            None => None,
        };
        raised.is_some_and(|name| {
            name == "AssertionError" || name == format!("{}.failureException", self.receiver)
        })
    }

    /// `if first != second: raise AssertionError(msg)`, or the same with
    /// `not first == second`, in a replaced `assertEqual`.
    fn raises_when_unequal(&self, guard: &ast::StmtIf) -> bool {
        self.name == "assertEqual"
            && matches!(guard.body.as_slice(), [Stmt::Raise(raise)] if self.fails(raise))
            && match guard.test.as_ref() {
                Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
                    self.compares_both(&unary.operand, ast::CmpOp::Eq)
                }
                test => self.compares_both(test, ast::CmpOp::NotEq),
            }
    }

    /// `assert first == second` in a replaced `assertEqual`.
    fn asserts_equal(&self, test: &Expr) -> Option<Definition> {
        (self.name == "assertEqual" && self.compares_both(test, ast::CmpOp::Eq))
            .then_some(Definition::Checks)
    }

    fn compares_both(&self, test: &Expr, op: ast::CmpOp) -> bool {
        let Expr::Compare(compare) = test else {
            return false;
        };
        let ([found], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
            return false;
        };
        *found == op && self.passes_them_all(&[compare.left.as_ref().clone(), right.clone()], &[])
    }

    /// Whether `stmt` may end the method or change an argument. `if result is
    /// None: result = self.defaultTestResult()` changes only an absent one.
    fn may_leave_or_rebind(&self, stmt: &Stmt) -> bool {
        if let Stmt::If(guard) = stmt
            && let Expr::Compare(compare) = guard.test.as_ref()
            && let (Expr::Name(tested), [ast::CmpOp::Is], [Expr::Constant(none)]) = (
                compare.left.as_ref(),
                compare.ops.as_slice(),
                compare.comparators.as_slice(),
            )
            && matches!(none.value, ast::Constant::None)
            && guard.orelse.is_empty()
            && !leaves(&guard.body)
        {
            let mut others = self.received();
            others.retain(|name| *name != tested.id.as_str());
            return rebinds(&guard.body, &others);
        }
        leaves(std::slice::from_ref(stmt)) || rebinds(std::slice::from_ref(stmt), &self.received())
    }

    /// The names that carry the deciding arguments: a message may change.
    fn received(&self) -> Vec<&str> {
        let deciding = deciding_arguments(self.name);
        let rest = self.rest.filter(|_| self.parameters.len() < deciding);
        self.parameters
            .iter()
            .copied()
            .take(deciding)
            .chain(rest)
            .collect()
    }
}

/// Whether a statement of `body`, at any depth outside a nested definition,
/// returns or raises.
fn leaves(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |stmt| {
        found |= matches!(stmt, Stmt::Return(_) | Stmt::Raise(_));
    });
    found
}

fn rebinds(body: &[Stmt], names: &[&str]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |stmt| {
        let mut bound = Vec::new();
        super::test_activation::names_rebound_by(stmt, &mut bound);
        if let Stmt::AugAssign(assign) = stmt
            && let Expr::Name(name) = assign.target.as_ref()
        {
            bound.push(name.id.as_str());
        }
        found |= bound.iter().any(|name| names.contains(name));
    });
    visit_exprs_in_statements(body, &mut |expr| {
        found |= matches!(expr, Expr::NamedExpr(named)
            if matches!(named.target.as_ref(), Expr::Name(name) if names.contains(&name.id.as_str())));
    });
    found
}
