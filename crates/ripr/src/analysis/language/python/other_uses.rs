//! Uses of a changed function, anywhere in the workspace, that no caller walk
//! follows.
//!
//! [`super::constant_arithmetic::owner_paths_enumerated`] says that the calls a
//! test spells are every call of the function. The caller walk sees `f(n)` in a
//! plain function. It does not see `REG = {"f": f}`, `map(f, ns)`,
//! `def run(n, fn=f)`, a property that calls `f`, or `from lib import f as go`:
//! a test that goes through one of these passes an input no row spells.

use super::admission::mentions_word;
use super::dead_code::is_dead;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::module_parse::parse_module_shared;
use super::owners_tests::import_source_module;
use super::related_tests::{owner_import_modules_for, owner_module_paths};
use super::source_utils::is_test_file;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rayon::prelude::*;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Sets `used_otherwise` and `used_beyond_raises` on each top-level function
/// and each method of a changed file.
pub(super) fn mark_other_uses<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = &'c Path>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
) {
    let changed: BTreeSet<&Path> = changed.collect();
    for owner in owners.iter_mut().filter(|owner| {
        changed.contains(owner.file.as_path())
            && !owner.class_path.is_empty()
            && owner.owner_kind == Some(OwnerKind::Method)
    }) {
        let used = class_used_elsewhere(owner, sources, tests);
        owner.used_otherwise = used;
        owner.used_beyond_raises = used;
    }
    let asked = |owner: &PythonOwner| {
        changed.contains(owner.file.as_path())
            && owner.class_path.is_empty()
            && owner.owner_kind == Some(OwnerKind::Function)
    };
    let names: HashSet<String> = owners
        .iter()
        .filter(|owner| asked(owner))
        .map(|owner| owner.name.clone())
        .collect();
    if names.is_empty() {
        return;
    }
    let mentions = Mentions::of(&names, sources);
    let modules = Modules::of(sources);
    // Each function's answer parses the files that name it, and depends on no
    // other function's.
    let token = crate::analysis::cancellation::current_token();
    owners
        .par_iter_mut()
        .filter(|owner| asked(owner))
        .for_each(|owner| {
            crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                let used = |raises_are_read: bool| {
                    mentions.files(&owner.name).any(|(path, source)| {
                        used_otherwise(path, source, owner, tests, &modules, raises_are_read)
                    })
                };
                let otherwise = used(false);
                let beyond_raises = otherwise && used(true);
                owner.used_otherwise = otherwise;
                owner.used_beyond_raises = beyond_raises;
            });
        });
}

#[cfg(test)]
thread_local! {
    /// Files read for the asked names, for runs started on this thread.
    static MENTION_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The files that mention each asked name as a whole word, from one read of
/// each file. A changed file with many functions asked every workspace file
/// once per function.
struct Mentions<'s> {
    files: HashMap<&'s str, Vec<(&'s Path, &'s str)>>,
}

impl<'s> Mentions<'s> {
    fn of(names: &'s HashSet<String>, sources: &'s HashMap<PathBuf, String>) -> Self {
        let is_word = |c: char| c == '_' || c.is_alphanumeric();
        // A name with a combining mark is no run of word characters.
        let (runs, others): (Vec<&str>, Vec<&str>) = names
            .iter()
            .map(String::as_str)
            .partition(|name| name.chars().all(is_word));
        let runs: HashSet<&str> = runs.into_iter().collect();
        let sources: Vec<(&Path, &str)> = sources
            .iter()
            .map(|(file, source)| (file.as_path(), source.as_str()))
            .collect();
        #[cfg(test)]
        MENTION_READS.with(|count| count.set(count.get() + sources.len()));
        let found: Vec<HashSet<&str>> = sources
            .par_iter()
            .map(|(_, source)| {
                source
                    .split(|c: char| !is_word(c))
                    .filter_map(|word| runs.get(word).copied())
                    .chain(
                        others
                            .iter()
                            .copied()
                            .filter(|name| mentions_word(source, name)),
                    )
                    .collect()
            })
            .collect();
        let mut files: HashMap<&str, Vec<_>> = HashMap::new();
        for (file, names) in sources.into_iter().zip(found) {
            for name in names {
                files.entry(name).or_default().push(file);
            }
        }
        Self { files }
    }

    fn files(&self, name: &str) -> impl Iterator<Item = (&'s Path, &'s str)> {
        self.files.get(name).into_iter().flatten().copied()
    }
}

/// Whether a file other than the method's own, and other than a test file
/// whose tests are read, names its class or spells `.<method>` (#22970
/// review): `def area(w): return Box(w).room * 2`, a subclass or a factory
/// there runs the method with an input no test row spells. A test that goes
/// through it is then a path the readers do not see.
fn class_used_elsewhere(
    owner: &PythonOwner,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
) -> bool {
    let class = owner
        .class_path
        .split('.')
        .next()
        .unwrap_or(owner.class_path.as_str());
    let attribute = format!(".{}", owner.name);
    sources.iter().any(|(path, source)| {
        let collects = is_test_file(path) && tests.iter().any(|test| test.file == *path);
        path != &owner.file
            && !collects
            && (mentions_word(source, class) || spells_attribute(source, &attribute))
            && runs_the_class(path, source, class, &owner.name)
    })
}

/// Whether `source` names `class` or spells `.<method>` outside comments, its
/// top-level imports and a plain `__all__` list (#22970 review). A package's
/// `from .lib import Box` and `__all__ = ["Box"]` run nothing: a test that
/// imports through the package is still read. A string holding either name
/// counts, as `getattr(b, "room")` may. A file that does not parse or lex
/// counts.
fn runs_the_class(path: &Path, source: &str, class: &str, method: &str) -> bool {
    let Ok(parsed) = parse_module_shared(path, source) else {
        return true;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return true;
    };
    let skipped: Vec<(usize, usize)> = module
        .body
        .iter()
        .filter(|statement| only_names(statement))
        .map(|statement| {
            let range = statement.range();
            (usize::from(range.start()), usize::from(range.end()))
        })
        .collect();
    let mut after_dot = false;
    for token in lex(source, Mode::Module) {
        let Ok((token, range)) = token else {
            return true;
        };
        let at = usize::from(range.start());
        if skipped
            .iter()
            .any(|(start, end)| (*start..*end).contains(&at))
        {
            after_dot = false;
            continue;
        }
        let used = match &token {
            Tok::Name { name } => name.as_str() == class || (after_dot && name.as_str() == method),
            Tok::String { value, .. } => value.as_str() == class || value.as_str() == method,
            _ => false,
        };
        if used {
            return true;
        }
        after_dot = matches!(token, Tok::Dot);
    }
    false
}

/// A top-level import, or `__all__` bound or extended to a list or tuple of
/// strings.
fn only_names(statement: &Stmt) -> bool {
    let strings = |value: &Expr| {
        let elts = match value {
            Expr::List(list) => &list.elts,
            Expr::Tuple(tuple) => &tuple.elts,
            _ => return false,
        };
        elts.iter().all(|elt| {
            matches!(
                elt,
                Expr::Constant(ast::ExprConstant {
                    value: Constant::Str(_),
                    ..
                })
            )
        })
    };
    let is_all =
        |target: &Expr| matches!(target, Expr::Name(name) if name.id.as_str() == "__all__");
    match statement {
        Stmt::Import(_) | Stmt::ImportFrom(_) => true,
        Stmt::Assign(assign) => {
            matches!(assign.targets.as_slice(), [target] if is_all(target))
                && strings(&assign.value)
        }
        Stmt::AugAssign(assign) => is_all(&assign.target) && strings(&assign.value),
        Stmt::AnnAssign(assign) => {
            is_all(&assign.target) && assign.value.as_deref().is_some_and(strings)
        }
        _ => false,
    }
}

/// Whether `source` holds `.<name>` not followed by another identifier
/// character.
fn spells_attribute(source: &str, attribute: &str) -> bool {
    source.match_indices(attribute).any(|(at, found)| {
        !source
            .get(at + found.len()..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|next| next.is_alphanumeric() || next == '_')
    })
}

/// Whether the file uses the owner in a way no walk follows. A file that does
/// not parse may. `raises_are_read` when `raises(Error, f, ...)` in a test is
/// no such use.
fn used_otherwise(
    file: &Path,
    source: &str,
    owner: &PythonOwner,
    tests: &[PythonTest],
    modules: &Modules<'_>,
    raises_are_read: bool,
) -> bool {
    let name = owner.name.as_str();
    let Ok(parsed) = parse_module_shared(file, source) else {
        return true;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return true;
    };
    if fetched_as_text(source, &module.body, name) {
        return true;
    }
    let Some(aliases) = names_given(file, &module.body, owner, modules) else {
        return false;
    };
    let locals: Vec<&str> = std::iter::once(name)
        .chain(aliases.iter().map(String::as_str))
        .collect();
    // The rows read a test file; what it does not collect may still run, as a
    // base class another file inherits.
    let uncollected = |function: &str, body: &[Stmt]| {
        function.starts_with("test")
            && locals.iter().any(|name| names(body, name).spelled > 0)
            && !tests
                .iter()
                .any(|test| test.file == file && test.name == function)
    };
    let mut found = false;
    visit_statements(&module.body, &mut |stmt| {
        found |= match stmt {
            Stmt::FunctionDef(function) => uncollected(&function.name, &function.body),
            Stmt::AsyncFunctionDef(function) => uncollected(&function.name, &function.body),
            _ => false,
        };
    });
    if found {
        return true;
    }
    if !is_test_file(file) {
        return !aliases.is_empty()
            || calls_through_package(&module.body, name)
            || module.body.iter().any(|stmt| escapes(stmt, name));
    }
    // A file without a test of its own (`tests/util.py`) works for the tests
    // of other files: it calls the function for them, or renames it.
    let collects = tests.iter().any(|test| test.file == file);
    !collects && !aliases.is_empty()
        || locals.iter().any(|name| {
            let uses = names(&module.body, name);
            // Without a direct call the file may be related to no test the
            // rows read, so its `raises(Error, f, ...)` stays unread.
            let raised = if raises_are_read && uses.called > 0 {
                raised_by_name(file, tests, name)
            } else {
                0
            };
            uses.spelled > 0 && (!collects || uses.spelled > uses.called + raised)
        })
}

/// The other names the file's imports give the owner (`from lib import f as
/// go`), or `None` where `f` cannot be the owner there: the file defines its
/// own, or takes it from a module that holds another `f`.
fn names_given(
    file: &Path,
    body: &[Stmt],
    owner: &PythonOwner,
    modules: &Modules<'_>,
) -> Option<BTreeSet<String>> {
    let name = owner.name.as_str();
    let mut may_be_it = file == owner.file;
    let mut given = BTreeSet::new();
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Import(import) => {
            may_be_it |= import
                .names
                .iter()
                .any(|alias| modules.may_lead_to(&alias.name, owner));
        }
        Stmt::ImportFrom(import) => {
            let module = import_source_module(file, import);
            for alias in &import.names {
                let imported = alias.name.as_str();
                if imported != "*" && imported != name {
                    // `from pkg import core`, then `core.f`.
                    may_be_it |= modules.may_lead_to(&format!("{module}.{imported}"), owner);
                } else if modules.may_give(&module, file, owner, &mut BTreeSet::new()) {
                    may_be_it = true;
                    given.extend(
                        alias
                            .asname
                            .as_ref()
                            .map(ToString::to_string)
                            .filter(|given| given != name),
                    );
                }
            }
        }
        _ => {}
    });
    may_be_it.then_some(given)
}

/// `core` of `pkg.core`.
fn last_name(dotted: &str) -> &str {
    dotted.rsplit('.').next().unwrap_or(dotted)
}

/// The workspace files, each with its dotted path, by the last name of that
/// path.
struct Modules<'s> {
    files: HashMap<String, Vec<(String, &'s Path, &'s str)>>,
}

impl<'s> Modules<'s> {
    fn of(sources: &'s HashMap<PathBuf, String>) -> Self {
        let mut files: HashMap<String, Vec<_>> = HashMap::new();
        for (file, source) in sources {
            if let Some(dotted) = owner_module_paths(file).into_iter().next() {
                files
                    .entry(last_name(&dotted).to_string())
                    .or_default()
                    .push((dotted, file.as_path(), source.as_str()));
            }
        }
        Self { files }
    }

    /// The files `module` may name, from any import root.
    fn named<'a>(&'a self, module: &'a str) -> impl Iterator<Item = (&'s Path, &'s str)> + 'a {
        self.files
            .get(last_name(module))
            .into_iter()
            .flatten()
            .filter(move |(dotted, ..)| {
                dotted
                    .strip_suffix(module)
                    .is_some_and(|root| root.is_empty() || root.ends_with('.'))
            })
            .map(|(_, file, source)| (*file, *source))
    }

    /// Whether an import of `module` may give a way to the owner
    /// (`import pkg`, then `pkg.core.f`): it is the owner's module, a package
    /// above it, or a module that may hold the owner.
    fn may_lead_to(&self, module: &str, owner: &PythonOwner) -> bool {
        let module = module.trim_start_matches('.');
        let path = owner_module_paths(&owner.file).into_iter().next();
        path.is_some_and(|path| format!(".{path}.").contains(&format!(".{module}.")))
            || self.may_give(module, &owner.file, owner, &mut BTreeSet::new())
    }

    /// Whether `from <module> import <owner's name>` may give the owner. A
    /// module of the workspace that defines another function of that name, or
    /// does not hold the name, does not; nor does one outside the workspace.
    fn may_give(
        &self,
        module: &str,
        importer: &Path,
        owner: &PythonOwner,
        read: &mut BTreeSet<PathBuf>,
    ) -> bool {
        module.is_empty()
            || owner.reexport_modules.iter().any(|known| known == module)
            || owner_import_modules_for(owner, importer)
                .iter()
                .any(|known| known == module)
            || self.named(module).any(|(file, source)| {
                file == owner.file
                    || read.insert(file.to_path_buf())
                        && (mentions_word(source, &owner.name) || source.contains("import *"))
                        && self.hands_on(file, source, owner, read)
            })
    }

    /// Whether the module at `file` may hold the owner under its own name.
    fn hands_on(
        &self,
        file: &Path,
        source: &str,
        owner: &PythonOwner,
        read: &mut BTreeSet<PathBuf>,
    ) -> bool {
        let Ok(parsed) = parse_module_shared(file, source) else {
            return true;
        };
        let Mod::Module(module) = parsed.as_ref() else {
            return true;
        };
        let name = owner.name.as_str();
        let own = module.body.iter().any(|stmt| match stmt {
            Stmt::FunctionDef(function) => function.name.as_str() == name,
            Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
            Stmt::ClassDef(class) => class.name.as_str() == name,
            _ => false,
        });
        if own {
            return false;
        }
        let mut handed = false;
        visit_statements(&module.body, &mut |stmt| {
            handed |= match stmt {
                Stmt::ImportFrom(import) => {
                    import.names.iter().any(|alias| {
                        let kept = alias
                            .asname
                            .as_ref()
                            .is_none_or(|given| given.as_str() == name);
                        alias.name.as_str() == "*" || alias.name.as_str() == name && kept
                    }) && self.may_give(&import_source_module(file, import), file, owner, read)
                }
                // `f = core.f`
                Stmt::Assign(assign) => assign.targets.iter().any(
                    |target| matches!(target, Expr::Name(target) if target.id.as_str() == name),
                ),
                _ => false,
            };
        });
        handed
    }
}

/// Whether a statement outside a function, or a function's own line, uses
/// `name`, or a body does more than call it. A use inside a class is one: the
/// walk does not follow `C().go(n)` to the method that calls the function.
fn escapes(stmt: &Stmt, name: &str) -> bool {
    let runs = |stmt: &Stmt| names(std::slice::from_ref(stmt), name).spelled > 0;
    let function = |function: &Stmt, args: &ast::Arguments, body: &[Stmt], decorated: bool| {
        let inside = names(body, name);
        let whole = names(std::slice::from_ref(function), name);
        let parameter = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .any(|parameter| parameter.def.arg.as_str() == name);
        // Its decorators and defaults are read where it is defined.
        !parameter
            && (whole.spelled > inside.spelled
                || inside.spelled > inside.called
                || inside.called > 0 && (decorated || inside.nested))
    };
    match stmt {
        Stmt::FunctionDef(def) => {
            function(stmt, &def.args, &def.body, !def.decorator_list.is_empty())
        }
        Stmt::AsyncFunctionDef(def) => {
            function(stmt, &def.args, &def.body, !def.decorator_list.is_empty())
        }
        Stmt::If(branch) => {
            let mut head = branch.clone();
            head.body.clear();
            head.orelse.clear();
            runs(&Stmt::If(head))
                || branch
                    .body
                    .iter()
                    .chain(&branch.orelse)
                    .any(|stmt| escapes(stmt, name))
        }
        Stmt::Try(attempt) => {
            let handlers = attempt.handlers.iter().flat_map(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                &handler.body
            });
            attempt
                .body
                .iter()
                .chain(handlers)
                .chain(&attempt.orelse)
                .chain(&attempt.finalbody)
                .any(|stmt| escapes(stmt, name))
        }
        _ => runs(stmt),
    }
}

#[derive(Default)]
struct Uses {
    /// Every read of the name, bare or as an attribute of a dotted name
    /// (`core.f`, `pkg.core.f`).
    spelled: usize,
    /// The reads that are the function of a call.
    called: usize,
    /// Whether the statements hold a nested function or `lambda`, which may
    /// run elsewhere.
    nested: bool,
}

/// Whether the statements call `pkg.core.f(n)`, which the walk does not follow
/// as it does `core.f(n)`.
fn calls_through_package(body: &[Stmt], name: &str) -> bool {
    let mut found = false;
    visit_exprs_in_statements(body, &mut |part| {
        found |= matches!(part, Expr::Call(call)
            if matches!(call.func.as_ref(), Expr::Attribute(method)
                if method.attr.as_str() == name
                    && matches!(method.value.as_ref(), Expr::Attribute(_))
                    && dotted_root(&method.value).is_some_and(|root| !matches!(root, "self" | "cls"))));
    });
    found
}

/// Whether the file may fetch the function by its name as text
/// (`getattr(core, "f")`, `globals()["f"]`) or from a module it loads by path.
fn fetched_as_text(source: &str, body: &[Stmt], name: &str) -> bool {
    if mentions_word(source, "import_module") {
        return true;
    }
    if !["getattr", "attrgetter", "vars", "globals", "__dict__"]
        .iter()
        .any(|word| mentions_word(source, word))
    {
        return false;
    }
    let mut found = false;
    visit_exprs_in_statements(body, &mut |part| {
        found |= matches!(part, Expr::Constant(constant)
            if matches!(&constant.value, Constant::Str(text) if text == name));
    });
    found
}

/// `pkg` of `pkg.core`.
fn dotted_root(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => dotted_root(&attribute.value),
        _ => None,
    }
}

/// How many assertions of the file's tests are `pytest.raises(Error, f, ...)`
/// or a unittest form of it, in code that runs. The rows hold that call, and
/// `body_calls_enumerated` decides whether a rule may rely on it. One in a
/// nested function or in dead code relates its test to nothing, so the rows
/// may not read the file at all.
fn raised_by_name(file: &Path, tests: &[PythonTest], name: &str) -> usize {
    tests
        .iter()
        .filter(|test| test.file == file)
        .flat_map(|test| {
            test.assertions.iter().filter(|assertion| {
                !assertion
                    .source_range
                    .is_some_and(|range| is_dead(&test.dead_ranges, usize::from(range.start())))
            })
        })
        .filter_map(|assertion| assertion.callable_call.as_deref()?.split_once('('))
        .filter(|(callee, _)| callee.trim() == name)
        .count()
}

fn names(body: &[Stmt], name: &str) -> Uses {
    let is_name = |expression: &Expr| match expression {
        Expr::Name(read) => read.id.as_str() == name,
        Expr::Attribute(read) => {
            read.attr.as_str() == name
                && dotted_root(&read.value).is_some_and(|root| !matches!(root, "self" | "cls"))
        }
        _ => false,
    };
    let mut uses = Uses::default();
    visit_exprs_in_statements(body, &mut |part| {
        uses.spelled += usize::from(is_name(part));
        match part {
            Expr::Call(call) => uses.called += usize::from(is_name(&call.func)),
            Expr::Lambda(_) => uses.nested = true,
            _ => {}
        }
    });
    visit_statements(body, &mut |stmt| {
        uses.nested |= matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        );
    });
    uses
}

#[cfg(test)]
mod tests;
