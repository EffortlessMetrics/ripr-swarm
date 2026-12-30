//! Directly exported functions of a runtime TypeScript namespace (#18443).

use super::*;
use oxc_ast::ast::{
    Function, TSModuleBlock, TSModuleDeclarationBody, TSModuleDeclarationKind,
    TSModuleDeclarationName,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct ExportedNamespace<'a> {
    pub name: &'a str,
    pub block: &'a TSModuleBlock<'a>,
    pub functions: Vec<&'a Function<'a>>,
}

/// Resolve all namespace identities together. Generated TypeScript may have
/// many namespaces in one file. Each value declaration and runtime reference
/// must be visited once, independent of the number of namespace roots.
pub(super) fn exported_namespaces<'a>(
    statements: &'a [Statement<'a>],
) -> BTreeMap<u32, ExportedNamespace<'a>> {
    let candidates: Vec<_> = statements
        .iter()
        .filter_map(|stmt| {
            let Statement::ExportNamedDeclaration(export) = stmt else {
                return None;
            };
            let Declaration::TSModuleDeclaration(ns) = export.declaration.as_ref()? else {
                return None;
            };
            let TSModuleDeclarationName::Identifier(id) = &ns.id else {
                return None;
            };
            let TSModuleDeclarationBody::TSModuleBlock(block) = ns.body.as_ref()? else {
                return None;
            };
            (!ns.declare && ns.kind == TSModuleDeclarationKind::Namespace).then_some((
                ns.span.start,
                id.name.as_str(),
                block.as_ref(),
            ))
        })
        .collect();
    if candidates.is_empty() {
        return BTreeMap::new();
    }
    let mut counts: BTreeMap<_, usize> = candidates.iter().map(|(_, name, _)| (*name, 0)).collect();
    for stmt in statements {
        count_values(stmt, &mut counts);
    }
    let stable = stable_member_calls(statements, counts.keys().copied());
    candidates
        .into_iter()
        .filter_map(|(start, name, block)| {
            if counts[name] != 1 || !stable.contains_key(name) {
                return None;
            }
            let functions = exported_functions(block)?;
            Some((
                start,
                ExportedNamespace {
                    name,
                    block,
                    functions,
                },
            ))
        })
        .collect()
}

/// A second value declaration can change the member identity; erased types
/// may safely share the namespace name (as in neverthrow's Result).
fn count_values(stmt: &Statement<'_>, counts: &mut BTreeMap<&str, usize>) {
    let mut count = |name: &str| {
        if let Some(n) = counts.get_mut(name) {
            *n += 1;
        }
    };
    let decl = match stmt {
        Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
        Statement::ExportDefaultDeclaration(export) => {
            let id = match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(func) => func.id.as_ref(),
                ExportDefaultDeclarationKind::ClassDeclaration(class) => class.id.as_ref(),
                _ => None,
            };
            if let Some(id) = id {
                count(id.name.as_str())
            }
            return;
        }
        other => other.as_declaration(),
    };
    match decl {
        None
        | Some(Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_)) => {
        }
        Some(Declaration::VariableDeclaration(vars)) => {
            for var in &vars.declarations {
                for id in var.id.get_binding_identifiers() {
                    count(id.name.as_str());
                }
            }
        }
        Some(decl) => {
            if let Some(id) = decl.id() {
                count(id.name.as_str())
            }
        }
    }
}

fn exported_functions<'a>(block: &'a TSModuleBlock<'a>) -> Option<Vec<&'a Function<'a>>> {
    let mut functions = Vec::new();
    let mut concrete = BTreeSet::new();
    for member in &block.body {
        let (declaration, exported) = match member {
            Statement::ExportNamedDeclaration(export) => (export.declaration.as_ref()?, true),
            other => (other.as_declaration()?, false),
        };
        match declaration {
            Declaration::FunctionDeclaration(function) if !function.declare => {
                if function.body.is_none() {
                    continue;
                } // overload signature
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
    (!functions.is_empty()).then_some(functions)
}

/// Members every object inherits that can return or change the object.
pub(super) fn is_inherited_object_member(name: &str) -> bool {
    matches!(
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
    )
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
) -> BTreeMap<&'n str, BTreeSet<String>> {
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
            if is_inherited_object_member(name) {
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

/// Match the imported root in this test's admitted body. Another test in the
/// same file can call the genuine namespace while this one calls a field of
/// the same name, including across whitespace or a comment after the dot.
pub(super) fn calls_member(body: &str, root: &str, member: &str) -> bool {
    if !body.contains(root) || !body.contains(member) {
        return false;
    }
    let code = classifier::ts_mask_literals_and_comments(body);
    mock_payload_guard::identifier_offsets(&code, root)
        .into_iter()
        .any(|at| {
            if code[..at].trim_end().ends_with('#') {
                return false;
            }
            let tail = code[at + root.len()..].trim_start();
            let tail = tail.strip_prefix('!').unwrap_or(tail).trim_start();
            let Some(tail) = tail.strip_prefix("?.").or_else(|| tail.strip_prefix('.')) else {
                return false;
            };
            let Some(tail) = tail.trim_start().strip_prefix(member) else {
                return false;
            };
            let tail = tail.trim_start();
            let call = tail.strip_prefix("?.").unwrap_or(tail).trim_start();
            call.starts_with('(') || enum_member_guard::generic_invocation_tail(call)
        })
}

/// The relation pre-filter also reads qualified names on exported entry
/// stand-ins. Its final identity check uses the namespace-member flag.
pub(super) fn member_name(owner: &TypeScriptOwner) -> Option<(&str, &str)> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || owner.class_name.is_some()
    {
        return None;
    }
    owner.name.split_once('.')
}
