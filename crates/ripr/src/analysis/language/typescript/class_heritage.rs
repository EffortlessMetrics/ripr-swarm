//! Classes that inherit a changed instance member (#15924).
//!
//! A test that builds `new SpecialCart()` and calls `apply` runs
//! `BaseCart.apply` when `SpecialCart extends BaseCart` and nothing between
//! them supplies another `apply`:
//!
//! ```ts
//! // src/cart.ts
//! export class BaseCart { apply(amount: number) { /* changed */ } }
//! // src/special.ts
//! import { BaseCart } from './cart';
//! export class SpecialCart extends BaseCart { extra() { return 1; } }
//! ```
//!
//! This module records, per source file, the top-level class declarations
//! that extend a plain identifier, with every name the class can put on an
//! instance or its prototype. The workspace-level walk that binds a base
//! identifier to the changed owner's class is
//! `ReExportIndex::inheriting_subclasses`; it reads these facts and refuses a
//! class that declares the member, or that is [`ClassHeritageFact::opaque`].
//!
//! Syntax-only and fail-closed. A class is opaque (never followed) when it
//! or its file can supply or replace a member without naming it as a plain
//! identifier key: a decorator, a computed, string or numeric key, a static
//! block, a constructor that returns a value, `this[...]`, `Object.assign(
//! this`, a `Reflect`/`Object` write whose first argument is `this`, a second
//! declaration or a reassignment of the class name, or any mention in the file
//! of `defineProperty`, `defineProperties`, `setPrototypeOf`, `__proto__` or
//! `<Class>.prototype`. A class expression,
//! a class nested in a function or namespace, and a mixin, call or member
//! heritage (`extends mixin(Base)`, `extends ns.Base`) are not recorded.

use super::*;
use std::collections::{BTreeMap, HashSet};

/// One top-level class declaration that extends a plain identifier.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ClassHeritageFact {
    /// The class's own name.
    pub(crate) name: String,
    /// The identifier after `extends`, as written in the file.
    pub(crate) base: String,
    /// The class is importable under its own name or as the default export:
    /// `export class`, `export default class`, or a same-name `export { C }`.
    pub(crate) exported: bool,
    /// `export default class`.
    pub(crate) default_export: bool,
    /// Every name the class declares or assigns on `this`: methods,
    /// accessors, fields (instance and static), constructor parameter
    /// properties and `this.<name> =` targets.
    pub(crate) members: Vec<String>,
    /// The class may supply or replace a member this record cannot name.
    pub(crate) opaque: bool,
}

impl ClassHeritageFact {
    /// Approximate retained bytes, for the export-facts cache bound.
    pub(crate) fn approx_bytes(&self) -> usize {
        self.name.len()
            + self.base.len()
            + self
                .members
                .iter()
                .map(|member| member.len() + 1)
                .sum::<usize>()
            + 4
    }
}

/// File-wide text that can rewire any class without naming its members.
const FILE_OPAQUE_WORDS: [&str; 4] = [
    "defineProperty",
    "defineProperties",
    "setPrototypeOf",
    "__proto__",
];

/// Whether the file's text can replace a class member from outside a class
/// body: any [`FILE_OPAQUE_WORDS`], `prototype` or `Object.assign` mention.
/// Text-level, so it can only over-report.
pub(crate) fn rewires_prototypes(source: &str) -> bool {
    FILE_OPAQUE_WORDS.iter().any(|word| source.contains(word))
        || source.contains("prototype")
        || source.contains("Object.assign")
}

/// The top-level class declarations the file's text rebinds (`Cart = class
/// {...}`): the name no longer has to hold the declared class.
pub(crate) fn rebound_class_names(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> Vec<String> {
    let mut names = Vec::new();
    for statement in body {
        let class = match statement {
            Statement::ClassDeclaration(class) => Some(&**class),
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref() {
                Some(Declaration::ClassDeclaration(class)) => Some(&**class),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::ClassDeclaration(class) => Some(&**class),
                _ => None,
            },
            _ => None,
        };
        if let Some(id) = class.and_then(|class| class.id.as_ref())
            && super::tests_extract::identifier_written_strictly(source, id.name.as_str())
        {
            names.push(id.name.as_str().to_string());
        }
    }
    names
}

/// The heritage facts of one parsed module.
pub(crate) fn class_heritage_facts(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> Vec<ClassHeritageFact> {
    // (class, exported, default export)
    let mut classes: Vec<(&Class<'_>, bool, bool)> = Vec::new();
    let mut listed_exports: Vec<String> = Vec::new();
    for statement in body {
        match statement {
            Statement::ClassDeclaration(class) => classes.push((class, false, false)),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::ClassDeclaration(class)) = export.declaration.as_ref() {
                    classes.push((class, true, false));
                } else if export.declaration.is_none()
                    && export.source.is_none()
                    && export.export_kind != ImportOrExportKind::Type
                {
                    for specifier in &export.specifiers {
                        if specifier.export_kind == ImportOrExportKind::Type {
                            continue;
                        }
                        if let (Some(local), Some(exported)) = (
                            module_export_name_text(&specifier.local),
                            module_export_name_text(&specifier.exported),
                        ) && local == exported
                        {
                            listed_exports.push(local);
                        }
                    }
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
                    classes.push((class, true, true));
                }
            }
            _ => {}
        }
    }
    if !classes
        .iter()
        .any(|(class, _, _)| class.super_class.is_some())
    {
        return Vec::new();
    }
    let mut declared: BTreeMap<&str, usize> = BTreeMap::new();
    for (class, _, _) in &classes {
        if let Some(id) = class.id.as_ref() {
            *declared.entry(id.name.as_str()).or_default() += 1;
        }
    }
    let file_opaque = FILE_OPAQUE_WORDS.iter().any(|word| source.contains(word));
    // Whitespace-free text, so `SpecialCart .prototype` and `this .apply =`
    // read like their unspaced forms.
    let compact_source: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    let mut facts = Vec::new();
    for (class, exported, default_export) in classes {
        let (Some(id), Some(base)) = (class.id.as_ref(), class.super_class.as_ref()) else {
            continue;
        };
        let Expression::Identifier(base) = unwrap_type_wrappers(base) else {
            continue;
        };
        let name = id.name.as_str();
        let text = source
            .get(class.span.start as usize..class.span.end as usize)
            .unwrap_or_default();
        let mut members: Vec<String> = Vec::new();
        let mut opaque = file_opaque
            || !class.decorators.is_empty()
            || declared.get(name) != Some(&1)
            || super::tests_extract::identifier_written_strictly(source, name)
            // The base binding may be rebound before `extends` reads it.
            || super::tests_extract::identifier_written_strictly(source, base.name.as_str())
            || compact_source.contains(&format!("{name}.prototype"))
            || text.is_empty()
            || super::instance_factories::this_written_without_a_name(text)
            || intrinsic_write_targets_this(class);
        for element in &class.body.body {
            let (key, computed) = match element {
                ClassElement::MethodDefinition(method) => {
                    if !method.decorators.is_empty() {
                        opaque = true;
                    }
                    if method.kind == oxc_ast::ast::MethodDefinitionKind::Constructor {
                        let constructor = source
                            .get(method.span.start as usize..method.span.end as usize)
                            .unwrap_or_default();
                        // A constructor that returns a value hands back
                        // another object.
                        if returns_a_value(constructor) {
                            opaque = true;
                        }
                        for parameter in &method.value.params.items {
                            if parameter.accessibility.is_some()
                                || parameter.readonly
                                || parameter.r#override
                            {
                                match parameter.pattern.get_binding_identifier() {
                                    Some(binding) => {
                                        members.push(binding.name.as_str().to_string())
                                    }
                                    None => opaque = true,
                                }
                            }
                        }
                    }
                    (&method.key, method.computed)
                }
                ClassElement::PropertyDefinition(field) => {
                    if !field.decorators.is_empty() {
                        opaque = true;
                    }
                    (&field.key, field.computed)
                }
                ClassElement::AccessorProperty(field) => {
                    if !field.decorators.is_empty() {
                        opaque = true;
                    }
                    (&field.key, field.computed)
                }
                ClassElement::StaticBlock(_) => {
                    opaque = true;
                    continue;
                }
                ClassElement::TSIndexSignature(_) => continue,
            };
            match key {
                // A `#private` name is never the public member.
                PropertyKey::PrivateIdentifier(_) => {}
                key => match property_key_name(key).filter(|_| !computed) {
                    Some(member) => members.push(member),
                    None => opaque = true,
                },
            }
        }
        members.extend(this_rebound_names(text));
        let compact_text: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        members.extend(this_rebound_names(&compact_text));
        members.sort();
        members.dedup();
        facts.push(ClassHeritageFact {
            name: name.to_string(),
            base: base.name.as_str().to_string(),
            exported: exported || listed_exports.iter().any(|listed| listed == name),
            default_export,
            members,
            opaque,
        });
    }
    facts
}

/// `true` when a call inside the class writes or deletes instance members
/// through a reflective intrinsic whose first argument is `this`. The AST walk
/// makes whitespace and comments irrelevant and follows small alias chains so
/// `const write = Reflect.set` cannot bypass the rule.
fn intrinsic_write_targets_this(class: &Class<'_>) -> bool {
    use oxc_ast_visit::Visit;

    #[derive(Default)]
    struct Visitor {
        intrinsic_aliases: HashSet<String>,
        namespace_aliases: HashSet<String>,
        identifier_aliases: Vec<(String, String)>,
        member_aliases: Vec<(String, String, String)>,
        aliased_this_calls: Vec<String>,
        found: bool,
    }

    impl Visitor {
        fn record_alias_initializer(&mut self, name: &str, expression: &Expression<'_>) {
            match expression.get_inner_expression() {
                expression if is_mutation_intrinsic_access(expression) => {
                    self.intrinsic_aliases.insert(name.to_string());
                }
                Expression::StaticMemberExpression(member)
                    if mutation_method_name(member.property.name.as_str()) =>
                {
                    if let Expression::Identifier(object) = member.object.get_inner_expression() {
                        self.member_aliases.push((
                            name.to_string(),
                            object.name.to_string(),
                            member.property.name.to_string(),
                        ));
                    }
                }
                Expression::Identifier(identifier) => {
                    self.identifier_aliases
                        .push((name.to_string(), identifier.name.to_string()));
                }
                _ => {}
            }
        }

        fn record_destructured_intrinsics(
            &mut self,
            pattern: &oxc_ast::ast::ObjectPattern<'_>,
            object: &str,
        ) {
            for property in &pattern.properties {
                let Some(key) = property.key.static_name() else {
                    continue;
                };
                if !mutation_method_name(key.as_ref()) {
                    continue;
                }
                let value = match &property.value {
                    oxc_ast::ast::BindingPattern::AssignmentPattern(default) => &default.left,
                    value => value,
                };
                if let oxc_ast::ast::BindingPattern::BindingIdentifier(identifier) = value {
                    self.member_aliases.push((
                        identifier.name.to_string(),
                        object.to_string(),
                        key.as_ref().to_string(),
                    ));
                }
            }
        }

        fn is_namespace_alias(&self, name: &str) -> bool {
            matches!(name, "Object" | "Reflect") || self.namespace_aliases.contains(name)
        }

        fn resolve_aliases(&mut self) {
            loop {
                let mut changed = false;
                for (name, target) in &self.identifier_aliases {
                    if self.intrinsic_aliases.contains(target)
                        && self.intrinsic_aliases.insert(name.clone())
                    {
                        changed = true;
                    }
                    if self.is_namespace_alias(target)
                        && self.namespace_aliases.insert(name.clone())
                    {
                        changed = true;
                    }
                }
                for (name, object, _) in &self.member_aliases {
                    if self.is_namespace_alias(object)
                        && self.intrinsic_aliases.insert(name.clone())
                    {
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            self.found |= self
                .aliased_this_calls
                .iter()
                .any(|callee| self.intrinsic_aliases.contains(callee));
        }
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
            if let Some(init) = &declarator.init {
                match &declarator.id {
                    oxc_ast::ast::BindingPattern::BindingIdentifier(identifier) => {
                        self.record_alias_initializer(identifier.name.as_str(), init);
                    }
                    oxc_ast::ast::BindingPattern::ObjectPattern(pattern) => {
                        if let Expression::Identifier(object) = init.get_inner_expression() {
                            self.record_destructured_intrinsics(pattern, object.name.as_str());
                        }
                    }
                    _ => {}
                }
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, declarator);
        }

        fn visit_assignment_expression(
            &mut self,
            assignment: &oxc_ast::ast::AssignmentExpression<'a>,
        ) {
            if assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                && let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(identifier) =
                    &assignment.left
            {
                self.record_alias_initializer(identifier.name.as_str(), &assignment.right);
            }
            oxc_ast_visit::walk::walk_assignment_expression(self, assignment);
        }

        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if intrinsic_call_writes_this(call) {
                self.found = true;
            } else if first_argument_is_this(call)
                && let Expression::Identifier(identifier) = call.callee.get_inner_expression()
            {
                self.aliased_this_calls.push(identifier.name.to_string());
            }
            oxc_ast_visit::walk::walk_call_expression(self, call);
        }
    }

    let mut visitor = Visitor::default();
    visitor.visit_class(class);
    visitor.resolve_aliases();
    visitor.found
}

fn first_argument_is_this(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    call.arguments
        .first()
        .and_then(|argument| argument.as_expression())
        .is_some_and(|target| {
            matches!(target.get_inner_expression(), Expression::ThisExpression(_))
        })
}

fn mutation_method_name(name: &str) -> bool {
    matches!(
        name,
        "assign"
            | "defineProperty"
            | "defineProperties"
            | "set"
            | "deleteProperty"
            | "setPrototypeOf"
    )
}

fn is_mutation_intrinsic_access(expression: &Expression<'_>) -> bool {
    [
        ("Object", "assign"),
        ("Object", "defineProperty"),
        ("Object", "defineProperties"),
        ("Object", "setPrototypeOf"),
        ("Reflect", "set"),
        ("Reflect", "defineProperty"),
        ("Reflect", "deleteProperty"),
        ("Reflect", "setPrototypeOf"),
    ]
    .iter()
    .any(|(object, method)| expression.is_specific_member_access(object, method))
}

fn intrinsic_call_writes_this(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    first_argument_is_this(call) && is_mutation_intrinsic_access(call.callee.get_inner_expression())
}

/// `true` when `constructor` holds a `return` that is not a bare `return;`.
/// Text-level, nested functions included: it can only over-report.
fn returns_a_value(constructor: &str) -> bool {
    constructor.match_indices("return").any(|(idx, _)| {
        let before = constructor[..idx].chars().next_back();
        let rest = &constructor[idx + "return".len()..];
        before.is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
            && rest
                .chars()
                .next()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
            && !rest.trim_start().starts_with([';', '}'])
    })
}

/// Names the class text assigns, deletes or defines on `this`.
fn this_rebound_names(class_text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (idx, _) in class_text.match_indices("this.") {
        let name: String = class_text[idx + "this.".len()..]
            .chars()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .collect();
        if !name.is_empty()
            && !names.contains(&name)
            && super::class_entries::rebinds_this_member(class_text, &name)
        {
            names.push(name);
        }
    }
    names
}
