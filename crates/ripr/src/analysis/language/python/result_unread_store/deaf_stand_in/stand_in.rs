//! Whether an object a test passes ignores the arguments of one call (#23305).
//!
//! Read as such are, written out in the test or its file:
//!
//! - a `Mock`, `MagicMock` or `AsyncMock` that answers with a set
//!   `return_value`, a list of answers or a raised built-in exception;
//! - a `lambda` or a function of the test or the top of its file that names none
//!   of its parameters;
//! - a `SimpleNamespace` holding one of these, written out or by its name in the
//!   test;
//! - an instance of a plain class of the test or its file whose method names none of
//!   its parameters (`local_receivers.rs`).
//!
//! A mock and a namespace are followed through the test, also under a second name
//! (`inner = c.get`): any use that may read
//! the argument (`assert_called_with`, `call_args`, a helper that takes the
//! mock) means it is not ignored. An unknown object is not read as one.

use super::super::super::exception_variant::builtin_exception_parent;
use super::super::dotted;
use crate::analysis::language::python::bool_oracle::count_bindings;
use crate::analysis::language::python::local_receivers::{TestModuleClass, plain_module_classes};
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements, walk_expr,
};
use crate::analysis::language::python::sink_alignment::argument_names;
use crate::analysis::language::python::{PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;

pub(super) struct StandIns<'a> {
    pub(super) test: &'a PythonTest,
    pub(super) parameters: &'a [String],
    pub(super) body: &'a [Stmt],
    /// The attributes from the object to each function that takes the changed
    /// argument.
    pub(super) paths: &'a [Vec<String>],
    /// Both versions pass as many arguments under the same names. Only a mock
    /// takes any.
    pub(super) same_shape: bool,
}

/// Most places followed from one object to the next (`c`, what `c` holds).
const MAX_HANDED: usize = 8;

/// The reads of a mock that show no argument.
const SILENT_READS: [&str; 6] = [
    "return_value",
    "called",
    "call_count",
    "assert_called",
    "assert_called_once",
    "assert_not_called",
];

impl StandIns<'_> {
    /// Whether `value`, one of the arguments `given` to the owner, ignores the
    /// arguments of the call at the end of every path.
    pub(super) fn ignore(&self, value: &Expr, given: &[Expr]) -> bool {
        // A test that hands out its locals shows the mock.
        let mut shown = false;
        visit_exprs_in_statements(self.body, &mut |expr| {
            shown |= matches!(expr, Expr::Name(name)
                if matches!(name.id.as_str(), "locals" | "vars" | "eval" | "exec"));
        });
        !shown
            && self.paths.iter().all(|path| {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                self.ignores(value, &path, given)
            })
    }

    /// The same for the object the test calls `local`. `given` are the places
    /// that hand it, or what holds it, to the owner.
    fn local_ignores(&self, local: &str, path: &[&str], given: &[Expr]) -> bool {
        if self.parameters.iter().any(|parameter| parameter == local) {
            return false;
        }
        match count_bindings(self.body, local) {
            0 => {
                let functions = &self.test.constant_rebinding.deaf_functions;
                return self.same_shape
                    && path.is_empty()
                    && functions.iter().any(|name| name == local);
            }
            1 => {}
            _ => return false,
        }
        let mut ignores = false;
        visit_statements(self.body, &mut |statement| match statement {
            Stmt::Assign(_) | Stmt::AnnAssign(_) => {
                if let Some((Expr::Name(target), value)) = assignment(statement)
                    && target.id.as_str() == local
                {
                    ignores = match value {
                        value @ Expr::Lambda(_) => self.ignores(value, path, given),
                        value if self.is_deaf_instance(value, path) => {
                            self.stays_as_built(local, path, given)
                        }
                        value => {
                            self.ignores(value, path, given)
                                && self.shows_nothing(local, path, given)
                        }
                    };
                }
            }
            statement if defined_name(statement) == Some(local) => {
                ignores = self.same_shape && path.is_empty() && is_deaf_function(statement);
            }
            _ => {}
        });
        ignores
    }

    /// The same for an expression that builds the object, `path` being what is
    /// left to the called function.
    fn ignores(&self, value: &Expr, path: &[&str], given: &[Expr]) -> bool {
        match value {
            Expr::Name(local) => {
                // `a.get = b` and `b.get = a` would go on for ever.
                if given.len() > MAX_HANDED {
                    return false;
                }
                let mut given = given.to_vec();
                given.push(value.clone());
                self.local_ignores(local.id.as_str(), path, &given)
            }
            Expr::Lambda(_) => self.same_shape && path.is_empty() && is_deaf_lambda(value),
            Expr::Call(call) if is_mock_class(self.test, &call.func) => {
                // `Mock(Client)`: the class it copies the attributes of.
                call.args.len() <= 1
                    && call.args.iter().all(|value| dotted(value).is_some())
                    && call.keywords.iter().all(|keyword| match &keyword.arg {
                        Some(name) => {
                            self.set_ignores(&[name.as_str()], &keyword.value, path, given)
                        }
                        None => self.spread_ignores(&keyword.value, path, given),
                    })
            }
            Expr::Call(call) if self.is_namespace(&call.func) => {
                let Some((first, rest)) = path.split_first() else {
                    return false;
                };
                call.args.is_empty()
                    && call
                        .keywords
                        .iter()
                        .find(|keyword| keyword.arg.as_deref() == Some(first))
                        .is_some_and(|keyword| self.ignores(&keyword.value, rest, given))
            }
            value => self.is_deaf_instance(value, path),
        }
    }

    /// `Stub()`, where the method the owner calls names none of its
    /// parameters. The fact covers every place of the test file that may put
    /// another function there.
    fn is_deaf_instance(&self, value: &Expr, path: &[&str]) -> bool {
        let Expr::Call(call) = value else {
            return false;
        };
        let Expr::Name(class) = call.func.as_ref() else {
            return false;
        };
        let class = class.id.as_str();
        let method = match path {
            [] => "__call__",
            [method] => method,
            _ => return false,
        };
        let deaf = |classes: &[TestModuleClass]| {
            classes
                .iter()
                .any(|known| known.name == class && known.deaf.iter().any(|name| name == method))
        };
        self.same_shape
            && !self.parameters.iter().any(|parameter| parameter == class)
            && match count_bindings(self.body, class) {
                0 => deaf(&self.test.module_classes),
                _ => deaf(&plain_module_classes(self.body)),
            }
    }

    /// Whether the test hands `local` to the owner only, and leaves the method
    /// at `path` and the object's own slots (`__class__`) alone.
    fn stays_as_built(&self, local: &str, path: &[&str], given: &[Expr]) -> bool {
        self.chains_of(local).iter().all(|(range, chain, load)| {
            let chain: Vec<&str> = chain.split('.').skip(1).collect();
            if chain.is_empty() {
                !load || given.iter().any(|value| value.range() == *range)
            } else {
                shared_steps(&chain, path) == 0
                    && chain
                        .first()
                        .is_some_and(|member| !member.starts_with("__"))
            }
        })
    }

    /// `Mock(**{"get.return_value": 5})`.
    fn spread_ignores(&self, value: &Expr, path: &[&str], given: &[Expr]) -> bool {
        let Expr::Dict(dict) = value else {
            return false;
        };
        dict.keys.iter().zip(&dict.values).all(|(key, value)| {
            let Some(Expr::Constant(key)) = key else {
                return false;
            };
            let Constant::Str(key) = &key.value else {
                return false;
            };
            self.set_ignores(&key.split('.').collect::<Vec<_>>(), value, path, given)
        })
    }

    /// Whether the call at `path` still ignores its arguments once the mock's
    /// attribute at `chain` is set to `value`.
    fn set_ignores(&self, chain: &[&str], value: &Expr, path: &[&str], given: &[Expr]) -> bool {
        let shared = shared_steps(chain, path);
        match (&chain[shared..], &path[shared..]) {
            (["wraps", ..], _) => false,
            ([], rest) => self.ignores(value, rest, given),
            (["side_effect"], []) => answers_from_a_list(value) || self.ignores(value, &[], given),
            _ => true,
        }
    }

    /// Whether no use of `local` in the test shows the arguments of the call
    /// at `path`.
    fn shows_nothing(&self, local: &str, path: &[&str], given: &[Expr]) -> bool {
        let mut silent = true;
        for (range, chain, load) in &self.chains_of(local) {
            let chain: Vec<&str> = chain.split('.').skip(1).collect();
            if chain.is_empty() && (!load || given.iter().any(|value| value.range() == *range)) {
                continue;
            }
            // `inner = c.get`: the same mock under another name.
            if *load
                && let Some(rest) = path.strip_prefix(chain.as_slice())
                && let Some(alias) = self.named_at(*range)
            {
                silent &= alias != local
                    && !self.parameters.iter().any(|parameter| parameter == alias)
                    && count_bindings(self.body, alias) == 1
                    && self.shows_nothing(alias, rest, given);
            } else if chain.is_empty() {
                silent = false;
            } else if *load {
                let shared = shared_steps(&chain, path);
                silent &= match (&chain[shared..], &path[shared..]) {
                    ([], _) => false,
                    ([read, ..], []) => SILENT_READS.contains(read),
                    // Another function of the mock, but not what the mock
                    // keeps of the calls on all its functions.
                    ([read, ..], [_, ..]) => {
                        SILENT_READS.contains(read)
                            || ![
                                "assert_",
                                "call",
                                "mock_",
                                "method_calls",
                                "configure",
                                "attach",
                            ]
                            .iter()
                            .any(|word| read.starts_with(word))
                    }
                };
            } else {
                silent &= self
                    .assigned_at(*range)
                    .is_some_and(|value| self.set_ignores(&chain, value, path, given));
            }
        }
        silent
    }

    /// The longest attribute chain at each mention of `local`, and whether it is
    /// read there.
    fn chains_of(&self, local: &str) -> Vec<(TextRange, String, bool)> {
        let mut chains: Vec<(TextRange, String, bool)> = Vec::new();
        visit_exprs_in_statements(self.body, &mut |expr| {
            let load = match expr {
                Expr::Name(name) if name.id.as_str() == local => name.ctx.is_load(),
                Expr::Attribute(attribute) => attribute.ctx.is_load(),
                _ => return,
            };
            let Some(chain) = dotted(expr) else {
                return;
            };
            if chain != local && !chain.starts_with(&format!("{local}.")) {
                return;
            }
            let start = expr.range().start();
            match chains.iter_mut().find(|(range, ..)| range.start() == start) {
                Some(longest) if longest.0.len() < expr.range().len() => {
                    *longest = (expr.range(), chain, load);
                }
                Some(_) => {}
                None => chains.push((expr.range(), chain, load)),
            }
        });
        chains
    }

    /// The name a statement of the test gives the value at `range`.
    fn named_at(&self, range: TextRange) -> Option<&str> {
        self.assigned(&|target, value| match target {
            Expr::Name(name) if value.range() == range => Some(name.id.as_str()),
            _ => None,
        })
    }

    /// The value a plain assignment stores in the target at `range`.
    fn assigned_at(&self, range: TextRange) -> Option<&Expr> {
        self.assigned(&|target, value| (target.range() == range).then_some(value))
    }

    /// The first answer of `pick` for the target and value of an assignment
    /// that every run of the test makes.
    fn assigned<'b, T>(&'b self, pick: &dyn Fn(&'b Expr, &'b Expr) -> Option<T>) -> Option<T> {
        fn find<'b, T>(
            statements: &'b [Stmt],
            pick: &dyn Fn(&'b Expr, &'b Expr) -> Option<T>,
        ) -> Option<T> {
            statements.iter().find_map(|statement| match statement {
                Stmt::With(with) => find(&with.body, pick),
                Stmt::AsyncWith(with) => find(&with.body, pick),
                statement => {
                    let (target, value) = assignment(statement)?;
                    pick(target, value)
                }
            })
        }
        find(self.body, pick)
    }

    fn is_namespace(&self, callee: &Expr) -> bool {
        let Some(name) = dotted(callee) else {
            return false;
        };
        let first = name.split('.').next().unwrap_or(&name);
        let imported = self.test.imports.iter().any(|import| match name.as_str() {
            "SimpleNamespace" => {
                import.source_module == "types" && import.imported == "SimpleNamespace"
            }
            "types.SimpleNamespace" => {
                import.imported == "types" || import.source_module == "types"
            }
            _ => false,
        });
        imported
            && count_bindings(self.body, first) == 0
            && !self.test.constant_rebinding.module_rebinds(first)
    }
}

/// The target and the value of `name = value` and `name: type = value`.
fn assignment(statement: &Stmt) -> Option<(&Expr, &Expr)> {
    match statement {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => Some((target, &assign.value)),
            _ => None,
        },
        Stmt::AnnAssign(assign) => Some((&assign.target, assign.value.as_deref()?)),
        _ => None,
    }
}

fn shared_steps(chain: &[&str], path: &[&str]) -> usize {
    chain
        .iter()
        .zip(path)
        .take_while(|(one, other)| one == other)
        .count()
}

/// [`argument_names`] leaves out what looks like an instance.
fn all_argument_names(args: &ast::Arguments) -> Vec<String> {
    let mut names = argument_names(args);
    names.extend(["self".to_string(), "cls".to_string()]);
    names
}

/// The functions and lambdas `statements` bind that name none of their
/// parameters. `replaced` is asked whether something else may be behind the
/// name; a text that spells it (`setattr(module, "fake", ..)`) counts too.
pub(in crate::analysis::language::python) fn deaf_module_functions(
    statements: &[Stmt],
    replaced: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut names: Vec<String> = statements
        .iter()
        .filter_map(|statement| match assignment(statement) {
            Some((Expr::Name(target), value @ Expr::Lambda(_))) => {
                is_deaf_lambda(value).then(|| target.id.to_string())
            }
            _ => is_deaf_function(statement)
                .then(|| defined_name(statement).map(str::to_string))
                .flatten(),
        })
        .filter(|name| !replaced(name))
        .collect();
    if !names.is_empty() {
        visit_exprs_in_statements(statements, &mut |expr| {
            if let Expr::Constant(constant) = expr
                && let Constant::Str(text) = &constant.value
            {
                names.retain(|name| text.rsplit('.').next() != Some(name.as_str()));
            }
        });
    }
    names
}

/// The name a function definition binds.
fn defined_name(statement: &Stmt) -> Option<&str> {
    match statement {
        Stmt::FunctionDef(function) => Some(function.name.as_str()),
        Stmt::AsyncFunctionDef(function) => Some(function.name.as_str()),
        _ => None,
    }
}

/// Whether `statement` defines a function without a decorator that names none
/// of its parameters.
fn is_deaf_function(statement: &Stmt) -> bool {
    let (decorators, args, body) = match statement {
        Stmt::FunctionDef(function) => (&function.decorator_list, &function.args, &function.body),
        Stmt::AsyncFunctionDef(function) => {
            (&function.decorator_list, &function.args, &function.body)
        }
        _ => return false,
    };
    decorators.is_empty()
        && names_none_of(&all_argument_names(args), |visit| {
            visit_every_expr(body, visit);
        })
}

fn is_deaf_lambda(value: &Expr) -> bool {
    matches!(value, Expr::Lambda(lambda)
    if names_none_of(&all_argument_names(&lambda.args), |visit| {
        walk_expr(&lambda.body, &mut |expr| visit(expr));
    }))
}

/// Visits every expression in the body of a stand-in, also those a shared walk
/// leaves out: the annotations of an inner function, the class of an `except`
/// and the values in a `case`.
pub(in crate::analysis::language::python) fn visit_every_expr(
    body: &[Stmt],
    visit: &mut dyn FnMut(&Expr),
) {
    visit_exprs_in_statements(body, &mut |expr| visit(expr));
    visit_statements(body, &mut |statement| {
        let (args, handlers) = match statement {
            Stmt::FunctionDef(function) => (Some(&function.args), None),
            Stmt::AsyncFunctionDef(function) => (Some(&function.args), None),
            Stmt::Try(attempt) => (None, Some(&attempt.handlers)),
            Stmt::TryStar(attempt) => (None, Some(&attempt.handlers)),
            Stmt::Match(choice) => {
                for case in &choice.cases {
                    visit_pattern(&case.pattern, visit);
                }
                (None, None)
            }
            _ => (None, None),
        };
        for annotation in args
            .into_iter()
            .flat_map(|args| {
                args.posonlyargs
                    .iter()
                    .chain(&args.args)
                    .chain(&args.kwonlyargs)
            })
            .filter_map(|argument| argument.def.annotation.as_deref())
        {
            walk_expr(annotation, &mut |expr| visit(expr));
        }
        for ast::ExceptHandler::ExceptHandler(handler) in handlers.into_iter().flatten() {
            if let Some(caught) = handler.type_.as_deref() {
                walk_expr(caught, &mut |expr| visit(expr));
            }
        }
    });
}

fn visit_pattern(pattern: &ast::Pattern, visit: &mut dyn FnMut(&Expr)) {
    let (values, inner): (&[Expr], Vec<&ast::Pattern>) = match pattern {
        ast::Pattern::MatchValue(value) => (std::slice::from_ref(&value.value), Vec::new()),
        ast::Pattern::MatchSequence(sequence) => (&[], sequence.patterns.iter().collect()),
        ast::Pattern::MatchMapping(mapping) => (&mapping.keys, mapping.patterns.iter().collect()),
        ast::Pattern::MatchClass(class) => (
            std::slice::from_ref(&class.cls),
            class.patterns.iter().chain(&class.kwd_patterns).collect(),
        ),
        ast::Pattern::MatchAs(named) => (&[], named.pattern.as_deref().into_iter().collect()),
        ast::Pattern::MatchOr(choices) => (&[], choices.patterns.iter().collect()),
        ast::Pattern::MatchSingleton(_) | ast::Pattern::MatchStar(_) => (&[], Vec::new()),
    };
    for value in values {
        walk_expr(value, &mut |expr| visit(expr));
    }
    for pattern in inner {
        visit_pattern(pattern, visit);
    }
}

/// Whether what `walk` visits names none of `parameters`, and no builtin that
/// could look them up.
pub(in crate::analysis::language::python) fn names_none_of(
    parameters: &[String],
    walk: impl FnOnce(&mut dyn FnMut(&Expr)),
) -> bool {
    let mut named = false;
    walk(&mut |expr| {
        if let Expr::Name(name) = expr {
            let name = name.id.as_str();
            named |= parameters.iter().any(|parameter| parameter == name)
                // `sys._getframe()` and `inspect.currentframe()` show them too.
                || matches!(
                    name,
                    "locals" | "vars" | "eval" | "exec" | "sys" | "inspect"
                );
        }
    });
    !named
}

/// A `side_effect` that is no function: answers in a list, or a built-in
/// exception to raise.
fn answers_from_a_list(value: &Expr) -> bool {
    let is_exception = |expr: &Expr| matches!(expr, Expr::Name(name) if builtin_exception_parent(name.id.as_str()).is_some());
    match value {
        Expr::List(_) | Expr::Tuple(_) => true,
        Expr::Constant(ast::ExprConstant { value, .. }) => matches!(value, Constant::None),
        Expr::Call(call) => is_exception(&call.func),
        value => is_exception(value),
    }
}

/// Whether `callee` names one of the three mock classes of `unittest.mock`.
fn is_mock_class(test: &PythonTest, callee: &Expr) -> bool {
    let Some(callee) = expr_full_name(callee) else {
        return false;
    };
    let (module, class) = callee.rsplit_once('.').unwrap_or(("", &callee));
    if !matches!(class, "Mock" | "MagicMock" | "AsyncMock") {
        return false;
    }
    let first = callee.split('.').next().unwrap_or(&callee);
    let mut bound = test.imports.iter().filter(|import| {
        import.alias == first || import.alias.is_empty() && import.imported == first
    });
    let (Some(import), None) = (bound.next(), bound.next()) else {
        return false;
    };
    !test.constant_rebinding.module_rebinds(first)
        && match module {
            "" => {
                import.imported == class
                    && matches!(import.source_module.as_str(), "unittest.mock" | "mock")
            }
            "mock" => {
                import.imported == "mock"
                    && matches!(import.source_module.as_str(), "unittest" | "")
            }
            _ => false,
        }
}
