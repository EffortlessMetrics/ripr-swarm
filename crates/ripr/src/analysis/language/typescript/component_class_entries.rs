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
//! A class counts only when it is a top-level declaration, the only one of its
//! name, without decorators, that extends `Component` or `PureComponent` bound
//! by an import of React or Preact.

use super::*;
use oxc_ast::ast::{
    Class, Declaration, ExportDefaultDeclarationKind, Expression, Program, Statement,
};
use std::collections::{BTreeMap, BTreeSet};

const COMPONENT_MODULES: &[&str] = &["react", "preact", "preact/compat"];
const COMPONENT_BASES: &[&str] = &["Component", "PureComponent"];
const MOUNT_METHODS: &[&str] = &["componentDidMount", "getDerivedStateFromProps", "render"];
/// Static methods React calls on the class itself.
const REACT_STATIC_METHODS: &[&str] = &["getDerivedStateFromError", "getDerivedStateFromProps"];

/// Add the exported names of each class component to its method owners.
pub(super) fn assign_component_class_entries(
    program: &Program<'_>,
    imports: &[TypeScriptImport],
    repeated_names: &BTreeSet<String>,
    owners: &mut [TypeScriptOwner],
) {
    let exports = component_class_exports(program, imports);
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
            .extend(names.iter().map(|(name, default)| TypeScriptModuleEntry {
                name: name.clone(),
                exported_as_default: *default,
                class_member: None,
                decorated: None,
                instance_factory: false,
                instance_kind: TypeScriptInstanceKind::default(),
                hops: 1,
                cross_module: None,
                closure: !every_mount,
                commonjs_whole: false,
                exported_class: None,
                callback_factory: None,
                object_property: None,
            }));
        owner.module_entries.sort();
    }
}

/// `class name -> [(exported name, is the default export)]` of every class
/// component the module exports. A default export keeps the class's own name.
fn component_class_exports(
    program: &Program<'_>,
    imports: &[TypeScriptImport],
) -> BTreeMap<String, BTreeSet<(String, bool)>> {
    let mut exports: BTreeMap<String, BTreeSet<(String, bool)>> = BTreeMap::new();
    let mut components: BTreeSet<&str> = BTreeSet::new();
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
    exports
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
