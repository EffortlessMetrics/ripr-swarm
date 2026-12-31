//! A bounded run of one React Testing Library test, read from source.
//!
//! The run works out what a small function component renders for the props the
//! test itself passes, follows the test's clicks and typing through hooks,
//! and answers the test's queries and matchers. It
//! starts no process and reads no file but the ones it is given. Everything
//! outside the modeled subset stops the run without an answer, and so does
//! the work limit, so a caller learns "passes", "fails" or nothing.

mod dom;
mod eval;
mod events;
mod files;
mod hooks;
mod keyed;
mod library;
mod names;
mod quiet;
mod react;
mod shared;
mod value;

use super::super::tsconfig::TsAliasMap;
use super::super::types::TypeScriptTest;
use files::{Import, MAX_FILES, ModuleMock, Project};
use hooks::Tree;
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use quiet::OnLoad;
use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use value::*;

/// Expressions, calls and rendered values of one run.
const MAX_STEPS: usize = 20_000;
const MAX_CALL_DEPTH: usize = 64;

/// Tests read for one changed line; a line with more related tests is left
/// alone.
const MAX_TESTS: usize = 16;

/// One source file of the run.
#[derive(Clone)]
struct RunSource {
    /// Path from the workspace root.
    file: PathBuf,
    source: String,
}

/// What the run answers for one test on one version of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestAnswer {
    Passes,
    /// The first and last line of the test statement that fails.
    FailsAt(usize, usize),
}

/// One test on the old and on the new version of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderOutcome {
    pub(crate) before: TestAnswer,
    pub(crate) after: TestAnswer,
}

/// The outcome of each test on the component before and after one replaced
/// line, `None` for a test that leaves the modeled subset. No outcome at all
/// when a version cannot be read.
pub(crate) fn outcomes(
    root: &Path,
    component: &Path,
    old: OldSide<'_>,
    tests: &[&TypeScriptTest],
    aliases: Option<&TsAliasMap>,
) -> Option<Vec<Option<RenderOutcome>>> {
    if tests.len() > MAX_TESTS || !tests.iter().any(|test| test.body_text.contains("render")) {
        return None;
    }
    let after = read_run_source(root, component)?;
    let before = RunSource {
        file: after.file.clone(),
        source: old.source(&after.source)?,
    };
    let mut project = Project::default();
    for file in tests.iter().flat_map(|test| test.mocks_in_file.iter()) {
        let file = &file.file;
        if !tests.iter().any(|test| test.file == *file) && !project.setup.contains(file) {
            project.files.push(read_run_source(root, file)?);
            project.setup.push(file.clone());
        }
    }
    let project = RefCell::new(project);
    let outcome = |test: &&TypeScriptTest| {
        let test_source = read_run_source(root, &test.file)?;
        let answer = |component| {
            answer(
                component,
                &test_source,
                test.line,
                &project,
                |(importer, from)| {
                    read_run_source(root, &imported_file(root, aliases, importer, from)?)
                },
            )
        };
        Some(RenderOutcome {
            after: answer(&after)?,
            before: answer(&before)?,
        })
    };
    Some(tests.iter().map(outcome).collect())
}

/// The project file that `importer` names as `from`.
fn imported_file(
    root: &Path,
    aliases: Option<&TsAliasMap>,
    importer: &Path,
    from: &str,
) -> Option<PathBuf> {
    if from.starts_with('.') {
        let target = joined(importer.parent()?, from)?;
        let target = super::super::paths::normalized_path(&target);
        return super::super::setup_file_mocks::module_file_candidates(&target)
            .into_iter()
            .find(|candidate| root.join(candidate).is_file())
            .map(PathBuf::from);
    }
    let aliases = aliases?;
    if from.starts_with('#') && !aliases.paths_key_matches(from) {
        return aliases.resolve_subpath_import(importer, from);
    }
    aliases
        .resolve(from)
        .or_else(|| aliases.resolve_under_base_url(from))
}

fn read_run_source(root: &Path, file: &Path) -> Option<RunSource> {
    let path = root.join(file);
    let size = std::fs::metadata(&path).ok()?.len();
    if size > super::super::bounded_read::MAX_WITNESS_SOURCE_BYTES {
        return None;
    }
    let source = super::super::bounded_read::normalize_crlf(super::super::read_source_text(&path)?);
    if super::super::parse::nesting_over_budget(&source, true).is_some() {
        return None;
    }
    Some(RunSource {
        file: file.to_path_buf(),
        source,
    })
}

/// What the changed file was before the edit.
#[derive(Clone, Copy)]
pub(crate) enum OldSide<'a> {
    /// Line `line` read `old` and reads `new` now.
    Line {
        line: usize,
        old: &'a str,
        new: &'a str,
    },
    /// The whole file, for an edit that only adds or only deletes one line.
    File { old: &'a str, new: &'a str },
}

impl OldSide<'_> {
    /// The old source; `None` when `source`, the file on disk, is not the new
    /// side of the edit.
    fn source(self, source: &str) -> Option<String> {
        match self {
            Self::Line { line, old, new } => with_line(source, line, new, old),
            Self::File { old, new } => {
                let normalize = super::super::bounded_read::normalize_crlf;
                (normalize(new.to_string()) == source).then(|| normalize(old.to_string()))
            }
        }
    }
}

/// `source` with line `line` put back to `old_text`; `None` when the line on
/// disk is not `new_text`.
fn with_line(source: &str, line: usize, new_text: &str, old_text: &str) -> Option<String> {
    let index = line.checked_sub(1)?;
    let mut lines: Vec<&str> = source.split('\n').collect();
    let held = lines.get_mut(index)?;
    if held.trim_end() != new_text.trim_end() {
        return None;
    }
    *held = old_text.trim_end_matches('\r');
    Some(lines.join("\n"))
}

/// The answer of one test. Each time the run reaches an import whose file it
/// does not have, `find` reads that file and the run starts again.
fn answer(
    component: &RunSource,
    test: &RunSource,
    test_line: usize,
    project: &RefCell<Project>,
    find: impl Fn((&Path, &str)) -> Option<RunSource>,
) -> Option<TestAnswer> {
    for _ in 0..=MAX_FILES * 2 {
        let (component, given) = (component.clone(), test.clone());
        let held = project.borrow().clone();
        let result = super::super::parse::parse_on_worker(
            &test.file,
            &test.source,
            move |_, _, allocator| run_test(&component, &given, test_line, &held, allocator),
        )
        .ok()?;
        let (importer, from) = match result {
            Ok(answer) => return Some(answer),
            Err((_, wanted)) => wanted?,
        };
        let source = find((&importer, &from));
        let mut project = project.borrow_mut();
        let file = source.as_ref().map(|source| source.file.clone());
        project.links.push(((importer, from), file));
        if let Some(source) = source
            && !project.files.iter().any(|held| held.file == source.file)
        {
            if project.files.len() >= MAX_FILES {
                return None;
            }
            project.files.push(source);
        }
    }
    None
}

struct Module<'a> {
    file: PathBuf,
    program: &'a Program<'a>,
    source: &'a str,
    scope: Scope<'a>,
    sharing: shared::Sharing,
    /// Module bindings being evaluated, to stop at a cycle.
    pending: Vec<&'a str>,
}

struct Machine<'a> {
    allocator: &'a Allocator,
    modules: Vec<Module<'a>>,
    project: &'a Project,
    /// The import the run stopped at because its file was not read yet.
    wanted: Option<Import>,
    mocks: Vec<ModuleMock<'a>>,
    made_mocks: Vec<Val<'a>>,
    /// `vi.clearAllMocks()` ran, so no mock holds calls of another test.
    calls_cleared: bool,
    /// Some test of the file gives a mock a result.
    changes_mock_results: bool,
    /// The run called a mock that is made once for the whole test file.
    asked_file_mock: bool,
    tree: Tree<'a>,
    /// The module and suite objects the run used: the file and the name.
    shared: Vec<(usize, String)>,
    steps: usize,
    depth: usize,
    /// The next call is the test callback, which may be `async`.
    entering_test: bool,
    in_test: bool,
    /// Inside `act`, whose renders wait until it ends.
    in_act: bool,
    /// React is running a handler or an effect, whose updates it renders.
    handling: bool,
    /// React is calling components now.
    rendering: bool,
    /// How many scopes there were when it began.
    scopes_before_render: usize,
    /// The expression under the last `await`, and whether the next call is it.
    awaited: Option<oxc_span::Span>,
    awaiting: bool,
    asserted: bool,
    /// The innermost statement of the test file that failed.
    failed: Option<oxc_span::Span>,
    /// Every scope of the run. A function and the scope that names it hold
    /// each other, so the run empties them all when it ends.
    scopes: Vec<Scope<'a>>,
}

impl Drop for Machine<'_> {
    fn drop(&mut self) {
        let modules = self.modules.iter().map(|module| &module.scope);
        for scope in self.scopes.iter().chain(modules) {
            scope.names.borrow_mut().clear();
        }
    }
}

/// Whether the test registered at `test_line` of `test` passes with the
/// component file as given, and where it fails. `Err` names what stopped the run.
fn run_test(
    component: &RunSource,
    test: &RunSource,
    test_line: usize,
    project: &Project,
    allocator: &Allocator,
) -> Result<TestAnswer, (&'static str, Option<Import>)> {
    let mut failed = None;
    let mut wanted = None;
    let outcome = (|| {
        let mut machine = Machine {
            allocator,
            modules: Vec::new(),
            project,
            wanted: None,
            mocks: Vec::new(),
            made_mocks: Vec::new(),
            calls_cleared: false,
            changes_mock_results: sets_mock_results(&test.source),
            asked_file_mock: false,
            shared: Vec::new(),
            tree: Tree::default(),
            steps: 0,
            depth: 0,
            entering_test: false,
            in_test: false,
            in_act: false,
            handling: false,
            rendering: false,
            scopes_before_render: 0,
            awaited: None,
            awaiting: false,
            asserted: false,
            failed: None,
            scopes: Vec::new(),
        };
        for given in [test, component] {
            let module = load(given, machine.modules.len(), allocator)?;
            machine.modules.push(module);
        }
        let ended = match machine.run(test_line) {
            Err(Stop::Unknown(why)) => Err(Stop::Unknown(why)),
            ended => machine.shared_objects_hold().and(ended),
        };
        failed = machine.failed;
        wanted = machine.wanted.take();
        ended?;
        if machine.asserted {
            Ok(())
        } else {
            Err(Stop::Unknown("no assertion ran"))
        }
    })();
    match outcome {
        Ok(()) => Ok(TestAnswer::Passes),
        Err(Stop::Thrown) => {
            let line = |at: u32| {
                let before = test.source.bytes().take(at as usize);
                1 + before.filter(|byte| *byte == b'\n').count()
            };
            let (start, end) = failed.map_or((0, 0), |span| (span.start, span.end));
            Ok(TestAnswer::FailsAt(line(start), line(end)))
        }
        Err(Stop::Unknown(why)) => Err((why, wanted)),
    }
}

fn load<'a>(given: &RunSource, index: usize, allocator: &'a Allocator) -> Run<Module<'a>> {
    let source: &'a str = allocator.alloc_str(&given.source);
    let parsed = oxc_parser::Parser::new(
        allocator,
        source,
        super::super::source_type_for(&given.file),
    )
    .parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return unknown("parse error");
    }
    let program: &'a Program<'a> = allocator.alloc(parsed.program);
    // `import "./patch";`, also behind an alias, can change anything the run relies on.
    let runs_unread_code = program.body.iter().any(|statement| {
        matches!(statement, Statement::ImportDeclaration(import)
            if import.specifiers.is_none()
                && !shared::from_library(import.source.value.as_str())
                && ![".css", ".less", ".sass", ".scss"]
                    .iter()
                    .any(|style| import.source.value.ends_with(style)))
    });
    if runs_unread_code {
        return unknown("import for its effects");
    }
    if quiet::calls_own_global(program) {
        return unknown("a known name for the file's own code");
    }
    Ok(Module {
        file: given.file.clone(),
        program,
        source,
        scope: Rc::new(ScopeData {
            names: RefCell::new(Vec::new()),
            parent: None,
            module: index,
        }),
        sharing: shared::Sharing::read(program, index == 0),
        pending: Vec::new(),
    })
}

/// Whether the text of a file names a method that gives a mock a result.
fn sets_mock_results(source: &str) -> bool {
    ["mockReturn", "mockImpl", "mockRes", "mockRej"]
        .iter()
        .any(|setter| source.contains(setter))
}

fn call_name<'b>(call: &'b CallExpression<'_>) -> Option<&'b str> {
    match &call.callee {
        Expression::Identifier(name) => Some(name.name.as_str()),
        _ => None,
    }
}

/// `vi.mock(..)` or `jest.mock(..)`.
fn is_module_mock(call: &CallExpression<'_>) -> bool {
    matches!(&call.callee, Expression::StaticMemberExpression(member)
        if member.property.name == "mock"
            && matches!(&member.object, Expression::Identifier(name)
                if matches!(name.name.as_str(), "vi" | "jest")))
}

fn callback<'a>(call: &'a CallExpression<'a>, at: usize) -> Option<&'a Expression<'a>> {
    call.arguments
        .get(at)
        .and_then(Argument::as_expression)
        .map(unwrapped)
}

fn body_of<'a>(function: &'a Expression<'a>) -> Option<&'a [Statement<'a>]> {
    match function {
        Expression::ArrowFunctionExpression(arrow) if !arrow.expression => {
            Some(&arrow.body.statements)
        }
        Expression::FunctionExpression(function) => function
            .body
            .as_ref()
            .map(|body| body.statements.as_slice()),
        _ => None,
    }
}

impl<'a> Machine<'a> {
    fn step(&mut self) -> Run<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return unknown("work limit");
        }
        Ok(())
    }

    fn child_scope(&mut self, parent: &Scope<'a>) -> Scope<'a> {
        let scope = Rc::new(ScopeData {
            names: RefCell::new(Vec::new()),
            parent: Some(Rc::clone(parent)),
            module: parent.module,
        });
        self.scopes.push(Rc::clone(&scope));
        scope
    }

    fn module_source(&self, scope: &Scope<'a>) -> &'a str {
        self.modules
            .get(scope.module)
            .map_or("", |module| module.source)
    }

    fn run(&mut self, test_line: usize) -> Run<()> {
        let Some(module) = self.modules.first() else {
            return unknown("test file");
        };
        let (program, source, scope) = (module.program, module.source, Rc::clone(&module.scope));
        self.note_module_mocks(0)?;
        let project = self.project;
        for file in &project.setup {
            let home = self.read_module(file)?;
            self.note_module_mocks(home)?;
        }
        for marker in [
            ".doMock(",
            ".unmock(",
            ".spyOn(",
            "stubGlobal",
            "stubEnv",
            "Timers",
            "globalThis",
            "window.",
            "document",
            "localStorage",
            "sessionStorage",
            "configure(",
            "expect.extend",
        ] {
            if source.contains(marker) {
                return unknown("test file changes its environment");
            }
        }
        let at = source
            .split_inclusive('\n')
            .take(test_line.saturating_sub(1))
            .map(str::len)
            .sum::<usize>();
        let line_end = source
            .get(at..)
            .and_then(|rest| rest.find('\n'))
            .map_or(source.len(), |end| at + end);
        // Imports run first.
        self.on_load(1)?;
        self.on_load(0)?;
        self.suite(&program.body, &scope, at as u32, line_end as u32, true)
    }

    /// Names are read on use, so a first value that calls other code is worked
    /// out here, whether or not the test uses it.
    pub(super) fn on_load(&mut self, index: usize) -> Run<()> {
        let Some(module) = self.modules.get(index) else {
            return unknown("module");
        };
        let program = module.program;
        let shown = self.tree.roots.len();
        for statement in &program.body {
            match quiet::on_load(statement, program, index == 0) {
                OnLoad::Nothing => {}
                OnLoad::Other => return unknown("module statement"),
                OnLoad::Values(declared) => {
                    for one in &declared.declarations {
                        let mut names = Vec::new();
                        shared::bound(&one.id, &mut names);
                        for name in names.iter().filter(|_| one.init.is_some()) {
                            self.module_value(index, name)?;
                        }
                    }
                }
            }
        }
        self.page_is_as_before(shown)
    }

    /// A page rendered outside `beforeEach` and the test is gone after the
    /// first test, and which test ran first is not read.
    fn page_is_as_before(&self, shown: usize) -> Run<()> {
        if self.tree.roots.len() == shown {
            Ok(())
        } else {
            unknown("page rendered before the tests")
        }
    }

    /// Run the hooks and declarations around the test, then the test itself.
    fn suite(
        &mut self,
        statements: &'a [Statement<'a>],
        scope: &Scope<'a>,
        at: u32,
        line_end: u32,
        top: bool,
    ) -> Run<()> {
        let mut inner = None;
        for statement in statements {
            match statement {
                Statement::ExpressionStatement(expression) => {
                    let Expression::CallExpression(call) = &expression.expression else {
                        return unknown("suite statement");
                    };
                    let program = self.modules.first().map(|module| module.program);
                    let Some(program) = program.filter(|program| {
                        (top && is_module_mock(call)) || quiet::only_registers(call, program)
                    }) else {
                        return unknown("suite call");
                    };
                    let name = call_name(call);
                    match name {
                        Some("beforeEach" | "beforeAll") => {
                            let Some(hook) = callback(call, 0) else {
                                return unknown("suite hook");
                            };
                            let hook = self.eval(hook, scope)?;
                            self.entering_test = true;
                            let shown = self.tree.roots.len();
                            self.call(&hook, Vec::new())?;
                            if name == Some("beforeAll") {
                                self.page_is_as_before(shown)?;
                            }
                        }
                        Some("it" | "test") if (at..=line_end).contains(&call.span.start) => {
                            inner = Some((*call).as_ref());
                        }
                        Some("describe") if call.span.start <= at && at < call.span.end => {
                            inner = Some((*call).as_ref());
                        }
                        // Its body runs before any test does.
                        Some("describe") if !quiet::quiet_suite(call, program) => {
                            return unknown("suite call");
                        }
                        Some("it" | "test" | "describe" | "afterEach" | "afterAll") => {}
                        None if top && is_module_mock(call) => {}
                        _ => {
                            // `it.each(..)(..)` and the like: another test.
                            let written = call.span.source_text(self.module_source(scope));
                            if !["it.", "test.", "describe."]
                                .iter()
                                .any(|other| written.starts_with(other))
                                || (written.starts_with("describe.")
                                    && !quiet::quiet_suite(call, program))
                            {
                                return unknown("suite call");
                            }
                        }
                    }
                }
                // Top-level names are read on use.
                _ if top => {}
                Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_) => {
                    let one = std::slice::from_ref(statement);
                    let shown = self.tree.roots.len();
                    self.block(one, scope)?;
                    self.page_is_as_before(shown)?;
                    if let Statement::VariableDeclaration(declared) = statement {
                        let mut names = Vec::new();
                        for one in &declared.declarations {
                            shared::bound(&one.id, &mut names);
                        }
                        for name in names {
                            let value = self.read_name(&name, scope)?;
                            self.outlives_tests(&value, 0, &name);
                        }
                    }
                }
                Statement::TSTypeAliasDeclaration(_)
                | Statement::TSInterfaceDeclaration(_)
                | Statement::EmptyStatement(_) => {}
                _ => return unknown("suite statement"),
            }
        }
        let Some(call) = inner else {
            return unknown("test not found");
        };
        if call.arguments.len() != 2 {
            return unknown("test options");
        }
        let Some(function) = callback(call, 1) else {
            return unknown("test callback");
        };
        if call_name(call) == Some("describe") {
            let Some(body) = body_of(function) else {
                return unknown("suite callback");
            };
            let scope = self.child_scope(scope);
            return self.suite(body, &scope, at, line_end, false);
        }
        let test = self.eval(function, scope)?;
        self.entering_test = true;
        self.in_test = true;
        self.call(&test, Vec::new())?;
        Ok(())
    }

    /// The value of a name: a local, a module binding, an import, a global.
    fn read_name(&mut self, name: &str, scope: &Scope<'a>) -> Run<Val<'a>> {
        match scope.read(name) {
            Some(value) => Ok(value),
            None => self.module_value(scope.module, name),
        }
    }

    fn module_value(&mut self, index: usize, name: &str) -> Run<Val<'a>> {
        let Some(module) = self.modules.get(index) else {
            return unknown("module");
        };
        let (program, scope) = (module.program, Rc::clone(&module.scope));
        if let Some(value) = scope.read(name) {
            return Ok(value);
        }
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    if import.import_kind == ImportOrExportKind::Type {
                        continue;
                    }
                    let from = import.source.value.as_str();
                    for specifier in import.specifiers.iter().flatten() {
                        let (local, imported) = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(one) => {
                                (one.local.name.as_str(), one.imported.name().to_string())
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(one) => {
                                (one.local.name.as_str(), "default".to_string())
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(one) => {
                                (one.local.name.as_str(), "*".to_string())
                            }
                        };
                        if local == name {
                            return self.imported(index, from, &imported);
                        }
                    }
                }
                Statement::ExportDefaultDeclaration(export) => {
                    if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                        &export.declaration
                        && let Some(value) = self.declared_function(function, name, &scope)?
                    {
                        return Ok(value);
                    }
                }
                Statement::ExportNamedDeclaration(export) => {
                    let found = match &export.declaration {
                        Some(Declaration::FunctionDeclaration(function)) => {
                            self.declared_function(function, name, &scope)?
                        }
                        Some(Declaration::VariableDeclaration(variables)) => {
                            self.declared_variable(index, variables, name, &scope)?
                        }
                        _ => None,
                    };
                    if let Some(value) = found {
                        return Ok(value);
                    }
                }
                Statement::FunctionDeclaration(function) => {
                    if let Some(value) = self.declared_function(function, name, &scope)? {
                        return Ok(value);
                    }
                }
                Statement::VariableDeclaration(variables) => {
                    if let Some(value) = self.declared_variable(index, variables, name, &scope)? {
                        return Ok(value);
                    }
                }
                Statement::ClassDeclaration(class)
                    if class.id.as_ref().is_some_and(|id| id.name == name) =>
                {
                    return unknown("class");
                }
                _ => {}
            }
        }
        match library::global(name) {
            Some(value) => Ok(value),
            None => unknown("unresolved name"),
        }
    }

    fn declared_function(
        &mut self,
        function: &'a Function<'a>,
        name: &str,
        scope: &Scope<'a>,
    ) -> Run<Option<Val<'a>>> {
        let Some(id) = function.id.as_ref().filter(|id| id.name == name) else {
            return Ok(None);
        };
        if function.body.is_none() {
            return Ok(None);
        }
        let value = self.function_value(function, scope)?;
        scope.declare(id.name.as_str(), value.clone());
        Ok(Some(value))
    }

    fn declared_variable(
        &mut self,
        index: usize,
        variables: &'a VariableDeclaration<'a>,
        name: &str,
        scope: &Scope<'a>,
    ) -> Run<Option<Val<'a>>> {
        for declarator in &variables.declarations {
            let written = declarator.id.span().source_text(self.module_source(scope));
            let bound = match &declarator.id {
                BindingPattern::BindingIdentifier(id) if id.name == name => id.name.as_str(),
                BindingPattern::BindingIdentifier(_) => continue,
                // `Cart` is not bound by `{ useCart }`: evaluating the pattern
                // for it would run `vi.hoisted` a second time.
                pattern
                    if pattern
                        .get_binding_identifiers()
                        .iter()
                        .any(|id| id.name == name) =>
                {
                    written
                }
                _ => continue,
            };
            // `let` may be written by any function of the module.
            let (VariableDeclarationKind::Const, Some(init)) = (variables.kind, &declarator.init)
            else {
                return unknown("module variable");
            };
            if let Some(module) = self.modules.get_mut(index) {
                if module.pending.contains(&bound) {
                    return unknown("module cycle");
                }
                module.pending.push(bound);
            }
            // Vitest runs `vi.hoisted` and the module's constants once.
            let value = self.outside_test(|machine| machine.eval(init, scope))?;
            if let Some(module) = self.modules.get_mut(index) {
                module.pending.pop();
            }
            self.bind(&declarator.id, value, scope)?;
            if let Some(value) = scope.read(name) {
                self.outlives_tests(&value, index, name);
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    /// Notes an object that code before the judged test may have changed.
    fn outlives_tests(&mut self, value: &Val<'a>, index: usize, name: &str) {
        if matches!(value, Val::Arr(_) | Val::Obj(_) | Val::Keyed(_)) {
            self.shared.push((index, name.to_string()));
        }
    }

    /// Stops when an object the run used may not be what its file says. Every
    /// file of the run is read by now.
    fn shared_objects_hold(&mut self) -> Run<()> {
        if self.shared.is_empty() && !self.asked_file_mock {
            return Ok(());
        }
        let changed = unknown("object that other code may change");
        let shared = std::mem::take(&mut self.shared);
        // Another file may import it, also one that is given nothing.
        let exported = shared.iter().any(|(index, name)| {
            self.modules
                .get(*index)
                .is_some_and(|module| shared::exports(module.program, name))
        });
        let exported = exported || self.asked_file_mock;
        let mut reader = 0;
        while let Some(module) = self.modules.get(reader) {
            if self.asked_file_mock && reader > 0 && sets_mock_results(module.source) {
                return unknown("mock result set by another file");
            }
            let sharing = module.sharing.clone();
            if !shared.is_empty() && sharing.writes
                || shared.iter().any(|(index, name)| {
                    *index == reader && sharing.given_away.iter().any(|given| given == name)
                })
            {
                return changed;
            }
            // Each file that may be handed or import the object is read in turn.
            for one in &sharing.uses {
                let is_file = !one.given_nothing || exported;
                if is_file
                    && !self.is_seen(reader, &one.from)?
                    && !one.given_nothing
                    && !shared.is_empty()
                {
                    return changed;
                }
            }
            reader += 1;
        }
        Ok(())
    }

    fn exported(&mut self, index: usize, name: &str) -> Run<Val<'a>> {
        let Some(module) = self.modules.get(index) else {
            return unknown("module");
        };
        let (program, scope) = (module.program, Rc::clone(&module.scope));
        if program.body.iter().any(|statement| {
            matches!(statement, Statement::ExpressionStatement(one)
                if !names_a_component(&one.expression))
        }) {
            return unknown("module with top-level effects");
        }
        for statement in &program.body {
            match statement {
                Statement::ExportDefaultDeclaration(export) if name == "default" => {
                    return match &export.declaration {
                        ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                            match &function.id {
                                Some(id) => self.module_value(index, id.name.as_str()),
                                None => self.function_value(function, &scope),
                            }
                        }
                        ExportDefaultDeclarationKind::Identifier(id) => {
                            self.module_value(index, id.name.as_str())
                        }
                        _ => unknown("default export"),
                    };
                }
                Statement::ExportNamedDeclaration(export) => {
                    let declares = match &export.declaration {
                        Some(Declaration::FunctionDeclaration(function)) => {
                            function.id.as_ref().is_some_and(|id| id.name == name)
                        }
                        Some(Declaration::VariableDeclaration(variables)) => variables
                            .declarations
                            .iter()
                            .any(|one| matches!(&one.id, BindingPattern::BindingIdentifier(id) if id.name == name)),
                        _ => false,
                    };
                    if declares {
                        return self.module_value(index, name);
                    }
                    for one in &export.specifiers {
                        if export.source.is_none() && one.exported.name() == name {
                            let local = one.local.name().to_string();
                            return self.module_value(index, &local);
                        }
                    }
                }
                _ => {}
            }
        }
        unknown("missing export")
    }
}

/// `Card.displayName = "Card"`.
fn names_a_component(expression: &Expression<'_>) -> bool {
    matches!(expression, Expression::AssignmentExpression(assignment)
        if matches!(&assignment.right, Expression::StringLiteral(_))
            && matches!(&assignment.left, AssignmentTarget::StaticMemberExpression(member)
                if member.property.name == "displayName"))
}

/// `base` joined with a relative module path, without `.` and `..` steps.
fn joined(base: &Path, from: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in base.join(from).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            part => out.push(part),
        }
    }
    Some(out)
}

/// Whether the module path `target` names `file`, by its full name, without
/// its extension, or as the index file of a directory.
fn names_module(target: &Path, file: &Path) -> bool {
    let stem = file.with_extension("");
    target == file
        || target == stem
        || (stem.file_name().is_some_and(|name| name == "index") && stem.parent() == Some(target))
}

#[cfg(test)]
mod tests;
