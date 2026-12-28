//! Names a test module replaces for good, and the tests whose calls are
//! known to run the replacement (#21626).
//!
//! `from shop import fee` followed by a module-level `def fee(x): return 30`
//! hands every later `fee(10)` to the stand-in. Credit is withheld from a
//! test only when that is all its assertions can read, so each part is shown
//! and anything not shown keeps the existing reading:
//!
//! - the module replaces the name and the replacement cannot run the owner
//!   ([`replacements`]);
//! - nothing rewires the replacement afterwards ([`Replacement::stateless`],
//!   [`rewired`]);
//! - no hook of the module reaches production code ([`hooks_are_inert`]);
//! - the test is closed: every value it reads comes from a replaced name, a
//!   literal or a builtin ([`closed_calls`]).

use super::super::PythonTest;
use super::super::source_utils::SourceText;
use super::{
    ScopeBindings, collect_scope_bindings, collect_target_names, visit_exprs_in_statements,
    visit_statements, visit_statements_while, walrus_target_names, words,
};
use rustpython_parser::ast::{self, Expr, ExprContext, Ranged, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

/// Names that reach another object by a run-time lookup.
const LOOKUPS: [&str; 13] = [
    "__builtins__",
    "__dict__",
    "__globals__",
    "__import__",
    "__subclasses__",
    "__wrapped__",
    "compile",
    "eval",
    "exec",
    "getattr",
    "globals",
    "locals",
    "vars",
];

/// Builtins that hand back only what their arguments hold.
const PLAIN_BUILTINS: [&str; 33] = [
    "abs",
    "all",
    "any",
    "bool",
    "bytes",
    "chr",
    "dict",
    "divmod",
    "enumerate",
    "filter",
    "float",
    "frozenset",
    "int",
    "isinstance",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "min",
    "next",
    "ord",
    "print",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
];

/// One module's facts the checks below share.
struct ModuleReading<'a> {
    source: &'a str,
    statements: &'a [Stmt],
    /// How often each name is bound at module scope.
    counts: &'a HashMap<&'a str, usize>,
    /// Names any function declares `global`.
    globals: &'a [String],
    /// `Mock` / `MagicMock` bound once, by `from unittest.mock import`.
    mocks: Vec<&'a str>,
}

/// The statement that replaces an imported name for good.
struct Replacement {
    /// Index of the statement in the module.
    statement: usize,
    /// A `def` or lambda with literal defaults: a call cannot change what a
    /// later call returns. A class, a mock or a mutable default can be wired
    /// to the owner by any code that names it.
    stateless: bool,
}

/// For each test, the replaced names it calls when the test can read nothing
/// but what those calls do; empty for every other test.
pub(super) fn stand_ins_called(
    source: &SourceText<'_>,
    statements: &[Stmt],
    counts: &HashMap<&str, usize>,
    globals: &[String],
    assigned_attributes: &[String],
    tests: &[PythonTest],
) -> Vec<Vec<String>> {
    let none = || vec![Vec::new(); tests.len()];
    let module = ModuleReading {
        source,
        statements,
        counts,
        globals,
        mocks: plain_mocks(statements, counts),
    };
    let mut replaced = replacements(&module, assigned_attributes);
    if replaced.is_empty() || !hooks_are_inert(&module, &replaced) {
        return none();
    }
    let functions = test_functions(&module);
    let Some(tokens) = name_tokens(source) else {
        return none();
    };
    let uncalled = uncalled_functions(&module, &tokens, &replaced);
    // A name some other code may rewire is not a stand-in, and a test that
    // spells it is then not closed either. Each round drops a name or ends.
    const ROUNDS: usize = 8;
    for _ in 0..ROUNDS {
        let calls: Vec<Option<BTreeSet<&str>>> = functions
            .iter()
            .map(|function| closed_calls(&module, function, &replaced))
            .collect();
        let closed: Vec<Range<usize>> = functions
            .iter()
            .zip(&calls)
            .filter(|(_, calls)| calls.is_some())
            .map(|(function, _)| function.range.clone())
            .collect();
        let rewired = rewired(&module, &tokens, &replaced, &closed, &uncalled);
        if rewired.is_empty() {
            let by_line: HashMap<usize, (&TestFunction<'_>, &BTreeSet<&str>)> = functions
                .iter()
                .zip(&calls)
                .filter_map(|(function, calls)| {
                    let line = source.line_for_offset(function.range.start);
                    calls.as_ref().map(|calls| (line, (function, calls)))
                })
                .collect();
            return tests
                .iter()
                .map(|test| {
                    by_line
                        .get(&test.line)
                        .filter(|(function, _)| function.qualified_name == test.qualified_name)
                        .map(|(_, calls)| calls.iter().map(|name| (*name).to_string()).collect())
                        .unwrap_or_default()
                })
                .collect();
        }
        for name in &rewired {
            replaced.remove(name.as_str());
        }
        if replaced.is_empty() {
            return none();
        }
    }
    none()
}

fn plain_mocks<'a>(statements: &'a [Stmt], counts: &HashMap<&str, usize>) -> Vec<&'a str> {
    let mut mocks = Vec::new();
    for stmt in statements {
        if let Stmt::ImportFrom(import) = stmt
            && import.module.as_ref().map(|module| module.as_str()) == Some("unittest.mock")
        {
            for alias in &import.names {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                if matches!(alias.name.as_str(), "Mock" | "MagicMock")
                    && counts.get(bound) == Some(&1)
                {
                    mocks.push(bound);
                }
            }
        }
    }
    mocks
}

impl ModuleReading<'_> {
    fn text(&self, node: &impl Ranged) -> &str {
        let range = node.range();
        self.source
            .get(usize::from(range.start())..usize::from(range.end()))
            .unwrap_or("")
    }

    /// Whether `text` spells no name of the module but `pytest`, a plain mock
    /// and the `known` ones, no `import`, no name a `global` may bind and no
    /// run-time lookup. Python folds a non-ASCII spelling to an ASCII name,
    /// so such a word is not known.
    fn is_inert(&self, text: &str, known: &dyn Fn(&str) -> bool) -> bool {
        words(text).all(|word| {
            known(word)
                || (word.is_ascii()
                    && word != "import"
                    && !LOOKUPS.contains(&word)
                    && !self.globals.iter().any(|global| global == word)
                    && (!self.counts.contains_key(word)
                        || word == "pytest"
                        || self.mocks.contains(&word)))
        })
    }

    fn defines(&self, name: &str) -> bool {
        self.counts.contains_key(name)
    }
}

/// How often `name` stands in `text` as a whole identifier.
fn identifier_mentions(text: &str, name: &str) -> usize {
    words(text).filter(|word| *word == name).count()
}

/// Names the module imports with `from ... import` and then replaces for
/// good, so that every later call of the bare name runs the replacement and
/// not the import. All of this must be shown:
///
/// - every binding of the name is a top-level statement: an import, a `def`,
///   a `class` or a one-name assignment. A binding under `if` / `try` / a
///   loop may not run, and `global` or a walrus may bind it elsewhere;
/// - the last of them is a `def`, a `class` or an assignment, written after
///   a `from ... import` of the name;
/// - that statement names the name once, as what it binds. A body or value
///   that uses the name may wrap the import (`fee = logged(fee)`);
/// - no other top-level statement but an import, `def` or `class` names it,
///   so no saved copy (`_fee = fee`) can carry the import into the stand-in;
/// - the replacement is inert: its whole text (decorators, defaults, bases
///   and body) spells no other name the module binds, so it cannot run the
///   owner through a second import name (`from shop.core import fee as
///   real`), the owner's module, a helper or a decorator, and no name that
///   looks one up at run time (`globals`, `getattr`, `__import__`). A `Mock`
///   or `MagicMock` imported from `unittest.mock` is the one module name it
///   may spell, and it holds no `import` of its own;
/// - the module assigns no attribute of that name (`m.fee = core.fee` in a
///   `setup_module`) and spells it in no string (`setattr(m, "fee", ...)`).
fn replacements<'a>(
    module: &ModuleReading<'a>,
    assigned_attributes: &[String],
) -> BTreeMap<&'a str, Replacement> {
    #[derive(Clone, Copy, PartialEq)]
    enum Binding {
        FromImport,
        OtherImport,
        Replacement,
    }
    // Per name: its top-level bindings in order, with the statement's index.
    let mut bindings: BTreeMap<&str, Vec<(Binding, usize)>> = BTreeMap::new();
    let mut bind = |name, binding, index| {
        bindings.entry(name).or_default().push((binding, index));
    };
    for (index, stmt) in module.statements.iter().enumerate() {
        match stmt {
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                    bind(name, Binding::FromImport, index);
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    let name = alias.asname.as_ref().map_or_else(
                        || alias.name.as_str().split('.').next().unwrap_or(""),
                        |name| name.as_str(),
                    );
                    bind(name, Binding::OtherImport, index);
                }
            }
            Stmt::FunctionDef(function) => {
                bind(function.name.as_str(), Binding::Replacement, index);
            }
            Stmt::ClassDef(class) => bind(class.name.as_str(), Binding::Replacement, index),
            Stmt::Assign(assign) => {
                if let [Expr::Name(target)] = assign.targets.as_slice() {
                    bind(target.id.as_str(), Binding::Replacement, index);
                }
            }
            _ => {}
        }
    }
    let walrus = walrus_target_names(module.source);
    bindings
        .into_iter()
        .filter_map(|(name, found)| {
            let Some((&(Binding::Replacement, last), earlier)) = found.split_last() else {
                return None;
            };
            let replaced = earlier
                .iter()
                .any(|(binding, _)| *binding == Binding::FromImport)
                && module.counts.get(name) == Some(&found.len())
                && !module.globals.iter().any(|global| global == name)
                && !walrus.contains(name)
                && !assigned_attributes
                    .iter()
                    .any(|attribute| attribute == name)
                && !module.source.contains(&format!("\"{name}\""))
                && !module.source.contains(&format!("'{name}'"))
                && module.statements.iter().enumerate().all(|(index, stmt)| {
                    if index == last {
                        let text = module.text(stmt);
                        // A statement's range starts at `def` / `class`, so
                        // its decorators are refused apart.
                        let decorated = match stmt {
                            Stmt::FunctionDef(function) => !function.decorator_list.is_empty(),
                            Stmt::ClassDef(class) => !class.decorator_list.is_empty(),
                            _ => false,
                        };
                        return !decorated
                            && identifier_mentions(text, name) == 1
                            && module.is_inert(text, &|word| word == name);
                    }
                    matches!(
                        stmt,
                        Stmt::Import(_)
                            | Stmt::ImportFrom(_)
                            | Stmt::FunctionDef(_)
                            | Stmt::AsyncFunctionDef(_)
                            | Stmt::ClassDef(_)
                    ) || identifier_mentions(module.text(stmt), name) == 0
                });
            let statement = module.statements.get(last)?;
            replaced.then(|| {
                let stateless = match statement {
                    Stmt::FunctionDef(function) => literal_defaults(&function.args),
                    Stmt::Assign(assign) => matches!(
                        assign.value.as_ref(),
                        Expr::Lambda(lambda) if literal_defaults(&lambda.args)
                    ),
                    _ => false,
                };
                (
                    name,
                    Replacement {
                        statement: last,
                        stateless,
                    },
                )
            })
        })
        .collect()
}

/// Whether every parameter default is a plain literal, so no call can leave
/// anything behind in one.
fn literal_defaults(args: &ast::Arguments) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter_map(|arg| arg.default.as_deref())
        .all(|default| match default {
            Expr::Constant(_) => true,
            Expr::UnaryOp(unary) => matches!(unary.operand.as_ref(), Expr::Constant(_)),
            _ => false,
        })
}

/// A check of one function: its statement, name and decorators, and whether
/// it is a method of a class with a base.
type FunctionCheck<'a> = dyn Fn(&Stmt, &str, &[Expr], bool) -> bool + 'a;

/// Whether nothing the runner executes around a test can reach production
/// code: such a hook may wire the stand-in to the owner, keep the owner's
/// value for the test, or check the owner itself. Hooks are setup and
/// teardown functions, `pytest_*` functions, autouse fixtures and any
/// function under another decorator; each must spell no module name but the
/// replaced ones. Module statements that run code are held to the same, and
/// a mark or plugin list that names fixtures by string is refused.
fn hooks_are_inert(module: &ModuleReading<'_>, replaced: &BTreeMap<&str, Replacement>) -> bool {
    fn is_hook_name(name: &str) -> bool {
        const PREFIXES: [&str; 8] = [
            "setup",
            "teardown",
            "setUp",
            "tearDown",
            "asyncSetUp",
            "asyncTearDown",
            "pytest_",
            "__",
        ];
        name == "load_tests" || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
    }
    let known = |word: &str| replaced.contains_key(word);
    // `overrides`: the function is a method of a class with a base, whose
    // runner may call any method by name.
    let function_is_inert =
        |stmt: &Stmt, name: &str, decorators: &[Expr], overrides: bool| -> bool {
            let on_request = |decorator: &Expr| {
                let text = module.text(decorator);
                matches!(
                    text.split('(').next(),
                    Some("pytest.fixture" | "fixture" | "staticmethod" | "classmethod")
                ) && !text.contains("autouse")
                    && !text.contains("**")
            };
            let is_test = name.starts_with("test");
            let implicit = is_hook_name(name)
                || (!is_test && (overrides || !decorators.iter().all(on_request)));
            let known = |word: &str| word == name || known(word);
            !implicit
                || (module.is_inert(module.text(stmt), &known)
                    && decorators
                        .iter()
                        .all(|decorator| module.is_inert(module.text(decorator), &known)))
        };
    fn suite_is_inert(
        module: &ModuleReading<'_>,
        statements: &[Stmt],
        overrides: bool,
        known: &dyn Fn(&str) -> bool,
        function_is_inert: &FunctionCheck<'_>,
    ) -> bool {
        statements.iter().all(|stmt| match stmt {
            Stmt::FunctionDef(function) => function_is_inert(
                stmt,
                function.name.as_str(),
                &function.decorator_list,
                overrides,
            ),
            Stmt::AsyncFunctionDef(function) => function_is_inert(
                stmt,
                function.name.as_str(),
                &function.decorator_list,
                overrides,
            ),
            Stmt::ClassDef(class) => suite_is_inert(
                module,
                &class.body,
                !class.bases.is_empty() || !class.keywords.is_empty(),
                known,
                function_is_inert,
            ),
            // `setup_module = core.prepare` is a hook too.
            Stmt::Assign(assign) => {
                let mut targets = ScopeBindings::default();
                for target in &assign.targets {
                    collect_target_names(target, &mut targets);
                }
                !targets.names.iter().any(|name| is_hook_name(name))
                    || module.is_inert(module.text(stmt), known)
            }
            Stmt::Import(_)
            | Stmt::ImportFrom(_)
            | Stmt::AnnAssign(_)
            | Stmt::AugAssign(_)
            | Stmt::Pass(_) => true,
            Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => true,
            // No test runner takes this branch.
            Stmt::If(branch)
                if matches!(
                    module.text(branch.test.as_ref()),
                    "__name__ == \"__main__\"" | "__name__ == '__main__'"
                ) && branch.orelse.is_empty() =>
            {
                true
            }
            Stmt::If(branch) => [&branch.body, &branch.orelse]
                .into_iter()
                .all(|suite| suite_is_inert(module, suite, overrides, known, function_is_inert)),
            Stmt::Try(branch) => [&branch.body, &branch.orelse, &branch.finalbody]
                .into_iter()
                .chain(branch.handlers.iter().map(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    &handler.body
                }))
                .all(|suite| suite_is_inert(module, suite, overrides, known, function_is_inert)),
            _ => module.is_inert(module.text(stmt), known),
        })
    }
    !module.source.contains("usefixtures")
        && !module.source.contains("pytest_plugins")
        && suite_is_inert(module, module.statements, false, &known, &function_is_inert)
}

/// A `test*` function of the module or of one of its top-level classes.
struct TestFunction<'a> {
    qualified_name: String,
    in_class: bool,
    range: Range<usize>,
    args: &'a ast::Arguments,
    body: &'a [Stmt],
    /// Parameters a `pytest.mark.parametrize` of the test itself supplies.
    /// Its decorators spell no name of the module, so the rows hold literals.
    row_values: Vec<&'a str>,
}

/// The names `@pytest.mark.parametrize("a, b", rows)` binds, when it hands
/// the row values straight to the test (no `indirect=`).
fn row_values(decorator: &Expr) -> Vec<&str> {
    let Expr::Call(call) = decorator else {
        return Vec::new();
    };
    let (Expr::Attribute(callee), [Expr::Constant(names), _]) =
        (call.func.as_ref(), call.args.as_slice())
    else {
        return Vec::new();
    };
    let only_ids = call.keywords.iter().all(|keyword| {
        keyword
            .arg
            .as_ref()
            .is_some_and(|name| name.as_str() == "ids")
    });
    match &names.value {
        ast::Constant::Str(names) if callee.attr.as_str() == "parametrize" && only_ids => {
            names.split(',').map(str::trim).collect()
        }
        _ => Vec::new(),
    }
}

/// The tests that run as written: only `pytest.mark` decorators that spell
/// no production name, in no class or one without a base of its own.
fn test_functions<'a>(module: &ModuleReading<'a>) -> Vec<TestFunction<'a>> {
    fn collect<'a>(
        module: &ModuleReading<'a>,
        statements: &'a [Stmt],
        class: Option<&str>,
        out: &mut Vec<TestFunction<'a>>,
    ) {
        let marks_only = |decorators: &[Expr]| {
            decorators.iter().all(|decorator| {
                let text = module.text(decorator);
                text.starts_with("pytest.mark.") && module.is_inert(text, &|_| false)
            })
        };
        for stmt in statements {
            let (name, args, body, decorators) = match stmt {
                Stmt::FunctionDef(function) => (
                    function.name.as_str(),
                    &function.args,
                    &function.body,
                    &function.decorator_list,
                ),
                Stmt::AsyncFunctionDef(function) => (
                    function.name.as_str(),
                    &function.args,
                    &function.body,
                    &function.decorator_list,
                ),
                Stmt::ClassDef(found) if class.is_none() => {
                    let plain_bases = found.keywords.is_empty()
                        && found.bases.iter().all(|base| {
                            matches!(
                                module.text(base),
                                "object" | "TestCase" | "unittest.TestCase"
                            )
                        });
                    if plain_bases && marks_only(&found.decorator_list) {
                        collect(module, &found.body, Some(found.name.as_str()), out);
                    }
                    continue;
                }
                _ => continue,
            };
            if name.starts_with("test") && marks_only(decorators) {
                let range = stmt.range();
                out.push(TestFunction {
                    qualified_name: class
                        .map_or_else(|| name.to_string(), |class| format!("{class}.{name}")),
                    in_class: class.is_some(),
                    range: usize::from(range.start())..usize::from(range.end()),
                    args,
                    body,
                    row_values: decorators.iter().flat_map(row_values).collect(),
                });
            }
        }
    }
    let mut functions = Vec::new();
    collect(module, module.statements, None, &mut functions);
    functions
}

/// The replaced names a closed test calls, or `None` when the test may read
/// something else. In a closed test each name is a replaced name being
/// called, a local the test binds, `pytest.raises` / `pytest.approx`,
/// `capsys` / `capfd` being read, a literal row value, a builtin or a builtin
/// exception. Any other parameter is a value from elsewhere whatever it is
/// called, and so are a module name and a member of `self`: each may hold the
/// owner's result (`@pytest.mark.parametrize("value", [core.fee(10)])`,
/// `self.result`).
fn closed_calls<'a>(
    module: &ModuleReading<'_>,
    function: &TestFunction<'_>,
    replaced: &BTreeMap<&'a str, Replacement>,
) -> Option<BTreeSet<&'a str>> {
    let args = function.args;
    if args.vararg.is_some() || args.kwarg.is_some() {
        return None;
    }
    let mut captures: Vec<&str> = Vec::new();
    let mut locals = ScopeBindings::default();
    for (index, arg) in args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .enumerate()
    {
        let name = arg.def.arg.as_str();
        // The receiver may be declared; the body may not spell it.
        let receiver = function.in_class && index == 0 && name == "self";
        let capture = matches!(name, "capsys" | "capfd") && !module.defines(name);
        let row_value = function.row_values.contains(&name);
        if arg.default.is_some() || !(receiver || capture || row_value) {
            return None;
        }
        if row_value {
            locals.names.push(name.to_string());
        } else if capture {
            captures.push(name);
        }
    }
    let mut plain = true;
    visit_statements(function.body, &mut |stmt| {
        plain &= matches!(
            stmt,
            Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Assert(_)
                | Stmt::Expr(_)
                | Stmt::With(_)
                | Stmt::If(_)
                | Stmt::For(_)
                | Stmt::While(_)
                | Stmt::Pass(_)
                | Stmt::Break(_)
                | Stmt::Continue(_)
                | Stmt::Return(_)
        );
    });
    if !plain {
        return None;
    }
    collect_scope_bindings(function.body, &mut locals);
    let locals: HashSet<&str> = locals.names.iter().map(String::as_str).collect();
    // A comprehension target lives only in its comprehension, so one that
    // shares a module name does not hide that name elsewhere in the test.
    let mut inner: HashSet<&str> = HashSet::new();
    visit_exprs_in_statements(function.body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Store
            && !locals.contains(name.id.as_str())
            && !module.defines(name.id.as_str())
        {
            // The closure sees the expression only for the call; keep the
            // name through the function body it was read from.
            if let Some(kept) = module
                .source
                .get(usize::from(name.range.start())..usize::from(name.range.end()))
            {
                inner.insert(kept);
            }
        }
    });
    let is_bound = |name: &str| locals.contains(name) || inner.contains(name);
    let is_capture = |name: &str| captures.contains(&name);
    let is_builtin_exception = |name: &str| {
        name.ends_with("Error")
            || name.ends_with("Warning")
            || matches!(
                name,
                "Exception"
                    | "BaseException"
                    | "StopIteration"
                    | "SystemExit"
                    | "KeyboardInterrupt"
            )
    };
    let is_special = |name: &str| {
        replaced.contains_key(name)
            || is_capture(name)
            || matches!(name, "pytest" | "self")
            || PLAIN_BUILTINS.contains(&name)
            || is_builtin_exception(name)
    };
    if locals.iter().chain(&inner).any(|name| is_special(name)) {
        return None;
    }
    let mut called = BTreeSet::new();
    let mut closed = true;
    // The walk reaches a call before its callee and an attribute before its
    // receiver, so each is noted by address when its parent is read.
    let mut callees: HashSet<*const Expr> = HashSet::new();
    let mut receivers: HashMap<*const Expr, bool> = HashMap::new();
    visit_exprs_in_statements(function.body, &mut |expr| {
        let at = std::ptr::from_ref(expr);
        match expr {
            Expr::Call(call) => {
                callees.insert(std::ptr::from_ref(call.func.as_ref()));
            }
            Expr::Attribute(attribute) => {
                let member = attribute.attr.as_str();
                let read = attribute.ctx == ExprContext::Load;
                closed &= read && !member.starts_with('_');
                let known = match attribute.value.as_ref() {
                    Expr::Name(name) if name.id.as_str() == "pytest" => {
                        matches!(member, "raises" | "approx") && callees.contains(&at)
                    }
                    Expr::Name(name) if is_capture(name.id.as_str()) => {
                        member == "readouterr" && callees.contains(&at)
                    }
                    _ => false,
                };
                receivers.insert(std::ptr::from_ref(attribute.value.as_ref()), known);
            }
            Expr::Name(name) => {
                let name = name.id.as_str();
                if let Some((stand_in, _)) = replaced.get_key_value(name) {
                    closed &= callees.contains(&at);
                    called.insert(*stand_in);
                } else if name == "pytest" || is_capture(name) {
                    closed &= receivers.get(&at) == Some(&true);
                } else {
                    closed &= is_bound(name)
                        || (!module.defines(name)
                            && (PLAIN_BUILTINS.contains(&name) || is_builtin_exception(name)));
                }
            }
            Expr::Lambda(_) | Expr::NamedExpr(_) | Expr::Yield(_) | Expr::YieldFrom(_) => {
                closed = false;
            }
            _ => {}
        }
    });
    let imports_pytest = module.counts.get("pytest").is_none_or(|count| *count == 1);
    (closed && imports_pytest).then_some(called)
}

/// A name the module's code spells: its place, and what surrounds it.
struct NameToken {
    at: usize,
    name: String,
    /// A plain call: not a member, a `def` or a keyword, and `(` follows.
    call: bool,
    /// A member or a nested `def` / `class`: another object of that name.
    other: bool,
}

/// Every name token of the module, f-string text included; `None` when the
/// source does not lex.
fn name_tokens(source: &str) -> Option<Vec<NameToken>> {
    let tokens = lex(source, Mode::Module)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let mut names = Vec::new();
    for (index, (token, range)) in tokens.iter().enumerate() {
        let at = usize::from(range.start());
        match token {
            Tok::Name { name } => {
                let before = index
                    .checked_sub(1)
                    .and_then(|before| tokens.get(before))
                    .map(|(token, _)| token);
                let after = tokens.get(index + 1).map(|(token, _)| token);
                names.push(NameToken {
                    at,
                    name: name.clone(),
                    call: matches!(after, Some(Tok::Lpar)),
                    other: matches!(before, Some(Tok::Dot | Tok::Def | Tok::Class)),
                });
            }
            Tok::String { kind, .. } if kind.is_any_fstring() => {
                let text = source.get(at..usize::from(range.end())).unwrap_or("");
                names.extend(words(text).map(|word| NameToken {
                    at,
                    name: word.to_string(),
                    call: false,
                    other: false,
                }));
            }
            _ => {}
        }
    }
    Some(names)
}

/// The functions nothing in the file runs: only their own `def`, or another
/// such function, names them. A helper written into its tests is one: its
/// statements are judged there (#21506). A hook or a base class may still run
/// one, so it may name nothing else of the module that a stand-in could keep.
fn uncalled_functions(
    module: &ModuleReading<'_>,
    tokens: &[NameToken],
    replaced: &BTreeMap<&str, Replacement>,
) -> Vec<Range<usize>> {
    let defines = |name: &str| {
        let named = |stmt: &Stmt| matches!(stmt, Stmt::FunctionDef(it) if it.name == *name);
        module.statements.iter().any(named)
    };
    // Prose, annotations and members name no code the body runs.
    let harmless = |token: &NameToken| {
        let name = token.name.as_str();
        let known = |_: &str| replaced.contains_key(name) || (token.call && defines(name));
        token.other || module.is_inert(name, &known)
    };
    let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
    for token in tokens {
        named.entry(&token.name).or_default().push(token.at);
    }
    let mut waiting = Vec::new();
    visit_statements_while(module.statements, &mut |stmt| {
        if let Stmt::FunctionDef(function) = stmt
            && function.decorator_list.is_empty()
            && !function.name.starts_with("test")
            && let Some(first) = function.body.first()
        {
            let end = usize::from(function.range().end());
            let body = usize::from(first.range().start())..end;
            let mut inside = tokens.iter().filter(|token| body.contains(&token.at));
            if inside.all(harmless) {
                waiting.push((function.name.to_string(), body));
            }
        }
        !matches!(stmt, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_))
    });
    let mut uncalled: Vec<Range<usize>> = Vec::new();
    loop {
        let before = uncalled.len();
        waiting.retain(|(name, range)| {
            let live = |at: &&usize| !uncalled.iter().any(|range| range.contains(*at));
            let places = named.get(name.as_str()).into_iter().flatten();
            let called = places.filter(live).count() != 1;
            if !called {
                uncalled.push(range.clone());
            }
            called
        });
        if uncalled.len() == before {
            return uncalled;
        }
    }
}

/// The replaced names some code outside the `closed` tests may rewire: it
/// spells the name other than as a plain call (`fee.configure_mock(
/// side_effect=core.fee)`, `wire(fee)`), or calls one that can keep state.
fn rewired(
    module: &ModuleReading<'_>,
    tokens: &[NameToken],
    replaced: &BTreeMap<&str, Replacement>,
    closed: &[Range<usize>],
    uncalled: &[Range<usize>],
) -> BTreeSet<String> {
    let binding_ranges = module
        .statements
        .iter()
        .enumerate()
        .filter(|(index, stmt)| {
            matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_))
                || replaced.values().any(|found| found.statement == *index)
        })
        .map(|(_, stmt)| usize::from(stmt.range().start())..usize::from(stmt.range().end()));
    let mut known: Vec<Range<usize>> = closed.iter().cloned().chain(binding_ranges).collect();
    known.sort_by_key(|range| range.start);
    let never_runs = |at: usize| uncalled.iter().any(|range| range.contains(&at));
    tokens
        .iter()
        .filter(|token| {
            !token.other
                && replaced
                    .get(token.name.as_str())
                    .is_some_and(|found| !(token.call && (found.stateless || never_runs(token.at))))
        })
        .filter(|token| {
            let after = known.partition_point(|range| range.start <= token.at);
            !after
                .checked_sub(1)
                .and_then(|index| known.get(index))
                .is_some_and(|range| range.contains(&token.at))
        })
        .map(|token| token.name.clone())
        .collect()
}

#[cfg(test)]
mod tests;
