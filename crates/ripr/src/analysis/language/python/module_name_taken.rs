//! Test files whose imports no longer hold the changed module (#23225).
//!
//! ```python
//! from pkg import core
//! core = fakes.Core        # every `core.limit(..)` below runs the fake
//! ```
//!
//! The name can also be taken by a later star import, a branch, a loop, or a
//! function with `global core`; and the package can hold another object under
//! the module's name (`from .fast import core` in `pkg/__init__.py`), which
//! `from pkg import core` then returns.
//!
//! The reading follows bindings from file to file and answers "taken" only for
//! one it can name. An import it cannot place is taken when it comes from
//! another package than the changed file, unless a branch beside it, or a line
//! above, holds the changed module: which of the two runs is then not known.

use super::module_constants::{collect_global_declarations, visit_statement_exprs};
use super::reexports::{
    import_binding, literal_all_names, stmt_binds, writes_namespace_dynamically,
};
use super::source_facts::parse_module_result;
use super::{PythonImport, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many files one name is followed through.
const MAX_DEPTH: usize = 4;

/// Records on each test the changed files that no import of its file reaches
/// any more.
pub(super) fn mark_lost_modules(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
    changed: &[&Path],
) {
    let mut reader = Reader {
        sources,
        bodies: HashMap::new(),
    };
    let mut lost_by_file: HashMap<PathBuf, Arc<Vec<PathBuf>>> = HashMap::new();
    for test in tests {
        let lost = lost_by_file.entry(test.file.clone()).or_insert_with(|| {
            let lost = changed
                .iter()
                .filter(|file| reader.is_lost(&test.file, &test.imports, file));
            Arc::new(lost.map(|file| file.to_path_buf()).collect())
        });
        if !lost.is_empty() {
            test.constant_rebinding.lost_modules = Arc::clone(lost);
        }
    }
}

/// What a name holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The changed module, or an object it defines.
    Changed,
    /// Another object, which the reading can name.
    Other,
    /// Something from a package that the workspace does not hold.
    Outside,
}

impl Held {
    /// The answer of an `if`, a loop or a `match`: one block with another
    /// object is enough, and a package that may not be there is not.
    fn in_any(paths: &[Option<Self>]) -> Option<Self> {
        [Self::Other, Self::Changed, Self::Outside]
            .into_iter()
            .find(|held| paths.contains(&Some(*held)))
    }
}

struct Reader<'s> {
    sources: &'s HashMap<PathBuf, String>,
    bodies: HashMap<PathBuf, Option<Arc<Vec<Stmt>>>>,
}

impl Reader<'_> {
    /// Whether every import of `test_file` that names `changed`, or something
    /// in it, has lost its name to another object.
    fn is_lost(&mut self, test_file: &Path, imports: &[PythonImport], changed: &Path) -> bool {
        let names_changed = |module: &str| names_module(changed, module);
        let mut found = false;
        for import in imports.iter().filter(|import| import.alias != "*") {
            let whole = if import.source_module.is_empty() {
                import.imported.clone()
            } else {
                format!("{}.{}", import.source_module, import.imported)
            };
            let is_module = names_changed(&whole);
            if !is_module && !names_changed(&import.source_module) {
                continue;
            }
            // `import pkg.core` binds `pkg`.
            let name = import.alias.split('.').next().unwrap_or(&import.alias);
            let taken = name == import.alias
                && matches!(
                    self.held(test_file, name, changed, 0),
                    Some(Held::Other | Held::Outside)
                );
            if !taken {
                return false;
            }
            found = true;
        }
        found
    }

    fn body(&mut self, file: &Path) -> Option<Arc<Vec<Stmt>>> {
        if let Some(body) = self.bodies.get(file) {
            return body.clone();
        }
        let body =
            self.sources
                .get(file)
                .and_then(|source| match parse_module_result(file, source) {
                    Ok(Mod::Module(module)) => Some(Arc::new(
                        super::guarded_imports::with_guarded_imports_open(source, module.body),
                    )),
                    _ => None,
                });
        self.bodies.insert(file.to_path_buf(), body.clone());
        body
    }

    /// What the name `name` of `file` holds once the file has run. None when
    /// nothing in it binds the name, or the file is not read.
    fn held(&mut self, file: &Path, name: &str, changed: &Path, depth: usize) -> Option<Held> {
        if depth > MAX_DEPTH {
            return None;
        }
        let body = self.body(file)?;
        let held = self.after(body.iter(), None, file, name, changed, depth);
        let written = self.sources.get(file).is_some_and(|source| {
            writes_namespace_dynamically(source)
                && ['"', '\'']
                    .iter()
                    .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
                && source.contains("globals(")
        });
        if held.is_none() || written {
            return held.map(|_| Held::Other);
        }
        // A function with `global core` may run before the test does.
        let mut functions = Vec::new();
        functions_that_declare(&body, name, &mut functions);
        for function in functions {
            if let Some(next @ (Held::Other | Held::Outside)) =
                self.after(function, held, file, name, changed, depth)
            {
                return Some(next);
            }
        }
        held
    }

    /// What `name` holds after `statements`, when it held `before`.
    fn after<'b>(
        &mut self,
        statements: impl IntoIterator<Item = &'b Stmt>,
        before: Option<Held>,
        file: &Path,
        name: &str,
        changed: &Path,
        depth: usize,
    ) -> Option<Held> {
        statements.into_iter().fold(before, |held, statement| {
            self.bound_by(statement, held, file, name, changed, depth)
                .or(held)
        })
    }

    fn bound_by(
        &mut self,
        statement: &Stmt,
        before: Option<Held>,
        file: &Path,
        name: &str,
        changed: &Path,
        depth: usize,
    ) -> Option<Held> {
        match statement {
            Stmt::ImportFrom(import) => {
                let mut held = None;
                for alias in &import.names {
                    let bound = if alias.name.as_str() == "*" {
                        self.bound_by_star(import, file, name, changed, depth)
                    } else if alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name {
                        self.imported(import, alias.name.as_str(), file, changed, depth)
                    } else {
                        None
                    };
                    held = bound.or(held);
                }
                held
            }
            Stmt::Import(import) => import
                .names
                .iter()
                .find(|alias| import_binding(alias) == name)
                .map(|alias| {
                    // Without `as`, `import pkg.core` binds the package.
                    let module = alias.asname.as_ref().map_or(name, |_| alias.name.as_str());
                    self.module(file, 0, module, changed)
                }),
            // `core: ModuleType` gives the name no value.
            Stmt::AnnAssign(assign) if assign.value.is_none() => None,
            // `core = importlib.reload(core)`
            Stmt::Assign(assign) if names(&assign.value, name) => None,
            Stmt::Assign(assign)
                if assign
                    .targets
                    .iter()
                    .any(|target| matches!(target, Expr::Name(id) if id.id.as_str() == name)) =>
            {
                Some(self.assigned(&assign.value, file, changed))
            }
            Stmt::If(branch) if is_type_checking(&branch.test) => None,
            Stmt::Try(tried) => self.after_try(
                (
                    &tried.body,
                    &tried.handlers,
                    &tried.orelse,
                    &tried.finalbody,
                ),
                before,
                file,
                name,
                changed,
                depth,
            ),
            Stmt::TryStar(tried) => self.after_try(
                (
                    &tried.body,
                    &tried.handlers,
                    &tried.orelse,
                    &tried.finalbody,
                ),
                before,
                file,
                name,
                changed,
                depth,
            ),
            Stmt::If(_)
            | Stmt::With(_)
            | Stmt::AsyncWith(_)
            | Stmt::For(_)
            | Stmt::AsyncFor(_)
            | Stmt::While(_)
            | Stmt::Match(_) => {
                if binds_in_header(statement, name) || binds_by_walrus(statement, name) {
                    return Some(Held::Other);
                }
                let paths: Vec<_> = blocks(statement)
                    .into_iter()
                    .map(|block| self.after(block, before, file, name, changed, depth))
                    .collect();
                // A package picks its own branch for the machine it runs on
                // (`if sys.version_info < (3, 0): from ..`).
                let picks = depth > 0
                    && matches!(statement, Stmt::If(branch)
                        if !matches!(*branch.test, Expr::Constant(_)));
                if picks && paths.contains(&Some(Held::Changed)) {
                    return Some(Held::Changed);
                }
                Held::in_any(&paths)
            }
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
                stmt_binds(statement, name, true).then_some(Held::Other)
            }
            other => (stmt_binds(other, name, true) || binds_by_walrus(other, name))
                .then_some(Held::Other),
        }
    }

    /// What `name` holds after a `try`. The body runs to its end unless a
    /// package outside the workspace is missing, so a handler counts only for
    /// a body that does not settle the name.
    fn after_try(
        &mut self,
        (body, handlers, orelse, finalbody): (&[Stmt], &[ast::ExceptHandler], &[Stmt], &[Stmt]),
        before: Option<Held>,
        file: &Path,
        name: &str,
        changed: &Path,
        depth: usize,
    ) -> Option<Held> {
        let run = self.after(
            body.iter().chain(orelse),
            before,
            file,
            name,
            changed,
            depth,
        );
        let mut held = run;
        if run != Some(Held::Other) {
            for handler in handlers {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                let handled = self.after(&handler.body, before, file, name, changed, depth);
                held = match (held, handled) {
                    (Some(Held::Changed), _) | (_, Some(Held::Changed)) => Some(Held::Changed),
                    (held, handled) => held.or(handled),
                };
            }
        }
        self.after(finalbody, held, file, name, changed, depth)
    }

    /// What `import <module>` finds.
    fn module(&self, file: &Path, level: usize, module: &str, changed: &Path) -> Held {
        match self.resolve(file, level, module, changed) {
            Some(found) if found == changed => Held::Changed,
            Some(_) => Held::Other,
            None if level > 0 || same_root(module, changed) => Held::Changed,
            None => Held::Outside,
        }
    }

    /// What `core = <value>` stores: the changed module again when the value
    /// imports it by its path (`import_module("pkg.core")`) or reads it from
    /// its package (`pkg.core`).
    fn assigned(&mut self, value: &Expr, file: &Path, changed: &Path) -> Held {
        if let Expr::Call(call) = value
            && super::expr_full_name(&call.func)
                .is_some_and(|name| name.ends_with("import_module") || name == "__import__")
        {
            return match call.args.first() {
                Some(Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Str(path),
                    ..
                })) => {
                    let module = path.trim_start_matches('.');
                    self.module(file, path.len() - module.len(), module, changed)
                }
                // A computed path.
                _ => Held::Changed,
            };
        }
        let Some(path) = super::expr_full_name(value).filter(|path| path.contains('.')) else {
            return Held::Other;
        };
        let (root, rest) = path.split_once('.').unwrap_or((&path, ""));
        let root = self
            .body(file)
            .and_then(|body| imported_path(&body, root))
            .unwrap_or_else(|| root.to_string());
        if names_module(changed, &format!("{root}.{rest}")) {
            Held::Changed
        } else {
            Held::Other
        }
    }

    /// What `from <module> import <member>` returns.
    fn imported(
        &mut self,
        import: &ast::StmtImportFrom,
        member: &str,
        file: &Path,
        changed: &Path,
        depth: usize,
    ) -> Option<Held> {
        let level = import.level.map_or(0, |level| level.to_usize());
        let module = import.module.as_deref().unwrap_or_default();
        let whole = if module.is_empty() {
            member.to_string()
        } else {
            format!("{module}.{member}")
        };
        let submodule = self.resolve(file, level, &whole, changed);
        match self.resolve(file, level, module, changed) {
            // A member of the changed module.
            Some(found) if found == changed => Some(Held::Changed),
            // The package's own name wins over its submodule. A package that
            // imports from itself names the submodule.
            Some(package) if package != file => {
                match self.held(&package, member, changed, depth + 1) {
                    Some(held) => Some(held),
                    None if submodule.as_deref().is_some_and(|found| found != changed) => {
                        Some(Held::Other)
                    }
                    None => Some(Held::Changed),
                }
            }
            _ => match submodule {
                Some(found) if found == changed => Some(Held::Changed),
                Some(_) => Some(Held::Other),
                None if level > 0 || same_root(module, changed) => Some(Held::Changed),
                None => Some(Held::Outside),
            },
        }
    }

    /// What `from <module> import *` puts under `name`.
    fn bound_by_star(
        &mut self,
        import: &ast::StmtImportFrom,
        file: &Path,
        name: &str,
        changed: &Path,
        depth: usize,
    ) -> Option<Held> {
        let level = import.level.map_or(0, |level| level.to_usize());
        let module = import.module.as_deref().unwrap_or_default();
        let found = self.resolve(file, level, module, changed)?;
        let body = self.body(&found)?;
        let is_exported = match literal_all_names(&body) {
            Some(listed) => listed.iter().any(|listed| listed == name),
            None => !name.starts_with('_'),
        };
        if !is_exported {
            return None;
        }
        // The changed module's own members are what the test means to call.
        if found == changed {
            return body
                .iter()
                .any(|statement| stmt_binds(statement, name, true))
                .then_some(Held::Changed);
        }
        self.held(&found, name, changed, depth + 1)
    }

    /// The file of a module that `file` imports. `core.py` and `tests/core.py`
    /// can both be `core`, and which one runs depends on how the tests are
    /// started: the changed file, and then a package around it, comes first.
    fn resolve(&self, file: &Path, level: usize, module: &str, changed: &Path) -> Option<PathBuf> {
        let below: PathBuf = module.split('.').filter(|part| !part.is_empty()).collect();
        let in_directory = |directory: &Path| {
            let whole = directory.join(&below);
            let plain = (!below.as_os_str().is_empty()).then(|| whole.with_extension("py"));
            [Some(whole.join("__init__.py")), plain]
                .into_iter()
                .flatten()
                .find(|candidate| self.sources.contains_key(candidate))
        };
        if level > 0 {
            return in_directory(file.ancestors().nth(level)?);
        }
        if below.as_os_str().is_empty() {
            return None;
        }
        let fits: Vec<PathBuf> = file
            .ancestors()
            .skip(1)
            .flat_map(|directory| {
                [
                    in_directory(directory),
                    in_directory(&directory.join("src")),
                ]
            })
            .flatten()
            .collect();
        let is_around = |found: &&PathBuf| {
            found.ends_with("__init__.py")
                && found
                    .parent()
                    .is_some_and(|package| changed.starts_with(package))
        };
        fits.iter()
            .find(|found| *found == changed)
            .or_else(|| fits.iter().find(is_around))
            .or_else(|| fits.first())
            .cloned()
    }
}

/// Whether `module` is a dotted path of the file `changed`, whole or from one
/// of its packages on.
fn names_module(changed: &Path, module: &str) -> bool {
    super::related_tests::owner_module_paths(changed)
        .iter()
        .any(|path| {
            path == module
                || path
                    .strip_suffix(module)
                    .is_some_and(|before| before.ends_with('.'))
        })
}

/// The dotted path that a top-level import of `body` binds to `name`.
fn imported_path(body: &[Stmt], name: &str) -> Option<String> {
    body.iter().rev().find_map(|statement| match statement {
        Stmt::Import(import) => import
            .names
            .iter()
            .find(|alias| {
                alias
                    .asname
                    .as_ref()
                    .is_some_and(|bound| bound.as_str() == name)
            })
            .map(|alias| alias.name.to_string()),
        Stmt::ImportFrom(import) => import
            .names
            .iter()
            .find(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name)
            .map(|alias| match &import.module {
                Some(module) => format!("{module}.{}", alias.name),
                None => alias.name.to_string(),
            }),
        _ => None,
    })
}

/// The bodies of the functions in `statements` that declare `global name`.
fn functions_that_declare<'b>(statements: &'b [Stmt], name: &str, found: &mut Vec<&'b [Stmt]>) {
    for statement in statements {
        let body = match statement {
            Stmt::FunctionDef(function) => &function.body,
            Stmt::AsyncFunctionDef(function) => &function.body,
            Stmt::ClassDef(class) => {
                functions_that_declare(&class.body, name, found);
                continue;
            }
            _ => {
                for block in blocks(statement) {
                    functions_that_declare(block, name, found);
                }
                continue;
            }
        };
        let mut globals = Vec::new();
        collect_global_declarations(body, &mut globals);
        if globals.iter().any(|global| global == name) {
            found.push(body);
        }
        functions_that_declare(body, name, found);
    }
}

/// Whether `module` lies in the package of `file`.
fn same_root(module: &str, file: &Path) -> bool {
    let root = module.split('.').next().unwrap_or_default();
    file.components().any(|part| {
        part.as_os_str()
            .to_str()
            .is_some_and(|part| part.trim_end_matches(".py") == root)
    })
}

fn names(expr: &Expr, name: &str) -> bool {
    let mut found = false;
    super::module_constants::walk_expr(expr, &mut |part| {
        found |= matches!(part, Expr::Name(id) if id.id.as_str() == name);
    });
    found
}

fn is_type_checking(test: &Expr) -> bool {
    match test {
        Expr::Name(name) => name.id.as_str() == "TYPE_CHECKING",
        Expr::Attribute(attribute) => attribute.attr.as_str() == "TYPE_CHECKING",
        _ => false,
    }
}

fn binds_by_walrus(statement: &Stmt, name: &str) -> bool {
    let mut found = false;
    visit_statement_exprs(statement, &mut |expr| {
        found |= matches!(expr, Expr::NamedExpr(named)
            if matches!(named.target.as_ref(), Expr::Name(target) if target.id.as_str() == name));
    });
    found
}

/// Whether the header of a compound statement binds `name`: a loop target, an
/// `as` target, a case pattern.
fn binds_in_header(statement: &Stmt, name: &str) -> bool {
    let in_a_block = blocks(statement)
        .into_iter()
        .flatten()
        .any(|inner| stmt_binds(inner, name, true));
    !in_a_block && stmt_binds(statement, name, true)
}

/// The blocks of a compound statement.
fn blocks(statement: &Stmt) -> Vec<&[Stmt]> {
    match statement {
        Stmt::If(s) => vec![&s.body, &s.orelse],
        Stmt::For(s) => vec![&s.body, &s.orelse],
        Stmt::AsyncFor(s) => vec![&s.body, &s.orelse],
        Stmt::While(s) => vec![&s.body, &s.orelse],
        Stmt::With(s) => vec![&s.body],
        Stmt::AsyncWith(s) => vec![&s.body],
        Stmt::Try(s) => tried(&s.body, &s.handlers, &s.orelse, &s.finalbody),
        Stmt::TryStar(s) => tried(&s.body, &s.handlers, &s.orelse, &s.finalbody),
        Stmt::Match(s) => s.cases.iter().map(|case| case.body.as_slice()).collect(),
        _ => Vec::new(),
    }
}

fn tried<'b>(
    body: &'b [Stmt],
    handlers: &'b [ast::ExceptHandler],
    orelse: &'b [Stmt],
    finalbody: &'b [Stmt],
) -> Vec<&'b [Stmt]> {
    let handled = handlers.iter().map(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler.body.as_slice()
    });
    [body, orelse, finalbody]
        .into_iter()
        .chain(handled)
        .collect()
}
