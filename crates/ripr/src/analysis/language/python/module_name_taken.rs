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
//! another package than the changed file.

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
    Other,
}

struct Reader<'s> {
    sources: &'s HashMap<PathBuf, String>,
    bodies: HashMap<PathBuf, Option<Arc<Vec<Stmt>>>>,
}

impl Reader<'_> {
    /// Whether every import of `test_file` that names `changed`, or something
    /// in it, has lost its name to another object.
    fn is_lost(&mut self, test_file: &Path, imports: &[PythonImport], changed: &Path) -> bool {
        let paths = super::related_tests::owner_module_paths(changed);
        let names_changed = |module: &str| {
            paths.iter().any(|path| {
                path == module
                    || path
                        .strip_suffix(module)
                        .is_some_and(|before| before.ends_with('.'))
            })
        };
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
            let taken =
                name == import.alias && self.held(test_file, name, changed, 0) == Some(Held::Other);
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
        let mut held = None;
        for statement in body.iter() {
            if let Some(next) = self.bound_by(statement, file, name, changed, depth) {
                held = Some(next);
            }
        }
        let mut globals = Vec::new();
        collect_global_declarations(&body, &mut globals);
        let written = self.sources.get(file).is_some_and(|source| {
            writes_namespace_dynamically(source)
                && ['"', '\'']
                    .iter()
                    .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
                && source.contains("globals(")
        });
        if held.is_some() && (written || globals.iter().any(|global| global == name)) {
            return Some(Held::Other);
        }
        held
    }

    fn bound_by(
        &mut self,
        statement: &Stmt,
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
                    match self.resolve(file, 0, module) {
                        Some(found) if found == changed => Held::Changed,
                        None if same_root(module, changed) => Held::Changed,
                        _ => Held::Other,
                    }
                }),
            // `core: ModuleType` gives the name no value.
            Stmt::AnnAssign(assign) if assign.value.is_none() => None,
            // `core = importlib.reload(core)`
            Stmt::Assign(assign) if names(&assign.value, name) => None,
            Stmt::If(branch) if is_type_checking(&branch.test) => None,
            Stmt::If(_)
            | Stmt::Try(_)
            | Stmt::TryStar(_)
            | Stmt::With(_)
            | Stmt::AsyncWith(_)
            | Stmt::For(_)
            | Stmt::AsyncFor(_)
            | Stmt::While(_)
            | Stmt::Match(_) => {
                let mut held = None;
                for inner in blocks(statement) {
                    let bound = self.bound_by(inner, file, name, changed, depth);
                    // One branch with another object is enough.
                    if bound == Some(Held::Other) {
                        return bound;
                    }
                    held = held.or(bound);
                }
                let own = binds_in_header(statement, name) || binds_by_walrus(statement, name);
                if own { Some(Held::Other) } else { held }
            }
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
                stmt_binds(statement, name, true).then_some(Held::Other)
            }
            other => (stmt_binds(other, name, true) || binds_by_walrus(other, name))
                .then_some(Held::Other),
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
        let submodule = self.resolve(file, level, &whole);
        match self.resolve(file, level, module) {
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
                None => Some(Held::Other),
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
        let found = self.resolve(file, level, module)?;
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

    /// The file of a module that `file` imports.
    fn resolve(&self, file: &Path, level: usize, module: &str) -> Option<PathBuf> {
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
        file.ancestors().skip(1).find_map(|directory| {
            in_directory(directory).or_else(|| in_directory(&directory.join("src")))
        })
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
        .any(|inner| stmt_binds(inner, name, true));
    !in_a_block && stmt_binds(statement, name, true)
}

/// The statements in the blocks of a compound statement.
fn blocks(statement: &Stmt) -> Vec<&Stmt> {
    match statement {
        Stmt::If(s) => s.body.iter().chain(&s.orelse).collect(),
        Stmt::For(s) => s.body.iter().chain(&s.orelse).collect(),
        Stmt::AsyncFor(s) => s.body.iter().chain(&s.orelse).collect(),
        Stmt::While(s) => s.body.iter().chain(&s.orelse).collect(),
        Stmt::With(s) => s.body.iter().collect(),
        Stmt::AsyncWith(s) => s.body.iter().collect(),
        Stmt::Try(s) => tried(&s.body, &s.handlers, &s.orelse, &s.finalbody),
        Stmt::TryStar(s) => tried(&s.body, &s.handlers, &s.orelse, &s.finalbody),
        Stmt::Match(s) => s.cases.iter().flat_map(|case| &case.body).collect(),
        _ => Vec::new(),
    }
}

fn tried<'b>(
    body: &'b [Stmt],
    handlers: &'b [ast::ExceptHandler],
    orelse: &'b [Stmt],
    finalbody: &'b [Stmt],
) -> Vec<&'b Stmt> {
    let handled = handlers.iter().flat_map(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        &handler.body
    });
    body.iter()
        .chain(handled)
        .chain(orelse)
        .chain(finalbody)
        .collect()
}
