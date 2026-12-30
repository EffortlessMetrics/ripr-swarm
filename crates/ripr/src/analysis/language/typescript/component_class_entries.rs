//! Methods of a React class component, reached by rendering the class (#20703).
//!
//! ```tsx
//! export class Greeting extends Component<Props> {
//!   render() { /* changed */ }
//! }
//! // test
//! render(<Greeting />)
//! ```
//!
//! No test calls `render` on the class: React does. This module gives every
//! method of an exported class component an entry named after the class, so a
//! test that renders `<Greeting />` relates to the changed method the way it
//! relates to a function component's caller.
//!
//! React runs the constructor, `getDerivedStateFromProps`, `render` and
//! `componentDidMount` on every mount. Any other method runs only when
//! something else happens (an update, an error, an event), which the syntax
//! does not settle, so its entry is a closure entry: reach through it is
//! never more than unknown. Neither kind is ever promoted to `exposed`.
//!
//! A test may also render something built from the class: `memo(Greeting)`,
//! `connect(...)(Greeting)`, a subclass, a component that renders it, in the
//! same module or in one that imports it ([`outbound_component_uses`]). Such
//! an export is a closure entry too, because what the wrapper does with the
//! class is not modeled.
//!
//! A class counts only when it is a top-level declaration, the only one of its
//! name, without decorators, that extends `Component` or `PureComponent` bound
//! by an import of React or Preact.

use super::module_entries::{References, export_entry};
use super::*;
use oxc_ast::ast::{
    BindingPattern, CallExpression, Class, ClassElement, Declaration, ExportDefaultDeclarationKind,
    Expression, Program, Statement, StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const COMPONENT_MODULES: &[&str] = &["react", "preact", "preact/compat"];
pub(super) const COMPONENT_BASES: &[&str] = &["Component", "PureComponent"];
pub(super) const MOUNT_METHODS: &[&str] =
    &["componentDidMount", "getDerivedStateFromProps", "render"];
/// Static methods React calls on the class itself.
const REACT_STATIC_METHODS: &[&str] = &["getDerivedStateFromError", "getDerivedStateFromProps"];

/// Add the exported names of each class component to its method owners.
pub(super) fn assign_component_class_entries(
    program: &Program<'_>,
    imports: &[TypeScriptImport],
    repeated_names: &BTreeSet<String>,
    owners: &mut [TypeScriptOwner],
) {
    let (components, exports) = component_class_exports(program, imports);
    if components.is_empty() {
        return;
    }
    let uses = DeclarationUses::of(program);
    let entries: BTreeMap<&str, Vec<TypeScriptModuleEntry>> = components
        .into_iter()
        .map(|class| {
            let direct = exports
                .get(class)
                .into_iter()
                .flatten()
                .map(|(name, default)| component_entry(name, *default, false));
            let built = uses
                .exports_using(class)
                .into_iter()
                .map(|(name, default)| component_entry(&name, default, true));
            (class, direct.chain(built).collect())
        })
        .collect();
    for owner in owners {
        let Some(entries) = owner
            .class_name
            .as_ref()
            .filter(|name| !repeated_names.contains(*name))
            .and_then(|name| entries.get(name.as_str()))
        else {
            continue;
        };
        let react_calls_it = match owner.owner_kind {
            OwnerKind::ClassMethod => REACT_STATIC_METHODS.contains(&owner.name.as_str()),
            _ => matches!(
                owner.method_kind,
                TypeScriptMethodKind::Ordinary
                    | TypeScriptMethodKind::Getter
                    | TypeScriptMethodKind::Setter
                    | TypeScriptMethodKind::Constructor
            ),
        };
        if owner.decorated || !react_calls_it {
            continue;
        }
        let every_mount = owner.method_kind == TypeScriptMethodKind::Constructor
            || MOUNT_METHODS.contains(&owner.name.as_str());
        owner
            .module_entries
            .extend(entries.iter().map(|entry| TypeScriptModuleEntry {
                closure: entry.closure || !every_mount,
                ..entry.clone()
            }));
        owner.module_entries.sort();
    }
}

/// An export a test renders to reach the class.
fn component_entry(name: &str, exported_as_default: bool, closure: bool) -> TypeScriptModuleEntry {
    TypeScriptModuleEntry {
        exported_as_default,
        instance_kind: TypeScriptInstanceKind::Component,
        hops: 1,
        closure,
        ..export_entry(name)
    }
}

/// The exports of this module built from a component it imports, one record
/// per import. Only the class component that the import turns out to bind
/// reads them (`ReExportIndex::cross_module_entries`). An import counts when it
/// is capitalized, as a component must be, in a file that can hold JSX or
/// imports React.
pub(super) fn outbound_component_uses(
    program: &Program<'_>,
    file: &Path,
    imports: &[TypeScriptImport],
) -> Vec<OutboundImportCall> {
    let holds_jsx = file
        .extension()
        .is_some_and(|extension| extension == "tsx" || extension == "jsx");
    let from_react =
        |import: &TypeScriptImport| COMPONENT_MODULES.contains(&import.source.as_str());
    if !holds_jsx && !imports.iter().any(from_react) {
        return Vec::new();
    }
    let candidates: Vec<&TypeScriptImport> = imports
        .iter()
        .filter(|import| {
            !import.namespace
                && import.imported.is_some()
                && import.local.starts_with(char::is_uppercase)
                && !from_react(import)
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let uses = DeclarationUses::of(program);
    candidates
        .into_iter()
        .filter_map(|import| {
            let entries: Vec<TypeScriptModuleEntry> = uses
                .exports_using(&import.local)
                .into_iter()
                .map(|(name, default)| component_entry(&name, default, true))
                .collect();
            (!entries.is_empty()).then(|| OutboundImportCall {
                value_read: false,
                receiver: Some(TypeScriptImportReceiver::Component),
                import: import.clone(),
                entries,
            })
        })
        .collect()
}

/// The names each top-level declaration's code uses, and what is exported.
#[derive(Default)]
struct DeclarationUses<'a> {
    declared: Vec<(&'a str, BTreeSet<&'a str>)>,
    /// The declarations that use each name.
    used_by: BTreeMap<&'a str, Vec<&'a str>>,
    /// `(local, exported, is the default export)`.
    exported: Vec<(&'a str, String, bool)>,
    /// Names used by `export default <expression>`.
    default_value: BTreeSet<&'a str>,
}

impl<'a> DeclarationUses<'a> {
    fn of(program: &'a Program<'a>) -> Self {
        let mut uses = Self::default();
        for statement in &program.body {
            match statement {
                Statement::ExportNamedDeclaration(export) => {
                    if let Some(declaration) = &export.declaration {
                        let from = uses.declared.len();
                        uses.declare(declaration);
                        for (name, _) in &uses.declared[from..] {
                            uses.exported.push((name, (*name).to_string(), false));
                        }
                    }
                    if export.source.is_none() {
                        for specifier in &export.specifiers {
                            let (Some(local), exported) =
                                (specifier.local.identifier_name(), specifier.exported.name())
                            else {
                                continue;
                            };
                            let default = exported == "default";
                            let name = if default {
                                local.as_str()
                            } else {
                                exported.as_str()
                            };
                            uses.exported
                                .push((local.as_str(), name.to_string(), default));
                        }
                    }
                }
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        let names =
                            used(|names| names.visit_function(function, ScopeFlags::empty()));
                        uses.add_default(function.id.as_ref().map(|id| id.name.as_str()), names);
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        let names = used(|names| names.visit_class(class));
                        uses.add_default(class.id.as_ref().map(|id| id.name.as_str()), names);
                    }
                    ExportDefaultDeclarationKind::Identifier(id) => {
                        let name = id.name.as_str();
                        uses.exported.push((name, name.to_string(), true));
                    }
                    value => {
                        uses.default_value =
                            used(|names| names.visit_export_default_declaration_kind(value));
                    }
                },
                statement => {
                    if let Some(declaration) = statement.as_declaration() {
                        uses.declare(declaration);
                    }
                }
            }
        }
        for (declared, names) in &uses.declared {
            for name in names {
                uses.used_by.entry(name).or_default().push(declared);
            }
        }
        uses
    }

    fn add_default(&mut self, name: Option<&'a str>, names: BTreeSet<&'a str>) {
        match name {
            Some(name) => {
                self.declared.push((name, names));
                self.exported.push((name, name.to_string(), true));
            }
            None => self.default_value = names,
        }
    }

    fn declare(&mut self, declaration: &'a Declaration<'a>) {
        match declaration {
            Declaration::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    let names = used(|names| names.visit_function(function, ScopeFlags::empty()));
                    self.declared.push((id.name.as_str(), names));
                }
            }
            Declaration::ClassDeclaration(class) => {
                if let Some(id) = &class.id {
                    self.declared
                        .push((id.name.as_str(), used(|names| names.visit_class(class))));
                }
            }
            Declaration::VariableDeclaration(variables) => {
                for declarator in &variables.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &declarator.id
                        && let Some(value) = &declarator.init
                    {
                        self.declared.push((
                            id.name.as_str(),
                            used(|names| names.visit_expression(value)),
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    /// The exports whose code uses `name`, through any number of the module's
    /// own declarations, as `(exported name, is the default export)`.
    fn exports_using(&self, name: &str) -> BTreeSet<(String, bool)> {
        let mut users: BTreeSet<&str> = BTreeSet::from([name]);
        let mut open = vec![name];
        while let Some(used) = open.pop() {
            for &declared in self.used_by.get(used).into_iter().flatten() {
                if users.insert(declared) {
                    open.push(declared);
                }
            }
        }
        let mut exports: BTreeSet<(String, bool)> = self
            .exported
            .iter()
            .filter(|(local, _, _)| *local != name && users.contains(local))
            .map(|(_, exported, default)| (exported.clone(), *default))
            .collect();
        if self.default_value.iter().any(|used| users.contains(used)) {
            exports.insert(("default".to_string(), true));
        }
        exports
    }
}

/// The names some code uses and does not bind itself.
fn used<'a>(visit: impl FnOnce(&mut References<'a>)) -> BTreeSet<&'a str> {
    let mut names = References::default();
    visit(&mut names);
    names.unbound()
}

/// Class name to its exports, each `(exported name, is the default export)`. A
/// default export keeps the class's own name.
type ClassExports = BTreeMap<String, BTreeSet<(String, bool)>>;

/// Every class component of the module, and the exports of those it exports.
fn component_class_exports<'a>(
    program: &'a Program<'a>,
    imports: &[TypeScriptImport],
) -> (BTreeSet<&'a str>, ClassExports) {
    let mut exports = ClassExports::new();
    let mut components: BTreeSet<&'a str> = BTreeSet::new();
    let mut add = |class: &str, exported: &str, default: bool| {
        exports
            .entry(class.to_string())
            .or_default()
            .insert((exported.to_string(), default));
    };
    for statement in &program.body {
        match statement {
            Statement::ClassDeclaration(class) => {
                components.extend(component_name(class, imports));
            }
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::ClassDeclaration(class)) = &export.declaration
                    && let Some(name) = component_name(class, imports)
                {
                    components.insert(name);
                    add(name, name, false);
                }
                if export.source.is_none() {
                    for specifier in &export.specifiers {
                        let local = specifier.local.name();
                        let exported = specifier.exported.name();
                        if exported == "default" {
                            add(local.as_str(), local.as_str(), true);
                        } else {
                            add(local.as_str(), exported.as_str(), false);
                        }
                    }
                }
            }
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    if let Some(name) = component_name(class, imports) {
                        components.insert(name);
                        add(name, name, true);
                    }
                }
                ExportDefaultDeclarationKind::Identifier(id) => {
                    add(id.name.as_str(), id.name.as_str(), true);
                }
                _ => {}
            },
            _ => {}
        }
    }
    exports.retain(|class, _| components.contains(class.as_str()));
    (components, exports)
}

/// A top-level class component and what rendering it renders.
pub(super) struct RenderingClass<'a> {
    pub(super) name: &'a str,
    /// The export its own declaration makes: its name, or `default`.
    pub(super) exported_as: Option<&'a str>,
    /// Names rendered as an element by `render`, or by a member that `render`
    /// uses through `this`.
    pub(super) rendered: BTreeSet<&'a str>,
}

pub(super) fn rendering_classes<'a>(
    statements: &'a [Statement<'a>],
    imports: &[TypeScriptImport],
) -> Vec<RenderingClass<'a>> {
    statements
        .iter()
        .filter_map(|statement| {
            let (class, default) = match statement {
                Statement::ClassDeclaration(class) => (class, None),
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::ClassDeclaration(class)) => (class, Some(false)),
                    _ => return None,
                },
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => (class, Some(true)),
                    _ => return None,
                },
                _ => return None,
            };
            let name = component_name(class, imports)?;
            let rendered = rendered_by(class);
            (!rendered.is_empty()).then(|| RenderingClass {
                name,
                exported_as: default.map(|default| if default { "default" } else { name }),
                rendered,
            })
        })
        .collect()
}

/// What one member of a class renders, and the members it uses on `this`.
#[derive(Default)]
struct MemberCode<'a> {
    names: References<'a>,
    own_members: BTreeSet<&'a str>,
}

impl<'a> Visit<'a> for MemberCode<'a> {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if matches!(member.object, Expression::ThisExpression(_)) {
            self.own_members.insert(member.property.name.as_str());
        }
        walk::walk_static_member_expression(self, member);
    }
}

fn rendered_by<'a>(class: &'a Class<'a>) -> BTreeSet<&'a str> {
    let members: Vec<(std::borrow::Cow<'a, str>, MemberCode<'a>)> = class
        .body
        .body
        .iter()
        .filter(|element| !element.r#static())
        .filter_map(|element| {
            let name = match element {
                ClassElement::MethodDefinition(method) => method.key.static_name(),
                ClassElement::PropertyDefinition(property) => property.key.static_name(),
                _ => None,
            }?;
            let mut code = MemberCode::default();
            code.visit_class_element(element);
            code.names.visit_class_element(element);
            Some((name, code))
        })
        .collect();
    let mut used: BTreeSet<&str> = BTreeSet::from(["render"]);
    let mut rendered = BTreeSet::new();
    let mut open = vec!["render"];
    while let Some(member) = open.pop() {
        for (_, code) in members.iter().filter(|(name, _)| name.as_ref() == member) {
            rendered.extend(code.names.unbound_rendered());
            open.extend(
                code.own_members
                    .iter()
                    .copied()
                    .filter(|next| used.insert(*next)),
            );
        }
    }
    rendered
}

/// Whether `call` is React's `memo` or `forwardRef`, imported by name or read
/// off the imported module (`React.memo`): what it builds is a component.
pub(super) fn is_react_wrapper(call: &CallExpression<'_>, imports: &[TypeScriptImport]) -> bool {
    const WRAPPERS: &[&str] = &["forwardRef", "memo"];
    let from_react = |local: &str| {
        imports.iter().find(|import| {
            import.local == local && COMPONENT_MODULES.contains(&import.source.as_str())
        })
    };
    match &call.callee {
        Expression::Identifier(callee) => from_react(callee.name.as_str())
            .and_then(|import| import.imported.as_deref())
            .is_some_and(|name| WRAPPERS.contains(&name)),
        Expression::StaticMemberExpression(member) => {
            WRAPPERS.contains(&member.property.name.as_str())
                && matches!(&member.object, Expression::Identifier(module)
                if from_react(module.name.as_str()).is_some_and(|import| {
                    import.namespace || import.imported.as_deref() == Some("default")
                }))
        }
        _ => false,
    }
}

/// The class's name when it extends an imported React component base.
fn component_name<'a>(class: &'a Class<'_>, imports: &[TypeScriptImport]) -> Option<&'a str> {
    let id = class.id.as_ref()?;
    if class.declare || !class.decorators.is_empty() {
        return None;
    }
    let from_react =
        |import: &&TypeScriptImport| COMPONENT_MODULES.contains(&import.source.as_str());
    let extends_component = match class.super_class.as_ref()? {
        Expression::Identifier(base) => imports.iter().filter(from_react).any(|import| {
            import.local == base.name.as_str()
                && import
                    .imported
                    .as_deref()
                    .is_some_and(|name| COMPONENT_BASES.contains(&name))
        }),
        Expression::StaticMemberExpression(member) => {
            COMPONENT_BASES.contains(&member.property.name.as_str())
                && matches!(&member.object, Expression::Identifier(module)
                if imports.iter().filter(from_react).any(|import| {
                    import.local == module.name.as_str()
                        && (import.namespace || import.imported.as_deref() == Some("default"))
                }))
        }
        _ => false,
    };
    extends_component.then_some(id.name.as_str())
}
