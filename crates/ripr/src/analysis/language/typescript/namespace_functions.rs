//! Directly exported functions of a runtime TypeScript namespace (#18443).

use super::*;
use oxc_ast::ast::{
    Function, TSModuleBlock, TSModuleDeclarationBody, TSModuleDeclarationKind,
    TSModuleDeclarationName,
};

pub(super) struct ExportedNamespace<'a> {
    pub name: &'a str,
    pub block: &'a TSModuleBlock<'a>,
    pub functions: Vec<&'a Function<'a>>,
}

/// A single nonambient declaration containing functions, overload
/// signatures, and erased types. A nested namespace, runtime initializer, or
/// second value declaration can change the member identity.
pub(super) fn exported_namespace<'a>(
    statement: &'a Statement<'a>,
    siblings: &'a [Statement<'a>],
) -> Option<ExportedNamespace<'a>> {
    let Statement::ExportNamedDeclaration(export) = statement else {
        return None;
    };
    let Declaration::TSModuleDeclaration(ns) = export.declaration.as_ref()? else {
        return None;
    };
    let TSModuleDeclarationName::Identifier(id) = &ns.id else {
        return None;
    };
    let name = id.name.as_str();
    let TSModuleDeclarationBody::TSModuleBlock(block) = ns.body.as_ref()? else {
        return None;
    };
    if ns.declare
        || ns.kind != TSModuleDeclarationKind::Namespace
        || siblings
            .iter()
            .any(|sibling| !std::ptr::eq(sibling, statement) && defines_value(sibling, name))
        || !stable_member_calls(siblings, [name]).contains_key(name)
    {
        return None;
    }
    let mut functions = Vec::new();
    let mut concrete = std::collections::BTreeSet::new();
    for member in &block.body {
        let (declaration, exported) = match member {
            Statement::ExportNamedDeclaration(export) => (export.declaration.as_ref()?, true),
            other => (other.as_declaration()?, false),
        };
        match declaration {
            Declaration::FunctionDeclaration(function) if !function.declare => {
                let Some(_) = &function.body else { continue }; // overload signature
                let id = function.id.as_ref()?;
                if !concrete.insert(id.name.as_str()) || reads_receiver(function) {
                    return None;
                }
                if exported && !function.generator {
                    functions.push(function.as_ref());
                }
            }
            Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_) => {}
            _ => return None,
        }
    }
    (!functions.is_empty()).then_some(ExportedNamespace {
        name,
        block,
        functions,
    })
}

fn defines_value(statement: &Statement<'_>, name: &str) -> bool {
    let declaration = match statement {
        Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
        other => other.as_declaration(),
    };
    declaration.is_some_and(|decl| match decl {
        Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_) => false,
        Declaration::VariableDeclaration(vars) => vars.declarations.iter().any(|var| {
            var.id
                .get_binding_identifiers()
                .iter()
                .any(|id| id.name.as_str() == name)
        }),
        _ => decl.id().is_some_and(|id| id.name.as_str() == name),
    })
}

/// A function called as N.f() can expose or replace the namespace via `this`.
fn reads_receiver(function: &Function<'_>) -> bool {
    struct Receiver(bool);
    impl<'a> oxc_ast_visit::Visit<'a> for Receiver {
        fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
            self.0 = true;
        }
    }
    let mut receiver = Receiver(false);
    oxc_ast_visit::Visit::visit_formal_parameters(&mut receiver, &function.params);
    if let Some(body) = &function.body {
        oxc_ast_visit::Visit::visit_function_body(&mut receiver, body);
    }
    receiver.0
}

/// Every runtime use must call a static member, or read the member into a
/// variable or argument. The latter reads allow function aliases and identity
/// comparisons without counting them as calls. The object itself cannot
/// escape, nor can a member be overwritten.
pub(super) fn stable_member_calls<'n>(
    statements: &[Statement<'_>],
    roots: impl IntoIterator<Item = &'n str>,
) -> std::collections::BTreeMap<&'n str, std::collections::BTreeSet<String>> {
    use std::collections::{BTreeMap, BTreeSet};
    #[derive(Default)]
    struct Uses {
        references: usize,
        accepted_uses: usize,
        members: BTreeSet<String>,
    }
    struct Reader<'n> {
        roots: BTreeMap<&'n str, Uses>,
        opaque: bool,
    }
    impl Reader<'_> {
        fn accept_member(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'_>,
            called: bool,
        ) {
            let Expression::Identifier(id) = member.object.get_inner_expression() else {
                return;
            };
            let Some(root) = self.roots.get_mut(id.name.as_str()) else {
                return;
            };
            let name = member.property.name.as_str();
            // Inherited members can return or change the namespace object.
            if matches!(
                name,
                "constructor"
                    | "valueOf"
                    | "toString"
                    | "toLocaleString"
                    | "hasOwnProperty"
                    | "isPrototypeOf"
                    | "propertyIsEnumerable"
                    | "__proto__"
                    | "__defineGetter__"
                    | "__defineSetter__"
                    | "__lookupGetter__"
                    | "__lookupSetter__"
            ) {
                return;
            }
            root.accepted_uses += 1;
            if called {
                root.members.insert(name.to_owned());
            }
        }
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Reader<'_> {
        fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if matches!(id.name.as_str(), "eval" | "Function") {
                self.opaque = true;
            }
            if let Some(root) = self.roots.get_mut(id.name.as_str()) {
                root.references += 1;
            }
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() {
                self.accept_member(member, true);
            }
            for arg in &call.arguments {
                if let oxc_ast::ast::Argument::StaticMemberExpression(member) = arg {
                    self.accept_member(member, false);
                }
            }
            oxc_ast_visit::walk::walk_call_expression(self, call);
        }
        fn visit_variable_declarator(&mut self, decl: &oxc_ast::ast::VariableDeclarator<'a>) {
            if let Some(Expression::StaticMemberExpression(member)) = &decl.init {
                self.accept_member(member, false);
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, decl);
        }
    }
    let mut reader = Reader {
        roots: roots
            .into_iter()
            .map(|name| (name, Uses::default()))
            .collect(),
        opaque: false,
    };
    if !reader.roots.is_empty() {
        for statement in statements {
            oxc_ast_visit::Visit::visit_statement(&mut reader, statement);
        }
    }
    if reader.opaque {
        return BTreeMap::new();
    }
    reader
        .roots
        .into_iter()
        .filter_map(|(name, uses)| {
            (uses.references == uses.accepted_uses).then_some((name, uses.members))
        })
        .collect()
}

/// The relation pre-filter also reads qualified names on exported entry
/// stand-ins. Its final identity check uses the namespace-member flag.
pub(super) fn member_name(owner: &TypeScriptOwner) -> Option<(&str, &str)> {
    if owner.owner_kind != OwnerKind::Function || owner.class_name.is_some() {
        return None;
    }
    owner.name.split_once('.')
}
