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
//! says nothing. Code a barrel runs while it loads is scanned with the files
//! it imports, whatever name was asked for. A file that cannot be found or read refuses.
//!
//! Such a file must also be one the diff leaves alone: with an edited input or
//! helper, nothing says the test held on the old expression.

use super::*;
use oxc_ast::ast::{CallExpression, ImportDeclarationSpecifier, ImportExpression};
use oxc_ast_visit::{Visit, walk};
use std::collections::{HashMap, HashSet, VecDeque};

/// Files read for one test file before the search is given up.
const MAX_FILES: usize = 64;

/// One name wanted from a module; `None` is the whole module.
type Wanted = Option<String>;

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
    /// The specifiers of `import '..'`.
    bare: Vec<String>,
    /// It assigns `exports`, which may export any name.
    common_js: bool,
}

/// `true` when every workspace file that supplies a name to `test_file` is
/// one for which `changed` answers `false`, and holds no code for which
/// `records` answers `true`. `records` gets the source and the same text with
/// comments and strings masked.
pub(super) fn imports_no_recorder(
    test_file: &Path,
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
    changed: impl Fn(&Path) -> bool,
    records: impl Fn(&str, &str) -> bool,
) -> bool {
    let by_module: HashMap<String, &PathBuf> = sources
        .keys()
        .map(|path| (normalized_module_path(path), path))
        .collect();
    // Outer `None` is a workspace file that was not found; inner `None` is a
    // package.
    let resolve = |importer: &Path, specifier: &str| -> Option<Option<PathBuf>> {
        match normalized_relative_import_module(importer, specifier, alias_map, Some(root)) {
            Some(module) => by_module
                .get(&module)
                .or_else(|| by_module.get(&format!("{module}/index")))
                .map(|path| Some((*path).clone())),
            None => (!specifier.starts_with(['.', '/', '~', '#', '$'])
                && !specifier.starts_with("@/"))
            .then_some(None),
        }
    };
    let test_path = normalized_path(test_file);
    let Some(test) = sources
        .iter()
        .find(|(path, _)| normalized_path(path) == test_path)
        .and_then(|(path, text)| read_module(path, text))
    else {
        return false;
    };
    // The importing file, the specifier, the name, and whether an `export *`
    // is only being asked for the name.
    let mut queue: VecDeque<(PathBuf, String, Wanted, bool)> = test
        .imports
        .into_iter()
        .map(|(from, name)| (test_file.to_path_buf(), from, name, false))
        .collect();
    let mut seen: HashSet<(PathBuf, Wanted)> = HashSet::new();
    let mut read: HashMap<PathBuf, Module> = HashMap::new();
    let mut scanned: HashSet<PathBuf> = HashSet::new();
    while let Some((importer, from, name, asked)) = queue.pop_front() {
        let Some(found) = resolve(&importer, &from) else {
            return false;
        };
        let Some(path) = found else {
            continue;
        };
        if normalized_path(&path) == test_path || !seen.insert((path.clone(), name.clone())) {
            continue;
        }
        let Some(source) = sources.get(&path) else {
            return false;
        };
        if !read.contains_key(&path) {
            let Some(module) = read_module(&path, source) else {
                return false;
            };
            if changed(&path) || read.len() >= MAX_FILES {
                return false;
            }
            read.insert(path.clone(), module);
        }
        let Some(module) = read.get(&path) else {
            return false;
        };
        let supplies = match name.as_deref() {
            None => module.own_code,
            Some(name) => {
                module.common_js || module.exports.iter().any(|exported| exported == name)
            }
        };
        if (supplies || module.runs) && scanned.insert(path.clone()) {
            let code = ts_mask_literals_and_comments(source);
            // An escape outside a literal can spell any name.
            if code.contains("\\u") || records(source, &code) {
                return false;
            }
            queue.extend(
                module
                    .imports
                    .iter()
                    .map(|(from, name)| (path.clone(), from.clone(), name.clone(), false)),
            );
        }
        queue.extend(
            module
                .bare
                .iter()
                .map(|from| (path.clone(), from.clone(), None, false)),
        );
        let mut named = false;
        for (from, exported, taken) in &module.reexports {
            if name.as_ref().is_none_or(|name| name == exported) {
                named = true;
                queue.push_back((path.clone(), from.clone(), taken.clone(), false));
            }
        }
        // A name neither declared nor listed comes from one of the stars.
        if name.is_none() || !(supplies || named) {
            if name.is_some() && module.stars.is_empty() && !asked {
                return false;
            }
            queue.extend(
                module
                    .stars
                    .iter()
                    .map(|from| (path.clone(), from.clone(), name.clone(), true)),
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

/// Whether a top-level `statement` does more than declare or re-export:
/// `install(tracked)`, `if (..) {..}`, `const done = install(tracked)`.
fn runs_on_load(statement: &Statement<'_>) -> bool {
    let declares = |declaration: &Declaration<'_>| match declaration {
        Declaration::VariableDeclaration(variable) => variable
            .declarations
            .iter()
            .all(|declarator| declarator.init.as_ref().is_none_or(only_holds)),
        Declaration::ClassDeclaration(class) => class
            .body
            .body
            .iter()
            .all(|member| !matches!(member, ClassElement::StaticBlock(_))),
        _ => true,
    };
    match statement {
        Statement::ExportNamedDeclaration(named) => {
            named.declaration.as_ref().is_some_and(|d| !declares(d))
        }
        Statement::ImportDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::ExportDefaultDeclaration(_)
        | Statement::EmptyStatement(_) => false,
        _ => statement.as_declaration().is_none_or(|d| !declares(d)),
    }
}

/// Whether evaluating a constant's `value` calls nothing: a literal, a regex,
/// a name, a function, or a plain object of those.
fn only_holds(value: &Expression<'_>) -> bool {
    match value {
        Expression::ParenthesizedExpression(inner) => only_holds(&inner.expression),
        Expression::TSAsExpression(inner) => only_holds(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => only_holds(&inner.expression),
        Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::Identifier(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && only_holds(&property.value))
        }),
        _ => value.is_literal(),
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
        let mut module = Module {
            imports: loads
                .specifiers
                .into_iter()
                .map(|from| (from, None))
                .collect(),
            ..Module::default()
        };
        for statement in &parsed.program.body {
            module.runs |= runs_on_load(statement);
            match statement {
                Statement::ImportDeclaration(import) => {
                    if import.import_kind.is_type() {
                        continue;
                    }
                    let from = import.source.value.to_string();
                    let Some(specifiers) = &import.specifiers else {
                        module.bare.push(from.clone());
                        module.imports.push((from, None));
                        continue;
                    };
                    for specifier in specifiers {
                        let name = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                                if named.import_kind.is_type() {
                                    continue;
                                }
                                Some(named.imported.name().to_string())
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                                Some("default".to_string())
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => None,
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
                        Some(name) => module.reexports.push((from, name.name().to_string(), None)),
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
                            Some(specifier.local.name().to_string()),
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
