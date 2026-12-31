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

#[derive(Debug, Clone)]
pub(super) struct DefaultSpy {
    owner_module: String,
    /// Unique local spy handles used solely to install a literal result.
    handles: Vec<String>,
}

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
        let mut checked_dirs = HashMap::new();
        let Some(parents) = super::super::committed_snapshot::directories_above_root(root, 16)
        else {
            return;
        };
        if parents
            .iter()
            .any(|dir| !default_runner_directory(dir, dir))
        {
            return;
        }
        for file in files {
            let Some(source) = sources.get(file) else {
                continue;
            };
            let Some(mut reads) = isolated_spies(file, source) else {
                continue;
            };
            // An imported helper invoked by the test can replace the owner
            // from its own scope, even if declaring that helper is inert.
            if reads.project_imports.len() != 2 {
                continue;
            }
            let directory = file.parent().unwrap_or_else(|| Path::new(""));
            if directory.ancestors().any(|ancestor| {
                crate::analysis::committed_source::snapshot_inputs_differ_in(root, ancestor)
                    || !*checked_dirs
                        .entry(ancestor.to_owned())
                        .or_insert_with(|| default_runner_directory(root, &root.join(ancestor)))
            }) {
                continue;
            }
            // Both imported modules must be inert until the test uses them.
            let defaults: Option<HashMap<_, _>> = reads
                .project_imports
                .iter()
                .map(|specifier| {
                    if !is_relative_specifier(specifier) || specifier.contains('\\') {
                        return None;
                    }
                    let joined = super::super::gap_reach::join_normalized(
                        &normalized_path(directory),
                        specifier,
                    )?;
                    let module =
                        normalized_relative_import_module(file, specifier, aliases, Some(root))?;
                    let module = self.canonical_module(&module);
                    if module != strip_typescript_module_extension(&joined)
                        || self.ambiguous_modules.contains(&module)
                        || !self.indexed_modules.contains(&module)
                    {
                        return None;
                    }
                    let target = modules.get(&module)?;
                    let kind = (*fresh_defaults.entry(module.clone()).or_insert_with(|| {
                        sources
                            .get(*target)
                            .and_then(|text| callable_default(target, text))
                    }))?;
                    Some((specifier.as_str(), (module, kind)))
                })
                .collect();
            let Some(defaults) = defaults else { continue };
            for (receiver, specifier, namespace) in reads.receivers {
                let Some((module, kind)) = defaults.get(specifier.as_str()) else {
                    continue;
                };
                let Some((owner_module, DefaultValue::Function)) =
                    defaults.values().find(|(other, _)| other != module)
                else {
                    continue;
                };
                if matches!(
                    (kind, namespace),
                    (DefaultValue::Function, true) | (DefaultValue::ObjectWithDefaultMethod, false)
                ) {
                    self.default_spy_modules
                        .entry(file.clone())
                        .or_default()
                        .insert(
                            receiver.clone(),
                            DefaultSpy {
                                owner_module: owner_module.clone(),
                                handles: reads.handles.remove(&receiver).unwrap_or_default(),
                            },
                        );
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
        owner.exported_as_default
            && self
                .default_spy_modules
                .get(&test.file)
                .and_then(|modules| modules.get(receiver))
                .is_some_and(|spy| spy.owner_module == normalized_module_path(&owner.file))
    }
    pub(in super::super) fn other_default_spy_handles(
        &self,
        test: &TypeScriptTest,
        owner: &TypeScriptOwner,
    ) -> Vec<String> {
        if !owner.exported_as_default {
            return Vec::new();
        }
        self.default_spy_modules
            .get(&test.file)
            .into_iter()
            .flat_map(|spies| spies.values())
            .filter(|spy| {
                !spy.handles.is_empty() && spy.owner_module == normalized_module_path(&owner.file)
            })
            .flat_map(|spy| spy.handles.iter().cloned())
            .collect()
    }
}

/// Vitest can load configuration from the package root or a repository
/// ancestor. An unresolved repository boundary cannot rule out setup code.
pub(in super::super) fn default_runner_for_root(root: &Path) -> bool {
    super::super::committed_snapshot::directories_above_root(
        root,
        crate::analysis::committed_source::SNAPSHOT_PARENT_LIMIT,
    )
    .is_some_and(|parents| {
        default_runner_directory(root, root)
            && parents.iter().all(|dir| default_runner_directory(dir, dir))
    })
}

/// A runner can replace both module names with a single object. A config
/// module can install custom resolvers or plugins without naming an alias.
/// `workspace_root` scopes the committed-input read of `package.json`; a
/// directory above the workspace is its own root.
fn default_runner_directory(workspace_root: &Path, dir: &Path) -> bool {
    let Ok(entries) = crate::analysis::committed_source::read_dir_at(dir) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == "package.json" {
            let Ok(text) =
                super::super::bounded_read::read_config_capped(workspace_root, &entry.path())
            else {
                return false;
            };
            let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
                return false;
            };
            if !manifest.is_object()
                || ["jest", "vitest", "vite", "babel"]
                    .iter()
                    .any(|key| manifest.get(key).is_some())
                || !default_test_commands(&manifest)
                || super::super::committed_snapshot::passes_config_by_path(&text)
            {
                return false;
            }
        } else if super::super::gap_reach::is_tool_config(name)
            || (!name.ends_with(".snap")
                && crate::analysis::language::snapshot_input(Path::new(name)))
        {
            return false;
        }
    }
    true
}

/// Package scripts can install a resolver, preload a module, or delegate to
/// another command without a config file. Recognize only plain runner commands.
fn default_test_commands(manifest: &serde_json::Value) -> bool {
    let Some(scripts) = manifest.get("scripts") else {
        return true;
    };
    scripts.as_object().is_some_and(|scripts| {
        scripts.iter().all(|(name, value)| {
            let Some(command) = value.as_str() else {
                return false;
            };
            let test_command =
                name.contains("test") || command.contains("jest") || command.contains("vitest");
            !test_command
                || matches!(
                    command.trim(),
                    "jest" | "jest --runInBand" | "vitest" | "vitest run"
                )
        })
    })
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
        // A fresh export does not prove an unrelated module if its top-level
        // code or an import it runs can install a mock before the assertion.
        if mixed.0
            || tree.program.body.iter().any(|statement| {
                !matches!(
                    statement,
                    Statement::ExportDefaultDeclaration(_)
                        | Statement::FunctionDeclaration(_)
                        | Statement::EmptyStatement(_)
                )
            })
        {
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
                        if property.computed
                            || !matches!(
                                property.value,
                                Expression::FunctionExpression(_)
                                    | Expression::ArrowFunctionExpression(_)
                                    | Expression::StringLiteral(_)
                                    | Expression::NumericLiteral(_)
                                    | Expression::BooleanLiteral(_)
                                    | Expression::NullLiteral(_)
                            )
                        {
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
    runner_calls: HashMap<String, usize>,
    has_mock: bool,
    handles: HashMap<String, String>,
    literal_setters: HashMap<String, usize>,
    writes: HashSet<String>,
}

impl<'a> Visit<'a> for Spies {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.has_mock |= matches!(
            id.name.as_str(),
            "require" | "module" | "eval" | "global" | "globalThis" | "Function"
        );
        *self.references.entry(id.name.to_string()).or_default() += 1;
    }

    fn visit_import_expression(&mut self, import: &oxc_ast::ast::ImportExpression<'a>) {
        self.has_mock = true;
        walk::walk_import_expression(self, import);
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

    fn visit_variable_declarator(&mut self, var: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let oxc_ast::ast::BindingPattern::BindingIdentifier(binding) = &var.id
            && let Some(Expression::CallExpression(call)) =
                var.init.as_ref().map(Expression::without_parentheses)
            && let Some(receiver) = default_spy_receiver(call)
        {
            if var.kind == oxc_ast::ast::VariableDeclarationKind::Const {
                self.handles
                    .insert(binding.name.to_string(), receiver.to_owned());
            } else {
                self.has_mock = true;
            }
        }
        walk::walk_variable_declarator(self, var);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            && member.property.name.starts_with("mock")
        {
            let literal_result = matches!(
                member.property.name.as_str(),
                "mockReturnValue" | "mockReturnValueOnce"
            ) && matches!(
                call.arguments.as_slice(),
                [Argument::NumericLiteral(_)
                    | Argument::StringLiteral(_)
                    | Argument::BooleanLiteral(_)
                    | Argument::NullLiteral(_)]
            );
            if !literal_result {
                self.has_mock = true;
            } else if let Expression::Identifier(id) = member.object.without_parentheses() {
                *self.literal_setters.entry(id.name.to_string()).or_default() += 1;
            }
        }
        if let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            && (member.object.is_specific_id("jest") || member.object.is_specific_id("vi"))
        {
            let runner = if member.object.is_specific_id("jest") {
                "jest"
            } else {
                "vi"
            };
            *self.runner_calls.entry(runner.into()).or_default() += 1;
            match member.property.name.as_str() {
                "mock" | "doMock" | "setMock" | "unstable_mockModule" | "enableAutomock" => {
                    self.has_mock = true
                }
                "spyOn" => {
                    if let Some(receiver) = default_spy_receiver(call) {
                        self.keys
                            .entry(receiver.to_owned())
                            .or_default()
                            .push(runner.into());
                    }
                }
                "restoreAllMocks" | "clearAllMocks" => {}
                _ => self.has_mock = true,
            }
        }
        walk::walk_call_expression(self, call);
    }
}

fn default_spy_receiver<'a>(call: &CallExpression<'a>) -> Option<&'a str> {
    let Expression::StaticMemberExpression(member) = call.callee.without_parentheses() else {
        return None;
    };
    let [Argument::Identifier(receiver), Argument::StringLiteral(key)] = call.arguments.as_slice()
    else {
        return None;
    };
    (!call.optional
        && !member.optional
        && (member.object.is_specific_id("jest") || member.object.is_specific_id("vi"))
        && member.property.name == "spyOn"
        && key.value == "default")
        .then_some(receiver.name.as_str())
}

struct SpyReads {
    handles: HashMap<String, Vec<String>>,
    project_imports: BTreeSet<String>,
    receivers: Vec<(String, String, bool)>,
}

fn isolated_spies(file: &Path, source: &str) -> Option<SpyReads> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        if !tree.errors.is_empty() {
            return None;
        }
        let mut spies = Spies::default();
        spies.visit_program(&tree.program);
        if spies.has_mock
            || spies.keys.is_empty()
            || ["jest", "vi"]
                .iter()
                .any(|runner| spies.references.get(*runner) != spies.runner_calls.get(*runner))
        {
            return None;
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
        let mut handles: HashMap<String, Vec<String>> = HashMap::new();
        for (handle, receiver) in spies.handles {
            if spies.bindings.get(&handle) != Some(&1)
                || spies.writes.contains(&handle)
                || !spies.literal_setters.contains_key(&handle)
                || spies.references.get(&handle) != spies.literal_setters.get(&handle)
            {
                spies.keys.remove(&receiver);
            } else {
                handles.entry(receiver).or_default().push(handle);
            }
        }
        // An additional helper or hook can call the changed owner with inputs
        // the assertion doesn't show. Only the same readable registrations
        // the guard-entry classifier can examine may regain owner credit.
        let allowed: Vec<&str> = imports
            .iter()
            .map(|import| import.local.as_str())
            .chain(["test", "it", "describe", "expect", "assert"])
            .collect();
        let known_handles: Vec<String> = handles.values().flatten().cloned().collect();
        for stmt in &tree.program.body {
            if matches!(
                stmt,
                Statement::ImportDeclaration(_) | Statement::EmptyStatement(_)
            ) {
                continue;
            }
            let Statement::ExpressionStatement(statement) = stmt else {
                return None;
            };
            let Expression::CallExpression(registration) =
                statement.expression.without_parentheses()
            else {
                return None;
            };
            let Expression::Identifier(name) = registration.callee.without_parentheses() else {
                return None;
            };
            if !matches!(name.name.as_str(), "test" | "it" | "describe")
                || !super::super::guard_entry_guard::calls_only_allowed(
                    statement.span.source_text(source),
                    &allowed,
                    &known_handles,
                )
            {
                return None;
            }
        }
        // Withhold if the receiver escapes or appears in another replacement:
        // a nested member could itself hold the changed module's namespace.
        let mut project_imports = BTreeSet::new();
        let mut imports = Vec::new();
        for stmt in &tree.program.body {
            let Statement::ImportDeclaration(decl) = stmt else {
                continue;
            };
            if decl.import_kind.is_type() {
                continue;
            }
            // A second binding of the receiver can call its default function
            // outside the visible spy and install a replacement on the owner.
            if !matches!(decl.source.value.as_str(), "@jest/globals" | "vitest")
                && (decl
                    .specifiers
                    .as_ref()
                    .is_none_or(|bindings| bindings.len() != 1)
                    || !project_imports.insert(decl.source.value.to_string()))
            {
                return None;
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
        Some(SpyReads {
            handles,
            project_imports,
            receivers: imports,
        })
    })
    .ok()
    .flatten()
}
