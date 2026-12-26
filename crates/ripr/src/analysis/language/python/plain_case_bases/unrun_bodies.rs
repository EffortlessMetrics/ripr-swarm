//! A test body that a plain `unittest.TestCase` never runs (#21844).
//!
//! `TestCase` calls a test method and ignores what it returns. An `async def`
//! method returns a coroutine nobody awaits, and a method that contains a
//! `yield` returns a generator nobody iterates. Both report a pass, and no
//! line of the body runs, so its assertions observe nothing.
//!
//! The test takes a control that says so only when nothing can run the body
//! another way. Every one of these must hold:
//!
//! - the class is bound once at the top level of the collected file, and
//!   every base, through every class it leads to, is `object`,
//!   `unittest.TestCase` itself, or a class of the workspace read the same
//!   way. `IsolatedAsyncioTestCase` and a framework's case (Django awaits
//!   these tests) are other classes and keep the credit;
//! - no class of the chain has a decorator, a keyword, or a member the runner
//!   calls to run a test or look it up;
//! - the method has only decorators that hand back a function of the same
//!   kind: pytest marks, unittest skips and `patch`;
//! - no file reads the method as an attribute or by its text, and nothing
//!   else names the class: `asyncio.run(self.test_fetch())` runs it;
//! - no file names a step of the runner that a project replaces to await its
//!   tests.

use super::super::expr_full_name;
use super::super::module_constants::{visit_statement_exprs, walk_expr};
use super::super::test_activation::{UNRUN_ASYNC, UNRUN_GENERATOR, collection_control};
use super::*;
use crate::analysis::language::python::test_activation::DeclarationSite;

/// Members through which a class decides how, or whether, a test method runs.
const RUN_MEMBERS: [&str; 14] = [
    "run",
    "debug",
    "__call__",
    "__init__",
    "__new__",
    "__class__",
    "__getattr__",
    "__getattribute__",
    "__init_subclass__",
    "_callTestMethod",
    "_callSetUp",
    "_callTearDown",
    "_callCleanup",
    "defaultTestResult",
];

/// Text of a file that may replace how `unittest` runs a test method, or that
/// looks for coroutine tests in order to await them.
const RUNNER_NAMES: [&str; 4] = [
    "_callTestMethod",
    "iscoroutinefunction",
    "isgeneratorfunction",
    "pytest_pycollect_makeitem",
];

/// Give each unittest test whose body its plain `TestCase` never runs the
/// control that says so.
pub(in super::super) fn mark_unrun_case_bodies(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
) {
    let files: BTreeSet<PathBuf> = tests
        .iter()
        .filter(|test| test.framework == PythonFramework::Unittest)
        .map(|test| test.collected_file().to_path_buf())
        .filter(|file| {
            sources
                .get(file)
                .is_some_and(|text| text.contains("async def test") || text.contains("yield"))
        })
        .collect();
    if files.is_empty()
        || sources
            .values()
            .any(|text| RUNNER_NAMES.iter().any(|name| text.contains(name)))
    {
        return;
    }
    let mut modules = Modules {
        sources,
        parsed: BTreeMap::new(),
    };
    let mut unrun: BTreeMap<(PathBuf, String), &'static str> = BTreeMap::new();
    for file in files {
        for (method, control) in unrun_methods(&file, &mut modules) {
            unrun.insert((file.clone(), method), control);
        }
    }
    for test in tests {
        if test.framework == PythonFramework::Unittest
            && test.file == test.collected_file()
            && let Some(control) = unrun.get(&(test.file.clone(), test.qualified_name.clone()))
        {
            test.activation_controls
                .push(collection_control(control, DeclarationSite::Function));
        }
    }
}

/// The `Class.method` names of `file` whose body no runner starts.
fn unrun_methods(file: &Path, modules: &mut Modules<'_>) -> Vec<(String, &'static str)> {
    let Some(statements) = modules.statements(file).map(<[Stmt]>::to_vec) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for stmt in &statements {
        let Stmt::ClassDef(class) = stmt else {
            continue;
        };
        let name = class.name.as_str();
        let methods: Vec<(&str, &'static str)> = class
            .body
            .iter()
            .filter_map(|member| unrun_method(file, member, &statements))
            .filter(|(method, _)| {
                method.starts_with("test")
                    && binding_count(&class.body, method) == 1
                    && !read_as_a_value(method, modules.sources)
            })
            .collect();
        if !methods.is_empty()
            && binding_count(&statements, name) == 1
            && plain_test_case(file, &statements, class, modules, 0) == Some(true)
            && !named_elsewhere(file, name, modules.sources)
        {
            found.extend(
                methods
                    .into_iter()
                    .map(|(method, control)| (format!("{name}.{method}"), control)),
            );
        }
    }
    found
}

/// The name and control of a method that hands back a coroutine or generator.
fn unrun_method<'s>(
    file: &Path,
    member: &'s Stmt,
    statements: &[Stmt],
) -> Option<(&'s str, &'static str)> {
    let (name, decorators, control) = match member {
        Stmt::AsyncFunctionDef(function) => (
            function.name.as_str(),
            &function.decorator_list,
            UNRUN_ASYNC,
        ),
        Stmt::FunctionDef(function) if yields_itself(&function.body) => (
            function.name.as_str(),
            &function.decorator_list,
            UNRUN_GENERATOR,
        ),
        _ => return None,
    };
    decorators
        .iter()
        .all(|decorator| keeps_the_kind(file, decorator, statements))
        .then_some((name, control))
}

/// Whether the function that holds `body` is a generator: a `yield` outside
/// any function, class or lambda nested in it.
fn yields_itself(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        if matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        ) {
            return false;
        }
        let (mut yields, mut lambda) = (false, false);
        let mut look = |expr: &Expr| {
            yields |= matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_));
            lambda |= matches!(expr, Expr::Lambda(_));
        };
        visit_statement_exprs(stmt, &mut look);
        if let Stmt::Match(node) = stmt {
            for guard in node.cases.iter().filter_map(|case| case.guard.as_ref()) {
                walk_expr(guard, &mut look);
            }
        }
        (yields && !lambda)
            || super::super::admission::nested_blocks(stmt)
                .into_iter()
                .any(yields_itself)
    })
}

/// Whether `decorator` returns a function of the same kind as the one it
/// takes: a pytest mark, a unittest skip or a `patch`.
fn keeps_the_kind(file: &Path, decorator: &Expr, statements: &[Stmt]) -> bool {
    let called = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    imported_path(file, called, statements).is_some_and(|path| {
        path.starts_with("pytest.mark.")
            || matches!(
                path.as_str(),
                "unittest.skip"
                    | "unittest.skipIf"
                    | "unittest.skipUnless"
                    | "unittest.mock.patch"
                    | "unittest.mock.patch.object"
                    | "unittest.mock.patch.dict"
                    | "unittest.mock.patch.multiple"
            )
    })
}

/// The module path `expr` names, when its first name is bound once in
/// `statements`, by an import there.
fn imported_path(file: &Path, expr: &Expr, statements: &[Stmt]) -> Option<String> {
    let name = expr_full_name(expr)?;
    let (root, tail) = match name.split_once('.') {
        Some((root, tail)) => (root, format!(".{tail}")),
        None => (name.as_str(), String::new()),
    };
    let bound = statements.iter().find_map(|stmt| match stmt {
        Stmt::Import(import) => import.names.iter().find_map(|name| match &name.asname {
            Some(alias) => (alias.as_str() == root).then(|| name.name.to_string()),
            None => (name.name.split('.').next() == Some(root)).then(|| root.to_string()),
        }),
        Stmt::ImportFrom(import) => import.names.iter().find_map(|name| {
            (name.asname.as_ref().unwrap_or(&name.name).as_str() == root)
                .then(|| format!("{}.{}", import_source_module(file, import), name.name))
        }),
        _ => None,
    })?;
    // `import unittest` beside `import unittest.mock` binds the same module.
    let same_module = statements
        .iter()
        .filter(|stmt| binding_count(std::slice::from_ref(*stmt), root) > 0)
        .all(|stmt| matches!(stmt, Stmt::Import(_)));
    (binding_count(statements, root) == 1 || (same_module && bound == root))
        .then(|| format!("{bound}{tail}"))
}

/// `Some` when every class `class` inherits from is read and none can change
/// how a test method runs. The value says whether the chain holds
/// `unittest.TestCase` itself.
fn plain_test_case(
    file: &Path,
    statements: &[Stmt],
    class: &ast::StmtClassDef,
    modules: &mut Modules<'_>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_BASE_DEPTH
        || !class.keywords.is_empty()
        || !class.decorator_list.is_empty()
        || RUN_MEMBERS
            .iter()
            .any(|member| binding_count(&class.body, member) > 0)
    {
        return None;
    }
    let mut case = false;
    for base in &class.bases {
        if let Expr::Name(name) = base {
            if name.id.as_str() == "object" && binding_count(statements, "object") == 0 {
                continue;
            }
            if let Some(local) = local_class_before(statements, name.id.as_str(), class) {
                case |= plain_test_case(file, statements, local, modules, depth + 1)?;
                continue;
            }
        }
        let path = imported_path(file, base, statements)?;
        if matches!(
            path.as_str(),
            "unittest.TestCase" | "unittest.case.TestCase"
        ) {
            case = true;
            continue;
        }
        case |= imported_test_case(&path, modules, depth)?;
    }
    Some(case)
}

/// [`plain_test_case`] for a class of another workspace module.
fn imported_test_case(path: &str, modules: &mut Modules<'_>, depth: usize) -> Option<bool> {
    let (module, name) = path.rsplit_once('.')?;
    let stem = module.replace('.', "/");
    let files = [format!("{stem}.py"), format!("{stem}/__init__.py")].map(PathBuf::from);
    let mut present = files
        .iter()
        .filter(|file| modules.sources.contains_key(*file));
    let (Some(target), None) = (present.next().cloned(), present.next()) else {
        return None;
    };
    let statements = modules.statements(&target)?.to_vec();
    if binding_count(&statements, name) != 1 {
        return None;
    }
    let class = statements.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    })?;
    plain_test_case(&target, &statements, class, modules, depth + 1)
}

/// Whether any file reads `method` as an attribute or spells it in quotes,
/// so other code may call the method and run what it returns.
fn read_as_a_value(method: &str, sources: &HashMap<PathBuf, String>) -> bool {
    sources.values().any(|text| {
        text.match_indices(method).any(|(at, _)| {
            let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
            matches!(text[..at].chars().next_back(), Some('.' | '"' | '\''))
                && !text[at + method.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
    })
}

#[cfg(test)]
#[path = "unrun_bodies_tests.rs"]
mod tests;
