//! Uses of a changed function, anywhere in the workspace, that no caller walk
//! follows.
//!
//! [`super::constant_arithmetic::owner_paths_enumerated`] says that the calls a
//! test spells are every call of the function. The caller walk sees `f(n)` in a
//! plain function. It does not see `REG = {"f": f}`, `map(f, ns)`,
//! `def run(n, fn=f)`, a property that calls `f`, or `from lib import f as go`:
//! a test that goes through one of these passes an input no row spells.

pub(super) mod test_files;

use super::admission::mentions_word;
use super::dead_code::is_dead;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::module_parse::parse_module_shared;
use super::owners_tests::import_source_module;
use super::related_tests::{owner_import_modules_for, owner_module_paths};
use super::source_utils::is_test_file;
use super::{PythonOwner, PythonTest};
use crate::analysis::diff::ChangedFile;
use crate::domain::OwnerKind;
use rayon::prelude::*;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Stmt};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Sets `used_otherwise` and `used_beyond_raises` on each top-level function
/// whose lines changed.
///
/// Each file is read once for all of them: asking function by function parsed
/// the whole workspace again for each, once it outgrew the parse memo (#21962).
pub(super) fn mark_other_uses<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = &'c ChangedFile>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
) {
    let asked: BTreeSet<usize> = changed
        .flat_map(|changed| changed_functions(owners, changed))
        .collect();
    if asked.is_empty() {
        return;
    }
    let functions: Vec<&PythonOwner> = asked.iter().map(|&at| &owners[at]).collect();
    let names: HashSet<&str> = functions.iter().map(|owner| owner.name.as_str()).collect();
    let mentions = Mentions::of(&names, sources);
    let modules = Modules::of(sources);
    let mut collected: HashMap<&Path, HashSet<&str>> = HashMap::new();
    for test in tests {
        collected
            .entry(test.file.as_path())
            .or_default()
            .insert(test.name.as_str());
    }
    // One worker reads a file for every function it names, so a file is parsed
    // once. Each answer is "some file does", whatever order they are read in.
    let answers: Vec<Answer> = functions.iter().map(|_| Answer::default()).collect();
    let token = crate::analysis::cancellation::current_token();
    mentions
        .files
        .par_iter()
        .for_each(|((file, source), names)| {
            crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                for (owner, answer) in functions.iter().zip(&answers) {
                    // A use beyond `raises` is also a use, so a function that has
                    // one is settled and needs no further file.
                    if !names.contains(owner.name.as_str())
                        || answer.beyond_raises.load(Ordering::Relaxed)
                    {
                        continue;
                    }
                    let used = |raises_are_read: bool| {
                        let collected = collected.get(file);
                        used_otherwise(
                            file,
                            source,
                            owner,
                            tests,
                            collected,
                            &modules,
                            raises_are_read,
                        )
                    };
                    if used(false) {
                        answer.otherwise.store(true, Ordering::Relaxed);
                        if used(true) {
                            answer.beyond_raises.store(true, Ordering::Relaxed);
                        }
                    }
                }
            });
        });
    for (at, answer) in asked.into_iter().zip(answers) {
        owners[at].used_otherwise = answer.otherwise.into_inner();
        owners[at].used_beyond_raises = answer.beyond_raises.into_inner();
    }
}

/// What the files read so far say about one function.
#[derive(Default)]
struct Answer {
    otherwise: AtomicBool,
    beyond_raises: AtomicBool,
}

#[cfg(test)]
thread_local! {
    /// Files read for the asked names, for runs started on this thread.
    static MENTION_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The asked names each file mentions as whole words, from one read of the
/// file. A changed file with many functions asked every workspace file once
/// per function. Files that mention none are left out.
struct Mentions<'s> {
    files: Vec<((&'s Path, &'s str), HashSet<&'s str>)>,
}

impl<'s> Mentions<'s> {
    fn of(names: &HashSet<&'s str>, sources: &'s HashMap<PathBuf, String>) -> Self {
        let is_word = |c: char| c == '_' || c.is_alphanumeric();
        // A name with a combining mark is no run of word characters.
        let (runs, others): (HashSet<&str>, HashSet<&str>) = names
            .iter()
            .copied()
            .partition(|name| name.chars().all(is_word));
        let sources: Vec<(&Path, &str)> = sources
            .iter()
            .map(|(file, source)| (file.as_path(), source.as_str()))
            .collect();
        #[cfg(test)]
        MENTION_READS.with(|count| count.set(count.get() + sources.len()));
        let files = sources
            .into_par_iter()
            .filter_map(|(file, source)| {
                let found: HashSet<&str> = source
                    .split(|c: char| !is_word(c))
                    .filter_map(|word| runs.get(word).copied())
                    .chain(
                        others
                            .iter()
                            .copied()
                            .filter(|name| mentions_word(source, name)),
                    )
                    .collect();
                (!found.is_empty()).then_some(((file, source), found))
            })
            .collect();
        Self { files }
    }

    #[cfg(test)]
    fn naming(&self, name: &str) -> impl Iterator<Item = &'s Path> {
        self.files
            .iter()
            .filter(move |(_, names)| names.contains(name))
            .map(|((file, _), _)| *file)
    }
}

/// Positions of the top-level functions of a changed file that a finding of
/// the file can belong to: those that hold an added line or the place of a
/// removed one, and the last one above that place, whose end may have gone
/// (`deleted_lines.rs`).
fn changed_functions(owners: &[PythonOwner], changed: &ChangedFile) -> Vec<usize> {
    let functions: Vec<(usize, &PythonOwner)> = owners
        .iter()
        .enumerate()
        .filter(|(_, owner)| {
            owner.file == changed.path
                && owner.class_path.is_empty()
                && owner.owner_kind == Some(OwnerKind::Function)
        })
        .collect();
    let mut held = BTreeSet::new();
    let lines = changed.added_lines.iter().chain(&changed.removed_lines);
    for line in lines.map(|line| line.new_side_line) {
        held.extend(
            functions
                .iter()
                .filter(|(_, owner)| {
                    let first = owner
                        .decorator_lines
                        .map_or(owner.start_line, |(first, _)| first.min(owner.start_line));
                    first <= line && line <= owner.end_line
                })
                .map(|(at, _)| *at),
        );
    }
    for line in changed.removed_lines.iter().map(|line| line.new_side_line) {
        let above = |owner: &PythonOwner| owner.end_line < line;
        let last = functions
            .iter()
            .filter(|(_, owner)| above(owner))
            .map(|(_, owner)| owner.end_line)
            .max();
        held.extend(
            functions
                .iter()
                .filter(|(_, owner)| Some(owner.end_line) == last)
                .map(|(at, _)| *at),
        );
    }
    held.into_iter().collect()
}

/// Whether the file uses the owner in a way no walk follows. A file that does
/// not parse may. `collected` names the tests the run reads from the file.
/// `raises_are_read` when `raises(Error, f, ...)` in a test is no such use.
fn used_otherwise(
    file: &Path,
    source: &str,
    owner: &PythonOwner,
    tests: &[PythonTest],
    collected: Option<&HashSet<&str>>,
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
            && !collected.is_some_and(|tests| tests.contains(function))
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
    let collects = collected.is_some();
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
pub(super) struct Modules<'s> {
    files: HashMap<String, Vec<(String, &'s Path, &'s str)>>,
}

impl<'s> Modules<'s> {
    pub(super) fn of(sources: &'s HashMap<PathBuf, String>) -> Self {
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
    pub(super) fn may_give(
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
