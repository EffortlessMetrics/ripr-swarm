//! Whether a file a test imports from can watch the replaced expression run
//! (#18936).
//!
//! A helper can hand the test an object that records what is read from it:
//!
//! ```ts
//! export const log = [];
//! export const tracked = { a: 1, get b() { log.push(1); return 2; } };
//! ```
//!
//! An assertion on `log` then tells two versions apart that return the same
//! value. The scans that refuse such an object in the test file itself are run
//! here over every workspace file that supplies a name the test imports. A
//! barrel is followed by name, so a file it only happens to export as well
//! says nothing. A file that runs code while it loads is scanned
//! whatever name was asked for, and so is each one it loads. A file that cannot be found or read refuses.
//!
//! Such a file must also be one the diff leaves alone: with an edited input or
//! helper, nothing says the test held on the old expression.

use super::*;
use oxc_ast::ast::{
    AssignmentExpression, CallExpression, Decorator, Function, ImportDeclarationSpecifier,
    ImportExpression, NewExpression, PropertyDefinition, TaggedTemplateExpression, UnaryExpression,
    UpdateExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::{operator::UnaryOperator, scope::ScopeFlags};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// Files read for one test file before the search is given up.
const MAX_FILES: usize = 256;

/// What a module is asked for.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Wanted {
    Whole,
    Name(String),
    /// Nothing: another module names it, so it loads and may run code.
    Load,
}

/// What one file loads, and the code it holds itself.
#[derive(Default)]
struct Module {
    /// Every value import: the specifier and the name taken from it.
    imports: Vec<(String, Wanted)>,
    /// `export { from as name } from '..'`: specifier, exported name, source
    /// name. `export * as name` takes the whole module.
    reexports: Vec<(String, String, Wanted)>,
    /// The specifiers of `export * from '..'`.
    stars: Vec<String>,
    /// The names it exports from its own code, `default` included.
    exports: Vec<String>,
    /// It holds statements other than those above.
    own_code: bool,
    /// It runs code while it loads, beyond declaring what it exports.
    runs: bool,
    /// It assigns `exports`, which may export any name.
    common_js: bool,
}

/// The workspace files the related tests of one changed line import from.
///
/// Test files share their helpers, so each helper is parsed and scanned once
/// for all of them: doing it again for every test file took most of the check
/// where a hundred of them import one large index (#21989).
pub(super) struct ImportedModules<'a> {
    sources: &'a HashMap<PathBuf, String>,
    alias_map: Option<&'a TsAliasMap>,
    root: &'a Path,
    by_path: HashMap<String, &'a PathBuf>,
    by_module: HashMap<String, &'a PathBuf>,
    /// `None` for a file that cannot be read.
    modules: HashMap<&'a Path, Option<Rc<Module>>>,
    /// Whether the code of a file may record a read.
    recording: HashMap<&'a Path, bool>,
}

impl<'a> ImportedModules<'a> {
    pub(super) fn of(
        sources: &'a HashMap<PathBuf, String>,
        alias_map: Option<&'a TsAliasMap>,
        root: &'a Path,
    ) -> Self {
        let by = |name: fn(&Path) -> String| -> HashMap<String, &'a PathBuf> {
            sources.keys().map(|path| (name(path), path)).collect()
        };
        Self {
            sources,
            alias_map,
            root,
            by_path: by(normalized_path),
            by_module: by(normalized_module_path),
            modules: HashMap::new(),
            recording: HashMap::new(),
        }
    }

    /// Outer `None` is a workspace file that was not found; inner `None` is a
    /// package.
    fn resolve(&self, importer: &Path, specifier: &str) -> Option<Option<&'a PathBuf>> {
        match normalized_relative_import_module(
            importer,
            specifier,
            self.alias_map,
            Some(self.root),
        ) {
            Some(module) => self
                .by_module
                .get(&module)
                .or_else(|| self.by_module.get(&format!("{module}/index")))
                .map(|path| Some(*path)),
            None => (!specifier.starts_with(['.', '/', '~', '#', '$'])
                && !specifier.starts_with("@/"))
            .then_some(None),
        }
    }

    fn module(&mut self, path: &'a Path) -> Option<Rc<Module>> {
        let sources = self.sources;
        self.modules
            .entry(path)
            .or_insert_with(|| {
                let source = sources.get(path)?;
                read_module(path, source).map(Rc::new)
            })
            .clone()
    }

    /// `records` gets the source and the same text with comments and strings
    /// masked.
    fn may_record(&mut self, path: &'a Path, records: impl Fn(&str, &str) -> bool) -> bool {
        let sources = self.sources;
        *self.recording.entry(path).or_insert_with(|| {
            sources.get(path).is_none_or(|source| {
                let code = ts_mask_literals_and_comments(source);
                // An escape outside a literal can spell any name.
                code.contains("\\u") || records(source, &code)
            })
        })
    }
}

/// `true` when every workspace file that supplies a name to `test_file` is
/// one for which `changed` answers `false`, and holds no code for which
/// `records` answers `true`. Every call on one `workspace` passes the same
/// `records`.
pub(super) fn imports_no_recorder(
    test_file: &Path,
    workspace: &mut ImportedModules<'_>,
    changed: impl Fn(&Path) -> bool,
    records: impl Fn(&str, &str) -> bool,
) -> bool {
    let test_path = normalized_path(test_file);
    let Some(test) = workspace
        .by_path
        .get(&test_path)
        .copied()
        .and_then(|path| workspace.module(path))
    else {
        return false;
    };
    // The importing file, the specifier, the name, and whether an `export *`
    // is only being asked for the name.
    let mut queue: VecDeque<(PathBuf, String, Wanted, bool)> = test
        .imports
        .iter()
        .map(|(from, name)| (test_file.to_path_buf(), from.clone(), name.clone(), false))
        .collect();
    let mut seen: HashSet<(&Path, Wanted)> = HashSet::new();
    let mut read: HashSet<&Path> = HashSet::new();
    let mut scanned: HashSet<&Path> = HashSet::new();
    while let Some((importer, from, name, asked)) = queue.pop_front() {
        let Some(found) = workspace.resolve(&importer, &from) else {
            return false;
        };
        let Some(path) = found else {
            continue;
        };
        if normalized_path(path) == test_path || !seen.insert((path, name.clone())) {
            continue;
        }
        let Some(module) = workspace.module(path) else {
            return false;
        };
        read.insert(path);
        if read.len() > MAX_FILES {
            return false;
        }
        if changed(path) && (name != Wanted::Load || module.runs) {
            return false;
        }
        let supplies = match &name {
            Wanted::Load => false,
            Wanted::Whole => module.own_code,
            Wanted::Name(name) => {
                module.common_js || module.exports.iter().any(|exported| exported == name)
            }
        };
        if (supplies || module.runs) && scanned.insert(path) {
            if workspace.may_record(path, &records) {
                return false;
            }
            queue.extend(
                module
                    .imports
                    .iter()
                    .map(|(from, name)| (path.to_path_buf(), from.clone(), name.clone(), false)),
            );
        }
        // Loading this file loads all it names, which may run code.
        let loaded = module
            .imports
            .iter()
            .map(|(from, _)| from)
            .chain(module.reexports.iter().map(|(from, ..)| from))
            .chain(&module.stars);
        queue.extend(loaded.map(|from| (path.to_path_buf(), from.clone(), Wanted::Load, false)));
        if name == Wanted::Load {
            continue;
        }
        let mut named = false;
        for (from, exported, taken) in &module.reexports {
            if matches!(&name, Wanted::Whole)
                || matches!(&name, Wanted::Name(name) if name == exported)
            {
                named = true;
                queue.push_back((path.to_path_buf(), from.clone(), taken.clone(), false));
            }
        }
        // A name neither declared nor listed comes from one of the stars.
        if name == Wanted::Whole || !(supplies || named) {
            if name != Wanted::Whole && module.stars.is_empty() && !asked {
                return false;
            }
            queue.extend(
                module
                    .stars
                    .iter()
                    .map(|from| (path.to_path_buf(), from.clone(), name.clone(), true)),
            );
        }
    }
    true
}

/// The modules `require('..')` and `import('..')` load.
#[derive(Default)]
struct Loads {
    specifiers: Vec<String>,
    /// A path that is not one string literal, or another loader.
    unread: bool,
}

impl<'a> Visit<'a> for Loads {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &call.callee
            && callee.name == "require"
        {
            match call
                .arguments
                .first()
                .and_then(|first| first.as_expression())
            {
                Some(Expression::StringLiteral(path)) => {
                    self.specifiers.push(path.value.to_string());
                }
                _ => self.unread = true,
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        match &import.source {
            Expression::StringLiteral(path) => self.specifiers.push(path.value.to_string()),
            _ => self.unread = true,
        }
        walk::walk_import_expression(self, import);
    }
}

/// Whether code calls, writes or loads anything while its module loads. The
/// body of a function or method runs later, and so does an instance field.
#[derive(Default)]
struct LoadTime {
    runs: bool,
}

impl<'a> Visit<'a> for LoadTime {
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    fn visit_property_definition(&mut self, field: &PropertyDefinition<'a>) {
        self.runs |= !field.decorators.is_empty();
        if field.r#static {
            walk::walk_property_definition(self, field);
        } else if field.computed {
            self.visit_property_key(&field.key);
        }
    }

    fn visit_decorator(&mut self, _: &Decorator<'a>) {
        self.runs = true;
    }

    fn visit_call_expression(&mut self, _: &CallExpression<'a>) {
        self.runs = true;
    }

    fn visit_new_expression(&mut self, _: &NewExpression<'a>) {
        self.runs = true;
    }

    fn visit_tagged_template_expression(&mut self, _: &TaggedTemplateExpression<'a>) {
        self.runs = true;
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.runs = true;
    }

    fn visit_assignment_expression(&mut self, _: &AssignmentExpression<'a>) {
        self.runs = true;
    }

    fn visit_update_expression(&mut self, _: &UpdateExpression<'a>) {
        self.runs = true;
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        self.runs |= unary.operator == UnaryOperator::Delete;
        walk::walk_unary_expression(self, unary);
    }
}

fn read_module(path: &Path, source: &str) -> Option<Module> {
    super::parse::parse_on_worker(path, source, |file, text, allocator| {
        let parsed = Parser::new(allocator, text, super::source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut loads = Loads::default();
        loads.visit_program(&parsed.program);
        if loads.unread
            || ["createRequire", "import.meta."]
                .iter()
                .any(|word| text.contains(word))
        {
            return None;
        }
        // The names such a call binds are not followed, so it takes them all.
        let mut load_time = LoadTime::default();
        load_time.visit_program(&parsed.program);
        let mut module = Module {
            runs: load_time.runs,
            imports: loads
                .specifiers
                .into_iter()
                .map(|from| (from, Wanted::Whole))
                .collect(),
            ..Module::default()
        };
        for statement in &parsed.program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    if import.import_kind.is_type() {
                        continue;
                    }
                    let from = import.source.value.to_string();
                    let Some(specifiers) = &import.specifiers else {
                        module.imports.push((from, Wanted::Whole));
                        continue;
                    };
                    for specifier in specifiers {
                        let name = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                                if named.import_kind.is_type() {
                                    continue;
                                }
                                Wanted::Name(named.imported.name().to_string())
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                                Wanted::Name("default".to_string())
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => {
                                Wanted::Whole
                            }
                        };
                        module.imports.push((from.clone(), name));
                    }
                }
                Statement::ExportAllDeclaration(all) => {
                    let from = all.source.value.to_string();
                    if all.export_kind.is_type() {
                        continue;
                    }
                    match &all.exported {
                        Some(name) => {
                            module
                                .reexports
                                .push((from, name.name().to_string(), Wanted::Whole))
                        }
                        None => module.stars.push(from),
                    }
                }
                Statement::ExportNamedDeclaration(named) if named.source.is_some() => {
                    if named.export_kind.is_type() {
                        continue;
                    }
                    let from = named.source.as_ref()?.value.to_string();
                    for specifier in &named.specifiers {
                        module.reexports.push((
                            from.clone(),
                            specifier.exported.name().to_string(),
                            Wanted::Name(specifier.local.name().to_string()),
                        ));
                    }
                }
                Statement::ExportNamedDeclaration(named) => {
                    module.own_code = true;
                    module.exports.extend(
                        named
                            .specifiers
                            .iter()
                            .map(|specifier| specifier.exported.name().to_string()),
                    );
                    match &named.declaration {
                        Some(Declaration::VariableDeclaration(variable)) => {
                            module.exports.extend(variable.declarations.iter().flat_map(
                                |declarator| {
                                    declarator
                                        .id
                                        .get_binding_identifiers()
                                        .into_iter()
                                        .map(|id| id.name.to_string())
                                },
                            ));
                        }
                        Some(declaration) => module
                            .exports
                            .extend(declaration.id().map(|id| id.name.to_string())),
                        None => {}
                    }
                }
                Statement::ExportDefaultDeclaration(_) => {
                    module.own_code = true;
                    module.exports.push("default".to_string());
                }
                Statement::TSExportAssignment(_) => {
                    module.own_code = true;
                    module.common_js = true;
                }
                _ => module.own_code = true,
            }
        }
        module.common_js |=
            super::classifier::word_occurrences(&ts_mask_literals_and_comments(text), "exports")
                > 0;
        Some(module)
    })
    .ok()
    .flatten()
}
