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
//! - the class is bound once in the collected file, in blocks and functions
//!   too, and every base, through every class it leads to, is `object`,
//!   `unittest.TestCase` itself, or a class of the workspace read the same
//!   way. `IsolatedAsyncioTestCase` and a framework's case (Django awaits
//!   these tests) are other classes and keep the credit;
//! - no class of the chain has a decorator, a keyword, a member the runner
//!   calls to run a test or look it up, or a method that hands `self` to
//!   other code;
//! - the method has only decorators that hand back a function of the same
//!   kind: pytest marks, unittest skips and `patch`;
//! - no file mentions the method or the class in any other place:
//!   `asyncio.run(self.test_fetch())` and `sync = async_to_sync(test_fetch)`
//!   run it;
//! - no file of the chain and no `conftest.py` above it looks methods up by a
//!   computed name;
//! - no file names a step of the runner that a project replaces to await its
//!   tests ([`mentions`]).

use super::super::admission::nested_blocks;
use super::super::bool_oracle::count_bindings;
use super::super::expr_full_name;
use super::super::module_constants::{visit_statement_exprs, walk_expr};
use super::super::test_activation::{
    UNRUN_ASYNC, UNRUN_ASYNC_GENERATOR, UNRUN_GENERATOR, collection_control,
};
use super::*;
use crate::analysis::language::python::test_activation::DeclarationSite;
use mentions::Mentions;

mod mentions;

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

/// Give each unittest test whose body its plain `TestCase` never runs the
/// control that says so.
pub(in super::super) fn mark_unrun_case_bodies(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
) {
    // Each file once: it may hold thousands of tests.
    let files: BTreeSet<&Path> = tests
        .iter()
        .filter(|test| test.framework == PythonFramework::Unittest)
        .map(|test| test.collected_file())
        .collect();
    let files: BTreeSet<PathBuf> = files
        .into_iter()
        .filter(|file| {
            sources
                .get(*file)
                .is_some_and(|text| text.contains("async def test") || text.contains("yield"))
        })
        .map(Path::to_path_buf)
        .collect();
    if files.is_empty() {
        return;
    }
    let mut modules = Modules {
        sources,
        parsed: BTreeMap::new(),
    };
    let candidates: Vec<Candidate> = files
        .iter()
        .flat_map(|file| candidates(file, &mut modules))
        .collect();
    if candidates.is_empty() {
        return;
    }
    let mentions = Mentions::read(
        sources,
        &candidates
            .iter()
            .map(|found| found.class.as_str())
            .collect(),
        &candidates
            .iter()
            .flat_map(|found| found.methods.iter().map(|(method, _)| method.as_str()))
            .collect(),
    );
    if mentions.runner_replaced {
        return;
    }
    let mut unrun: BTreeMap<(PathBuf, String), &'static str> = BTreeMap::new();
    for found in &candidates {
        if mentions.class_elsewhere(&found.file, &found.class)
            || mentions.looked_up_above(&found.file)
            || !case_leaves_bodies(found, &mut modules, &mentions)
        {
            continue;
        }
        for (method, control) in &found.methods {
            if !mentions.method_used(method) {
                unrun.insert(
                    (found.file.clone(), format!("{}.{method}", found.class)),
                    control,
                );
            }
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

/// A class with test methods that hand back a coroutine or generator.
struct Candidate {
    file: PathBuf,
    class: String,
    methods: Vec<(String, &'static str)>,
}

fn candidates(file: &Path, modules: &mut Modules<'_>) -> Vec<Candidate> {
    let Some(statements) = modules.statements(file) else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|stmt| {
            let Stmt::ClassDef(class) = stmt else {
                return None;
            };
            let methods: Vec<(String, &'static str)> = class
                .body
                .iter()
                .filter_map(|member| unrun_method(file, member, statements))
                .filter(|(method, _)| {
                    method.starts_with("test") && member_bindings(&class.body, method) == 1
                })
                .map(|(method, control)| (method.to_string(), control))
                .collect();
            (!methods.is_empty() && count_bindings(statements, class.name.as_str()) == 1).then(
                || Candidate {
                    file: file.to_path_buf(),
                    class: class.name.to_string(),
                    methods,
                },
            )
        })
        .collect()
}

/// Whether the candidate's class is a plain `TestCase`.
fn case_leaves_bodies(
    found: &Candidate,
    modules: &mut Modules<'_>,
    mentions: &Mentions<'_>,
) -> bool {
    let Some(statements) = modules.statements(&found.file).map(<[Stmt]>::to_vec) else {
        return false;
    };
    let class = statements.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == found.class => Some(class),
        _ => None,
    });
    class.is_some_and(|class| {
        plain_test_case(&found.file, &statements, class, modules, mentions, 0) == Some(true)
    })
}

/// How many statements of a class body bind `name`, in its blocks too but not
/// in its functions.
fn member_bindings(body: &[Stmt], name: &str) -> usize {
    binding_count(body, name)
        + body
            .iter()
            .filter(|stmt| {
                !matches!(
                    stmt,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                )
            })
            .flat_map(nested_blocks)
            .map(|block| member_bindings(block, name))
            .sum::<usize>()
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
            if yields_itself(&function.body) {
                UNRUN_ASYNC_GENERATOR
            } else {
                UNRUN_ASYNC
            },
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
        (yields && !lambda) || nested_blocks(stmt).into_iter().any(yields_itself)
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
        .filter(|stmt| count_bindings(std::slice::from_ref(*stmt), root) > 0)
        .all(|stmt| matches!(stmt, Stmt::Import(_)));
    (count_bindings(statements, root) == 1 || (same_module && bound == root))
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
    mentions: &Mentions<'_>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_BASE_DEPTH
        || mentions.looks_up_methods(file)
        || hands_self_on(&class.body, None)
        || !class.keywords.is_empty()
        || !class.decorator_list.is_empty()
        || RUN_MEMBERS
            .iter()
            .any(|member| member_bindings(&class.body, member) > 0)
    {
        return None;
    }
    let mut case = false;
    for base in &class.bases {
        if let Expr::Name(name) = base {
            if name.id.as_str() == "object" && count_bindings(statements, "object") == 0 {
                continue;
            }
            if count_bindings(statements, name.id.as_str()) == 1
                && let Some(local) = local_class_before(statements, name.id.as_str(), class)
            {
                case |= plain_test_case(file, statements, local, modules, mentions, depth + 1)?;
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
        case |= imported_test_case(&path, modules, mentions, depth)?;
    }
    Some(case)
}

/// [`plain_test_case`] for a class of another workspace module.
fn imported_test_case(
    path: &str,
    modules: &mut Modules<'_>,
    mentions: &Mentions<'_>,
    depth: usize,
) -> Option<bool> {
    let (module, name) = path.rsplit_once('.')?;
    let stem = module.replace('.', "/");
    let files = [format!("{stem}.py"), format!("{stem}/__init__.py")].map(PathBuf::from);
    // Python searches the test's own directory too, so a second file that
    // ends in the same path may be the one it takes.
    let mut present = modules
        .sources
        .keys()
        .filter(|file| files.iter().any(|name| file.ends_with(name)));
    let (Some(target), None) = (present.next().cloned(), present.next()) else {
        return None;
    };
    if !files.contains(&target) {
        return None;
    }
    let statements = modules.statements(&target)?.to_vec();
    if count_bindings(&statements, name) != 1 {
        return None;
    }
    let class = statements.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
        _ => None,
    })?;
    plain_test_case(&target, &statements, class, modules, mentions, depth + 1)
}

/// Whether a method passes `self` to other code, which may look the tests up
/// and run them. `super(Base, self)` and `Base.setUp(self)` inside `setUp` do
/// not.
fn hands_self_on(body: &[Stmt], method: Option<&str>) -> bool {
    body.iter().any(|stmt| {
        let within = match stmt {
            Stmt::FunctionDef(function) => Some(function.name.as_str()),
            Stmt::AsyncFunctionDef(function) => Some(function.name.as_str()),
            _ => method,
        };
        let mut handed = false;
        visit_statement_exprs(stmt, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            let own_step = match call.func.as_ref() {
                Expr::Name(name) => name.id.as_str() == "super",
                Expr::Attribute(attribute) => Some(attribute.attr.as_str()) == within,
                _ => false,
            };
            let is_self =
                |arg: &Expr| matches!(arg, Expr::Name(name) if name.id.as_str() == "self");
            handed |= !own_step
                && (call.args.iter().any(is_self)
                    || call.keywords.iter().any(|keyword| is_self(&keyword.value)));
        });
        handed
            || nested_blocks(stmt)
                .into_iter()
                .any(|block| hands_self_on(block, within))
    })
}

#[cfg(test)]
#[path = "unrun_bodies_tests.rs"]
mod tests;
