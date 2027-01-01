//! Whether a class published under a value alias may be patched through that
//! alias (#20687, RIPR-SPEC-0243).
//!
//! The patch scans key on the class's own name, so `export const Box =
//! BoxImpl; (Box as any).of = fake;` is invisible to them. Rather than teach
//! every scan every alias name, a class loses its alias mapping when a loaded
//! module replaces a member through an alias (casts, `!`, parentheses and
//! `satisfies` aside):
//!
//! - an assignment, update or `delete` whose target is a member of the alias
//!   or of its `prototype`;
//! - `Object.assign`, `Object.defineProperty`, `Object.defineProperties`,
//!   `Object.setPrototypeOf` or their `Reflect` forms (`set`,
//!   `defineProperty`, `deleteProperty`, `setPrototypeOf`) with the alias or
//!   its `prototype` as the first argument;
//! - the same writes through a second name the module gives the alias, its
//!   `prototype` or a namespace holding it (`const P = Box.prototype`,
//!   `const { prototype } = Box`, `const m = await import('./box')`);
//! - a spy or stub call ([`REPLACEMENT_CALLS`]) whose first argument is the
//!   alias or its `prototype`, or a namespace and whose second names the
//!   alias (`vi.spyOn(m, 'Box')`);
//! - `eval` in the declaring module or in a module that imports the alias.
//!
//! Reading a member, constructing, holding the class in an object or array,
//! passing it as an argument and loading its module replace nothing. A write
//! made by a function the alias is passed to, or through an object or array
//! that holds it, is not seen.
//!
//! Where an import cannot be traced (a bundler alias, a package name, a
//! barrel over one), the write is judged by name, as the loaded-module scan
//! judges a binding it cannot follow: the local binding, the imported name or
//! a member read on the way that names the class refuses the reach.
//!
//! The refusal covers only the reach this mapping adds: an import that already
//! resolved to the class without it (a re-export barrel over `export const` or
//! a renaming export list) still does. A `*.test.*` or `*.spec.*` file that
//! registers tests and that no source spells the name of is left to the
//! in-file replacement scans; every other file is read here.

use super::super::fact_prefetch::{map_in_parallel, workers};
use super::super::method_replacement_guard::REPLACEMENT_CALLS;
use super::super::module_entries::unwrap_type_wrappers;
use super::super::parse::parse_on_worker;
use super::super::paths::normalized_path;
use super::super::source_type_for;
use super::super::tsconfig::TsAliasMap;
use super::super::types::TypeScriptTest;
use super::{
    ExportResolution, ExportedClasses, ReExportIndex, normalized_module_path,
    normalized_relative_import_module,
};
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression, Declaration,
    ExportDefaultDeclaration, Expression, ImportDeclarationSpecifier, ImportOrExportKind, Program,
    SimpleAssignmentTarget, Statement, TSImportEqualsDeclaration, TSModuleReference,
    UnaryExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The chain segment for an instance: `new Box()`.
const INSTANCE: &str = "#new";
/// The chain segment for a computed member whose key is not a literal.
const ANY_MEMBER: &str = "*";
/// Longest chain followed; a longer one names no alias.
const CHAIN_LIMIT: usize = 8;
/// Most values one second name is followed to, so that a common local name in
/// a large module stays cheap.
const HELD_LIMIT: usize = 8;

/// A name and the members read from it: `["m", "Box", "prototype"]`.
type Chain = Vec<String>;

/// What an expression may hold: a chain, and whether its root is a second
/// name (an import or a local bound from another chain) rather than a name the
/// module declares itself.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Held {
    chain: Chain,
    aliased: bool,
}

/// An import of `imported` from `specifier`; `None` is the namespace.
struct ModuleImport {
    specifier: String,
    imported: Option<String>,
}

/// The alias-relevant facts of one module.
#[derive(Default)]
struct ModuleAliasUses {
    /// Import bindings, and one namespace entry per `require` or `import()`.
    imports: HashMap<String, ModuleImport>,
    /// Local names bound from another chain.
    second_names: HashMap<String, BTreeSet<Held>>,
    /// Values a member of which the module replaces, through a second name.
    replaced: BTreeSet<Chain>,
    /// What `export default` forwards when it names a second name.
    default_export: Vec<Held>,
    calls_eval: bool,
}

/// Cancel the steps that lead back to a value: an instance's `constructor` is
/// its class, its `__proto__` the class's `prototype`.
fn normalized(members: &[String]) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for member in members {
        match (out.last().copied(), member.as_str()) {
            (Some(INSTANCE), "constructor") | (Some("prototype"), "constructor") => {
                out.pop();
            }
            (Some(INSTANCE), "__proto__") => {
                out.pop();
                out.push("prototype");
            }
            (_, member) => out.push(member),
        }
    }
    out
}

/// Whether replacing a member of the value `members` leads to from a class
/// replaces one of the class's members.
fn replaces_class_member(members: &[String]) -> bool {
    matches!(
        normalized(members).as_slice(),
        [] | ["prototype"] | [ANY_MEMBER]
    )
}

/// The classes among `classes` whose members `program` itself may replace,
/// through the class's own name or a second name of it, or with `eval`.
pub(crate) fn classes_the_module_may_patch<'a>(
    program: &Program<'a>,
    classes: impl IntoIterator<Item = &'a String> + Clone,
) -> HashSet<String> {
    let mut reader = Reader::default();
    for class in classes.clone() {
        reader.declared.insert(class.clone());
        reader.name(
            class,
            [Held {
                chain: vec![class.clone()],
                aliased: true,
            }],
        );
    }
    reader.read(program);
    if reader.facts.calls_eval {
        return classes.into_iter().cloned().collect();
    }
    reader
        .facts
        .replaced
        .iter()
        .filter_map(|chain| {
            let (name, members) = chain.split_first()?;
            replaces_class_member(members).then(|| name.clone())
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
        reader.read(&ret.program);
        reader.facts
    })
    .unwrap_or_default()
}

/// The `x.test` or `x.spec` name the runner would collect `path` by; `None`
/// for a helper or setup file that happens to register tests.
fn runner_test_name(path: &Path) -> Option<&str> {
    let name = path.file_stem()?.to_str()?;
    (name.ends_with(".test") || name.ends_with(".spec")).then_some(name)
}

/// Every `x.test` and `x.spec` some source spells, as an import of that file
/// would (`./x.test`, `@suite/x.spec.js`).
fn mentioned_test_names(sources: &HashMap<PathBuf, String>) -> HashSet<&str> {
    let mut names = HashSet::new();
    let ends_name = |c: char| matches!(c, '/' | '\'' | '"' | '`') || c.is_whitespace();
    for source in sources.values() {
        for suffix in [".test", ".spec"] {
            for (at, _) in source.match_indices(suffix) {
                let start = source[..at]
                    .char_indices()
                    .rev()
                    .find(|(_, c)| ends_name(*c))
                    .map_or(0, |(found, c)| found + c.len_utf8());
                names.insert(&source[start..at + suffix.len()]);
            }
        }
    }
    names
}

#[derive(Default)]
struct Reader {
    facts: ModuleAliasUses,
    /// The module's own top-level classes and `const`s. A second name is
    /// followed only from one of these or from an import.
    declared: HashSet<String>,
}

impl Reader {
    /// Visit twice, so a write above the declaration of its second name is
    /// still seen.
    fn read<'a>(&mut self, program: &Program<'a>) {
        for statement in &program.body {
            self.bind_imports(statement);
            self.declare(statement);
        }
        self.visit_program(program);
        self.visit_program(program);
    }

    fn declare(&mut self, statement: &Statement<'_>) {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            _ => statement.as_declaration(),
        };
        match declaration {
            Some(Declaration::ClassDeclaration(class)) => {
                if let Some(id) = &class.id {
                    self.declared.insert(id.name.to_string());
                }
            }
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    if let Some(id) = declarator.id.get_binding_identifier() {
                        self.declared.insert(id.name.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    fn bind_imports(&mut self, statement: &Statement<'_>) {
        let Statement::ImportDeclaration(import) = statement else {
            return;
        };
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
            self.facts.imports.insert(
                local.to_string(),
                ModuleImport {
                    specifier: import.source.value.to_string(),
                    imported,
                },
            );
        }
    }

    fn name(&mut self, local: &str, held: impl IntoIterator<Item = Held>) {
        let (declared, imports) = (&self.declared, &self.facts.imports);
        let mut held = held
            .into_iter()
            .filter(|held| {
                held.chain
                    .first()
                    .is_some_and(|root| declared.contains(root) || imports.contains_key(root))
            })
            .map(|held| Held {
                aliased: true,
                ..held
            })
            .peekable();
        if held.peek().is_some() {
            let names = self
                .facts
                .second_names
                .entry(local.to_string())
                .or_default();
            for held in held {
                if names.len() >= HELD_LIMIT {
                    break;
                }
                names.insert(held);
            }
        }
    }

    /// Name the values `pattern` takes out of `held`.
    fn name_pattern(&mut self, pattern: &BindingPattern<'_>, held: &[Held]) {
        match pattern {
            BindingPattern::BindingIdentifier(local) => {
                self.name(local.name.as_str(), held.iter().cloned());
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    if let Some(key) = property.key.static_name() {
                        self.name_pattern(&property.value, &read_member(held, &key));
                    }
                }
            }
            BindingPattern::AssignmentPattern(assignment) => {
                self.name_pattern(&assignment.left, held);
            }
            BindingPattern::ArrayPattern(_) => {}
        }
    }

    /// The namespace of the module `specifier` names.
    fn load(&mut self, specifier: &Expression<'_>) -> Vec<Held> {
        let specifier = match specifier {
            Expression::StringLiteral(literal) => literal.value.to_string(),
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
                match template.quasis.first() {
                    Some(quasi) => quasi.value.raw.to_string(),
                    None => return Vec::new(),
                }
            }
            _ => return Vec::new(),
        };
        let name = format!("#load {specifier}");
        self.facts.imports.insert(
            name.clone(),
            ModuleImport {
                specifier,
                imported: None,
            },
        );
        vec![Held {
            chain: vec![name],
            aliased: true,
        }]
    }

    /// What `expression` may hold.
    fn held(&mut self, expression: &Expression<'_>) -> Vec<Held> {
        match unwrap_type_wrappers(expression) {
            Expression::TSTypeAssertion(inner) => self.held(&inner.expression),
            Expression::TSInstantiationExpression(inner) => self.held(&inner.expression),
            Expression::Identifier(name) => {
                let name = name.name.as_str();
                let bare = |aliased| Held {
                    chain: vec![name.to_string()],
                    aliased,
                };
                if self.facts.imports.contains_key(name) {
                    return vec![bare(true)];
                }
                match self.facts.second_names.get(name) {
                    Some(held) => held.iter().cloned().collect(),
                    None => vec![bare(false)],
                }
            }
            Expression::StaticMemberExpression(member) => {
                let object = self.held(&member.object);
                read_member(&object, member.property.name.as_str())
            }
            Expression::ComputedMemberExpression(member) => {
                let key = match &member.expression {
                    Expression::StringLiteral(literal) => literal.value.to_string(),
                    _ => ANY_MEMBER.to_string(),
                };
                let object = self.held(&member.object);
                read_member(&object, &key)
            }
            Expression::ChainExpression(chain) => match chain.expression.as_member_expression() {
                Some(member) => {
                    let key = member.static_property_name().unwrap_or(ANY_MEMBER);
                    let object = self.held(member.object());
                    read_member(&object, key)
                }
                None => Vec::new(),
            },
            Expression::NewExpression(new) => {
                let class = self.held(&new.callee);
                read_member(&class, INSTANCE)
            }
            Expression::CallExpression(call) => self.held_by_call(call),
            Expression::ImportExpression(import) => self.load(&import.source),
            Expression::AwaitExpression(awaited) => self.held(&awaited.argument),
            Expression::AssignmentExpression(assignment) => self.held(&assignment.right),
            Expression::SequenceExpression(sequence) => match sequence.expressions.last() {
                Some(last) => self.held(last),
                None => Vec::new(),
            },
            Expression::ConditionalExpression(conditional) => {
                let mut held = self.held(&conditional.consequent);
                held.extend(self.held(&conditional.alternate));
                held
            }
            Expression::LogicalExpression(logical) => {
                let mut held = self.held(&logical.left);
                held.extend(self.held(&logical.right));
                held
            }
            _ => Vec::new(),
        }
    }

    /// `require('./box')`, or `Object.getPrototypeOf(new Box())`.
    fn held_by_call(&mut self, call: &CallExpression<'_>) -> Vec<Held> {
        let Some(first) = call.arguments.first().and_then(Argument::as_expression) else {
            return Vec::new();
        };
        match &call.callee {
            Expression::Identifier(callee) if callee.name == "require" => self.load(first),
            callee if global_method(callee) == Some("getPrototypeOf") => {
                let mut held = self.held(first);
                held.retain(|held| held.chain.last().is_some_and(|last| last == INSTANCE));
                for held in &mut held {
                    held.chain.pop();
                    held.chain.push("prototype".to_string());
                }
                held
            }
            _ => Vec::new(),
        }
    }

    /// Record that a member of what `object` holds is replaced.
    fn replace(&mut self, object: &Expression<'_>) {
        for held in self.held(object) {
            if held.aliased {
                self.facts.replaced.insert(held.chain);
            }
        }
    }

    /// `vi.spyOn(Box, 'twice')` replaces a member of `Box`; `vi.spyOn(m,
    /// 'Box')` replaces the export itself.
    fn replace_by_call(&mut self, call: &CallExpression<'_>) {
        let Some(first) = call.arguments.first().and_then(Argument::as_expression) else {
            return;
        };
        if !is_replacement_call(call) {
            return;
        }
        let key = match call.arguments.get(1).and_then(Argument::as_expression) {
            Some(Expression::StringLiteral(key)) => Some(key.value.to_string()),
            _ => None,
        };
        for held in self.held(first) {
            if !held.aliased {
                continue;
            }
            if let Some(key) = &key {
                let mut export = held.chain.clone();
                export.push(key.clone());
                self.facts.replaced.insert(export);
            }
            self.facts.replaced.insert(held.chain);
        }
    }

    /// `import('./box').then(({ Box }) => ..)` names the namespace's values.
    fn name_loaded(&mut self, call: &CallExpression<'_>) {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return;
        };
        if member.property.name != "then"
            || !matches!(
                unwrap_type_wrappers(&member.object),
                Expression::ImportExpression(_)
            )
        {
            return;
        }
        let parameters = match call.arguments.first().and_then(Argument::as_expression) {
            Some(Expression::ArrowFunctionExpression(arrow)) => &arrow.params,
            Some(Expression::FunctionExpression(function)) => &function.params,
            _ => return,
        };
        if let Some(parameter) = parameters.items.first() {
            let held = self.held(&member.object);
            self.name_pattern(&parameter.pattern, &held);
        }
    }
}

/// `held` with `member` read from each value.
fn read_member(held: &[Held], member: &str) -> Vec<Held> {
    held.iter()
        .filter(|held| held.chain.len() < CHAIN_LIMIT)
        .map(|held| {
            let mut held = held.clone();
            held.chain.push(member.to_string());
            held
        })
        .collect()
}

/// The method `Object.<name>` or `Reflect.<name>` spells.
fn global_method<'a>(callee: &Expression<'a>) -> Option<&'a str> {
    let Expression::StaticMemberExpression(member) = callee else {
        return None;
    };
    let Expression::Identifier(object) = unwrap_type_wrappers(&member.object) else {
        return None;
    };
    matches!(object.name.as_str(), "Object" | "Reflect").then(|| member.property.name.as_str())
}

/// Whether `call` spies on or stubs a member of its first argument. The
/// receiver and argument-count filters are the loaded-module scan's: `method`
/// only on a `mock`, and `replace` only with a third argument.
fn is_replacement_call(call: &CallExpression<'_>) -> bool {
    let (callee, receiver) = match unwrap_type_wrappers(&call.callee) {
        Expression::Identifier(callee) => (callee.name.as_str(), None),
        Expression::StaticMemberExpression(member) => (
            member.property.name.as_str(),
            match unwrap_type_wrappers(&member.object) {
                Expression::Identifier(object) => Some(object.name.as_str()),
                // `t.mock.method(..)`
                Expression::StaticMemberExpression(object) => Some(object.property.name.as_str()),
                _ => None,
            },
        ),
        _ => return false,
    };
    match callee {
        "method" => receiver == Some("mock"),
        "replace" => call.arguments.len() >= 3,
        _ => REPLACEMENT_CALLS.contains(&callee),
    }
}

/// The object whose member `target` writes.
fn written_object<'a>(target: &'a SimpleAssignmentTarget<'a>) -> Option<&'a Expression<'a>> {
    if let Some(member) = target.as_member_expression() {
        return Some(member.object());
    }
    let member = unwrap_type_wrappers(target.get_expression()?).as_member_expression()?;
    Some(member.object())
}

impl<'a> Visit<'a> for Reader {
    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let Some(expression) = export.declaration.as_expression() {
            let mut held = self.held(expression);
            held.retain(|held| held.aliased);
            self.facts.default_export = held;
        }
        walk::walk_export_default_declaration(self, export);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let held = self.held(init);
            self.name_pattern(&declarator.id, &held);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(local) = &assignment.left {
            let held = self.held(&assignment.right);
            self.name(local.name.as_str(), held);
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let Some(object) = written_object(target) {
            self.replace(object);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator.as_str() == "delete"
            && let Some(member) = unwrap_type_wrappers(&unary.argument).as_member_expression()
        {
            self.replace(member.object());
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(callee) if callee.name == "eval") {
            self.facts.calls_eval = true;
        }
        if matches!(
            global_method(&call.callee),
            Some(
                "assign"
                    | "defineProperty"
                    | "defineProperties"
                    | "set"
                    | "deleteProperty"
                    | "setPrototypeOf"
            )
        ) && let Some(first) = call.arguments.first().and_then(Argument::as_expression)
        {
            self.replace(first);
        }
        self.replace_by_call(call);
        self.name_loaded(call);
        walk::walk_call_expression(self, call);
    }

    fn visit_ts_import_equals_declaration(&mut self, import: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(reference) = &import.module_reference {
            self.facts.imports.insert(
                import.id.name.to_string(),
                ModuleImport {
                    specifier: reference.expression.value.to_string(),
                    imported: None,
                },
            );
        }
    }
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
        // The in-file scans read a test file's own text only, so one that
        // another file may load is read here as well.
        let mentioned = mentioned_test_names(sources);
        let mut files: Vec<(PathBuf, &String)> = sources
            .iter()
            .filter(|(path, source)| {
                (!test_files.contains(&normalized_path(path))
                    || runner_test_name(path).is_none_or(|name| mentioned.contains(name)))
                    && (candidates.contains_key(&normalized_module_path(path))
                        || ["import", "require", "from"]
                            .iter()
                            .any(|word| source.contains(word)))
            })
            .map(|(path, source)| (path.clone(), source))
            .collect();
        files.sort_by(|left, right| left.0.cmp(&right.0));
        let facts = alias_uses(&files);
        let by_module: HashMap<String, (&Path, &ModuleAliasUses)> = files
            .iter()
            .zip(&facts)
            .map(|((file, _), facts)| (normalized_module_path(file), (file.as_path(), facts)))
            .collect();
        let names = binding_names(&candidates, &by_module);
        let mut misused = HashSet::new();
        for ((file, _), facts) in files.iter().zip(&facts) {
            let search = AliasSearch {
                by_module: &by_module,
                index: self,
                classes,
                candidates: &candidates,
                names: &names,
                file,
                alias_map,
                workspace_root,
            };
            search.collect(facts, &mut misused);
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

/// Every name a binding of one candidate class may go by: the class, its alias
/// exports and the declaring module's own second names (`const Box = BoxImpl;
/// export default Box`).
struct BindingNames {
    class: (String, String),
    names: HashSet<String>,
}

fn binding_names(
    candidates: &Candidates,
    by_module: &HashMap<String, (&Path, &ModuleAliasUses)>,
) -> Vec<BindingNames> {
    let mut out = Vec::new();
    for (module, classes) in candidates {
        for (class, aliases) in classes {
            let mut names = aliases.clone();
            names.remove("default");
            names.insert(class.clone());
            if let Some((_, facts)) = by_module.get(module) {
                let second = facts.second_names.iter().filter(|(_, held)| {
                    held.iter()
                        .any(|held| held.chain.len() == 1 && held.chain.first() == Some(class))
                });
                names.extend(second.map(|(name, _)| name.clone()));
            }
            out.push(BindingNames {
                class: (module.clone(), class.clone()),
                names,
            });
        }
    }
    out
}

/// What an exported name of a module stands for.
enum AliasTarget {
    /// Another module's namespace (`export * as ns from`).
    Namespace(String),
    /// A candidate class under a name other than its own.
    Alias((String, String)),
    Other,
}

/// The uses of one module, resolved through the export graph.
#[derive(Clone, Copy)]
struct AliasSearch<'a> {
    index: &'a ReExportIndex,
    classes: &'a ExportedClasses,
    candidates: &'a Candidates,
    names: &'a [BindingNames],
    by_module: &'a HashMap<String, (&'a Path, &'a ModuleAliasUses)>,
    file: &'a Path,
    alias_map: Option<&'a TsAliasMap>,
    workspace_root: Option<&'a Path>,
}

impl AliasSearch<'_> {
    fn collect(&self, facts: &ModuleAliasUses, misused: &mut HashSet<(String, String)>) {
        let own = normalized_module_path(self.file);
        for chain in &facts.replaced {
            let Some((name, members)) = chain.split_first() else {
                continue;
            };
            match facts.imports.get(name) {
                Some(import) => self.follow(name, import, members, 0, misused),
                None => {
                    if self.is_candidate(&own, name) && replaces_class_member(members) {
                        misused.insert((own.clone(), name.clone()));
                    }
                }
            }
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
            for (local, import) in &facts.imports {
                let members: &[String] = match import.imported {
                    Some(_) => &[],
                    None => &[ANY_MEMBER.to_string()],
                };
                self.follow(local, import, members, 0, misused);
            }
        }
    }

    fn is_candidate(&self, module: &str, class: &str) -> bool {
        self.candidates
            .get(module)
            .is_some_and(|classes| classes.contains_key(class))
    }

    /// Follow the binding `local` of `import`, then `members`, to the value a
    /// member of which is replaced; where that cannot be traced, judge the
    /// binding by name.
    fn follow(
        &self,
        local: &str,
        import: &ModuleImport,
        members: &[String],
        hops: usize,
        misused: &mut HashSet<(String, String)>,
    ) {
        let resolved = normalized_relative_import_module(
            self.file,
            &import.specifier,
            self.alias_map,
            self.workspace_root,
        )
        .map(|module| self.index.canonical_module(&module))
        .filter(|module| self.index.modules.contains(module));
        let names: Vec<&String> = import.imported.iter().chain(members).collect();
        if !resolved
            .as_deref()
            .zip(names.first())
            .is_some_and(|(module, name)| self.declared_apart(module, name))
        {
            self.by_name(local, import, members, misused);
        }
        let Some(mut module) = resolved else {
            return;
        };
        let mut names = names.into_iter();
        while let Some(name) = names.next() {
            if name == ANY_MEMBER {
                self.escape(module, misused);
                return;
            }
            match self.target(&module, name) {
                AliasTarget::Namespace(next) => module = next,
                AliasTarget::Alias(class) => {
                    let rest: Vec<String> = names.cloned().collect();
                    if replaces_class_member(&rest) {
                        misused.insert(class);
                    }
                    return;
                }
                AliasTarget::Other => {
                    if name == "default" {
                        let rest: Vec<String> = names.cloned().collect();
                        self.follow_default(&module, &rest, hops, misused);
                    }
                    return;
                }
            }
        }
    }

    /// Whether `module`'s export `name` is proven to be another value than a
    /// candidate's: the module it resolves to declares it and imports nothing.
    fn declared_apart(&self, module: &str, name: &str) -> bool {
        let ExportResolution::Found(module, binding) = self.index.resolve_export_binding(
            module,
            name,
            0,
            &mut Vec::new(),
            &|_| false,
            super::ExportLookup::Owner,
        ) else {
            return false;
        };
        !self.candidates.contains_key(&module)
            && self
                .index
                .local_exports
                .get(&module)
                .is_some_and(|names| names.contains(&binding))
            && self
                .by_module
                .get(&module)
                .is_none_or(|(_, facts)| facts.imports.is_empty())
    }

    /// Refuse each class one of whose names is the local binding, the
    /// imported name or a member read on the way to the replaced value. A
    /// computed member of a namespace may name any.
    fn by_name(
        &self,
        local: &str,
        import: &ModuleImport,
        members: &[String],
        misused: &mut HashSet<(String, String)>,
    ) {
        let imported = import.imported.as_deref().filter(|name| *name != "default");
        let whole = replaces_class_member(members);
        for candidate in self.names {
            let names = |name: &str| candidate.names.contains(name);
            let binding = whole && (names(local) || imported.is_some_and(names));
            let member = members.iter().enumerate().any(|(at, member)| {
                (names(member) || (member == ANY_MEMBER && import.imported.is_none()))
                    && members.get(at + 1..).is_some_and(replaces_class_member)
            });
            if binding || member {
                misused.insert(candidate.class.clone());
            }
        }
    }

    /// `import { Box } from './box'; export default Box;` hands the import
    /// on under a name the export index does not resolve.
    fn follow_default(
        &self,
        module: &str,
        members: &[String],
        hops: usize,
        misused: &mut HashSet<(String, String)>,
    ) {
        let Some((file, facts)) = self.by_module.get(module) else {
            return;
        };
        let search = AliasSearch { file, ..*self };
        for held in &facts.default_export {
            let Some((name, first)) = held.chain.split_first() else {
                continue;
            };
            if let Some(import) = facts.imports.get(name)
                && hops < CHAIN_LIMIT
            {
                let chain: Vec<String> = first.iter().chain(members).cloned().collect();
                search.follow(name, import, &chain, hops + 1, misused);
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

    /// Every alias reachable through `module`'s namespace object, for a
    /// computed key that may name any of them.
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
