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
//! this`, a `Reflect`/`Object` write whose first argument is `this`, or any
//! other bare `this` outside a direct member read/write or an established
//! statement-level freezing intrinsic. Nested member projections and
//! constructor/prototype/`__proto__` projections are not direct member
//! accesses. Dynamic code (`eval`, `Function` or `with`) can mutate the
//! instance or intrinsics outside visible syntax and is opaque; computed
//! global or string-literal dynamic-constructor access is included. Storing
//! `this` in any variable, property or container is opaque immediately; no
//! carrier-alias shape is enumerated. A
//! second declaration or a reassignment of the class name, or any mention in
//! the file of `defineProperty`, `defineProperties`, `setPrototypeOf`,
//! `__proto__` or `<Class>.prototype`. A class expression,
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

/// Whether runtime imports in this file can rewrite intrinsics before class
/// code runs. The module that supplies an `extends` base is the target-side
/// import needed by the class itself; the test runner is the other narrow
/// exception. Every side-effect or unrelated runtime import is opaque because
/// its module evaluation order precedes the constructor's freezing call.
fn imports_make_freezing_intrinsics_uncertain(
    body: &oxc_allocator::Vec<'_, Statement<'_>>,
    heritage_base_names: &HashSet<&str>,
) -> bool {
    body.iter().any(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return false;
        };
        if import.import_kind.is_type() {
            return false;
        }
        let Some(specifiers) = &import.specifiers else {
            return true;
        };
        if specifiers.is_empty() {
            return true;
        }
        let specifier = import.source.value.as_str();
        if super::pass_through_input::test_runner_module(specifier) {
            return false;
        }
        !specifiers
            .iter()
            .any(|specifier| heritage_base_names.contains(specifier.local().name.as_str()))
    })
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
    let heritage_base_names: HashSet<&str> = classes
        .iter()
        .filter_map(|(class, _, _)| {
            class.super_class.as_ref().and_then(|base| {
                if let Expression::Identifier(base) = unwrap_type_wrappers(base) {
                    Some(base.name.as_str())
                } else {
                    None
                }
            })
        })
        .collect();
    let file_opaque = FILE_OPAQUE_WORDS.iter().any(|word| source.contains(word));
    // Whitespace-free text, so `SpecialCart .prototype` and `this .apply =`
    // read like their unspaced forms.
    let compact_source: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    let freezing_intrinsics_uncertain =
        imports_make_freezing_intrinsics_uncertain(body, &heritage_base_names)
            || intrinsic_roots_shadowed(body)
            || freezing_member_rewritten(body)
            || (["freeze", "seal", "preventExtensions"]
                .iter()
                .any(|member| source.contains(member))
                && super::pass_through_input::intrinsic_roots_may_be_rewritten(body, source));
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
            || rewriting_call_takes_this(class, freezing_intrinsics_uncertain);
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
        members.extend(this_member_write_names(class));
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

/// `true` when `expression` mentions `this` anywhere, including as the
/// receiver object of a method callee. Call and constructor receivers need
/// this broader scan: `this.method()` hands the instance to that method even
/// though the same spelling as a plain property read would not expose it.
fn expression_mentions_this(expression: &Expression<'_>) -> bool {
    use oxc_ast_visit::Visit;

    #[derive(Default)]
    struct Visitor {
        found: bool,
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_this_expression(&mut self, _expression: &oxc_ast::ast::ThisExpression) {
            self.found = true;
        }
    }

    let mut visitor = Visitor::default();
    visitor.visit_expression(expression);
    visitor.found
}

/// The exact statement-level freezing call that is allowed to mention `this`.
/// Anything nested in a larger expression is not exempted: its result is the
/// same object, so storing or forwarding that result is itself an escape.
fn established_freezing_statement<'a>(
    expression: &'a Expression<'a>,
    freezing_intrinsics_uncertain: bool,
) -> Option<&'a oxc_ast::ast::CallExpression<'a>> {
    if freezing_intrinsics_uncertain {
        return None;
    }
    let Expression::CallExpression(call) = unwrap_type_wrappers(expression) else {
        return None;
    };
    if !non_overwriting_intrinsic_access(call.callee.get_inner_expression())
        || call.arguments.len() != 1
    {
        return None;
    }
    let argument = call.arguments.first()?.as_expression()?;
    matches!(
        unwrap_type_wrappers(argument),
        Expression::ThisExpression(_)
    )
    .then_some(call)
}

/// `true` when class code exposes `this` outside a direct member read/write
/// or an established statement-level freezing intrinsic. There is deliberately no
/// carrier fixed point here: storing `this` in a binding, property, array,
/// object, template hole, return value, or opaque call/new makes the class
/// opaque immediately, whichever local alias later carries that value.
fn rewriting_call_takes_this(class: &Class<'_>, freezing_intrinsics_uncertain: bool) -> bool {
    use oxc_ast_visit::{Visit, walk};

    #[derive(Default)]
    struct Visitor {
        freezing_intrinsics_uncertain: bool,
        this_spans: HashSet<(u32, u32)>,
        member_object_this_spans: HashSet<(u32, u32)>,
        nested_member_object_this_spans: HashSet<(u32, u32)>,
        freezing_call_spans: Vec<(u32, u32)>,
        receiver_exposes_this: bool,
    }

    impl Visitor {
        fn collect_this_spans(expression: &Expression<'_>) -> Vec<(u32, u32)> {
            #[derive(Default)]
            struct ThisSpans {
                spans: Vec<(u32, u32)>,
            }

            impl<'a> Visit<'a> for ThisSpans {
                fn visit_this_expression(&mut self, expression: &oxc_ast::ast::ThisExpression) {
                    self.spans
                        .push((expression.span.start, expression.span.end));
                }
            }

            let mut visitor = ThisSpans::default();
            visitor.visit_expression(expression);
            visitor.spans
        }

        fn arguments_mention_this(arguments: &[oxc_ast::ast::Argument<'_>]) -> bool {
            arguments.iter().any(|argument| {
                if let oxc_ast::ast::Argument::SpreadElement(spread) = argument {
                    expression_mentions_this(&spread.argument)
                } else {
                    argument
                        .as_expression()
                        .is_some_and(expression_mentions_this)
                }
            })
        }

        /// Direct `this.member` reads/writes are the narrow non-opaque shape.
        /// Once that member value is itself projected (`this.member.nested`,
        /// `this.constructor`, or `this.constructor.prototype`), the result is
        /// no longer a direct instance-member access and the underlying `this`
        /// is not exempted even when the inner member node is visited later.
        fn mark_member_object_this(
            &mut self,
            expression: &Expression<'_>,
            sensitive_projection: bool,
        ) {
            if let Expression::ThisExpression(this_expression) = unwrap_type_wrappers(expression) {
                let span = (this_expression.span.start, this_expression.span.end);
                if sensitive_projection {
                    self.nested_member_object_this_spans.insert(span);
                } else {
                    self.member_object_this_spans.insert(span);
                }
                return;
            }
            if expression_mentions_this(expression) {
                self.nested_member_object_this_spans
                    .extend(Self::collect_this_spans(expression));
            }
        }

        fn freezing_call_contains(&self, span: oxc_span::Span) -> bool {
            self.freezing_call_spans
                .iter()
                .any(|(start, end)| span.start >= *start && span.end <= *end)
        }

        fn exposes_this(&self) -> bool {
            self.receiver_exposes_this
                || self.this_spans.iter().any(|span| {
                    (!self.member_object_this_spans.contains(span)
                        || self.nested_member_object_this_spans.contains(span))
                        && !self.freezing_call_contains(oxc_span::Span::new(span.0, span.1))
                })
        }
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_expression_statement(
            &mut self,
            statement: &oxc_ast::ast::ExpressionStatement<'a>,
        ) {
            if let Some(call) = established_freezing_statement(
                &statement.expression,
                self.freezing_intrinsics_uncertain,
            ) {
                self.freezing_call_spans
                    .push((call.span.start, call.span.end));
            }
            walk::walk_expression_statement(self, statement);
        }

        fn visit_this_expression(&mut self, expression: &oxc_ast::ast::ThisExpression) {
            self.this_spans
                .insert((expression.span.start, expression.span.end));
        }

        fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.receiver_exposes_this |=
                super::pass_through_input::dynamic_code_name(identifier.name.as_str());
        }

        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.receiver_exposes_this |=
                super::pass_through_input::dynamic_code_name(identifier.name.as_str());
        }

        fn visit_identifier_name(&mut self, identifier: &oxc_ast::ast::IdentifierName<'a>) {
            self.receiver_exposes_this |=
                super::pass_through_input::dynamic_code_name(identifier.name.as_str());
        }

        fn visit_ts_type(&mut self, _type: &oxc_ast::ast::TSType<'a>) {}

        fn visit_with_statement(&mut self, statement: &oxc_ast::ast::WithStatement<'a>) {
            self.receiver_exposes_this = true;
            walk::walk_with_statement(self, statement);
        }

        fn visit_static_member_expression(
            &mut self,
            member: &oxc_ast::ast::StaticMemberExpression<'a>,
        ) {
            self.receiver_exposes_this |= member.property.name.as_str() == "constructor";
            let sensitive =
                matches!(
                    member.property.name.as_str(),
                    "constructor" | "prototype" | "__proto__"
                ) || super::pass_through_input::member_projection_is_sensitive(&member.object);
            self.mark_member_object_this(&member.object, sensitive);
            walk::walk_static_member_expression(self, member);
        }

        fn visit_computed_member_expression(
            &mut self,
            member: &oxc_ast::ast::ComputedMemberExpression<'a>,
        ) {
            self.receiver_exposes_this |=
                super::pass_through_input::computed_member_dynamic_code_access(member);
            let sensitive = member
                .static_property_name()
                .map(|name| matches!(name.as_ref(), "constructor" | "prototype" | "__proto__"))
                .unwrap_or(true)
                || super::pass_through_input::member_projection_is_sensitive(&member.object);
            self.mark_member_object_this(&member.object, sensitive);
            walk::walk_computed_member_expression(self, member);
        }

        fn visit_private_field_expression(
            &mut self,
            member: &oxc_ast::ast::PrivateFieldExpression<'a>,
        ) {
            let sensitive =
                super::pass_through_input::member_projection_is_sensitive(&member.object);
            self.mark_member_object_this(&member.object, sensitive);
            walk::walk_private_field_expression(self, member);
        }

        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            let span = call.span;
            let exempt = self
                .freezing_call_spans
                .iter()
                .any(|(start, end)| span.start == *start && span.end == *end);
            if !exempt
                && (expression_mentions_this(call.callee.get_inner_expression())
                    || Self::arguments_mention_this(&call.arguments))
            {
                self.receiver_exposes_this = true;
            }
            walk::walk_call_expression(self, call);
        }

        fn visit_new_expression(&mut self, new: &oxc_ast::ast::NewExpression<'a>) {
            if expression_mentions_this(new.callee.get_inner_expression())
                || Self::arguments_mention_this(&new.arguments)
            {
                self.receiver_exposes_this = true;
            }
            walk::walk_new_expression(self, new);
        }

        fn visit_tagged_template_expression(
            &mut self,
            tagged: &oxc_ast::ast::TaggedTemplateExpression<'a>,
        ) {
            if expression_mentions_this(tagged.tag.get_inner_expression())
                || tagged
                    .quasi
                    .expressions
                    .iter()
                    .any(expression_mentions_this)
            {
                self.receiver_exposes_this = true;
            }
            walk::walk_tagged_template_expression(self, tagged);
        }
    }

    let mut visitor = Visitor {
        freezing_intrinsics_uncertain,
        ..Visitor::default()
    };
    visitor.visit_class(class);
    visitor.exposes_this()
}

/// `true` when the file writes a freezing member through any object spelling.
/// The object does not need to be established as an `Object`/`Reflect` alias: an
/// unproven target may be either namespace, and a dynamic computed key may be
/// one of the freezing members. This only withholds the narrow freezing
/// exception, never grants credit.
fn freezing_member_rewritten(body: &oxc_allocator::Vec<'_, Statement<'_>>) -> bool {
    use oxc_ast_visit::Visit;

    fn freezing_name(name: &str) -> bool {
        matches!(name, "freeze" | "seal" | "preventExtensions")
    }

    #[derive(Default)]
    struct Visitor {
        found: bool,
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            use oxc_ast::ast::SimpleAssignmentTarget as Target;
            match target {
                Target::StaticMemberExpression(member) => {
                    self.found |= freezing_name(member.property.name.as_str());
                }
                Target::ComputedMemberExpression(member) => {
                    self.found |= member
                        .static_property_name()
                        .map(|name| freezing_name(name.as_ref()))
                        .unwrap_or(true);
                }
                _ => {}
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }
    }

    let mut visitor = Visitor::default();
    for statement in body {
        visitor.visit_statement(statement);
    }
    visitor.found
}

/// `true` when the file binds `Object` or `Reflect` anywhere, however nested.
/// Type-only false entries only withhold credit; a runtime shadow means the
/// apparent freezing call is not an established intrinsic.
fn intrinsic_roots_shadowed(body: &oxc_allocator::Vec<'_, Statement<'_>>) -> bool {
    use oxc_ast_visit::Visit;

    #[derive(Default)]
    struct Visitor {
        found: bool,
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
            if matches!(identifier.name.as_str(), "Object" | "Reflect") {
                self.found = true;
            }
        }
    }

    let mut visitor = Visitor::default();
    for statement in body {
        visitor.visit_statement(statement);
    }
    visitor.found
}

fn non_overwriting_intrinsic_access(expression: &Expression<'_>) -> bool {
    [
        ("Object", "freeze"),
        ("Object", "seal"),
        ("Object", "preventExtensions"),
        ("Reflect", "preventExtensions"),
    ]
    .iter()
    .any(|(object, method)| expression.is_specific_member_access(object, method))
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

/// Names assigned or deleted through a member whose receiver unwraps to
/// `this`. The AST scan is the precise inventory: parentheses, type wrappers
/// and whitespace do not change the runtime receiver but do defeat the older
/// textual `this.` spelling.
fn this_member_write_names(class: &Class<'_>) -> Vec<String> {
    use oxc_ast_visit::{Visit, walk};

    fn object_is_this(expression: &Expression<'_>) -> bool {
        matches!(
            unwrap_type_wrappers(expression),
            Expression::ThisExpression(_)
        )
    }

    fn member_write_name(expression: &Expression<'_>) -> Option<String> {
        match unwrap_type_wrappers(expression) {
            Expression::StaticMemberExpression(member) if object_is_this(&member.object) => {
                Some(member.property.name.to_string())
            }
            Expression::ComputedMemberExpression(member) if object_is_this(&member.object) => {
                member
                    .static_property_name()
                    .map(|name| name.as_ref().to_string())
            }
            _ => None,
        }
    }

    fn assignment_target_name(target: &oxc_ast::ast::SimpleAssignmentTarget<'_>) -> Option<String> {
        use oxc_ast::ast::SimpleAssignmentTarget as Target;
        match target {
            Target::StaticMemberExpression(member) if object_is_this(&member.object) => {
                Some(member.property.name.to_string())
            }
            Target::ComputedMemberExpression(member) if object_is_this(&member.object) => member
                .static_property_name()
                .map(|name| name.as_ref().to_string()),
            Target::TSAsExpression(wrapped) => member_write_name(&wrapped.expression),
            Target::TSSatisfiesExpression(wrapped) => member_write_name(&wrapped.expression),
            Target::TSNonNullExpression(wrapped) => member_write_name(&wrapped.expression),
            Target::TSTypeAssertion(wrapped) => member_write_name(&wrapped.expression),
            _ => None,
        }
    }

    #[derive(Default)]
    struct Visitor {
        names: Vec<String>,
    }

    impl<'a> Visit<'a> for Visitor {
        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            if let Some(name) = assignment_target_name(target)
                && !self.names.contains(&name)
            {
                self.names.push(name);
            }
            walk::walk_simple_assignment_target(self, target);
        }

        fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
            if unary.operator == oxc_ast::ast::UnaryOperator::Delete
                && let Some(name) = member_write_name(&unary.argument)
                && !self.names.contains(&name)
            {
                self.names.push(name);
            }
            walk::walk_unary_expression(self, unary);
        }
    }

    let mut visitor = Visitor::default();
    visitor.visit_class(class);
    visitor.names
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
