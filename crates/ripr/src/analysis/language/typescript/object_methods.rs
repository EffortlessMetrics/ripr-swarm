//! Methods of a module-level object literal (`const def = { code(a) { .. } }`)
//! as owners of their own (#21708).
//!
//! `def.code(3)` runs the method the way `Def.code(3)` runs a static method, so
//! each method is read as one. The constant stays the owner of every other
//! line, and of a method no test calls through it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use oxc_ast::ast::{
    AssignmentTarget, BindingPattern, Declaration, Expression, Function, ImportDeclaration,
    ImportDeclarationSpecifier, ObjectExpression, ObjectProperty, ObjectPropertyKind, Program,
    PropertyKey, PropertyKind, SimpleAssignmentTarget, Statement, StaticMemberExpression, Super,
    TSType, ThisExpression, UnaryExpression, UnaryOperator, UpdateExpression, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;

use super::ChangedFile;
use super::classifier::{ts_mask_keeping_byte_offsets, ts_mask_literals_and_comments};
use super::comment_whitespace_only::reconstruct_old_source;
use super::owners::{
    default_exported_locals, extract_imports_from_statements, member_root_name,
    module_export_name_text, owner_from_function,
};
use super::parse::parse_on_worker;
use super::paths::SourceText;
use super::related_tests::import_source_matches_owner;
use super::result_reach::assertions_that_run;
use super::returned_value_witness::strict_primitive_equality;
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::{Shared, TypeScriptImport, TypeScriptOwner, TypeScriptTest};
use super::version_run::seen::{self, MethodVersions};
use super::version_run::{Observed, ObservingFile};
use crate::domain::{ExposureClass, Finding, OwnerKind};

/// The methods of every top-level `const` object literal of the file that
/// nothing in the file can replace.
pub(crate) fn object_method_owners(
    program: &Program<'_>,
    file: &Path,
    source: &str,
) -> Vec<TypeScriptOwner> {
    let constants: Vec<_> = program
        .body
        .iter()
        .filter_map(top_level_constants)
        .flat_map(|declaration| &declaration.declarations)
        .filter_map(|declarator| {
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let init = declarator.init.as_ref()?.get_inner_expression();
            let Expression::ObjectExpression(object) = init else {
                return None;
            };
            let methods = plain_methods(object)?;
            (!methods.is_empty()).then_some((id.name.as_str(), methods))
        })
        .collect();
    if constants.is_empty() || imports_itself(program, file) {
        return Vec::new();
    }
    let mut uses = Uses::default();
    uses.visit_program(program);
    let defaults = default_exported_locals(&program.body);
    let named = exported_by_name(program);
    let imports: Shared<TypeScriptImport> = extract_imports_from_statements(&program.body).into();
    let text = &SourceText::new(source);
    let mut owners = Vec::new();
    for (constant, methods) in constants {
        let by_default = defaults.contains(constant);
        let by_name = named.contains(constant);
        // Another value may be exported under the name of the constant.
        if uses.escaped.contains(constant) || uses.any_this_member || !(by_default || by_name) {
            continue;
        }
        for (name, property, function) in methods {
            if uses.this_members.contains(name) {
                continue;
            }
            let span = property.span;
            let Some(method_text) = source.get(span.start as usize..span.end as usize) else {
                continue;
            };
            let mut owner = owner_from_function(
                file,
                text,
                name,
                function,
                OwnerKind::ClassMethod,
                false,
                &imports,
            );
            owner.start_line = text.line_for_offset(span.start as usize);
            owner.end_line = text.line_for_offset(span.end as usize);
            owner.source_text = Some(method_text.to_string());
            owner.class_name = Some(constant.to_string());
            // The marker stops a named import from relating, so it is set
            // only where the default export is the one way out.
            owner.class_default_export = by_default && !by_name;
            owners.push(owner);
        }
    }
    owners
}

/// The methods [`object_method_owners`] finds in `source`, read on its own.
fn extract_object_methods(file: &Path, source: &str) -> Vec<TypeScriptOwner> {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.errors.is_empty() {
            object_method_owners(&parsed.program, file, source)
        } else {
            Vec::new()
        }
    })
    .unwrap_or_default()
}

/// Whether the file loads a module named like itself: `me.def` is then `def`.
fn imports_itself(program: &Program<'_>, file: &Path) -> bool {
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    program.body.iter().any(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return false;
        };
        let loaded = import.source.value.as_str();
        let last = loaded.rsplit('/').next().unwrap_or(loaded);
        matches!(last, "" | "." | "..")
            || loaded.starts_with(['.', '#', '@', '~'])
                && Path::new(last).file_stem().and_then(|name| name.to_str()) == stem
    })
}

/// The constants of the file that are exported under their own name.
fn exported_by_name(program: &Program<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in &program.body {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        if export.source.is_some() {
            continue;
        }
        if let Some(Declaration::VariableDeclaration(declaration)) = &export.declaration {
            for declarator in &declaration.declarations {
                let bound = declarator.id.get_binding_identifiers();
                names.extend(bound.iter().map(|id| id.name.to_string()));
            }
        }
        for specifier in &export.specifiers {
            let local = module_export_name_text(&specifier.local);
            if local == module_export_name_text(&specifier.exported) {
                names.extend(local);
            }
        }
    }
    names
}

/// The method of `owners` whose lines hold `line`, when no other one shares
/// that line and it is not the line `container` starts on.
pub(crate) fn method_at<'o>(
    owners: &'o [TypeScriptOwner],
    container: &TypeScriptOwner,
    line: usize,
) -> Option<(usize, &'o TypeScriptOwner)> {
    let mut held = owners
        .iter()
        .enumerate()
        .filter(|(_, owner)| (owner.start_line..=owner.end_line).contains(&line));
    let (at, method) = held.next()?;
    let inside = method.class_name.as_deref() == Some(container.name.as_str())
        && container.start_line < method.start_line
        && method.end_line <= container.end_line;
    (inside && held.next().is_none()).then_some((at, method))
}

/// The finding of a changed line inside `method`, or of its `constant` alone.
///
/// A test of the object's state, or one that reaches the method through another
/// member, relates to the constant alone: the method never lowers what the
/// constant earns. It raises that only where the versions, run on the inputs of
/// a test, show it: the readers that find a test blind to a change follow plain
/// functions alone.
pub(crate) fn finding_of_line<'o>(
    constant: Option<(usize, &'o TypeScriptOwner)>,
    method: Option<(usize, &'o TypeScriptOwner)>,
    edit: &Edit<'_>,
    mut classify: impl FnMut((usize, &'o TypeScriptOwner)) -> Option<Finding>,
) -> Option<Finding> {
    let of_method = method.and_then(|(at, method)| {
        let finding = classify((at, method))?;
        let usable = !finding.related_tests.is_empty()
            && !names_a_replacing_spy(&finding)
            && (finding.class != ExposureClass::Exposed
                || only_calls_the_method(method, &finding, edit.tests));
        usable.then_some(finding)
    });
    match of_method {
        Some(finding) if finding.class == ExposureClass::Exposed => {
            let constant = constant.and_then(classify);
            let agrees = constant
                .as_ref()
                .is_some_and(|constant| constant.class == ExposureClass::Exposed);
            if agrees || method.is_some_and(|(_, method)| edit.is_seen(method, &finding)) {
                Some(finding)
            } else {
                constant
            }
        }
        Some(finding) => match constant.and_then(classify) {
            Some(constant) if constant_says_more(&constant, &finding) => Some(constant),
            _ => Some(finding),
        },
        None => constant.and_then(classify),
    }
}

/// Whether the finding of a method says that a test replaces it. That reader
/// goes by the name of the method alone, so it also means `spyOn(other, "code")`;
/// the one of the constant looks at the object.
fn names_a_replacing_spy(finding: &Finding) -> bool {
    finding
        .evidence
        .iter()
        .any(|line| line == "typescript_limitation: typescript_spy_fabricated_observer")
}

/// The changed line, and the tests that may see it.
pub(crate) struct Edit<'e> {
    pub(crate) file: &'e ChangedFile,
    pub(crate) line: usize,
    pub(crate) new: &'e str,
    /// The line it replaces.
    pub(crate) old: Option<&'e str>,
    /// The text of the changed file, and its methods of objects.
    pub(crate) module: Option<&'e str>,
    pub(crate) methods: &'e [TypeScriptOwner],
    pub(crate) tests: &'e [TypeScriptTest],
    pub(crate) sources: &'e HashMap<PathBuf, String>,
    pub(crate) aliases: Option<&'e TsAliasMap>,
    pub(crate) root: &'e Path,
}

impl Edit<'_> {
    /// Whether an exact assertion of a related test holds with one version of
    /// `method` and not with the other.
    fn is_seen(&self, method: &TypeScriptOwner, finding: &Finding) -> bool {
        // One file is read once, however many tests it has.
        let mut files: BTreeMap<(&Path, String), Vec<&TypeScriptTest>> = BTreeMap::new();
        for test in self.tests {
            let is_related = finding
                .related_tests
                .iter()
                .any(|related| test.line == related.line && test.file == related.file);
            if is_related && let Some(object) = called_object(&test.body_text, &method.name) {
                let of_file = files.entry((&test.file, object)).or_default();
                of_file.push(test);
            }
        }
        files.into_iter().any(|((path, object), tests)| {
            self.is_seen_in(path, object, &tests, method)
                .unwrap_or(false)
        })
    }

    fn is_seen_in(
        &self,
        path: &Path,
        object: String,
        tests: &[&TypeScriptTest],
        method: &TypeScriptOwner,
    ) -> Option<bool> {
        let source = self.sources.get(path)?;
        let imports = &tests.first()?.imports_in_file;
        let import = imports.iter().find(|import| import.local == object)?;
        let from_module =
            import_source_matches_owner(import, path, method, self.aliases, Some(self.root));
        // `import { def, alias } from "./m"`: both may be the one object.
        let is_alone = imports.iter().all(|other| {
            other.local == object
                || other.source != import.source
                || !other.namespace
                    && other
                        .imported
                        .as_deref()
                        .is_some_and(|name| name != "default")
                    && !self
                        .module
                        .is_none_or(|module| has_another_name(module, method))
        });
        let calls = |name: &str| {
            self.methods
                .iter()
                .any(|known| known.name == name && known.class_name == method.class_name)
        };
        if !from_module
            || !is_alone
            || !only_calls_members(&ts_mask_literals_and_comments(source), &object, calls)
            || !loads_nothing_else(path, source, Some(&import.source))
            || !loads_nothing_else(&method.file, self.module?, None)
        {
            return None;
        }
        let versions = self.versions(method)?;
        let assertions: Vec<_> = tests
            .iter()
            .flat_map(|test| exact_assertions(test))
            .collect();
        let (observed, expected) = assertions.into_iter().unzip();
        let file = ObservingFile {
            path: path.to_path_buf(),
            source: source.clone(),
            receivers: vec![object],
            in_object: true,
            observed,
        };
        Some(seen::change_is_seen(versions, file, expected))
    }

    fn versions(&self, method: &TypeScriptOwner) -> Option<MethodVersions> {
        let module = self.module?;
        let (added, removed) = (&self.file.added_lines, &self.file.removed_lines);
        let old_file = if added.len() == 1 && removed.len() == 1 {
            None
        } else {
            let source = reconstruct_old_source(module, added, removed)?;
            let mut same = extract_object_methods(&method.file, &source)
                .into_iter()
                .filter(|old| (&old.name, &old.class_name) == (&method.name, &method.class_name));
            let text = same.next()?.source_text?;
            same.next().is_none().then_some((source, text)).map(Some)?
        };
        let old_file = old_file
            .as_ref()
            .map(|(source, text)| (source.as_str(), text.as_str()));
        MethodVersions::read(method, module, self.line, (self.new, self.old?), old_file)
    }
}

/// Whether masked `code` names `object` once, in its import, and otherwise only
/// calls its members that `is_method` knows. Another use reads or changes what
/// the run does not know.
fn only_calls_members(code: &str, object: &str, is_method: impl Fn(&str) -> bool) -> bool {
    let is_call = |end: usize| {
        let rest = code[end..].trim_start();
        let rest = rest.strip_prefix(['!', '?']).unwrap_or(rest);
        let Some(member) = rest.strip_prefix('.').map(str::trim_start) else {
            return false;
        };
        let after = member.trim_start_matches(in_name);
        let name = &member[..member.len() - after.len()];
        let after = after.trim_start();
        let after = after.strip_prefix("?.").unwrap_or(after);
        is_method(name) && after.starts_with(['(', '<'])
    };
    mentions(code, object)
        .filter(|(_, end)| !is_call(*end))
        .count()
        == 1
}

/// Whether the module may export the object of `method` under two names.
fn has_another_name(module: &str, method: &TypeScriptOwner) -> bool {
    let code = ts_mask_literals_and_comments(module);
    let object = method.class_name.as_deref().unwrap_or_default();
    mentions(&code, object).any(|(start, end)| {
        let mut after = code[end..]
            .split(|letter: char| !in_name(letter))
            .filter(|word| !word.is_empty());
        let is_renamed = code[end..].trim_start().starts_with("as")
            && after.next() == Some("as")
            && after.next() != Some("const");
        is_renamed || code[..start].trim_end().ends_with("default")
    })
}

/// Modules of test runners and assertion libraries.
const RUNNERS: [&str; 15] = [
    "@jest/globals",
    "@playwright/test",
    "assert",
    "assert/strict",
    "ava",
    "bun:test",
    "chai",
    "mocha",
    "node:assert",
    "node:assert/strict",
    "node:test",
    "tape",
    "uvu",
    "uvu/assert",
    "vitest",
];

/// Names that load a module at run time, or lead to one that does.
const LOADERS: [&str; 11] = [
    "Function",
    "createRequire",
    "eval",
    "global",
    "globalThis",
    "jest",
    "mock",
    "module",
    "process",
    "require",
    "vi",
];

/// Members of `vi` and `jest` that load and replace no module.
const HARMLESS: [&str; 7] = [
    "advanceTimersByTime",
    "clearAllMocks",
    "fn",
    "resetAllMocks",
    "setSystemTime",
    "useFakeTimers",
    "useRealTimers",
];

/// Whether `file` loads its runner and `module` alone. Any other module can
/// replace a method of the object, also through a name of its own.
fn loads_nothing_else(file: &Path, source: &str, module: Option<&str>) -> bool {
    let module = module.map(str::to_string);
    let imports = parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut imports = Vec::new();
        for statement in &parsed.program.body {
            match statement {
                Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                    let loaded = import.source.value.as_str();
                    let is_runner = RUNNERS.contains(&loaded) && has_plain_names(import);
                    if !is_runner && module.as_deref() != Some(loaded) {
                        return None;
                    }
                    imports.push(import.span.start as usize..import.span.end as usize);
                }
                Statement::ExportNamedDeclaration(export)
                    if export.source.is_some() && !export.export_kind.is_type() =>
                {
                    return None;
                }
                Statement::ExportAllDeclaration(export) if !export.export_kind.is_type() => {
                    return None;
                }
                Statement::TSImportEqualsDeclaration(_) => return None,
                _ => {}
            }
        }
        Some(imports)
    });
    let Ok(Some(imports)) = imports else {
        return false;
    };
    let code = ts_mask_keeping_byte_offsets(source);
    let is_harmless = |end: usize| {
        let member = code[end..].trim_start().strip_prefix('.');
        let member = member.map(str::trim_start).unwrap_or_default();
        let after = member.trim_start_matches(in_name);
        HARMLESS.contains(&&member[..member.len() - after.len()])
    };
    // An escape spells a name that the search does not know.
    !code.contains("\\u")
        && mentions(&code, "import").all(|(start, end)| {
            imports.iter().any(|import| import.contains(&start))
                || !code[end..].trim_start().starts_with(['(', '.'])
        })
        && LOADERS.iter().all(|name| {
            mentions(&code, name).all(|(start, end)| {
                imports.iter().any(|import| import.contains(&start)) || is_harmless(end)
            })
        })
}

/// Whether what an import of a runner binds keeps its name, so that a search
/// for `vi` finds it.
fn has_plain_names(import: &ImportDeclaration<'_>) -> bool {
    import
        .specifiers
        .iter()
        .flatten()
        .all(|specifier| match specifier {
            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                named.imported.name() == named.local.name
            }
            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => true,
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => false,
        })
}

/// The exact assertions that `test` always runs, with their expected text.
fn exact_assertions(test: &TypeScriptTest) -> Vec<(Observed, String)> {
    let run = assertions_that_run(test);
    test.assertions
        .iter()
        .filter(|assertion| strict_primitive_equality(assertion))
        .filter_map(|assertion| {
            let text = assertion.observed_expression.clone()?;
            let expected = assertion.expected_value_or_variant.clone()?;
            let runs = run
                .iter()
                .any(|run| run.contains(text.trim()) && run.contains(expected.trim()));
            let observed = Observed {
                text,
                start: assertion.observed_start,
                by_content: false,
            };
            runs.then_some((observed, expected))
        })
        .collect()
}

/// The object of `def.code(..)`, when the test names it by one name.
fn called_object(body: &str, method: &str) -> Option<String> {
    let code = ts_mask_literals_and_comments(body);
    let (start, _) = mentions(&code, method).next()?;
    match receiver_chain(&code[..start])?.as_slice() {
        [object] => Some((*object).to_string()),
        _ => None,
    }
}

/// Whether the related tests of `finding` use the object for nothing but calls
/// of the method, and call no other function of its name.
///
/// The classifier matches a call by the name of the method, so `code(3, 3)` or
/// `other.code(3, 3)` beside `def.code(1, 3)` could lend it an input or an
/// assertion. `vi.spyOn(def, key)`, `def[key] = ..` or `def.valueOf()` could
/// replace it, and `def.log.length` observes something else than its result.
fn only_calls_the_method(
    method: &TypeScriptOwner,
    finding: &Finding,
    tests: &[TypeScriptTest],
) -> bool {
    finding.related_tests.iter().all(|related| {
        tests
            .iter()
            .filter(|test| test.line == related.line && test.file == related.file)
            .all(|test| body_only_calls(&test.body_text, &method.name))
    })
}

fn body_only_calls(body: &str, method: &str) -> bool {
    let code = ts_mask_literals_and_comments(body);
    let mut receiver: Option<Vec<&str>> = None;
    let mut calls = 0;
    for (start, end) in mentions(&code, method) {
        let Some(chain) = receiver_chain(&code[..start]) else {
            return false;
        };
        let rest = code[end..].trim_start();
        let rest = rest
            .strip_prefix("?.")
            .or_else(|| rest.strip_prefix('!'))
            .unwrap_or(rest);
        if !rest.trim_start().starts_with(['(', '<'])
            || receiver.as_ref().is_some_and(|first| *first != chain)
        {
            return false;
        }
        receiver = Some(chain);
        calls += 1;
    }
    receiver.is_some_and(|chain| {
        chain
            .iter()
            .all(|name| mentions(&code, name).count() == calls)
    })
}

/// The names of `a.b` in a text that ends with `a.b.`, last one first. `None`
/// when the object is not named that way, as in `make().b.`.
fn receiver_chain(before: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut rest = before;
    while let Some(object) = rest.trim_end().strip_suffix('.') {
        if !names.is_empty() && object.ends_with("..") {
            break;
        }
        let object = object.trim_end().trim_end_matches(['?', '!']).trim_end();
        let start = object
            .char_indices()
            .rev()
            .take_while(|(_, c)| in_name(*c))
            .last()
            .map(|(at, _)| at)?;
        names.push(&object[start..]);
        rest = &object[..start];
    }
    (!names.is_empty()).then_some(names)
}

/// Whether the finding of the constant says more than the one of its method: a
/// higher class, or a related test that the method lacks.
fn constant_says_more(constant: &Finding, method: &Finding) -> bool {
    let rank = |finding: &Finding| match finding.class {
        ExposureClass::Exposed => 2,
        ExposureClass::WeaklyExposed => 1,
        _ => 0,
    };
    rank(constant) > rank(method)
        || constant.related_tests.iter().any(|test| {
            !method.related_tests.iter().any(|other| {
                (&other.file, other.line, &other.name) == (&test.file, test.line, &test.name)
            })
        })
}

/// Where `name` stands as a whole name in `code`.
fn mentions<'c>(code: &'c str, name: &'c str) -> impl Iterator<Item = (usize, usize)> + 'c {
    code.match_indices(name).filter_map(move |(start, _)| {
        let end = start + name.len();
        let apart = !code[..start].ends_with(in_name) && !code[end..].starts_with(in_name);
        apart.then_some((start, end))
    })
}

fn in_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn top_level_constants<'p, 'a>(
    statement: &'p Statement<'a>,
) -> Option<&'p VariableDeclaration<'a>> {
    let declaration = match statement {
        Statement::VariableDeclaration(declaration) => declaration,
        Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
            Declaration::VariableDeclaration(declaration) => declaration,
            _ => return None,
        },
        _ => return None,
    };
    (declaration.kind == VariableDeclarationKind::Const && !declaration.declare)
        .then_some(&**declaration)
}

type Method<'p, 'a> = (&'p str, &'p ObjectProperty<'a>, &'p Function<'a>);

/// The `name(..) { .. }` members of a literal in which each key is written
/// once. `None` for a key or a member that this reading cannot name.
fn plain_methods<'p, 'a>(object: &'p ObjectExpression<'a>) -> Option<Vec<Method<'p, 'a>>> {
    let mut keys = HashSet::new();
    let mut methods = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => return None,
        };
        if property.computed || key == "__proto__" || !keys.insert(key) {
            return None;
        }
        if let Expression::FunctionExpression(function) = &property.value
            && property.method
            && property.kind == PropertyKind::Init
            && !function.generator
            && function.body.is_some()
            && matches!(property.key, PropertyKey::StaticIdentifier(_))
        {
            methods.push((key, &**property, &**function));
        }
    }
    Some(methods)
}

/// Names that code of the file may use to replace a member: every use but a
/// member read and an export, and every member written through `this`.
#[derive(Default)]
struct Uses {
    escaped: HashSet<String>,
    this_members: HashSet<String>,
    any_this_member: bool,
}

impl Uses {
    fn write(&mut self, target: &Expression<'_>) {
        if let Some(root) = member_root_name(target) {
            self.escaped.insert(root.to_string());
        }
    }

    fn write_member(&mut self, object: &Expression<'_>, name: Option<&str>) {
        self.write(object);
        if matches!(object.get_inner_expression(), Expression::ThisExpression(_)) {
            match name {
                Some(name) => {
                    self.this_members.insert(name.to_string());
                }
                None => self.any_this_member = true,
            }
        }
    }

    fn write_target(&mut self, target: &SimpleAssignmentTarget<'_>) {
        match target {
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                self.write_member(&member.object, Some(member.property.name.as_str()));
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                self.write_member(&member.object, None);
            }
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
            | SimpleAssignmentTarget::PrivateFieldExpression(_) => {}
            // A write through a cast: which member it names is not read.
            _ => self.any_this_member = true,
        }
    }
}

impl<'a> Visit<'a> for Uses {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        // `exports.def` is `def` under another name.
        self.any_this_member |= matches!(id.name.as_str(), "exports" | "module");
        self.escaped.insert(id.name.to_string());
    }

    fn visit_super(&mut self, _: &Super) {
        // `super.code = ..` writes on the object the method is called on.
        self.any_this_member = true;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `def.keyword`, `def.code(..)` and `this.limit` leave the object as
        // it is; `def.valueOf()` is the object again, and
        // `def.__defineGetter__(..)` replaces a member.
        let name = member.property.name.as_str();
        let leaves_object = match &member.object {
            Expression::Identifier(object) => !matches!(object.name.as_str(), "exports" | "module"),
            Expression::ThisExpression(_) => true,
            _ => false,
        };
        if name == "valueOf" || name.starts_with("__") || !leaves_object {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        // Of an assignment, a pattern or a `for (def.code of ..)` head.
        match target.as_simple_assignment_target() {
            Some(simple) => self.write_target(simple),
            None => self.any_this_member = true,
        }
        walk::walk_assignment_target(self, target);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.write_target(&update.argument);
        walk::walk_update_expression(self, update);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            match unary.argument.get_inner_expression() {
                Expression::StaticMemberExpression(member) => {
                    self.write_member(&member.object, Some(member.property.name.as_str()));
                }
                _ => self.any_this_member = true,
            }
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        // `patch(this)`, `const self = this`, `this[key]`.
        self.any_this_member = true;
    }

    fn visit_export_default_declaration(
        &mut self,
        export: &oxc_ast::ast::ExportDefaultDeclaration<'a>,
    ) {
        let bare = export
            .declaration
            .as_expression()
            .is_some_and(|value| matches!(value, Expression::Identifier(_)));
        if !bare {
            walk::walk_export_default_declaration(self, export);
        }
    }

    fn visit_export_specifier(&mut self, _: &oxc_ast::ast::ExportSpecifier<'a>) {}

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}
