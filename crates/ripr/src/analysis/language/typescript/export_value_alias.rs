//! `export const name = local as T` (#17395): an exported `const` whose whole
//! initializer is a module binding, behind any `as T`, `as unknown as T`,
//! `satisfies T`, `x!` or parentheses, exports that binding's value under a
//! new name, the same as `export { local as name }`.
//!
//! A class is often published this way (`class BoxImpl {}; export const Box =
//! BoxImpl;`, then `new Box()` in the tests); the relation layer reads such an
//! import as the import of `BoxImpl`.
//!
//! zustand writes `const persistImpl = (...) => ...` and then
//! `export const persist = persistImpl as unknown as Persist`; tests import
//! `persist`. Without this hop every edit inside `persistImpl` read
//! `no_static_path`.
//!
//! The fact is positive-resolution only: it is recorded only when the local
//! is declared exactly once at the top of the module, by a function or class
//! declaration (a named default export counts) or a single-name `const`
//! declarator, and never assigned. Any
//! other shape records nothing, so resolution falls back to what it did
//! before.

use super::module_entries::unwrap_type_wrappers;
use super::*;
use oxc_ast::ast::{Declaration, ExportDefaultDeclarationKind, VariableDeclarationKind};

/// Stable top-level bindings of one module, built once per module on the
/// first alias candidate so an alias-heavy module walks its body once.
#[derive(Default)]
pub(crate) struct StableBindings {
    built: bool,
    stable: std::collections::HashSet<String>,
    /// `alias -> binding` of the module's value aliases, built on the first
    /// listed or default export that asks.
    aliases: Option<std::collections::HashMap<String, String>>,
}

impl StableBindings {
    fn contains(&mut self, body: &[Statement<'_>], name: &str) -> bool {
        if !self.built {
            self.stable = stable_top_level_bindings(body);
            self.built = true;
        }
        self.stable.contains(name)
    }
}

/// The module binding `declarator` re-exports under its own name, when its
/// initializer is that binding behind type-only wrappers and the binding is a
/// stable top-level declaration of this module (see the module docs).
pub(crate) fn exported_const_value_alias<'a>(
    body: &[Statement<'_>],
    stable: &mut StableBindings,
    kind: VariableDeclarationKind,
    declarator: &'a oxc_ast::ast::VariableDeclarator<'a>,
) -> Option<(&'a str, &'a str)> {
    if kind != VariableDeclarationKind::Const {
        return None;
    }
    let exported = declarator.id.get_binding_identifier()?.name.as_str();
    let Expression::Identifier(local) = unwrap_type_wrappers(declarator.init.as_ref()?) else {
        return None;
    };
    let local = local.name.as_str();
    (local != exported && stable.contains(body, local)).then_some((exported, local))
}

/// The module class the top-level `name` is a value alias of, for a module
/// that exports `name` apart from its declaration: `const Box = BoxImpl;
/// export default Box;` or `export { Box };`. A class or other declaration
/// named `name` is no alias, and an alias of a function is not followed. The
/// module's aliases are read once, so a long export list does not rescan the
/// body per name.
pub(crate) fn top_level_class_alias<'a>(
    body: &[Statement<'_>],
    stable: &'a mut StableBindings,
    name: &str,
) -> Option<&'a str> {
    if stable.aliases.is_none() {
        let mut aliases = std::collections::HashMap::new();
        let classes: std::collections::HashSet<&str> =
            body.iter().filter_map(declared_class_name).collect();
        for statement in body {
            let variables = match statement {
                Statement::VariableDeclaration(variables) => variables,
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::VariableDeclaration(variables)) => variables,
                    _ => continue,
                },
                _ => continue,
            };
            for declarator in &variables.declarations {
                if let Some((alias, local)) =
                    exported_const_value_alias(body, stable, variables.kind, declarator)
                    && classes.contains(local)
                {
                    aliases
                        .entry(alias.to_string())
                        .or_insert_with(|| local.to_string());
                }
            }
        }
        stable.aliases = Some(aliases);
    }
    stable.aliases.as_ref()?.get(name).map(String::as_str)
}

/// The name of the class a top-level statement declares.
fn declared_class_name<'a>(statement: &'a Statement<'_>) -> Option<&'a str> {
    let class = match statement {
        Statement::ClassDeclaration(class) => class,
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::ClassDeclaration(class)) => class,
            _ => return None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::ClassDeclaration(class) => class,
            _ => return None,
        },
        _ => return None,
    };
    class.id.as_ref().map(|id| id.name.as_str())
}

/// Names declared exactly once at the top of the module, by a function or
/// class declaration (named default exports included) or a `const`
/// declarator binding the bare name, that no statement of the module writes.
fn stable_top_level_bindings(body: &[Statement<'_>]) -> std::collections::HashSet<String> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut unstable: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut count = |name: &str| *counts.entry(name.to_string()).or_default() += 1;
    for statement in body {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            Statement::FunctionDeclaration(_)
            | Statement::ClassDeclaration(_)
            | Statement::VariableDeclaration(_) => statement.as_declaration(),
            Statement::ExportDefaultDeclaration(export) => {
                // `export default function impl() {}` binds `impl` too; an
                // anonymous default binds no local name.
                match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        if let Some(id) = &function.id {
                            count(id.name.as_str());
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        if let Some(id) = &class.id {
                            count(id.name.as_str());
                        }
                    }
                    _ => {}
                }
                None
            }
            _ => None,
        };
        match declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                if let Some(id) = &function.id {
                    count(id.name.as_str());
                }
            }
            Some(Declaration::ClassDeclaration(class)) => {
                if let Some(id) = &class.id {
                    count(id.name.as_str());
                }
            }
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    // A `let`/`var` binding or a destructured one is not a
                    // stable value.
                    let plain_const = variables.kind == VariableDeclarationKind::Const
                        && declarator.id.get_binding_identifier().is_some();
                    for id in declarator.id.get_binding_identifiers() {
                        if plain_const {
                            count(id.name.as_str());
                        } else {
                            unstable.insert(id.name.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let writes = super::owners::identifier_writes(body);
    counts
        .into_iter()
        .filter(|(name, count)| *count == 1 && !unstable.contains(name) && !writes.contains(name))
        .map(|(name, _)| name)
        .collect()
}
