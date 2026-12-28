//! Resolve `spyOn(ns, 'default')` for the note about a replaced function
//! (#21730). A spy on a namespace import replaces the `default` of that module
//! only when the module declares the function itself. A barrel, a namespace
//! passed on as a value, a mocked or remapped module and anything else that
//! could hand over the changed function keep the note.
//!
//! So does a test file that imports the changed function or a caller of it.
//! Credit through such a test is withheld by the closed proof of
//! `default_spy_modules`, and the note is what says why.

use super::*;
use oxc_ast::ast::{
    BindingIdentifier, BindingPattern, CallExpression, ExportDefaultDeclarationKind,
    IdentifierReference, ImportDeclarationSpecifier, ImportExpression, MemberExpression,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};

/// The imports of a test file whose spied namespaces are all resolved.
#[derive(Debug, Clone)]
pub(super) struct OwnDefaultImports {
    /// Namespace import -> module that declares its own default function.
    namespaces: HashMap<String, String>,
    /// Module and imported name of every project import, `None` for a
    /// namespace.
    project: Vec<(String, Option<String>)>,
}

impl ReExportIndex {
    pub(in super::super) fn index_own_default_namespaces(
        &mut self,
        tests: &[TypeScriptTest],
        sources: &HashMap<PathBuf, String>,
        aliases: Option<&TsAliasMap>,
        root: &Path,
    ) {
        let files: BTreeSet<_> = tests
            .iter()
            .filter(|test| {
                test.mocks_in_file.is_empty()
                    && test
                        .function_replacements_in_file
                        .iter()
                        .any(|entry| entry.ends_with(".default"))
            })
            .map(|test| &test.file)
            .collect();
        if files.is_empty() || super::super::gap_reach::runner_may_remap(root, aliases) {
            return;
        }
        let modules: HashMap<_, _> = sources
            .keys()
            .map(|file| (normalized_module_path(file), file))
            .collect();
        let mut own_defaults: HashMap<String, bool> = HashMap::new();
        for file in files {
            let Some(source) = sources.get(file) else {
                continue;
            };
            let Some(imports) = project_imports(file, source) else {
                continue;
            };
            let mut found = OwnDefaultImports {
                namespaces: HashMap::new(),
                project: Vec::new(),
            };
            let resolved = imports.into_iter().all(|import| {
                let module =
                    normalized_relative_import_module(file, &import.source, aliases, Some(root));
                let relative = is_relative_specifier(&import.source);
                let Some(module) = module else {
                    // A package outside the project cannot be the owner.
                    return !relative;
                };
                if relative && relative_import_base(file, &import.source).is_none() {
                    return false;
                }
                let module = self.canonical_module(&module);
                if self.ambiguous_modules.contains(&module)
                    || !self.indexed_modules.contains(&module)
                {
                    return false;
                }
                if import.imported.is_none() {
                    let Some(local) = import.plain_namespace else {
                        return false;
                    };
                    let own = *own_defaults.entry(module.clone()).or_insert_with(|| {
                        modules.get(&module).is_some_and(|target| {
                            sources
                                .get(*target)
                                .is_some_and(|text| declares_own_default(target, text))
                        })
                    });
                    if !own {
                        return false;
                    }
                    found.namespaces.insert(local, module.clone());
                }
                found.project.push((module, import.imported));
                true
            });
            if resolved && !found.namespaces.is_empty() {
                self.own_default_imports.insert(file.clone(), found);
            }
        }
    }

    /// Whether `target`, the first argument of a spy or the object of a write,
    /// is the namespace of a module that declares its own default function, in
    /// a test file that imports neither the owner nor a caller of it.
    pub(in super::super) fn spies_other_own_default(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        target: &str,
    ) -> bool {
        let Some(imports) = self.own_default_imports.get(&test.file) else {
            return false;
        };
        if super::super::function_replacement::root_identifier(target)
            .is_none_or(|local| !imports.namespaces.contains_key(local))
        {
            return false;
        }
        let owner_module = normalized_module_path(&owner.file);
        let reaches = |module: &str| {
            module == owner_module
                || owner.module_entries.iter().any(|entry| {
                    entry.cross_module.as_ref().is_some_and(|link| {
                        normalized_module_path(&link.file) == module
                            || link.via_modules.iter().any(|via| via == module)
                    })
                })
        };
        !imports.project.iter().any(|(module, imported)| {
            reaches(module)
                || imported.as_deref().is_some_and(|name| {
                    match self.resolve_export(module, name, 0, &mut Vec::new(), &|_| false) {
                        ExportResolution::Found(found, _) => reaches(&found),
                        ExportResolution::NotFound => false,
                        ExportResolution::Unknown => true,
                    }
                })
        })
    }
}

/// What a file does with its names.
#[derive(Default)]
struct Uses {
    bindings: HashMap<String, usize>,
    writes: HashSet<String>,
    /// Identifiers read as `x.member` for a member other than `default`, or
    /// as `x[key]`, and those whose `x.default` may have a member replaced
    /// (`spyOn(x.default, "default")`, `x.default.default = f`).
    member_reads: HashSet<String>,
    /// The file can replace a module or its exports object.
    replaces_modules: bool,
    /// The file loads a module by `import(...)`.
    loads_modules: bool,
}

impl<'a> Visit<'a> for Uses {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.bindings.entry(id.name.to_string()).or_default() += 1;
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.replaces_modules |=
            matches!(id.name.as_str(), "module" | "exports" | "require" | "eval");
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.loads_modules = true;
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
            self.writes.insert(id.name.to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        let object = member.object().get_inner_expression();
        let default = member.static_property_name() == Some("default");
        match object {
            Expression::Identifier(id) if !default => {
                self.member_reads.insert(id.name.to_string());
            }
            _ if default => {
                self.member_reads
                    .extend(default_member_root(object).map(str::to_string));
            }
            _ => {}
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `spyOn(x.default, ...)`, `Object.assign(x.default, ...)`.
        if call.arguments.len() > 1 {
            self.member_reads.extend(
                call.arguments
                    .first()
                    .and_then(oxc_ast::ast::Argument::as_expression)
                    .and_then(default_member_root)
                    .map(str::to_string),
            );
        }
        if let Some(member) = call.callee.get_inner_expression().as_member_expression() {
            self.replaces_modules |= matches!(
                member.static_property_name(),
                Some(
                    "mock"
                        | "doMock"
                        | "setMock"
                        | "module"
                        | "mockModule"
                        | "unstable_mockModule"
                        | "enableAutomock"
                        | "requireActual"
                        | "importActual"
                )
            );
        }
        walk::walk_call_expression(self, call);
    }
}

/// `x` for `x.default`.
fn default_member_root<'a>(value: &Expression<'a>) -> Option<&'a str> {
    let member = value.get_inner_expression().as_member_expression()?;
    match member.object().get_inner_expression() {
        Expression::Identifier(id) if member.static_property_name() == Some("default") => {
            Some(id.name.as_str())
        }
        _ => None,
    }
}

struct ProjectImport {
    source: String,
    imported: Option<String>,
    /// The local of `import * as ns`, when `ns` is its only binding and is
    /// read only as a whole or through `ns.default`. `ns.member` could itself
    /// be, or call, the changed function.
    plain_namespace: Option<String>,
}

/// The value imports of a test file. `None` when it can load or replace a
/// module any other way.
fn project_imports(file: &Path, source: &str) -> Option<Vec<ProjectImport>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let mut uses = Uses::default();
        uses.visit_program(&tree.program);
        if uses.replaces_modules || uses.loads_modules {
            return None;
        }
        let mut imports = Vec::new();
        for statement in &tree.program.body {
            let Statement::ImportDeclaration(declaration) = statement else {
                continue;
            };
            if declaration.import_kind.is_type() {
                continue;
            }
            let source = declaration.source.value.as_str();
            let relative = is_relative_specifier(source);
            let Some(specifiers) = &declaration.specifiers else {
                // `import './setup'` runs code that can replace anything.
                if relative {
                    return None;
                }
                continue;
            };
            for specifier in specifiers {
                let (imported, plain_namespace) = match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                        if specifier.import_kind.is_type() {
                            continue;
                        }
                        (Some(specifier.imported.name().to_string()), None)
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                        (Some("default".to_string()), None)
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                        let local = specifier.local.name.as_str();
                        let plain = uses.bindings.get(local) == Some(&1)
                            && !uses.member_reads.contains(local);
                        (None, plain.then(|| local.to_string()))
                    }
                };
                imports.push(ProjectImport {
                    source: source.to_string(),
                    imported,
                    plain_namespace,
                });
            }
        }
        Some(imports)
    })
    .ok()
    .flatten()
}

/// Whether the default export is a function or class the module writes itself:
/// inline, or a name it binds once to one. An imported value, a call result
/// or an object may be, or may hold, the changed function.
fn declares_own_default(file: &Path, source: &str) -> bool {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return false;
        }
        let mut uses = Uses::default();
        uses.visit_program(&tree.program);
        if uses.replaces_modules {
            return false;
        }
        let body = &tree.program.body;
        let declared = |name: &str| {
            uses.bindings.get(name) == Some(&1)
                && !uses.writes.contains(name)
                && body
                    .iter()
                    .any(|statement| declares_function(statement, name))
        };
        body.iter().any(|statement| match statement {
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                    function.body.is_some()
                        && function
                            .id
                            .as_ref()
                            .is_none_or(|id| !uses.writes.contains(id.name.as_str()))
                }
                ExportDefaultDeclarationKind::ClassDeclaration(class) => class
                    .id
                    .as_ref()
                    .is_none_or(|id| !uses.writes.contains(id.name.as_str())),
                other => other.as_expression().is_some_and(|value| {
                    is_function_value(value)
                        || matches!(value.get_inner_expression(), Expression::Identifier(id) if declared(&id.name))
                }),
            },
            Statement::ExportNamedDeclaration(export) if export.source.is_none() => {
                export.specifiers.iter().any(|specifier| {
                    module_export_name_text(&specifier.exported).as_deref() == Some("default")
                        && module_export_name_text(&specifier.local)
                            .is_some_and(|local| declared(&local))
                })
            }
            _ => false,
        })
    })
    .unwrap_or(false)
}

fn is_function_value(value: &Expression<'_>) -> bool {
    matches!(
        value.get_inner_expression(),
        Expression::FunctionExpression(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::ClassExpression(_)
    )
}

/// Whether the top-level `statement` declares `name` as a function, a class,
/// or a `const` holding one.
fn declares_function(statement: &Statement<'_>, name: &str) -> bool {
    let variables = match statement {
        Statement::FunctionDeclaration(function) => {
            return function.body.is_some()
                && function.id.as_ref().is_some_and(|id| id.name == name);
        }
        Statement::ClassDeclaration(class) => {
            return class.id.as_ref().is_some_and(|id| id.name == name);
        }
        Statement::VariableDeclaration(variables) => variables,
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                return function.body.is_some()
                    && function.id.as_ref().is_some_and(|id| id.name == name);
            }
            Some(Declaration::ClassDeclaration(class)) => {
                return class.id.as_ref().is_some_and(|id| id.name == name);
            }
            Some(Declaration::VariableDeclaration(variables)) => variables,
            _ => return false,
        },
        _ => return false,
    };
    variables.kind == VariableDeclarationKind::Const
        && variables.declarations.iter().any(|declarator| {
            matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == name)
                && declarator.init.as_ref().is_some_and(is_function_value)
        })
}
