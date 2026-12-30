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
//! An export that uses the class as a value (`connect(mapState)(Greeting)`,
//! `memo(Greeting)`, a function that renders `<Greeting />`, a subclass) is a
//! closure entry too: a test that renders `<Wrapped />` may run the method.
//!
//! A class counts only when it is a top-level declaration, the only one of its
//! name, without decorators, that extends `Component` or `PureComponent` bound
//! by an import of React or Preact.

use super::*;
use oxc_ast::ast::{
    BindingPattern, Class, Declaration, ExportDefaultDeclarationKind, Expression, Program,
    Statement, VariableDeclaration,
};
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, BTreeSet};

const COMPONENT_MODULES: &[&str] = &["react", "preact", "preact/compat"];
const COMPONENT_BASES: &[&str] = &["Component", "PureComponent"];
/// Exports kept per class, so a module of wrappers stays bounded.
const MAX_WRAPPING_EXPORTS: usize = 16;
const MOUNT_METHODS: &[&str] = &["componentDidMount", "getDerivedStateFromProps", "render"];
/// Static methods React calls on the class itself.
const REACT_STATIC_METHODS: &[&str] = &["getDerivedStateFromError", "getDerivedStateFromProps"];

/// Add the exported names of each class component to its method owners.
pub(super) fn assign_component_class_entries(
    program: &Program<'_>,
    source: &str,
    imports: &[TypeScriptImport],
    repeated_names: &BTreeSet<String>,
    owners: &mut [TypeScriptOwner],
) {
    let exports = component_class_exports(program, source, imports);
    if exports.is_empty() {
        return;
    }
    for owner in owners {
        let Some(names) = owner
            .class_name
            .as_ref()
            .filter(|name| !repeated_names.contains(*name))
            .and_then(|name| exports.get(name))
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
            .extend(names.iter().map(|export| TypeScriptModuleEntry {
                name: export.name.clone(),
                exported_as_default: export.default,
                class_member: None,
                decorated: None,
                instance_factory: false,
                instance_kind: TypeScriptInstanceKind::default(),
                hops: 1,
                cross_module: None,
                closure: export.wraps || !every_mount,
                commonjs_whole: false,
                exported_class: None,
                callback_factory: None,
                object_property: None,
            }));
        owner.module_entries.sort();
    }
}

/// One exported name through which a test can render a class component.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ComponentExport {
    name: String,
    default: bool,
    /// The export is another value that uses the class, not the class itself.
    wraps: bool,
}

/// The top-level declarations and exports of one module.
#[derive(Default)]
struct ModuleNames {
    /// Declared name and the code that declares it.
    declared: Vec<(String, Span)>,
    /// `(local name, exported name, is the default export)`. A default export
    /// of a named declaration keeps that name.
    exported: Vec<(String, String, bool)>,
    /// The value of an `export default` that declares no name.
    default_value: Option<Span>,
}

impl ModuleNames {
    fn declare(&mut self, name: &str, span: Span, exported: bool) {
        self.declared.push((name.to_string(), span));
        if exported {
            self.exported
                .push((name.to_string(), name.to_string(), false));
        }
    }

    fn declare_variables(&mut self, declaration: &VariableDeclaration<'_>, exported: bool) {
        for declarator in &declaration.declarations {
            if let BindingPattern::BindingIdentifier(id) = &declarator.id
                && let Some(init) = &declarator.init
            {
                self.declare(id.name.as_str(), init.span(), exported);
            }
        }
    }

    fn declare_default(&mut self, name: Option<&str>, span: Span) {
        match name {
            Some(name) => {
                self.declared.push((name.to_string(), span));
                self.exported
                    .push((name.to_string(), name.to_string(), true));
            }
            None => self.default_value = Some(span),
        }
    }

    fn of(program: &Program<'_>) -> Self {
        let mut names = Self::default();
        for statement in &program.body {
            match statement {
                Statement::ClassDeclaration(class) => {
                    if let Some(id) = &class.id {
                        names.declare(id.name.as_str(), class.span, false);
                    }
                }
                Statement::FunctionDeclaration(function) => {
                    if let Some(id) = &function.id {
                        names.declare(id.name.as_str(), function.span, false);
                    }
                }
                Statement::VariableDeclaration(declaration) => {
                    names.declare_variables(declaration, false);
                }
                Statement::ExportNamedDeclaration(export) => {
                    match &export.declaration {
                        Some(Declaration::ClassDeclaration(class)) => {
                            if let Some(id) = &class.id {
                                names.declare(id.name.as_str(), class.span, true);
                            }
                        }
                        Some(Declaration::FunctionDeclaration(function)) => {
                            if let Some(id) = &function.id {
                                names.declare(id.name.as_str(), function.span, true);
                            }
                        }
                        Some(Declaration::VariableDeclaration(declaration)) => {
                            names.declare_variables(declaration, true);
                        }
                        _ => {}
                    }
                    if export.source.is_none() {
                        for specifier in &export.specifiers {
                            let local = specifier.local.name().to_string();
                            let exported = specifier.exported.name();
                            let default = exported == "default";
                            let name = if default {
                                local.clone()
                            } else {
                                exported.to_string()
                            };
                            names.exported.push((local, name, default));
                        }
                    }
                }
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        let id = class.id.as_ref().map(|id| id.name.as_str());
                        names.declare_default(id, class.span);
                    }
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        let id = function.id.as_ref().map(|id| id.name.as_str());
                        names.declare_default(id, function.span);
                    }
                    ExportDefaultDeclarationKind::Identifier(id) => {
                        let name = id.name.to_string();
                        names.exported.push((name.clone(), name, true));
                    }
                    other => names.default_value = Some(other.span()),
                },
                _ => {}
            }
        }
        names
    }

    /// The exports a test can render `class` through.
    fn exports_of(&self, class: &str, masked: &str) -> BTreeSet<ComponentExport> {
        let uses = |span: Span, names: &BTreeSet<&str>| {
            masked
                .get(span.start as usize..span.end as usize)
                .is_some_and(|code| {
                    names
                        .iter()
                        .any(|name| !mock_payload_guard::identifier_offsets(code, name).is_empty())
                })
        };
        // The class and every declaration whose code uses it, directly or
        // through another one.
        let mut reaching = BTreeSet::from([class]);
        loop {
            let more: Vec<&str> = self
                .declared
                .iter()
                .filter(|(name, span)| !reaching.contains(name.as_str()) && uses(*span, &reaching))
                .map(|(name, _)| name.as_str())
                .collect();
            if more.is_empty() {
                break;
            }
            reaching.extend(more);
        }
        let mut exports: BTreeSet<ComponentExport> = self
            .exported
            .iter()
            .filter(|(local, _, _)| reaching.contains(local.as_str()))
            .map(|(local, name, default)| ComponentExport {
                name: name.clone(),
                default: *default,
                wraps: local != class,
            })
            .collect();
        if self.default_value.is_some_and(|span| uses(span, &reaching)) {
            exports.insert(ComponentExport {
                name: "default".to_string(),
                default: true,
                wraps: true,
            });
        }
        let (own, wrapping): (BTreeSet<_>, BTreeSet<_>) =
            exports.into_iter().partition(|export| !export.wraps);
        own.into_iter()
            .chain(wrapping.into_iter().take(MAX_WRAPPING_EXPORTS))
            .collect()
    }
}

/// The exports through which a test can render each class component of the
/// module, by class name.
fn component_class_exports(
    program: &Program<'_>,
    source: &str,
    imports: &[TypeScriptImport],
) -> BTreeMap<String, BTreeSet<ComponentExport>> {
    let components: BTreeSet<&str> = program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ClassDeclaration(class) => Some(&**class),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::ClassDeclaration(class)) => Some(&**class),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => Some(&**class),
                _ => None,
            },
            _ => None,
        })
        .filter_map(|class| component_name(class, imports))
        .collect();
    if components.is_empty() {
        return BTreeMap::new();
    }
    let names = ModuleNames::of(program);
    let masked = classifier::ts_mask_keeping_byte_offsets(source);
    components
        .into_iter()
        .map(|class| (class.to_string(), names.exports_of(class, &masked)))
        .filter(|(_, exports)| !exports.is_empty())
        .collect()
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
