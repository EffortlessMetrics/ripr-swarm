//! Whether a class published under a value alias may be patched through that
//! alias (#20687, RIPR-SPEC-0243).
//!
//! The patch scans key on the class's own name, so `export const Box =
//! BoxImpl; (Box as any).of = fake;` is invisible to them. Rather than teach
//! every scan every alias name, an alias earns reach only while every use of
//! it is one that cannot replace a member:
//!
//! - in the declaring module, the alias is declared and exported and nothing
//!   else (type positions aside), and the module calls no `eval`;
//! - in every other loaded module, a binding of the alias is only
//!   constructed (`new Box()`), read or called through a plain member
//!   (`Box.of(2)`), tested with `instanceof`, extended, re-exported by an
//!   export list, or named in a type.
//!
//! Anything else refuses every alias of that class: a cast or `!` around the
//! name, a write or `delete` of a member, `prototype`, a computed member, the
//! bare name passed or stored, a `require()` or `import()` of the module.
//! Test files that register tests are left to the in-file replacement scans,
//! which read them as they read a test of the plain class export.

use super::super::fact_prefetch::{map_in_parallel, workers};
use super::super::module_entries::unwrap_type_wrappers;
use super::super::parse::parse_on_worker;
use super::super::paths::{is_relative_specifier, normalized_path};
use super::super::source_type_for;
use super::super::tsconfig::TsAliasMap;
use super::super::types::TypeScriptTest;
use super::{
    ExportResolution, ExportedClasses, ReExportIndex, normalized_module_path,
    normalized_relative_import_module,
};
use oxc_ast::ast::{
    Argument, BinaryExpression, CallExpression, Class, ExportDefaultDeclaration,
    ExportDefaultDeclarationKind, ExportSpecifier, Expression, IdentifierReference,
    ImportDeclarationSpecifier, ImportExpression, ImportOrExportKind, NewExpression, Program,
    SimpleAssignmentTarget, Statement, StaticMemberExpression, TSClassImplements,
    TSImportEqualsDeclaration, TSInterfaceDeclaration, TSModuleReference, TSType, UnaryExpression,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What a tracked local name of one module holds.
#[derive(Clone)]
enum AliasBinding {
    /// An import of `imported` from `specifier`; `None` is the namespace.
    Import {
        specifier: String,
        imported: Option<String>,
    },
    /// A top-level `const` alias of this module's own class.
    Local { class: String },
}

/// How a module uses a chain of plain member reads from a tracked name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum AliasUseKind {
    /// Constructed, `instanceof` or `extends`: the value is only used as a
    /// class.
    Construct,
    /// Read or called, as written.
    Read,
    /// Assigned, updated or deleted.
    Write,
}

/// One use: `chain[0]` is the local name, the rest are member names.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct AliasUse {
    chain: Vec<String>,
    kind: AliasUseKind,
}

/// The alias-relevant facts of one module.
#[derive(Default)]
struct ModuleAliasUses {
    bindings: HashMap<String, AliasBinding>,
    uses: BTreeSet<AliasUse>,
    /// Specifiers whose whole module value is taken (`require`, `import()`).
    loads: BTreeSet<String>,
    calls_eval: bool,
    /// The module can walk from an instance to its prototype, so constructing
    /// the class is no longer harmless.
    reaches_prototypes: bool,
}

/// Whether `source` spells a way from an instance to its class's prototype.
fn may_reach_prototypes(source: &str) -> bool {
    ["getPrototypeOf", "__proto__", ".constructor"]
        .iter()
        .any(|spelling| source.contains(spelling))
}

impl ModuleAliasUses {
    /// The kind a use counts as in this module.
    fn kind(&self, kind: AliasUseKind) -> AliasUseKind {
        match kind {
            AliasUseKind::Construct if self.reaches_prototypes => AliasUseKind::Read,
            kind => kind,
        }
    }
}

/// Members whose read can hand out or replace what the class holds.
fn exposes_class_internals(member: &str) -> bool {
    matches!(member, "prototype" | "constructor" | "valueOf") || member.starts_with("__")
}

/// Whether a use of a class value, with `members` read after it, may replace
/// one of the class's members.
fn use_may_replace_member(members: &[String], kind: AliasUseKind) -> bool {
    match members.first() {
        None => kind != AliasUseKind::Construct,
        Some(member) => {
            exposes_class_internals(member) || (members.len() == 1 && kind == AliasUseKind::Write)
        }
    }
}

/// The classes among `classes` whose members `program` itself may replace,
/// through the class's own name or a `const` alias of it, or with `eval`.
pub(crate) fn classes_the_module_may_patch<'a>(
    program: &Program<'a>,
    classes: impl IntoIterator<Item = &'a String> + Clone,
) -> HashSet<String> {
    let mut reader = Reader::default();
    for statement in &program.body {
        reader.bind(statement);
    }
    for class in classes.clone() {
        reader.facts.bindings.insert(
            class.clone(),
            AliasBinding::Local {
                class: class.clone(),
            },
        );
    }
    reader.visit_program(program);
    if reader.facts.calls_eval {
        return classes.into_iter().cloned().collect();
    }
    let facts = reader.facts;
    facts
        .uses
        .iter()
        .filter_map(|used| {
            let (name, members) = used.chain.split_first()?;
            match facts.bindings.get(name)? {
                AliasBinding::Local { class } if use_may_replace_member(members, used.kind) => {
                    Some(class.clone())
                }
                _ => None,
            }
        })
        .collect()
}

/// Read the alias uses of each source in `files`. A source that cannot be
/// parsed contributes nothing: the runner cannot load it either.
fn alias_uses(files: &[(PathBuf, &String)]) -> Vec<ModuleAliasUses> {
    map_in_parallel(files, workers(), |(file, source)| module_uses(file, source))
}

fn module_uses(file: &Path, source: &str) -> ModuleAliasUses {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return ModuleAliasUses::default();
        }
        let mut reader = Reader::default();
        for statement in &ret.program.body {
            reader.bind(statement);
        }
        reader.visit_program(&ret.program);
        reader.facts.reaches_prototypes = may_reach_prototypes(source);
        reader.facts
    })
    .unwrap_or_default()
}

/// Whether `specifier`, which resolves to no workspace module, still spells
/// `module` the way a path alias does (`@/box`, `~/lib/box`).
fn may_spell_module(specifier: &str, module: &str) -> bool {
    if is_relative_specifier(specifier) {
        return false;
    }
    let stem = |path: &str| {
        let path = normalized_path(Path::new(path));
        let path = path.strip_suffix("/index").unwrap_or(&path);
        let last = path.rsplit('/').next().unwrap_or(path);
        last.split('.').next().unwrap_or(last).to_string()
    };
    specifier.contains('/') && stem(specifier) == stem(module)
}

#[derive(Default)]
struct Reader {
    facts: ModuleAliasUses,
}

impl Reader {
    /// Record the names a top-level statement binds to an import or to an
    /// alias of another name.
    fn bind(&mut self, statement: &Statement<'_>) {
        let variables = match statement {
            Statement::ImportDeclaration(import) => {
                if import.import_kind == ImportOrExportKind::Type {
                    return;
                }
                for specifier in import.specifiers.iter().flatten() {
                    let (local, imported) = match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                            if specifier.import_kind == ImportOrExportKind::Type {
                                continue;
                            }
                            (
                                specifier.local.name.as_str(),
                                Some(specifier.imported.name().to_string()),
                            )
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                            (specifier.local.name.as_str(), Some("default".to_string()))
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                            (specifier.local.name.as_str(), None)
                        }
                    };
                    self.facts.bindings.insert(
                        local.to_string(),
                        AliasBinding::Import {
                            specifier: import.source.value.to_string(),
                            imported,
                        },
                    );
                }
                return;
            }
            Statement::VariableDeclaration(variables) => variables,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(variables)) => variables,
                _ => return,
            },
            _ => return,
        };
        if variables.kind != VariableDeclarationKind::Const {
            return;
        }
        for declarator in &variables.declarations {
            if let Some(alias) = declarator.id.get_binding_identifier()
                && let Some(Expression::Identifier(class)) =
                    declarator.init.as_ref().map(unwrap_type_wrappers)
            {
                self.facts.bindings.insert(
                    alias.name.to_string(),
                    AliasBinding::Local {
                        class: class.name.to_string(),
                    },
                );
            }
        }
    }

    /// `name.a.b` over a tracked name, or `None`.
    fn chain(&self, expression: &Expression<'_>) -> Option<Vec<String>> {
        match expression {
            Expression::Identifier(name) => self.name_chain(name),
            Expression::StaticMemberExpression(member) => self.member_chain(member),
            _ => None,
        }
    }

    fn name_chain(&self, name: &IdentifierReference<'_>) -> Option<Vec<String>> {
        let name = name.name.as_str();
        self.facts
            .bindings
            .contains_key(name)
            .then(|| vec![name.to_string()])
    }

    fn member_chain(&self, member: &StaticMemberExpression<'_>) -> Option<Vec<String>> {
        let mut chain = self.chain(&member.object)?;
        chain.push(member.property.name.to_string());
        Some(chain)
    }

    fn record(&mut self, chain: Vec<String>, kind: AliasUseKind) {
        self.facts.uses.insert(AliasUse { chain, kind });
    }

    /// Record `expression` as used with `kind` when it is a tracked chain;
    /// otherwise walk it.
    fn used<'a>(&mut self, expression: &Expression<'a>, kind: AliasUseKind) {
        match self.chain(expression) {
            Some(chain) => self.record(chain, kind),
            None => self.visit_expression(expression),
        }
    }

    fn load(&mut self, specifier: &Expression<'_>) {
        match specifier {
            Expression::StringLiteral(literal) => {
                self.facts.loads.insert(literal.value.to_string());
            }
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
                if let Some(quasi) = template.quasis.first() {
                    self.facts.loads.insert(quasi.value.raw.to_string());
                }
            }
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for Reader {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if let Some(chain) = self.name_chain(name) {
            self.record(chain, AliasUseKind::Read);
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        match self.member_chain(member) {
            Some(chain) => self.record(chain, AliasUseKind::Read),
            None => walk::walk_static_member_expression(self, member),
        }
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::StaticMemberExpression(member) = target
            && let Some(chain) = self.member_chain(member)
        {
            self.record(chain, AliasUseKind::Write);
            return;
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator.as_str() == "delete" {
            self.used(&unary.argument, AliasUseKind::Write);
        } else {
            walk::walk_unary_expression(self, unary);
        }
    }

    fn visit_new_expression(&mut self, expression: &NewExpression<'a>) {
        self.used(&expression.callee, AliasUseKind::Construct);
        for argument in &expression.arguments {
            self.visit_argument(argument);
        }
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        if binary.operator.as_str() == "instanceof" {
            self.visit_expression(&binary.left);
            self.used(&binary.right, AliasUseKind::Construct);
        } else {
            walk::walk_binary_expression(self, binary);
        }
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(superclass) = &class.super_class {
            self.used(superclass, AliasUseKind::Construct);
        }
        self.visit_decorators(&class.decorators);
        self.visit_class_body(&class.body);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &call.callee {
            if callee.name == "eval" {
                self.facts.calls_eval = true;
            }
            if callee.name == "require"
                && let Some(argument) = call.arguments.first().and_then(Argument::as_expression)
            {
                self.load(argument);
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.load(&import.source);
        walk::walk_import_expression(self, import);
    }

    fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(reference) = &import.module_reference {
            self.facts
                .loads
                .insert(reference.expression.value.to_string());
        }
    }

    /// An export list forwards the binding; its consumers are read in turn.
    fn visit_export_specifier(&mut self, _: &ExportSpecifier<'a>) {}

    /// `export default Box;` exports a module's own alias. Over an import it
    /// is a use: no edge follows it to the next consumer.
    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let ExportDefaultDeclarationKind::Identifier(name) = &export.declaration
            && matches!(
                self.facts.bindings.get(name.name.as_str()),
                Some(AliasBinding::Local { .. })
            )
        {
            return;
        }
        walk::walk_export_default_declaration(self, export);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_class_implements(&mut self, _: &TSClassImplements<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
}

impl ReExportIndex {
    /// Find the aliased classes of the changed files that some loaded module
    /// may patch through an alias (see the module docs). No alias of such a
    /// class is followed. Parses nothing when no changed class is aliased.
    pub(crate) fn index_misused_class_aliases(
        &mut self,
        sources: &HashMap<PathBuf, String>,
        tests: &[TypeScriptTest],
        classes: &ExportedClasses,
        changed_paths: &[String],
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) {
        let candidates = self.class_alias_candidates(classes, changed_paths);
        if candidates.is_empty() {
            return;
        }
        let test_files: HashSet<String> = tests
            .iter()
            .map(|test| normalized_path(&test.file))
            .collect();
        let mut files: Vec<(PathBuf, &String)> = sources
            .iter()
            .filter(|(path, source)| {
                !test_files.contains(&normalized_path(path))
                    && (candidates.contains_key(&normalized_module_path(path))
                        || ["import", "require", "from"]
                            .iter()
                            .any(|word| source.contains(word)))
            })
            .map(|(path, source)| (path.clone(), source))
            .collect();
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let mut misused = HashSet::new();
        for ((file, _), facts) in files.iter().zip(alias_uses(&files)) {
            let search = AliasSearch {
                index: self,
                classes,
                candidates: &candidates,
                file,
                alias_map,
                workspace_root,
            };
            search.collect(&facts, &mut misused);
        }
        self.misused_class_aliases = misused;
    }

    /// `module -> class -> alias export names` for each class a changed file
    /// declares and also publishes under a value alias or a renamed export.
    fn class_alias_candidates(
        &self,
        classes: &ExportedClasses,
        changed_paths: &[String],
    ) -> Candidates {
        let changed: HashSet<String> = changed_paths
            .iter()
            .map(|path| normalized_module_path(Path::new(path)))
            .collect();
        let values = self
            .value_aliases
            .iter()
            .map(|((module, exported), class)| (module, exported, class));
        let renames = self
            .entries
            .iter()
            .filter(|((module, exported), (class, source))| module == source && exported != class)
            .map(|((module, exported), (class, _))| (module, exported, class));
        let mut candidates = Candidates::new();
        for (module, exported, class) in values.chain(renames) {
            if changed.contains(module) && classes.named.contains(&(module.clone(), class.clone()))
            {
                candidates
                    .entry(module.clone())
                    .or_default()
                    .entry(class.clone())
                    .or_default()
                    .insert(exported.clone());
            }
        }
        candidates
    }
}

type Candidates = HashMap<String, HashMap<String, HashSet<String>>>;

/// What an exported name of a module stands for.
enum AliasTarget {
    /// Another module's namespace (`export * as ns from`).
    Namespace(String),
    /// A candidate class under a name other than its own.
    Alias((String, String)),
    Other,
}

/// The uses of one module, resolved through the export graph.
struct AliasSearch<'a> {
    index: &'a ReExportIndex,
    classes: &'a ExportedClasses,
    candidates: &'a Candidates,
    file: &'a Path,
    alias_map: Option<&'a TsAliasMap>,
    workspace_root: Option<&'a Path>,
}

impl AliasSearch<'_> {
    fn collect(&self, facts: &ModuleAliasUses, misused: &mut HashSet<(String, String)>) {
        let own = normalized_module_path(self.file);
        for used in &facts.uses {
            let Some((name, members)) = used.chain.split_first() else {
                continue;
            };
            let kind = facts.kind(used.kind);
            match facts.bindings.get(name) {
                Some(AliasBinding::Local { class }) => {
                    if self.is_candidate(&own, class) && use_may_replace_member(members, kind) {
                        misused.insert((own.clone(), class.clone()));
                    }
                }
                Some(AliasBinding::Import {
                    specifier,
                    imported,
                }) => self.follow(specifier, imported.as_deref(), members, kind, misused),
                None => {}
            }
        }
        for specifier in &facts.loads {
            self.follow(specifier, None, &[], AliasUseKind::Read, misused);
        }
        // `eval` can write any name in scope.
        if facts.calls_eval {
            for class in self
                .candidates
                .get(&own)
                .into_iter()
                .flat_map(HashMap::keys)
            {
                misused.insert((own.clone(), class.clone()));
            }
            for binding in facts.bindings.values() {
                if let AliasBinding::Import {
                    specifier,
                    imported,
                } = binding
                {
                    self.follow(
                        specifier,
                        imported.as_deref(),
                        &[],
                        AliasUseKind::Read,
                        misused,
                    );
                }
            }
        }
    }

    fn is_candidate(&self, module: &str, class: &str) -> bool {
        self.candidates
            .get(module)
            .is_some_and(|classes| classes.contains_key(class))
    }

    /// Follow `imported` from `specifier` (`None`: the namespace), then
    /// `members`, to the value used.
    fn follow(
        &self,
        specifier: &str,
        imported: Option<&str>,
        members: &[String],
        kind: AliasUseKind,
        misused: &mut HashSet<(String, String)>,
    ) {
        let resolved = normalized_relative_import_module(
            self.file,
            specifier,
            self.alias_map,
            self.workspace_root,
        )
        .map(|module| self.index.canonical_module(&module))
        .filter(|module| self.index.modules.contains(module));
        let mut names = imported
            .into_iter()
            .chain(members.iter().map(String::as_str));
        let Some(mut module) = resolved else {
            // A path alias nothing resolves still names the declaring file.
            for (declaring, classes) in self.candidates {
                if !may_spell_module(specifier, declaring) {
                    continue;
                }
                let name = names.clone().next();
                for (class, aliases) in classes {
                    if name.is_none_or(|name| aliases.contains(name)) {
                        misused.insert((declaring.clone(), class.clone()));
                    }
                }
            }
            return;
        };
        loop {
            let Some(name) = names.next() else {
                // The bare namespace object is used.
                if kind != AliasUseKind::Construct {
                    self.escape(module, misused);
                }
                return;
            };
            match self.target(&module, name) {
                AliasTarget::Namespace(next) => module = next,
                AliasTarget::Alias(class) => {
                    let rest: Vec<String> = names.map(str::to_string).collect();
                    if use_may_replace_member(&rest, kind) {
                        misused.insert(class);
                    }
                    return;
                }
                AliasTarget::Other => return,
            }
        }
    }

    fn target(&self, module: &str, name: &str) -> AliasTarget {
        let index = self.index;
        let namespace = |module: &str, name: &str| {
            index
                .namespace_exports
                .get(&(module.to_string(), name.to_string()))
                .map(|source| AliasTarget::Namespace(index.canonical_module(source)))
        };
        if let Some(target) = namespace(module, name) {
            return target;
        }
        let ExportResolution::Found(module, binding) = index.resolve_export_binding(
            module,
            name,
            0,
            &mut Vec::new(),
            &|_| false,
            super::ExportLookup::Owner,
        ) else {
            return AliasTarget::Other;
        };
        if let Some(target) = namespace(&module, &binding) {
            return target;
        }
        let key = (module, binding);
        let class = match index.value_aliases.get(&key) {
            Some(class) => class.clone(),
            None if key.1 == "default" => match self.classes.default_modules.get(&key.0) {
                Some(class) => class.clone(),
                None => return AliasTarget::Other,
            },
            None => key.1,
        };
        if class != name && self.is_candidate(&key.0, &class) {
            AliasTarget::Alias((key.0, class))
        } else {
            AliasTarget::Other
        }
    }

    /// Every alias reachable through `module`'s namespace object is used as a
    /// value nobody follows.
    fn escape(&self, module: String, misused: &mut HashSet<(String, String)>) {
        let index = self.index;
        let mut pending = vec![module];
        let mut visited = HashSet::new();
        while let Some(module) = pending.pop() {
            if !visited.insert(module.clone()) {
                continue;
            }
            let namespaces = index
                .namespace_exports
                .keys()
                .filter(|(at, _)| *at == module)
                .map(|(_, name)| name.as_str());
            let aliases = index
                .value_aliases
                .keys()
                .filter(|(at, _)| *at == module)
                .map(|(_, name)| name.as_str());
            let names: HashSet<&str> = index
                .enum_exported_names(&module)
                .into_iter()
                .chain(namespaces)
                .chain(aliases)
                .collect();
            for name in names {
                match self.target(&module, name) {
                    AliasTarget::Namespace(next) => pending.push(next),
                    AliasTarget::Alias(class) => {
                        misused.insert(class);
                    }
                    AliasTarget::Other => {}
                }
            }
        }
    }
}
