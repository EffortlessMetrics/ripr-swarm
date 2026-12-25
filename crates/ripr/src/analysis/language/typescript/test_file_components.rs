//! A component a test file declares, and the imports its code uses (#21317).
//!
//! ```ts
//! const Control = defineComponent({
//!   setup() {
//!     const { ariaAttrs } = useAriaAttrs(); // changed
//!     return () => h('input', ariaAttrs.value);
//!   },
//! });
//! test('...', () => { mount(Control); });
//! ```
//!
//! No test body calls `useAriaAttrs`: the framework runs `Control`, and
//! `Control` calls it. This module records which imports each top-level
//! component of a test file uses, itself or through other declarations of the
//! file, so a test that names `Control` relates to the imported function.
//!
//! When the framework runs the component, and what it makes of the value, is
//! not modeled. Such an entry is a closure entry: reach through it reads
//! unknown and is never promoted to `exposed`.
//!
//! Only a component counts: a declaration with a capitalized name, or one
//! whose value is a `defineComponent(...)` call. A test calls any other
//! function itself, which helper inlining already reads.

use super::component_class_entries::DeclarationUses;
use super::module_entries::export_entry;
use super::*;
use oxc_ast::ast::{BindingPattern, Declaration, Expression, Program, Statement};
use std::collections::BTreeSet;

/// One record per import that a component of this test file uses.
pub(super) fn outbound(
    program: &Program<'_>,
    file: &Path,
    imports: &[TypeScriptImport],
) -> Vec<OutboundImportCall> {
    if !is_test_file(file) {
        return Vec::new();
    }
    let components = declared_components(program);
    if components.is_empty() {
        return Vec::new();
    }
    let uses = DeclarationUses::of(program);
    imports
        .iter()
        .filter(|import| !import.namespace && import.imported.is_some())
        .filter_map(|import| {
            let users = uses.users_of(&import.local);
            let entries: Vec<TypeScriptModuleEntry> = components
                .iter()
                .filter(|name| **name != import.local && users.contains(*name))
                .map(|name| TypeScriptModuleEntry {
                    hops: 1,
                    closure: true,
                    ..export_entry(name)
                })
                .collect();
            (!entries.is_empty()).then(|| OutboundImportCall {
                receiver: Some(TypeScriptImportReceiver::TestFile),
                import: import.clone(),
                entries,
            })
        })
        .collect()
}

/// The calls of `facts` that a component of a test file makes.
pub(super) fn calls(facts: &ModuleExportFacts) -> impl Iterator<Item = &OutboundImportCall> {
    facts
        .outbound_calls
        .iter()
        .filter(|call| call.receiver == Some(TypeScriptImportReceiver::TestFile))
}

/// The part of a test file's facts the re-export index reads: these calls.
pub(super) fn callers_only(facts: &ModuleExportFacts) -> Option<ModuleExportFacts> {
    let outbound_calls: Vec<OutboundImportCall> = calls(facts).cloned().collect();
    (!outbound_calls.is_empty()).then(|| ModuleExportFacts {
        outbound_calls,
        ..ModuleExportFacts::default()
    })
}

/// Whether the test names the component `entry` stands for: declared in the
/// test's own file, and not rebound by the test or a scope around it.
pub(super) fn test_names_component(test: &TypeScriptTest, component: &TypeScriptOwner) -> bool {
    if normalized_module_path(&test.file) != normalized_module_path(&component.file) {
        return false;
    }
    let view = test.reach_view();
    let test = view.as_ref().unwrap_or(test);
    let body = classifier::ts_mask_literals_and_comments(&test.body_text);
    contains_identifier_reference(&body, &component.name)
        && !enclosing_scope_shadows(test, &component.name)
        && !local_identifier_declared_in_test_body(&body, &component.name)
}

fn declared_components<'a>(program: &'a Program<'a>) -> BTreeSet<&'a str> {
    let mut components = BTreeSet::new();
    for statement in &program.body {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            statement => statement.as_declaration(),
        };
        match declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                components.extend(
                    function
                        .id
                        .iter()
                        .map(|id| id.name.as_str())
                        .filter(|name| is_component_name(name)),
                );
            }
            Some(Declaration::ClassDeclaration(class)) => {
                components.extend(
                    class
                        .id
                        .iter()
                        .map(|id| id.name.as_str())
                        .filter(|name| is_component_name(name)),
                );
            }
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    if let BindingPattern::BindingIdentifier(id) = &declarator.id
                        && let Some(value) = &declarator.init
                        && (is_component_name(id.name.as_str()) || is_define_component(value))
                    {
                        components.insert(id.name.as_str());
                    }
                }
            }
            _ => {}
        }
    }
    components
}

fn is_component_name(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

fn is_define_component(value: &Expression<'_>) -> bool {
    matches!(
        value.get_inner_expression(),
        Expression::CallExpression(call)
            if matches!(&call.callee, Expression::Identifier(callee) if callee.name == "defineComponent")
    )
}
