//! Direct calls to imported helpers from public, exported static methods (#18519).

use super::*;
use oxc_ast::ast::{Class, Function, MethodDefinitionKind, PropertyKey, TSAccessibility};
use oxc_ast_visit::Visit;
use std::collections::{BTreeMap, BTreeSet};

/// The declaration must already be an ordinary method owner. This reuses the
/// same overwritten-member and top-level class reassignment decisions as a
/// change to the method itself.
pub(super) fn outbound(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
    owners: &[TypeScriptOwner],
    imports: &[TypeScriptImport],
    repeated_classes: &BTreeSet<String>,
) -> Vec<OutboundImportCall> {
    if imports.is_empty() {
        return Vec::new();
    }
    let mut eligible = BTreeMap::new();
    for owner in owners
        .iter()
        .filter(|owner| owner.owner_kind == OwnerKind::ClassMethod)
    {
        let Some(class) = owner.class_name.as_deref() else {
            continue;
        };
        let key = (class, owner.name.as_str(), owner.start_line, owner.end_line);
        let live = owner.method_kind == TypeScriptMethodKind::Ordinary && !owner.decorated;
        // On a single source line an overwritten declaration and its
        // replacement can have the very same owner key. Refuse both.
        eligible
            .entry(key)
            .and_modify(|slot| *slot &= live)
            .or_insert(live);
    }
    eligible.retain(|_, live| *live);
    if eligible.is_empty() {
        return Vec::new();
    }
    let class_names = eligible.keys().map(|(name, _, _, _)| *name);
    let stable = static_class_receivers::stable_classes(&program.body, class_names);
    let assigned = module_entries::reassigned_names(&program.body);
    let mut bindings: BTreeMap<&str, Option<&TypeScriptImport>> = BTreeMap::new();
    for import in imports.iter().filter(|import| {
        !import.namespace && import.imported.is_some() && !assigned.contains(import.local.as_str())
    }) {
        bindings
            .entry(&import.local)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(import));
    }
    // A TypeScript namespace can merge runtime members into a class.
    let merged: BTreeSet<_> = program
        .body
        .iter()
        .filter_map(|stmt| {
            let declaration = match stmt {
                Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
                other => other.as_declaration(),
            };
            match declaration? {
                Declaration::TSModuleDeclaration(ns) if !ns.declare => match &ns.id {
                    oxc_ast::ast::TSModuleDeclarationName::Identifier(id) => Some(id.name.as_str()),
                    _ => None,
                },
                _ => None,
            }
        })
        .collect();
    let mut calls = Vec::new();
    for statement in &program.body {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        let Some(Declaration::ClassDeclaration(class)) = &export.declaration else {
            continue;
        };
        let Some(id) = &class.id else { continue };
        let class_name = id.name.as_str();
        let opaque_class = class.body.body.iter().any(|element| {
            matches!(element, ClassElement::StaticBlock(_))
                || element.has_decorator()
                || (element.r#static() && (element.computed() || static_receiver_access(element)))
                || class_handle_access(element)
        });
        if class.declare
            || class.super_class.is_some()
            || !class.decorators.is_empty()
            || opaque_class
            || merged.contains(class_name)
            || repeated_classes.contains(class_name)
            || assigned.contains(class_name)
            || !stable.contains(class_name)
        {
            continue;
        }
        for element in &class.body.body {
            let ClassElement::MethodDefinition(method) = element else {
                continue;
            };
            let PropertyKey::StaticIdentifier(key) = &method.key else {
                continue;
            };
            let Some(body) = &method.value.body else {
                continue;
            }; // an overload signature
            let name = key.name.as_str();
            if !method.r#static
                || method.computed
                || method.value.generator
                || method.kind != MethodDefinitionKind::Method
                || matches!(
                    method.accessibility,
                    Some(TSAccessibility::Private | TSAccessibility::Protected)
                )
                || !eligible.contains_key(&(
                    class_name,
                    name,
                    source.line_for_offset(method.span.start as usize),
                    source.line_for_offset(method.span.end as usize),
                ))
            {
                continue;
            }
            let scope = &source[method.span.start as usize..method.span.end as usize];
            // A unicode escape can spell a parameter or local that shadows the
            // import (`d\u0065code`) where the raw-text checks cannot see it.
            if scope.contains("\\u") {
                continue;
            }
            let mut reader = ImportedCalls {
                bindings: &bindings,
                found: BTreeSet::new(),
                shadowed: BTreeSet::new(),
            };
            reader.visit_function_body(body);
            for local in reader.found.difference(&reader.shadowed) {
                let Some(Some(binding)) = bindings.get(local.as_str()) else {
                    continue;
                };
                if module_entries::every_mention_is_a_bare_call(scope, local) {
                    calls.push(OutboundImportCall {
                        import: (*binding).clone(),
                        receiver: Some(TypeScriptImportReceiver::StaticClass(
                            class_name.to_owned(),
                        )),
                        entries: vec![module_entries::export_entry(name)],
                        value_read: false,
                    });
                }
            }
        }
    }
    calls
}

struct ImportedCalls<'a> {
    bindings: &'a BTreeMap<&'a str, Option<&'a TypeScriptImport>>,
    found: BTreeSet<String>,
    shadowed: BTreeSet<String>,
}
impl<'a> Visit<'a> for ImportedCalls<'_> {
    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if let Expression::Identifier(id) = call.callee.get_inner_expression()
            && self
                .bindings
                .get(id.name.as_str())
                .is_some_and(Option::is_some)
        {
            self.found.insert(id.name.to_string());
        }
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }
    // A nested declaration binds its name even though its body does not run.
    // Comments and a generator star may separate the name from `function`.
    fn visit_function(&mut self, function: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
        if function.is_declaration()
            && let Some(id) = &function.id
            && self.bindings.contains_key(id.name.as_str())
        {
            self.shadowed.insert(id.name.to_string());
        }
    }
    fn visit_arrow_function_expression(&mut self, _: &oxc_ast::ast::ArrowFunctionExpression<'a>) {}
    fn visit_class(&mut self, _: &Class<'a>) {}
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
}

/// A static `this` or `super` can expose or replace another static method,
/// without mentioning the exported class binding.
fn static_receiver_access(element: &ClassElement<'_>) -> bool {
    #[derive(Default)]
    struct Receiver(bool);
    impl<'a> Visit<'a> for Receiver {
        fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
            self.0 = true;
        }
        fn visit_super(&mut self, _: &oxc_ast::ast::Super) {
            self.0 = true;
        }
    }
    let mut receiver = Receiver::default();
    receiver.visit_class_element(element);
    receiver.0
}

/// A constructor, instance member or static member that reaches the class
/// itself through `this.constructor`, `this[key]`, a `"constructor"` string
/// or `new.target` can replace a static method without naming the exported
/// class binding.
fn class_handle_access(element: &ClassElement<'_>) -> bool {
    #[derive(Default)]
    struct Handle(bool);
    impl<'a> Visit<'a> for Handle {
        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            self.0 |= member.property.name == "constructor";
            oxc_ast_visit::walk::walk_static_member_expression(self, member);
        }
        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            // `this[key]` can spell `constructor` with any key.
            self.0 |= matches!(
                member.object.get_inner_expression(),
                Expression::ThisExpression(_) | Expression::Super(_)
            );
            oxc_ast_visit::walk::walk_computed_member_expression(self, member);
        }
        fn visit_string_literal(&mut self, literal: &oxc_ast::ast::StringLiteral<'a>) {
            // `x["constructor"]`, `Reflect.get(this, "constructor")`.
            self.0 |= literal.value == "constructor";
        }
        fn visit_meta_property(&mut self, _: &oxc_ast::ast::MetaProperty<'a>) {
            self.0 = true;
        }
    }
    let mut handle = Handle::default();
    handle.visit_class_element(element);
    handle.0
}
