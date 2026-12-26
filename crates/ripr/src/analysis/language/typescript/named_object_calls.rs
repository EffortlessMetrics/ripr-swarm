//! Candidate test reads of a named exported object property (#17493). These
//! snapshot-local facts never establish that the test ran or observed an edit.

use super::*;
use oxc_ast::ast::{
    Argument, CallExpression, ObjectPropertyKind, PropertyKind, StaticMemberExpression,
    VariableDeclarationKind,
};
mod jest_mapper;
mod reads;
use jest_mapper::jest_targets;
use reads::test_reads;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone)]
pub(super) struct Site {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    object: String,
    key: String,
    pub(super) registration: usize,
    pub(super) title: Option<String>,
}

impl Site {
    pub(super) fn description(&self, owner: &str) -> String {
        format!(
            "The test registration at {}:{} references `{}.{}` at line {}. The export initializes this property with `{owner}`. The runtime member and assertion are unresolved.",
            super::paths::normalized_path(&self.file),
            self.registration,
            self.object,
            self.key,
            self.line
        )
    }
}

type Binding = (String, String, String);
pub(super) type Sites = BTreeMap<(PathBuf, String), Vec<Site>>;

pub(super) fn sites_for(
    sites: &Sites,
    owner: &TypeScriptOwner,
    tests: &[TypeScriptTest],
) -> Vec<Site> {
    if owner.class_name.is_none()
        && matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
    {
        let mut sites = sites
            .get(&(owner.file.clone(), owner.name.clone()))
            .cloned()
            .unwrap_or_default();
        // This runs once per owner. A changed line must not rescan the workspace
        // for the display name of each registration.
        for site in &mut sites {
            let Some(local_title) = site.title.take() else {
                continue;
            };
            let mut matches = tests.iter().filter(|t| {
                t.file == site.file && t.line == site.registration && t.local_name == local_title
            });
            if let (Some(test), None) = (matches.next(), matches.next()) {
                site.title = Some(test.name.clone());
            }
        }
        sites
    } else {
        Vec::new()
    }
}

/// Restrict parsing to edited modules and test sources that mention one of
/// their actual exported objects. The cached owner/test facts stay unchanged.
/// `is_test` is the adapter's resolved test predicate (#19515): a file named
/// like a test that a Jest config excludes (#17556) is a production module
/// here too, and a file a runner config includes is a test.
pub(super) fn collect(
    sources: &HashMap<PathBuf, String>,
    changes: &[String],
    graph: &ReExportIndex,
    aliases: Option<&TsAliasMap>,
    root: &Path,
    is_test: &dyn Fn(&Path) -> bool,
) -> Sites {
    let mut bindings = BTreeMap::new();
    for path in changes {
        let file = Path::new(path);
        let Some(source) = sources.get(file) else {
            continue;
        };
        if is_test(file) || !source.contains("export") || !source.contains("const") {
            continue;
        }
        for (object, key, owner) in exported_members(file, source) {
            bindings
                .entry(object)
                .or_insert_with(Vec::new)
                .push((file.to_owned(), key, owner));
        }
    }
    let mut sites = Sites::new();
    if bindings.is_empty() {
        return sites;
    }
    let jest = jest_targets(sources);
    for (file, source) in sources {
        if !is_test(file) || !bindings.keys().any(|name| source.contains(name.as_str())) {
            continue;
        }
        for read in test_reads(file, source) {
            let Some(declarations) = bindings.get(&read.object) else {
                continue;
            };
            let module = jest.get(&read.source).cloned().or_else(|| {
                normalized_relative_import_module(file, &read.source, aliases, Some(root))
            });
            let Some(module) = module else {
                continue;
            };
            for (owner_file, key, owner) in declarations {
                if *key != read.key
                    || !graph.named_object_export_reaches(&module, &read.object, owner_file)
                {
                    continue;
                }
                sites
                    .entry((owner_file.clone(), owner.clone()))
                    .or_default()
                    .push(Site {
                        file: file.clone(),
                        line: read.line,
                        object: read.object.clone(),
                        key: key.clone(),
                        registration: read.registration,
                        title: read.title.clone(),
                    });
            }
        }
    }
    for entries in sites.values_mut() {
        entries.sort_by(|a, b| {
            (&a.file, a.line, &a.title, &a.key).cmp(&(&b.file, b.line, &b.title, &b.key))
        });
        entries.dedup_by(|a, b| {
            a.file == b.file
                && a.line == b.line
                && a.title == b.title
                && a.registration == b.registration
                && a.key == b.key
        });
    }
    sites
}

fn exported_members(file: &Path, source: &str) -> Vec<Binding> {
    parse_on_worker(file, source, |file, source, allocator| {
        let tree = Parser::new(allocator, source, source_type_for(file)).parse();
        let mut bindings = Vec::new();
        if !tree.errors.is_empty() {
            return bindings;
        }
        let mut objects = Vec::new();
        for stmt in &tree.program.body {
            let Statement::ExportNamedDeclaration(export) = stmt else {
                continue;
            };
            let Some(Declaration::VariableDeclaration(vars)) = &export.declaration else {
                continue;
            };
            if vars.kind != VariableDeclarationKind::Const {
                continue;
            }
            for var in &vars.declarations {
                let BindingPattern::BindingIdentifier(id) = &var.id else {
                    continue;
                };
                let Some(Expression::ObjectExpression(obj)) = &var.init else {
                    continue;
                };
                objects.push((id, obj));
            }
        }
        if objects.is_empty() {
            return bindings;
        }
        // Only fresh local function declarations and const arrow bindings
        // can name the changed owner. A class method or imported value with
        // the same spelling is a different declaration.
        let mut functions = std::collections::HashSet::new();
        let mut record_vars = |vars: &VariableDeclaration<'_>| {
            if vars.kind == VariableDeclarationKind::Const {
                for var in &vars.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &var.id
                        && matches!(var.init, Some(Expression::ArrowFunctionExpression(_)))
                    {
                        functions.insert(id.name.to_string());
                    }
                }
            }
        };
        let mut declared_functions = Vec::new();
        for stmt in &tree.program.body {
            let decl = match stmt {
                Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
                _ => stmt.as_declaration(),
            };
            match decl {
                Some(Declaration::VariableDeclaration(vars)) => record_vars(vars),
                Some(Declaration::FunctionDeclaration(f)) if f.body.is_some() => {
                    if let Some(id) = &f.id {
                        declared_functions.push(id.name.to_string());
                    }
                }
                _ => {}
            }
        }
        functions.extend(declared_functions);
        // A second use in the exporting module could replace or expose its object.
        // Its export declaration itself is a binding, not a reference.
        #[derive(Default)]
        struct Uses {
            references: std::collections::HashSet<String>,
            binding_counts: HashMap<String, usize>,
            writes: std::collections::HashSet<String>,
        }
        impl<'a> oxc_ast_visit::Visit<'a> for Uses {
            fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
                *self.binding_counts.entry(id.name.to_string()).or_default() += 1;
            }
            fn visit_simple_assignment_target(
                &mut self,
                target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
            ) {
                if let oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target
                {
                    self.writes.insert(id.name.to_string());
                }
                oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
            }
            fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
                self.references.insert(id.name.to_string());
            }
        }
        let mut uses = Uses::default();
        oxc_ast_visit::Visit::visit_program(&mut uses, &tree.program);
        for (id, obj) in objects {
            let mut keys = BTreeMap::new();
            let plain = obj.properties.iter().all(|prop| {
                let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                    return false;
                };
                let (PropertyKey::StaticIdentifier(key), Expression::Identifier(value)) =
                    (&prop.key, &prop.value)
                else {
                    return false;
                };
                !prop.computed
                    && !prop.method
                    && prop.kind == PropertyKind::Init
                    && key.name != "__proto__"
                    && keys
                        .insert(key.name.to_string(), value.name.to_string())
                        .is_none()
            });
            if plain && !uses.references.contains(id.name.as_str()) {
                bindings.extend(
                    keys.into_iter()
                        .filter(|(_, owner)| {
                            functions.contains(owner)
                                && uses.binding_counts.get(owner) == Some(&1)
                                && !uses.writes.contains(owner)
                        })
                        .map(|(key, owner)| (id.name.to_string(), key, owner)),
                );
            }
        }
        bindings
    })
    .unwrap_or_default()
}
