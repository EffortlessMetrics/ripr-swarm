//! Members of an exported class as entries of the module-entry graph
//! (#17560).
//!
//! ```ts
//! const validate = (interval: number, strict: boolean): void => {
//!   if (strict && interval === 0) throw new TypeError('...'); // changed
//! };
//! export default class Queue {
//!   constructor(options) { validate(options.interval, options.strict); }
//! }
//! ```
//!
//! A test cannot call the module-private `validate`, but `new Queue({...})`
//! runs it. A test of an exported function that calls `validate` already
//! relates through the module-entry graph; this module gives the class's
//! constructor, plain instance methods and getters the same standing: each is
//! an exported entry `Class::member` of the graph, whose stand-in in
//! `module_entry_owner` is the class member itself, so a test relates only
//! when it constructs the class, calls the method or reads the getter on a
//! receiver it built, through the existing receiver relation and its guards.
//!
//! Reach only. The relation is the existing weaker-than-direct module entry:
//! it never lends `exposed`, and an exact oracle behind it reads unknown.
//!
//! Fail-closed. A class is followed only when it is named, not abstract or
//! ambient, has no class decorator and no `@` anywhere in its code (a member
//! decorator may replace a method), and the module never reassigns its name.
//! A member is an entry only when it is a non-static, non-computed
//! constructor, plain method or getter with a body (no generator, whose body
//! runs only when its iterator advances), keyed by a plain identifier that no
//! other member of the class shares, and, for a method or getter, the class
//! never rebinds it on `this`, the module never assigns a member of that name
//! on any receiver and never names it as a literal bracket key. An `extends`
//! clause does not refuse the class: the test constructs this class and calls
//! the member it declares, the premise the direct method-owner relation
//! already uses for a subclass.

use super::class_entries::{assigns_member_named, rebinds_this_member};
use super::module_class_nodes::mentions_literal_key;
use super::module_entries::{
    blank_spans, function_references, returned_functions, returned_generators,
};
use super::*;
use oxc_ast::ast::{Class, ClassElement, Function, MethodDefinitionKind, PropertyKey};
use std::collections::BTreeMap;

/// One followable member of an exported class: `key` is `Class::member`, a
/// graph key no top-level declaration or module-private class method
/// (`Class.method`) can share.
pub(super) struct ExportedClassMember<'s> {
    pub(super) key: String,
    pub(super) entry: TypeScriptModuleEntry,
    /// The member's whole text, the scope of its calls.
    pub(super) text: &'s str,
    /// `text` with the functions and generators its body returns blanked:
    /// calling the member runs none of their bodies (`makeTask(n) { return ()
    /// => runTask(n); }` never calls `runTask`), so their bare calls are not
    /// the entry's calls.
    pub(super) calls: std::borrow::Cow<'s, str>,
    /// Params and body only: the member's own `name(...) {` header must not
    /// count as a shadowing declaration of `name` (#19507).
    pub(super) shadow_scope: std::borrow::Cow<'s, str>,
    /// Names the member's code reads and never binds, nested functions
    /// included: the imported values it may use (#12950).
    pub(super) references: Vec<&'s str>,
}

/// An exported class declaration the graph may follow, before the
/// module-wide checks: `default_export` is `true` for `export default class`.
pub(super) struct ExportedClass<'s> {
    class: &'s Class<'s>,
    default_export: bool,
    text: &'s str,
}

impl<'s> ExportedClass<'s> {
    pub(super) fn new(class: &'s Class<'s>, source: &'s str, default_export: bool) -> Self {
        Self {
            class,
            default_export,
            text: span_text(source, class.span),
        }
    }

    /// The whole class text.
    pub(super) fn text(&self) -> &'s str {
        self.text
    }

    fn name(&self) -> Option<&'s str> {
        self.class.id.as_ref().map(|id| id.name.as_str())
    }
}

/// The members of `classes` that are entries. `masked` is `source` with
/// comments and literals masked, in source byte coordinates; `reassigned`
/// answers whether the module ever writes a name.
pub(super) fn exported_class_members<'s>(
    classes: &[ExportedClass<'s>],
    source: &'s str,
    masked: &str,
    reassigned: impl Fn(&str) -> bool,
) -> Vec<ExportedClassMember<'s>> {
    let mut members = Vec::new();
    for exported in classes {
        let Some(class_name) = exported.name() else {
            continue;
        };
        let class = exported.class;
        let class_text = exported.text;
        if class.r#abstract
            || class.declare
            || !class.decorators.is_empty()
            || ts_mask_literals_and_comments(class_text).contains('@')
            || reassigned(class_name)
            || classes
                .iter()
                .filter(|other| other.name() == Some(class_name))
                .count()
                != 1
        {
            continue;
        }
        // Every member name, so a method that shares its name with a field,
        // an accessor, a static or an overload implementation is no entry.
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for element in &class.body.body {
            let key = match element {
                ClassElement::MethodDefinition(method) => {
                    // An overload signature carries no body and is not a
                    // member.
                    if method.value.body.is_none() {
                        continue;
                    }
                    &method.key
                }
                ClassElement::PropertyDefinition(property) => &property.key,
                ClassElement::AccessorProperty(property) => &property.key,
                _ => continue,
            };
            if let Some(name) = counted_name(key) {
                *counts.entry(name).or_default() += 1;
            }
        }
        for element in &class.body.body {
            let ClassElement::MethodDefinition(method) = element else {
                continue;
            };
            let PropertyKey::StaticIdentifier(name) = &method.key else {
                continue;
            };
            let name = name.name.as_str();
            if method.r#static
                || method.computed
                || method.value.body.is_none()
                || method.value.generator
                || !method.decorators.is_empty()
                || counts.get(name) != Some(&1)
            {
                continue;
            }
            let method_kind = match method.kind {
                MethodDefinitionKind::Constructor => TypeScriptMethodKind::Constructor,
                MethodDefinitionKind::Method => TypeScriptMethodKind::Ordinary,
                MethodDefinitionKind::Get => TypeScriptMethodKind::Getter,
                MethodDefinitionKind::Set => continue,
            };
            // A method or getter the module may replace (`this.add = ...`,
            // `Queue.prototype.add = ...`, `["add"]`,
            // `Object.defineProperty(Queue.prototype, 'add', ...)`) may be
            // anything when called. The descriptor call names the member in
            // a string the masked text blanks, so it is read on the source
            // too; a match inside a comment or string only withholds the
            // entry. `new Class(...)` always runs the declared constructor.
            if method_kind != TypeScriptMethodKind::Constructor
                && (rebinds_this_member(class_text, name)
                    || assigns_member_named(masked, name)
                    || assigns_member_named(source, name)
                    || mentions_literal_key(source, name))
            {
                continue;
            }
            let text = span_text(source, method.span);
            let shadow_scope = member_shadow_scope(source, &method.value);
            let calls = member_calls_text(source, method.span, &method.value);
            members.push(ExportedClassMember {
                key: format!("{class_name}::{name}"),
                entry: TypeScriptModuleEntry {
                    name: name.to_string(),
                    exported_as_default: false,
                    object_property: None,
                    class_member: None,
                    decorated: None,
                    instance_factory: false,
                    instance_kind: TypeScriptInstanceKind::default(),
                    hops: 0,
                    cross_module: None,
                    closure: false,
                    callback_factory: None,
                    commonjs_whole: false,
                    exported_class: Some(TypeScriptExportedClassMember {
                        class_name: class_name.to_string(),
                        default_export: exported.default_export,
                        method_kind,
                    }),
                },
                text,
                calls,
                shadow_scope,
                references: function_references(&method.value),
            });
        }
    }
    members
}

/// The name a member key counts under: a quoted key (`"add"() {}`) shares
/// the name of the identifier it spells. A number or private key never
/// equals a plain identifier.
fn counted_name<'k>(key: &'k PropertyKey<'k>) -> Option<&'k str> {
    match key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.as_str()),
        PropertyKey::StringLiteral(literal) => Some(literal.value.as_str()),
        _ => None,
    }
}

fn span_text(source: &str, span: oxc_span::Span) -> &str {
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or_default()
}

/// Executable call text for a member entry: formal parameters and body, with
/// the member key/header and returned nested functions blanked (#19507).
fn member_calls_text<'s>(
    source: &'s str,
    method_span: oxc_span::Span,
    function: &Function<'s>,
) -> std::borrow::Cow<'s, str> {
    let text = span_text(source, method_span);
    let base = method_span.start;
    let mut blanks: Vec<oxc_span::Span> = Vec::new();
    if function.params.span.start > base {
        blanks.push(oxc_span::Span::new(base, function.params.span.start));
    }
    if let Some(body) = &function.body {
        blanks.extend(returned_functions(&body.statements));
        blanks.extend(returned_generators(&body.statements));
    }
    blank_spans(text, base, blanks.iter())
}

/// Source slices for formal parameters and the body, excluding the member key
/// and header, for shadowing-declaration checks (#19507).
fn member_shadow_scope<'s>(source: &'s str, function: &Function<'s>) -> std::borrow::Cow<'s, str> {
    let params = span_text(source, function.params.span);
    let body = function
        .body
        .as_ref()
        .map(|block| span_text(source, block.span))
        .filter(|slice| !slice.is_empty());
    match (params.is_empty(), body) {
        (true, None) => std::borrow::Cow::Borrowed(""),
        (false, None) => std::borrow::Cow::Borrowed(params),
        (true, Some(body)) => std::borrow::Cow::Borrowed(body),
        (false, Some(body)) => {
            let mut joined = String::with_capacity(params.len() + 1 + body.len());
            joined.push_str(params);
            joined.push('\n');
            joined.push_str(body);
            std::borrow::Cow::Owned(joined)
        }
    }
}
