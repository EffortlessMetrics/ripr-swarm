//! What one piece of code outside the tests writes, calls and binds.

use super::super::super::module_constants::{
    visit_exprs_in_statements, visit_statement_exprs, visit_statements, walk_expr,
};
use super::super::{Replaced, callee_text, is_python_identifier_char};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct CodeFacts {
    pub(super) replaced: Replaced,
    pub(super) calls: Vec<Call>,
    /// The names each name may be bound to: by an assignment, a loop or a
    /// parameter's default.
    pub(super) aliases: BTreeMap<String, BTreeSet<String>>,
    /// Parameters of the code's functions, and the words of its strings: each
    /// may name a fixture.
    pub(super) words: BTreeSet<String>,
    parameters: BTreeSet<String>,
}

pub(super) struct Call {
    callee: String,
    /// The names it hands over: bare ones, last names of dotted ones, those in
    /// a literal container and, in a call made only for its effect, the words
    /// of its strings.
    pub(super) handed: Vec<String>,
}

impl CodeFacts {
    /// Read `stmt` with all it holds. In a method, `receiver` is its first
    /// parameter: a write on it changes the test object.
    pub(super) fn read(&mut self, stmt: &Stmt, receiver: Option<&str>) {
        let suite = std::slice::from_ref(stmt);
        let receiver = receiver.filter(|receiver| !rebinds(stmt, receiver));
        self.replaced.read(suite, receiver);
        visit_statements(suite, &mut |stmt| self.read_bindings(stmt));
        visit_exprs_in_statements(suite, &mut |expr| self.read_expr(expr));
    }

    /// Read what a class or compound statement holds outside its suites.
    pub(super) fn read_header(&mut self, stmt: &Stmt) {
        if let Stmt::For(stmt) = stmt {
            self.replaced.read_target(&stmt.target, None);
        }
        if let Stmt::With(stmt) = stmt {
            for target in stmt
                .items
                .iter()
                .filter_map(|item| item.optional_vars.as_ref())
            {
                self.replaced.read_target(target, None);
            }
        }
        self.read_bindings(stmt);
        visit_statement_exprs(stmt, &mut |expr| {
            self.replaced.read_expr(expr, None);
            self.read_expr(expr);
        });
    }

    pub(super) fn read_decorator(&mut self, decorator: &Expr) {
        self.read_effect(decorator);
        walk_expr(decorator, &mut |expr| self.read_expr(expr));
    }

    /// Read a function's parameters, with the names their defaults bind.
    pub(super) fn read_parameters(&mut self, args: &ast::Arguments) {
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            let name = arg.def.arg.to_string();
            for value in arg.default.iter().flat_map(|default| names_in(default)) {
                self.bind_name(&name, value);
            }
            self.words.insert(name.clone());
            self.parameters.insert(name);
        }
        for arg in [&args.vararg, &args.kwarg].into_iter().flatten() {
            self.parameters.insert(arg.arg.to_string());
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.replaced.merge(&other.replaced);
        self.calls.extend(other.calls);
        for (alias, values) in other.aliases {
            self.aliases.entry(alias).or_default().extend(values);
        }
        self.words.extend(other.words);
        self.parameters.extend(other.parameters);
    }

    pub(super) fn bind_name(&mut self, alias: &str, value: String) {
        self.aliases
            .entry(alias.to_string())
            .or_default()
            .insert(value);
    }

    /// Whether a parameter, under any alias, is handed to a function that may
    /// write it.
    pub(super) fn hands_parameters_on(&self, modules: &BTreeMap<String, String>) -> bool {
        let mut pending: Vec<&String> = self
            .calls
            .iter()
            .filter(|call| self.may_write(call, modules))
            .flat_map(|call| &call.handed)
            .collect();
        let mut seen: BTreeSet<&String> = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if self.parameters.contains(name) {
                return true;
            }
            if seen.insert(name) {
                pending.extend(self.aliases.get(name).into_iter().flatten());
            }
        }
        false
    }

    /// Whether `call` runs a function of another test file, which may replace
    /// what it is handed: one imported from a module that is named like test
    /// support, one a fixture hands over, or a method this file does not
    /// import the object of.
    pub(super) fn may_write(&self, call: &Call, modules: &BTreeMap<String, String>) -> bool {
        if call.handed.is_empty() {
            return false;
        }
        let root = call.callee.split('.').next().unwrap_or(&call.callee);
        modules.get(root).map_or_else(
            || call.callee == root && self.parameters.contains(root),
            |module| is_test_support(module),
        )
    }

    fn read_bindings(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Expr(statement) => self.read_effect(&statement.value),
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    self.bind(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.bind(&assign.target, value);
                }
            }
            Stmt::For(stmt) => self.bind_each(&stmt.target, &stmt.iter),
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    self.read_effect(&item.context_expr);
                }
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    self.read_effect(&item.context_expr);
                }
            }
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.read_effect(decorator);
                }
            }
            Stmt::FunctionDef(function) => {
                for decorator in &function.decorator_list {
                    self.read_effect(decorator);
                }
            }
            _ => {}
        }
    }

    fn read_expr(&mut self, expr: &Expr) {
        match expr {
            // `CLIENT = Client(Stats)` builds an object from the class, and
            // `assert_registered(Stats)` checks it.
            Expr::Call(call)
                if !callee_text(&call.func).is_some_and(|callee| {
                    let last = callee.rsplit('.').next().unwrap_or(&callee);
                    names_a_class(last) || last.starts_with("assert")
                }) =>
            {
                self.push_call(call, false);
            }
            Expr::NamedExpr(named) => self.bind(&named.target, &named.value),
            Expr::ListComp(comp) => self.bind_generators(&comp.generators),
            Expr::SetComp(comp) => self.bind_generators(&comp.generators),
            Expr::DictComp(comp) => self.bind_generators(&comp.generators),
            Expr::GeneratorExp(comp) => self.bind_generators(&comp.generators),
            Expr::Constant(constant) => {
                if let Constant::Str(text) = &constant.value {
                    self.words.extend(words(text));
                }
            }
            _ => {}
        }
    }

    /// A call that is a whole statement, `with` item or decorator runs for its
    /// effect, whatever its name: `with Swapped(Stats):`. A string it is
    /// handed can name what it replaces.
    fn read_effect(&mut self, value: &Expr) {
        match value {
            Expr::Call(call)
                if !callee_text(&call.func).is_some_and(|callee| {
                    callee
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| last.starts_with("assert"))
                }) =>
            {
                self.push_call(call, true);
            }
            Expr::Await(awaited) => self.read_effect(&awaited.value),
            _ => {}
        }
    }

    fn bind(&mut self, target: &Expr, value: &Expr) {
        match target {
            Expr::Name(name) => {
                for value in names_in(value) {
                    self.bind_name(&name.id, value);
                }
            }
            Expr::Attribute(attribute) => {
                for value in names_in(value) {
                    self.bind_name(&attribute.attr, value);
                }
            }
            Expr::Starred(starred) => self.bind(&starred.value, value),
            // Element by element would be exact; any may hold the class.
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for target in elts {
                    self.bind(target, value);
                }
            }
            _ => {}
        }
    }

    /// Bind a loop's target to every name of its iterable
    /// (`enumerate([Stats])`).
    fn bind_each(&mut self, target: &Expr, iterable: &Expr) {
        walk_expr(iterable, &mut |expr| self.bind(target, expr));
    }

    fn bind_generators(&mut self, generators: &[ast::Comprehension]) {
        for generator in generators {
            self.bind_each(&generator.target, &generator.iter);
        }
    }

    fn push_call(&mut self, call: &ast::ExprCall, for_effect: bool) {
        let Some(callee) = callee_text(&call.func) else {
            return;
        };
        let mut handed = Vec::new();
        for argument in call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value))
        {
            handed.extend(names_in(argument));
            if for_effect
                && let Expr::Constant(constant) = argument
                && let Constant::Str(text) = &constant.value
            {
                handed.extend(words(text));
            }
        }
        self.calls.push(Call { callee, handed });
    }
}

/// Whether `module`, a dotted path that ends in the imported name, is a file
/// of test support: imported relative to the test file, or named like one.
fn is_test_support(module: &str) -> bool {
    /// Libraries with `test`, `mock` or the like in a name.
    const LIBRARIES: [&str; 14] = [
        "django",
        "fastapi",
        "flask",
        "hypothesis",
        "mock",
        "model_bakery",
        "numpy",
        "pandas",
        "pytest",
        "rest_framework",
        "sqlalchemy",
        "starlette",
        "twisted",
        "unittest",
    ];
    const WORDS: [&str; 10] = [
        "test", "conftest", "helper", "fixture", "support", "stub", "fake", "mock", "double",
        "util",
    ];
    let root = module.split('.').next().unwrap_or(module);
    if root.is_empty() {
        return true;
    }
    if LIBRARIES.contains(&root) || root.starts_with("pytest_") {
        return false;
    }
    // The last segment is the imported name unless it is the only one.
    let path = module.rsplit_once('.').map_or(module, |(path, _)| path);
    // `app.utils` is the program's; `utils` stands beside the tests.
    path.split('.').any(|segment| {
        let segment = segment.to_ascii_lowercase();
        WORDS
            .iter()
            .filter(|word| **word != "util" || path == root)
            .any(|word| segment.contains(word))
    })
}

/// Whether `stmt`, a method, binds `name` again: `for cls in classes:`, or a
/// nested function with a parameter of that name.
fn rebinds(stmt: &Stmt, name: &str) -> bool {
    let mut times = 0_usize;
    let mut count = |args: &ast::Arguments| {
        times += args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .filter(|arg| arg.def.arg.as_str() == name)
            .count();
    };
    visit_statements(std::slice::from_ref(stmt), &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => count(&function.args),
        Stmt::AsyncFunctionDef(function) => count(&function.args),
        _ => {}
    });
    let mut bound = false;
    visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| match expr {
        Expr::Name(found) => {
            bound |= found.id.as_str() == name && matches!(found.ctx, ast::ExprContext::Store);
        }
        Expr::Lambda(lambda) => count(&lambda.args),
        _ => {}
    });
    bound || times > 1
}

fn names_a_class(name: &str) -> bool {
    name.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
}

/// The names `expr` holds: itself, the last name of a dotted one, or those of
/// a literal container.
fn names_in(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::Name(name) => vec![name.id.to_string()],
        Expr::Attribute(attribute) => vec![attribute.attr.to_string()],
        Expr::Starred(starred) => names_in(&starred.value),
        Expr::Tuple(ast::ExprTuple { elts, .. })
        | Expr::List(ast::ExprList { elts, .. })
        | Expr::Set(ast::ExprSet { elts, .. }) => elts.iter().flat_map(names_in).collect(),
        Expr::Dict(dict) => dict.values.iter().flat_map(names_in).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value == Constant::Bool(false))
}
