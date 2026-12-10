//! Resolve a fabricated spy on a literal default export to its receiver (#7814).
//! Only a direct import with an independently indexed, fresh default value can
//! rule out replacing the changed module. Unknown receivers retain the guard.

use super::*;
use oxc_ast::ast::{
    Argument, BindingIdentifier, CallExpression, ExportDefaultDeclarationKind, ObjectPropertyKind,
    PropertyKind,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeMap;

impl ReExportIndex {
    pub(in super::super) fn index_default_spies(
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
        if files.is_empty() || super::super::gap_reach::has_hidden_resolution(root, aliases) {
            return;
        }
        let modules: HashMap<_, _> = sources
            .keys()
            .map(|file| (normalized_module_path(file), file))
            .collect();
        let mut fresh_defaults = HashMap::new();
        for file in files {
            let Some(source) = sources.get(file) else {
                continue;
            };
            let directory = normalized_path(file.parent().unwrap_or_else(|| Path::new("")));
            for (receiver, specifier, namespace) in isolated_spies(file, source) {
                if !is_relative_specifier(&specifier) || specifier.contains('\\') {
                    continue;
                }
                let Some(joined) = super::super::gap_reach::join_normalized(&directory, &specifier)
                else {
                    continue;
                };
                let Some(module) =
                    normalized_relative_import_module(file, &specifier, aliases, Some(root))
                else {
                    continue;
                };
                let module = self.canonical_module(&module);
                if module != strip_typescript_module_extension(&joined)
                    || self.ambiguous_modules.contains(&module)
                    || !self.indexed_modules.contains(&module)
                {
                    continue;
                }
                let Some(target) = modules.get(&module) else {
                    continue;
                };
                let kind = fresh_defaults.entry(module.clone()).or_insert_with(|| {
                    sources
                        .get(*target)
                        .and_then(|text| callable_default(target, text))
                });
                if matches!(
                    (*kind, namespace),
                    (Some(DefaultValue::Function), true)
                        | (Some(DefaultValue::ObjectWithDefaultMethod), false)
                ) {
                    self.default_spy_modules
                        .entry(file.clone())
                        .or_default()
                        .insert(receiver, module);
                }
            }
        }
    }

    pub(in super::super) fn is_other_default_spy(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
        receiver: &str,
    ) -> bool {
        self.default_spy_modules
            .get(&test.file)
            .and_then(|modules| modules.get(receiver))
            .is_some_and(|module| *module != normalized_module_path(&owner.file))
    }
}

#[derive(Clone, Copy)]
enum DefaultValue {
    Function,
    ObjectWithDefaultMethod,
}

/// A default import receives the value itself. A namespace import reads
/// the module's export. In either case the spied property must be callable.
fn callable_default(file: &Path, source: &str) -> Option<DefaultValue> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let mut mixed = MixedExports::default();
        mixed.visit_program(&tree.program);
        if mixed.0 {
            return None;
        }
        let mut defaults = tree.program.body.iter().filter_map(|stmt| match stmt {
            Statement::ExportDefaultDeclaration(decl) => Some(&decl.declaration),
            _ => None,
        });
        let (Some(decl), None) = (defaults.next(), defaults.next()) else {
            return None;
        };
        match decl {
            ExportDefaultDeclarationKind::FunctionDeclaration(f) if f.body.is_some() => {
                Some(DefaultValue::Function)
            }
            _ => match decl.as_expression()?.without_parentheses() {
                Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
                    Some(DefaultValue::Function)
                }
                Expression::ObjectExpression(obj) => {
                    let mut found = false;
                    for entry in &obj.properties {
                        let ObjectPropertyKind::ObjectProperty(property) = entry else {
                            return None;
                        };
                        if property.computed {
                            return None;
                        }
                        let key = property.key.static_name()?;
                        if key == "default" {
                            if found
                                || property.kind != PropertyKind::Init
                                || !matches!(
                                    property.value,
                                    Expression::FunctionExpression(_)
                                        | Expression::ArrowFunctionExpression(_)
                                )
                            {
                                return None;
                            }
                            found = true;
                        }
                    }
                    found.then_some(DefaultValue::ObjectWithDefaultMethod)
                }
                _ => None,
            },
        }
    })
    .ok()
    .flatten()
}

// A mixed-format module can replace the ESM object the syntax names.
#[derive(Default)]
struct MixedExports(bool);
impl<'a> Visit<'a> for MixedExports {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0 |= matches!(
            id.name.as_str(),
            "module" | "exports" | "require" | "eval" | "globalThis"
        );
    }
}

#[derive(Default)]
struct Spies {
    bindings: HashMap<String, usize>,
    keys: BTreeMap<String, Vec<String>>,
    references: HashMap<String, usize>,
    has_mock: bool,
    writes: HashSet<String>,
}

impl<'a> Visit<'a> for Spies {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        *self.references.entry(id.name.to_string()).or_default() += 1;
    }

    fn visit_binding_identifier(&mut self, binding: &BindingIdentifier<'a>) {
        *self.bindings.entry(binding.name.to_string()).or_default() += 1;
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

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            && (member.object.is_specific_id("jest") || member.object.is_specific_id("vi"))
        {
            match member.property.name.as_str() {
                "mock" | "doMock" | "setMock" | "unstable_mockModule" | "enableAutomock" => {
                    self.has_mock = true
                }
                "spyOn" => {
                    if let [Argument::Identifier(receiver), Argument::StringLiteral(key)] =
                        call.arguments.as_slice()
                        && key.value == "default"
                        && !call.optional
                        && !member.optional
                    {
                        self.keys
                            .entry(receiver.name.to_string())
                            .or_default()
                            .push(if member.object.is_specific_id("jest") {
                                "jest".into()
                            } else {
                                "vi".into()
                            });
                    }
                }
                _ => {}
            }
        }
        walk::walk_call_expression(self, call);
    }
}

fn isolated_spies(file: &Path, source: &str) -> Vec<(String, String, bool)> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return Vec::new();
        }
        let mut spies = Spies::default();
        spies.visit_program(&tree.program);
        if spies.has_mock || spies.keys.is_empty() {
            return Vec::new();
        }
        let imports = extract_imports_for_test_file(&tree.program.body);
        for positions in spies.keys.values_mut() {
            positions.retain(|runner| {
                let framework = match runner.as_str() {
                    "jest" => "@jest/globals",
                    _ => "vitest",
                };
                let imported = imports.iter().any(|i| {
                    i.source == framework
                        && i.local == *runner
                        && i.imported.as_ref() == Some(runner)
                });
                spies.bindings.get(runner).copied().unwrap_or(0) == usize::from(imported)
            });
        }
        spies.keys.retain(|_, positions| !positions.is_empty());
        // Withhold if the receiver escapes or appears in another replacement:
        // a nested member could itself hold the changed module's namespace.
        let mut imports = Vec::new();
        for stmt in &tree.program.body {
            let Statement::ImportDeclaration(decl) = stmt else {
                continue;
            };
            if decl.import_kind.is_type() {
                continue;
            }
            for specifier in decl.specifiers.iter().flatten() {
                use oxc_ast::ast::ImportDeclarationSpecifier as Specifier;
                let (id, namespace) = match specifier {
                    Specifier::ImportDefaultSpecifier(i) => (&i.local, false),
                    Specifier::ImportNamespaceSpecifier(i) => (&i.local, true),
                    Specifier::ImportSpecifier(i)
                        if !i.import_kind.is_type() && i.imported.name() == "default" =>
                    {
                        (&i.local, false)
                    }
                    _ => continue,
                };
                let receiver = id.name.as_str();
                let Some(calls) = spies.keys.get(receiver) else {
                    continue;
                };
                if spies.references.get(receiver).copied() == Some(calls.len())
                    && spies.bindings.get(receiver) == Some(&1)
                    && !spies.writes.contains(receiver)
                {
                    imports.push((
                        receiver.to_owned(),
                        decl.source.value.to_string(),
                        namespace,
                    ));
                }
            }
        }
        imports
    })
    .unwrap_or_default()
}
