//! The other files of a bounded render run: which file an import names, which
//! modules the test replaces, and reading them one at a time (RIPR-SPEC-0471).
//!
//! The run itself never touches the disk. When it reaches an import it has no
//! file for, it stops and names the import; the caller reads that file and
//! starts the run again, a bounded number of times.

use super::value::*;
use super::{Machine, RunSource, is_module_mock, joined, library, load, names_module, unwrapped};
use oxc_ast::ast::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Files read for one changed line, the test and component files aside.
pub(super) const MAX_FILES: usize = 32;

/// An import the run could not follow: the importing file and the specifier.
pub(super) type Import = (PathBuf, String);

/// The files read so far, and what each import names.
#[derive(Clone, Default)]
pub(super) struct Project {
    pub(super) files: Vec<RunSource>,
    /// The runner's setup files that replace a module for the test file.
    pub(super) setup: Vec<PathBuf>,
    /// The file an import names; `None` when it names no file of the project.
    pub(super) links: Vec<(Import, Option<PathBuf>)>,
}

/// A module replaced with `vi.mock(path, factory)`.
pub(super) struct ModuleMock<'a> {
    /// The file that asks for it: the test file or a setup file.
    home: usize,
    from: &'a str,
    factory: Option<&'a Expression<'a>>,
    made: Option<Val<'a>>,
}

/// What an import names.
enum Target {
    Module(usize),
    /// A package, or a path that names no file of the project.
    Package,
}

impl<'a> Machine<'a> {
    /// Records `vi.mock(..)` and `jest.mock(..)`; both run before any import.
    pub(super) fn note_module_mock(
        &mut self,
        home: usize,
        call: &'a CallExpression<'a>,
    ) -> Run<()> {
        let mut arguments = call.arguments.iter().map(Argument::as_expression);
        let (Some(Some(from)), factory, None) =
            (arguments.next(), arguments.next(), arguments.next())
        else {
            return unknown("module mock");
        };
        let Expression::StringLiteral(from) = unwrapped(from) else {
            return unknown("module mock");
        };
        let from = from.value.as_str();
        // React and the page read through these without an import of the test.
        if [
            "react/",
            "react-dom",
            "@testing-library/dom",
            "@testing-library/jest-dom",
        ]
        .iter()
        .any(|package| from.starts_with(package))
        {
            return unknown("mock of the test runtime");
        }
        self.mocks.push(ModuleMock {
            home,
            from,
            factory: factory.flatten().map(unwrapped),
            made: None,
        });
        Ok(())
    }

    /// The module mocks file `home` asks for. They run before every import,
    /// wherever the file writes them.
    pub(super) fn note_module_mocks(&mut self, home: usize) -> Run<()> {
        let Some((program, source)) = self
            .modules
            .get(home)
            .map(|module| (module.program, module.source))
        else {
            return unknown("module");
        };
        let before = self.mocks.len();
        for statement in &program.body {
            if let Statement::ExpressionStatement(expression) = statement
                && let Expression::CallExpression(call) = &expression.expression
                && is_module_mock(call)
            {
                self.note_module_mock(home, call)?;
            }
        }
        if source.matches(".mock(").count() != self.mocks.len() - before {
            return unknown("module mock inside a function");
        }
        Ok(())
    }

    /// The value `name` of the module that file `index` imports as `from`.
    pub(super) fn imported(&mut self, index: usize, from: &str, name: &str) -> Run<Val<'a>> {
        if let Some(mock) = self.mock_of(index, from)? {
            return self.mocked(mock, name);
        }
        if let Some(value) = library::library_export(from, name) {
            return Ok(value);
        }
        if library::is_known_module(from) {
            return unknown("package import");
        }
        match self.target(index, from)? {
            Target::Module(found) => self.exported(found, name),
            Target::Package => unknown("package import"),
        }
    }

    /// The mock that replaces what file `index` imports as `from`.
    fn mock_of(&mut self, index: usize, from: &str) -> Run<Option<usize>> {
        if self.mocks.is_empty() {
            return Ok(None);
        }
        // The test file's own mocks are noted first, and win.
        let names: Vec<(usize, &'a str)> = self
            .mocks
            .iter()
            .map(|mock| (mock.home, mock.from))
            .collect();
        let relative = |name: &str| name.starts_with('.');
        // The same words name the same module in one file, and a package or
        // alias path does everywhere.
        if let Some(at) = names
            .iter()
            .position(|(home, name)| *name == from && (*home == index || !relative(from)))
        {
            return Ok(Some(at));
        }
        if library::is_known_module(from) {
            return Ok(None);
        }
        let Target::Module(module) = self.target(index, from)? else {
            return Ok(None);
        };
        for (at, (home, name)) in names.into_iter().enumerate() {
            match self.target(home, name)? {
                Target::Module(mocked) if mocked == module => return Ok(Some(at)),
                Target::Module(_) => {}
                Target::Package => {
                    let file = self.modules.get(module).map(|module| module.file.clone());
                    let stem = file.unwrap_or_default().with_extension("");
                    // An alias that is not resolved may name this very file.
                    if relative(name)
                        || stem.ends_with(Path::new(name.trim_start_matches(['@', '~', '#', '/'])))
                    {
                        return unknown("mock of an unresolved path");
                    }
                }
            }
        }
        Ok(None)
    }

    fn mocked(&mut self, at: usize, name: &str) -> Run<Val<'a>> {
        let Some(mock) = self.mocks.get(at) else {
            return unknown("module mock");
        };
        let made = match (&mock.made, mock.factory) {
            (Some(made), _) => made.clone(),
            (None, Some(factory)) => {
                let Some(scope) = self
                    .modules
                    .get(mock.home)
                    .map(|module| Rc::clone(&module.scope))
                else {
                    return unknown("module mock");
                };
                let factory = self.eval(factory, &scope)?;
                let made = self.outside_test(|machine| machine.call(&factory, Vec::new()))?;
                if let Some(mock) = self.mocks.get_mut(at) {
                    mock.made = Some(made.clone());
                }
                self.outlives_tests(&made, 0, "vi.mock");
                made
            }
            (None, None) => return unknown("automatic module mock"),
        };
        match &made {
            Val::Obj(_) if name == "*" => Ok(made),
            Val::Obj(held) if !held.open => match held.get(name) {
                Some(value) => Ok(value),
                None => unknown("export missing from a mock"),
            },
            _ => unknown("module mock"),
        }
    }

    /// Runs `body` as code that runs once for the whole test file.
    pub(super) fn outside_test<T>(&mut self, body: impl FnOnce(&mut Self) -> Run<T>) -> Run<T> {
        let held = (self.in_test, self.rendering);
        (self.in_test, self.rendering) = (false, false);
        let result = body(self)?;
        (self.in_test, self.rendering) = held;
        Ok(result)
    }

    /// The project file that file `index` imports as `from`, read if need be.
    pub(super) fn file_behind(&mut self, index: usize, from: &str) -> Run<Option<usize>> {
        if self.mock_of(index, from)?.is_some() {
            return Ok(None);
        }
        Ok(match self.target(index, from)? {
            Target::Module(found) => Some(found),
            Target::Package => None,
        })
    }

    /// Whether file `index` imports a mock or a project file as `from`. The file
    /// is one of the run's from here on.
    pub(super) fn is_seen(&mut self, index: usize, from: &str) -> Run<bool> {
        Ok(self.mock_of(index, from)?.is_some()
            || matches!(self.target(index, from)?, Target::Module(_)))
    }

    fn target(&mut self, index: usize, from: &str) -> Run<Target> {
        let Some(importer) = self.modules.get(index).map(|module| module.file.clone()) else {
            return unknown("module");
        };
        let path = if from.starts_with('.') {
            let Some(target) = importer.parent().and_then(|base| joined(base, from)) else {
                return unknown("import path");
            };
            if let Some(found) = self
                .modules
                .iter()
                .position(|module| names_module(&target, &module.file))
            {
                return Ok(Target::Module(found));
            }
            None
        } else {
            Some(())
        };
        let project = self.project;
        let link = project
            .links
            .iter()
            .find(|((file, name), _)| *file == importer && name == from);
        let Some((_, file)) = link else {
            self.wanted = Some((importer, from.to_string()));
            return unknown("import of another file");
        };
        let Some(file) = file else {
            return match path {
                None => unknown("import of a missing file"),
                Some(()) => Ok(Target::Package),
            };
        };
        if let Some(found) = self.modules.iter().position(|module| module.file == *file) {
            return Ok(Target::Module(found));
        }
        let read = self.read_module(file)?;
        self.outside_test(|machine| machine.on_load(read))?;
        Ok(Target::Module(read))
    }

    /// Adds a file that is already read to the modules of the run.
    pub(super) fn read_module(&mut self, file: &Path) -> Run<usize> {
        let project = self.project;
        let Some(source) = project.files.iter().find(|source| source.file == file) else {
            return unknown("file that is not read");
        };
        let next = self.modules.len();
        let module = load(source, next, self.allocator)?;
        self.modules.push(module);
        Ok(next)
    }
}
