//! Factories that build an instance of an instance-member owner's own class.
//!
//! A test cannot construct a class the module only exposes through a factory,
//! and it often reads the changed getter on the value the factory returned:
//!
//! ```ts
//! export class Cached<T> {
//!   get value(): T { /* changed */ }
//! }
//! export function cached<T>(getter: () => T): Cached<T> {
//!   return new Cached(getter);
//! }
//! ```
//!
//! A test with `const box = cached(() => 1); expect(box.value).toBe(1)` runs
//! the getter. This module records, on each getter owner, the exported
//! factories that return a fresh instance of the owner's class, so the
//! relation layer can treat a receiver bound to such a factory call like a
//! receiver bound to `new Class(...)` (RIPR-SPEC-0243 decision 23, #10402).
//!
//! An ordinary method owner gets the same factories (#15924): `const c =
//! makeCart(); c.apply(...)` runs `Cart.apply`. Both owner kinds also record
//! the STATIC factories of their class (`static make(): Cart { return new
//! Cart(); }`, reached as `Cart.make()`), marked
//! [`TypeScriptInstanceKind::StaticFactory`]: a static method that is the
//! only member of its name in the class, is not async, a generator,
//! an accessor, computed or decorated, passes the same return and mention
//! checks as an exported factory, and is not named by any member assignment
//! in the file.
//!
//! The analysis is
//! syntax-only, same-file and fail-closed. A factory qualifies only when:
//!
//! - it is the only top-level declaration of its name: a plain (not async, not
//!   generator) function declaration that is never assigned, or a `const`
//!   binding of a plain arrow or function expression, or of one of the class's
//!   static factories (`export const of = BoxImpl.of;`);
//! - it is exported (directly, by `export { local as exported }`, as the
//!   default export, named or anonymous, or as a CommonJS module's one whole
//!   export);
//! - every `return` the function itself runs (nested functions and classes
//!   are not entered) is `new Class(...)` of the owner's class, and the last
//!   top-level statement is a `return` or `throw`, so no path yields
//!   something else. A leading pass-through `if (p instanceof Class) return
//!   p;` of a plain parameter also qualifies (see [`pass_through_guard`],
//!   #20623), unless the file declares a class that extends `Class`;
//! - its parameters mention the class name only inside a type annotation, and
//!   its body mentions it only as `new Class` (or in that guard), so nothing
//!   shadows or aliases the class.
//!
//! The owner's class must be declared once in the file and never reassigned,
//! declare the getter once, carry no instance field, `this.<getter> =`
//! assignment, `defineProperty` or `Class.prototype` edit that could replace
//! the getter on the instance, have no constructor that returns a value, and
//! the file must not mention `__proto__`. A class that extends another is
//! admitted only when every ancestor is a plain same-file class that passes the
//! same checks (an imported, called or member base refuses, because its
//! constructor could return another object or define the member on `this`).

use super::related_tests::class_alias_uses::classes_the_module_may_patch;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Maximum factories recorded per owner. Dropping entries only withholds
/// reach, so the bound is fail-closed.
const INSTANCE_FACTORY_MAX_PER_OWNER: usize = 16;

/// A top-level binding the module declares, with the class its value builds
/// when it is a qualifying factory.
struct FactoryDeclaration<'a> {
    local: &'a str,
    class_name: Option<String>,
    /// Offset of the `const` binding name; `None` for a function declaration.
    declarator_at: Option<usize>,
}

/// Record, on each getter or ordinary-method owner, the exported and static
/// factories of its class.
pub(crate) fn assign_instance_factories(
    program: &oxc_ast::ast::Program<'_>,
    source: &SourceText<'_>,
    owners: &mut [TypeScriptOwner],
    instance_fields: &BTreeMap<String, BTreeSet<String>>,
    repeated_names: &BTreeSet<String>,
) {
    let wanted: BTreeSet<&str> = owners
        .iter()
        .filter(|owner| is_instance_member_owner(owner))
        .filter_map(|owner| owner.class_name.as_deref())
        .filter(|class_name| !repeated_names.contains(*class_name))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let text = source.text();
    let mut declarations: Vec<FactoryDeclaration<'_>> = Vec::new();
    let mut declared_counts: BTreeMap<&str, usize> = BTreeMap::new();
    // `local -> exported names` and whether an export named the default.
    let mut exports: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let static_factories = static_factories(program, text, &wanted);
    // `export const of = BoxImpl.of;` holds whatever `of` is by then, so a
    // module that may replace a member of the class earns no factory alias.
    let mut aliasable = static_factories.clone();
    if !aliasable.is_empty() {
        let patched = classes_the_module_may_patch(program, static_factories.keys());
        aliasable.retain(|class, _| !patched.contains(class));
    }
    for statement in &program.body {
        collect_statement(
            statement,
            text,
            &wanted,
            &aliasable,
            &mut declarations,
            &mut declared_counts,
            &mut exports,
        );
    }
    // `module.exports = box;` (or `= v => new Box(v)`): `require()` hands
    // back the factory itself (#20493).
    let commonjs_factory = commonjs_whole_factory(program, text, &wanted, &declarations)
        .filter(|(local, _, _)| declared_counts.get(local).is_none_or(|count| *count == 1))
        .filter(|(local, declarator_at, _)| {
            *local == ANONYMOUS_DEFAULT || only_binding_of(text, local, *declarator_at)
        });
    let class_member_sources = class_member_sources(owners);
    let (supers, decorated_classes) = class_supers(program);
    let facts = ClassFacts {
        file_text: text,
        instance_fields,
        member_sources: &class_member_sources,
        supers: &supers,
        decorated_classes: &decorated_classes,
        repeated_names,
    };
    let mut additions: Vec<(usize, Vec<TypeScriptModuleEntry>)> = Vec::new();
    for (index, owner) in owners.iter().enumerate() {
        if !is_instance_member_owner(owner) {
            continue;
        }
        let Some(class_name) = owner.class_name.as_deref() else {
            continue;
        };
        if repeated_names.contains(class_name)
            || !is_safe_javascript_identifier(&owner.name)
            || text.contains("__proto__")
            || super::tests_extract::identifier_written_strictly(text, class_name)
            || owner.decorated
            || owners
                .iter()
                .filter(|other| {
                    other.file == owner.file
                        && other.class_name.as_deref() == Some(class_name)
                        && other.name == owner.name
                        && other.owner_kind == owner.owner_kind
                        && other.method_kind == owner.method_kind
                })
                .count()
                != 1
            || !class_chain_cannot_replace_getter(class_name, &owner.name, &owner.file, &facts)
        {
            continue;
        }
        let mut entries: Vec<TypeScriptModuleEntry> = Vec::new();
        for declaration in &declarations {
            if declaration.class_name.as_deref() != Some(class_name)
                || declared_counts.get(declaration.local) != Some(&1)
            {
                continue;
            }
            for exported in exports.get(declaration.local).into_iter().flatten() {
                entries.push(TypeScriptModuleEntry {
                    name: exported.clone(),
                    exported_as_default: exported == "default",
                    class_member: None,
                    decorated: None,
                    instance_factory: true,
                    instance_kind: TypeScriptInstanceKind::ExportedFactory,
                    hops: 0,
                    cross_module: None,
                    closure: false,
                    callback_factory: None,
                    commonjs_whole: false,
                    object_property: None,
                    exported_class: None,
                });
            }
        }
        if let Some((_, _, built)) = &commonjs_factory
            && built == class_name
        {
            entries.push(TypeScriptModuleEntry {
                name: "default".to_string(),
                exported_as_default: true,
                class_member: None,
                decorated: None,
                instance_factory: true,
                instance_kind: TypeScriptInstanceKind::ExportedFactory,
                hops: 0,
                cross_module: None,
                closure: false,
                commonjs_whole: true,
                object_property: None,
                exported_class: None,
                callback_factory: None,
            });
        }
        // Exported factories keep their slots: a class with many static
        // factories must not displace one a test already relates through.
        entries.sort();
        entries.dedup();
        entries.truncate(INSTANCE_FACTORY_MAX_PER_OWNER);
        let mut statics: Vec<TypeScriptModuleEntry> = Vec::new();
        for name in static_factories.get(class_name).into_iter().flatten() {
            statics.push(TypeScriptModuleEntry {
                name: name.clone(),
                exported_as_default: false,
                class_member: None,
                decorated: None,
                instance_factory: true,
                instance_kind: TypeScriptInstanceKind::StaticFactory,
                hops: 0,
                cross_module: None,
                closure: false,
                callback_factory: None,
                commonjs_whole: false,
                object_property: None,
                exported_class: None,
            });
        }
        statics.sort();
        statics.dedup();
        statics.truncate(INSTANCE_FACTORY_MAX_PER_OWNER.saturating_sub(entries.len()));
        entries.extend(statics);
        entries.sort();
        if !entries.is_empty() {
            additions.push((index, entries));
        }
    }
    for (index, entries) in additions {
        owners[index].module_entries.extend(entries);
    }
}

/// `class name -> extends`: `None` for a class with no `extends` clause,
/// `Some(base)` for `extends Base`, `Some("")` for any other heritage
/// expression (a call, a member, a mixin).
fn class_supers(
    program: &oxc_ast::ast::Program<'_>,
) -> (BTreeMap<String, Option<String>>, BTreeSet<String>) {
    let mut out = BTreeMap::new();
    let mut decorated = BTreeSet::new();
    let mut visit = |class: &Class<'_>| {
        let Some(id) = class.id.as_ref() else {
            return;
        };
        // A class decorator can return a replacement class.
        if !class.decorators.is_empty() {
            decorated.insert(id.name.as_str().to_string());
        }
        let base = class
            .super_class
            .as_ref()
            .map(|base| match unwrap_type_wrappers(base) {
                Expression::Identifier(ident) => ident.name.as_str().to_string(),
                _ => String::new(),
            });
        out.insert(id.name.as_str().to_string(), base);
    };
    for statement in &program.body {
        match statement {
            Statement::ClassDeclaration(class) => visit(class),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::ClassDeclaration(class)) = export.declaration.as_ref() {
                    visit(class);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
                    visit(class);
                }
            }
            _ => {}
        }
    }
    (out, decorated)
}

type MemberSources<'a> = BTreeMap<(PathBuf, String), Vec<(TypeScriptMethodKind, &'a str)>>;

/// File-wide class facts the getter-replacement gate reads.
struct ClassFacts<'a> {
    file_text: &'a str,
    instance_fields: &'a BTreeMap<String, BTreeSet<String>>,
    member_sources: &'a MemberSources<'a>,
    supers: &'a BTreeMap<String, Option<String>>,
    decorated_classes: &'a BTreeSet<String>,
    repeated_names: &'a BTreeSet<String>,
}

/// The class and every same-file ancestor it extends must be unable to
/// replace the getter on an instance. An ancestor that is not a plain
/// same-file class (imported, a call, a member) refuses: its constructor could
/// return another object or define the member on `this`.
fn class_chain_cannot_replace_getter(
    class_name: &str,
    name: &str,
    file: &Path,
    facts: &ClassFacts<'_>,
) -> bool {
    let mut current = class_name.to_string();
    for _ in 0..MAX_CLASS_CHAIN {
        let sources = facts
            .member_sources
            .get(&(file.to_path_buf(), current.clone()));
        if facts.repeated_names.contains(&current)
            || facts.decorated_classes.contains(&current)
            || !class_cannot_replace_getter(
                &current,
                name,
                facts.file_text,
                facts.instance_fields,
                sources,
            )
        {
            return false;
        }
        match facts.supers.get(&current) {
            Some(None) => return true,
            Some(Some(base)) if !base.is_empty() => current = base.clone(),
            _ => return false,
        }
    }
    false
}

/// Longest `extends` chain followed; a longer one refuses.
const MAX_CLASS_CHAIN: usize = 4;

/// A getter (reached by a property read) or an ordinary instance method
/// (reached by a member call) of a named class.
fn is_instance_member_owner(owner: &TypeScriptOwner) -> bool {
    owner.owner_kind == OwnerKind::Method
        && matches!(
            owner.method_kind,
            TypeScriptMethodKind::Getter | TypeScriptMethodKind::Ordinary
        )
        && owner.class_name.is_some()
}

/// `class name -> static factory names`: the static methods of each wanted
/// top-level class whose every return is `new <that class>(...)`.
fn static_factories(
    program: &oxc_ast::ast::Program<'_>,
    text: &str,
    wanted: &BTreeSet<&str>,
) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut visit = |class: &Class<'_>| {
        let Some(class_name) = class.id.as_ref().map(|id| id.name.as_str()) else {
            return;
        };
        if !wanted.contains(class_name) {
            return;
        }
        // An indexed or bulk write on the class (`Cart['make'] = ...`,
        // `Object.assign(Cart, ...)`) can replace a static this scan trusts.
        // Whitespace may sit before the bracket or inside the call
        // (`Cart ['make'] = ...`, `Object.assign( Cart, ...)`).
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let indexed = text.match_indices(class_name).any(|(at, _)| {
            let after = text[at + class_name.len()..].trim_start();
            // `Cart[]` is an array type, and `SmartCart[` another name.
            after
                .strip_prefix('[')
                .is_some_and(|rest| !rest.trim_start().starts_with(']'))
                && !text[..at]
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
        });
        if indexed || compact.contains(&format!("Object.assign({class_name}")) {
            return;
        }
        // Every plain member name with how often the class declares it; a
        // key this scan cannot name could be any of them.
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut unnamed_key = false;
        let mut candidates: Vec<String> = Vec::new();
        for element in &class.body.body {
            let (key, computed) = match element {
                ClassElement::MethodDefinition(method) => (&method.key, method.computed),
                ClassElement::PropertyDefinition(field) => (&field.key, field.computed),
                ClassElement::AccessorProperty(field) => (&field.key, field.computed),
                ClassElement::StaticBlock(_) => {
                    unnamed_key = true;
                    continue;
                }
                ClassElement::TSIndexSignature(_) => continue,
            };
            if matches!(key, PropertyKey::PrivateIdentifier(_)) {
                continue;
            }
            let Some(name) = property_key_name(key).filter(|_| !computed) else {
                unnamed_key = true;
                continue;
            };
            *counts.entry(name.clone()).or_default() += 1;
            if let ClassElement::MethodDefinition(method) = element
                && method.r#static
                && method.kind == oxc_ast::ast::MethodDefinitionKind::Method
                && method.decorators.is_empty()
                && function_factory_class(&method.value, text, wanted).as_deref()
                    == Some(class_name)
            {
                candidates.push(name);
            }
        }
        if unnamed_key {
            return;
        }
        candidates.retain(|name| {
            counts.get(name) == Some(&1)
                && is_safe_javascript_identifier(name)
                && !super::class_entries::assigns_member_named(text, name)
        });
        if !candidates.is_empty() {
            out.insert(class_name.to_string(), candidates);
        }
    };
    for statement in &program.body {
        match statement {
            Statement::ClassDeclaration(class) => visit(class),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::ClassDeclaration(class)) = export.declaration.as_ref() {
                    visit(class);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(class) = &export.declaration {
                    visit(class);
                }
            }
            _ => {}
        }
    }
    out
}

/// Source text of every method of each `(file, class)`, so an instance-level
/// rebinding anywhere in the class shadows the getter.
fn class_member_sources(owners: &[TypeScriptOwner]) -> MemberSources<'_> {
    let mut out: MemberSources<'_> = BTreeMap::new();
    for owner in owners {
        if owner.owner_kind == OwnerKind::Method
            && let Some(class_name) = owner.class_name.as_ref()
            && let Some(source) = owner.source_text.as_deref()
        {
            out.entry((owner.file.clone(), class_name.clone()))
                .or_default()
                .push((owner.method_kind, source));
        }
    }
    out
}

/// `false` when something can put a different `name` on an instance of
/// `class_name`: an instance field of that name (or a computed one), a
/// `this.name = ...` / `defineProperty(this` in a class method, a
/// `defineProperty` call naming it, or any `Class.prototype` mention.
fn class_cannot_replace_getter(
    class_name: &str,
    name: &str,
    file_text: &str,
    instance_fields: &BTreeMap<String, BTreeSet<String>>,
    member_sources: Option<&Vec<(TypeScriptMethodKind, &str)>>,
) -> bool {
    if instance_fields
        .get(class_name)
        .is_some_and(|fields| fields.contains(name) || fields.contains("*"))
    {
        return false;
    }
    if member_sources.is_some_and(|sources| {
        sources.iter().any(|(kind, source)| {
            rebinds_this_member(source, name)
                // An indexed or bulk write on `this` can name any member.
                || this_written_without_a_name(source)
                // A constructor that returns a value hands back another object.
                || (*kind == TypeScriptMethodKind::Constructor
                    && word_offsets(source, "return").next().is_some())
        })
    }) {
        return false;
    }
    // Closed rule: any mention of a property-replacement API in the owner
    // file refuses, whatever its arguments or spacing.
    !(file_text.contains(&format!("{class_name}.prototype"))
        || [
            "defineProperty",
            "defineProperties",
            "setPrototypeOf",
            "replaceProperty",
            "__proto__",
        ]
        .iter()
        .any(|word| file_text.contains(word)))
}

/// `this[...]` or `Object.assign(this`, whatever the spacing: a write on the
/// instance that names no member this scan can read.
pub(crate) fn this_written_without_a_name(source: &str) -> bool {
    let compact: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.contains("this[") || compact.contains("Object.assign(this")
}

fn collect_statement<'a>(
    statement: &'a Statement<'a>,
    text: &str,
    wanted: &BTreeSet<&str>,
    statics: &BTreeMap<String, Vec<String>>,
    declarations: &mut Vec<FactoryDeclaration<'a>>,
    declared_counts: &mut BTreeMap<&'a str, usize>,
    exports: &mut BTreeMap<String, BTreeSet<String>>,
) {
    match statement {
        Statement::FunctionDeclaration(func) => {
            collect_function(func, text, wanted, declarations, declared_counts);
        }
        Statement::VariableDeclaration(decl) => {
            collect_variables(decl, text, wanted, statics, declarations, declared_counts);
        }
        Statement::ClassDeclaration(class) => count_class(class, declared_counts),
        Statement::ExportNamedDeclaration(export) => {
            if export.export_kind == ImportOrExportKind::Type {
                return;
            }
            match export.declaration.as_ref() {
                Some(Declaration::FunctionDeclaration(func)) => {
                    if let Some(name) =
                        collect_function(func, text, wanted, declarations, declared_counts)
                    {
                        record_export(exports, name, name);
                    }
                }
                Some(Declaration::VariableDeclaration(decl)) => {
                    for name in collect_variables(
                        decl,
                        text,
                        wanted,
                        statics,
                        declarations,
                        declared_counts,
                    ) {
                        record_export(exports, name, name);
                    }
                }
                Some(Declaration::ClassDeclaration(class)) => count_class(class, declared_counts),
                Some(_) => {}
                None if export.source.is_none() => {
                    for specifier in &export.specifiers {
                        if specifier.export_kind == ImportOrExportKind::Type {
                            continue;
                        }
                        let (Some(local), Some(exported)) = (
                            module_export_name_text(&specifier.local),
                            module_export_name_text(&specifier.exported),
                        ) else {
                            continue;
                        };
                        record_export(exports, &local, &exported);
                    }
                }
                None => {}
            }
        }
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                if let Some(id) = func.id.as_ref() {
                    let name = id.name.as_str();
                    if collect_function(func, text, wanted, declarations, declared_counts).is_some()
                    {
                        record_export(exports, name, "default");
                    }
                } else if let Some(class_name) = function_factory_class(func, text, wanted) {
                    push_anonymous_default(class_name, declarations, declared_counts, exports);
                }
            }
            ExportDefaultDeclarationKind::Identifier(ident) => {
                record_export(exports, ident.name.as_str(), "default");
            }
            ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                count_class(class, declared_counts);
            }
            // `export default v => new Box(v)` and `export default
            // function (v) {...}` bind no local name. `default` is reserved,
            // so it cannot collide with one as their stand-in (#20493).
            other => {
                if let Some(class_name) = other
                    .as_expression()
                    .and_then(|value| value_factory_class(value, text, wanted))
                {
                    push_anonymous_default(class_name, declarations, declared_counts, exports);
                }
            }
        },
        _ => {}
    }
}

/// The local name standing for an anonymous default-exported factory.
const ANONYMOUS_DEFAULT: &str = "default";

fn push_anonymous_default<'a>(
    class_name: String,
    declarations: &mut Vec<FactoryDeclaration<'a>>,
    declared_counts: &mut BTreeMap<&'a str, usize>,
    exports: &mut BTreeMap<String, BTreeSet<String>>,
) {
    *declared_counts.entry(ANONYMOUS_DEFAULT).or_default() += 1;
    declarations.push(FactoryDeclaration {
        local: ANONYMOUS_DEFAULT,
        class_name: Some(class_name),
        declarator_at: None,
    });
    record_export(exports, ANONYMOUS_DEFAULT, "default");
}

/// The class an arrow or function expression builds, when it is a factory.
fn value_factory_class(
    value: &Expression<'_>,
    text: &str,
    wanted: &BTreeSet<&str>,
) -> Option<String> {
    match unwrap_type_wrappers(value) {
        Expression::ArrowFunctionExpression(arrow) => arrow_factory_class(arrow, text, wanted),
        Expression::FunctionExpression(func) => function_factory_class(func, text, wanted),
        _ => None,
    }
}

/// `true` when the top-level declaration is the only thing in `text` that
/// binds `local`. A CommonJS module is a sloppy script unless it says
/// otherwise, so a block, `if`, `switch`, `try` or labelled `function local`
/// rebinds the top-level one (Annex B.3.3), which the top-level declaration
/// count does not see. `declarator_at` is the offset of the `const` binding
/// name, `None` for a function declaration. Both masks must agree, so a `/`
/// misread cannot hide a second spelling.
fn only_binding_of(text: &str, local: &str, declarator_at: Option<usize>) -> bool {
    [
        super::tests_extract::byte_preserving_code_mask(text),
        super::tests_extract::byte_preserving_division_mask(text),
    ]
    .into_iter()
    .all(|mask| {
        mask.is_some_and(|code| {
            let functions = super::tests_extract::function_declaration_names(&code)
                .iter()
                .filter(|(name, _)| name == local)
                .count();
            functions == usize::from(declarator_at.is_none())
                && super::tests_extract::strict_identifier_writes(&code)
                    .iter()
                    .all(|(name, at)| name != local || Some(*at) == declarator_at)
        })
    })
}

/// `(local, declarator offset, class)` when the module's one whole CommonJS
/// export is a qualifying factory: a top-level factory by name, or an inline function
/// (whose local is [`ANONYMOUS_DEFAULT`]).
fn commonjs_whole_factory<'a>(
    program: &'a oxc_ast::ast::Program<'a>,
    text: &str,
    wanted: &BTreeSet<&str>,
    declarations: &[FactoryDeclaration<'a>],
) -> Option<(&'a str, Option<usize>, String)> {
    let named = |name: &'a str| {
        declarations
            .iter()
            .find(|declaration| declaration.local == name)
            .and_then(|declaration| {
                let class_name = declaration.class_name.clone()?;
                Some((name, declaration.declarator_at, class_name))
            })
    };
    match super::owners::sole_whole_export_value(program)? {
        super::owners::WholeExport::Name(name) => named(name),
        super::owners::WholeExport::Value(value) => match unwrap_type_wrappers(value) {
            Expression::Identifier(ident) => named(ident.name.as_str()),
            inline => value_factory_class(inline, text, wanted)
                .map(|class_name| (ANONYMOUS_DEFAULT, None, class_name)),
        },
    }
}

fn count_class<'a>(class: &'a Class<'a>, declared_counts: &mut BTreeMap<&'a str, usize>) {
    if let Some(id) = class.id.as_ref() {
        *declared_counts.entry(id.name.as_str()).or_default() += 1;
    }
}

fn record_export(exports: &mut BTreeMap<String, BTreeSet<String>>, local: &str, exported: &str) {
    exports
        .entry(local.to_string())
        .or_default()
        .insert(exported.to_string());
}

/// Record a function declaration; returns its name when it is a qualifying
/// factory.
///
/// An overload signature (`export function ok<T>(value: T): Ok<T>` with no
/// body) is type-only: it declares no binding of its own and never runs, so
/// it neither qualifies nor counts as a second declaration of the name. The
/// one implementation that follows the signatures is the function every call
/// runs, and it is judged alone. An ambient `declare function` has no body
/// either and so never qualifies.
fn collect_function<'a>(
    func: &'a Function<'a>,
    text: &str,
    wanted: &BTreeSet<&str>,
    declarations: &mut Vec<FactoryDeclaration<'a>>,
    declared_counts: &mut BTreeMap<&'a str, usize>,
) -> Option<&'a str> {
    let name = func.id.as_ref()?.name.as_str();
    if func.body.is_none() && !func.declare {
        return None;
    }
    *declared_counts.entry(name).or_default() += 1;
    let class_name = function_factory_class(func, text, wanted)
        // A reassigned function declaration is some other value at the call.
        .filter(|_| !super::tests_extract::identifier_written_strictly(text, name));
    let qualifies = class_name.is_some();
    declarations.push(FactoryDeclaration {
        local: name,
        class_name,
        declarator_at: None,
    });
    qualifies.then_some(name)
}

/// Record the `const` declarators this module can follow and count every other
/// declarator so a duplicate declaration disqualifies the name.
fn collect_variables<'a>(
    decl: &'a VariableDeclaration<'a>,
    text: &str,
    wanted: &BTreeSet<&str>,
    statics: &BTreeMap<String, Vec<String>>,
    declarations: &mut Vec<FactoryDeclaration<'a>>,
    declared_counts: &mut BTreeMap<&'a str, usize>,
) -> Vec<&'a str> {
    let mut names = Vec::new();
    let is_const = decl.kind == oxc_ast::ast::VariableDeclarationKind::Const;
    for declarator in &decl.declarations {
        let Some(name) = binding_identifier_name(&declarator.id) else {
            continue;
        };
        *declared_counts.entry(name).or_default() += 1;
        let class_name =
            declarator.init.as_ref().filter(|_| is_const).and_then(
                |init| match unwrap_type_wrappers(init) {
                    // `const of = BoxImpl.of;` is the static factory itself.
                    Expression::StaticMemberExpression(member) => {
                        static_factory_alias_class(member, statics)
                    }
                    value => value_factory_class(value, text, wanted),
                },
            );
        if class_name.is_some() {
            names.push(name);
        }
        declarations.push(FactoryDeclaration {
            local: name,
            class_name,
            declarator_at: match &declarator.id {
                oxc_ast::ast::BindingPattern::BindingIdentifier(id) => Some(id.span.start as usize),
                _ => None,
            },
        });
    }
    names
}

/// The class of `Class.make` when `make` is one of its static factories.
fn static_factory_alias_class(
    member: &oxc_ast::ast::StaticMemberExpression<'_>,
    statics: &BTreeMap<String, Vec<String>>,
) -> Option<String> {
    let Expression::Identifier(class) = unwrap_type_wrappers(&member.object) else {
        return None;
    };
    let class = class.name.as_str();
    (!member.optional
        && statics
            .get(class)?
            .iter()
            .any(|name| name == member.property.name.as_str()))
    .then(|| class.to_string())
}

fn function_factory_class(
    func: &Function<'_>,
    text: &str,
    wanted: &BTreeSet<&str>,
) -> Option<String> {
    if func.r#async || func.generator {
        return None;
    }
    let body = func.body.as_ref()?;
    // `function Box(v) { return new Box(v) }`: the function's own name shadows
    // the class, so it constructs itself.
    block_factory_class(&func.params, body, text, wanted).filter(|class_name| {
        func.id
            .as_ref()
            .is_none_or(|id| id.name != class_name.as_str())
    })
}

fn arrow_factory_class(
    arrow: &ArrowFunctionExpression<'_>,
    text: &str,
    wanted: &BTreeSet<&str>,
) -> Option<String> {
    if arrow.r#async {
        return None;
    }
    if !arrow.expression {
        return block_factory_class(&arrow.params, &arrow.body, text, wanted);
    }
    let Some(Statement::ExpressionStatement(statement)) = arrow.body.statements.first() else {
        return None;
    };
    let class_name = single_class(&[new_class_name(&statement.expression)], wanted)?;
    (!params_mention_class(&arrow.params, text, &class_name)
        && only_new_mentions(span_text(text, arrow.body.span), &class_name))
    .then_some(class_name)
}

/// The class a function with a block body builds on every path, or `None`.
fn block_factory_class(
    params: &FormalParameters<'_>,
    body: &oxc_ast::ast::FunctionBody<'_>,
    text: &str,
    wanted: &BTreeSet<&str>,
) -> Option<String> {
    let mut returned = Vec::new();
    let mut guards = Vec::new();
    for statement in &body.statements {
        match pass_through_guard(statement, params) {
            Some(guard) => guards.push(guard),
            None => collect_statement_returns(statement, &mut returned),
        }
    }
    let class_name = single_class(&returned, wanted)?;
    let body_text = span_text(text, body.span);
    if !ends_in_return_or_throw(&body.statements) || params_mention_class(params, text, &class_name)
    {
        return None;
    }
    if guards.is_empty() {
        return only_new_mentions(body_text, &class_name).then_some(class_name);
    }
    // The parameter may hold an instance of a subclass, whose own member
    // could run instead, and `Symbol.hasInstance` can admit any value.
    if guards.iter().any(|guard| {
        guard.class_name != class_name
            || super::tests_extract::identifier_written_strictly(body_text, guard.parameter)
    }) || declares_subclass_of(text, &class_name)
        || text.contains("hasInstance")
    {
        return None;
    }
    // Every mention outside the guards' tests must still be a `new`.
    let mut rest = String::with_capacity(body_text.len());
    let mut copied = body.span.start;
    for guard in &guards {
        rest.push_str(span_text(
            text,
            oxc_span::Span::new(copied, guard.test.start),
        ));
        copied = guard.test.end;
    }
    rest.push_str(span_text(text, oxc_span::Span::new(copied, body.span.end)));
    only_new_mentions(&rest, &class_name).then_some(class_name)
}

/// `if (p instanceof Class) return p;`: a call handed an existing instance
/// gives that instance back.
struct PassThroughGuard<'a> {
    parameter: &'a str,
    class_name: &'a str,
    test: oxc_span::Span,
}

/// Reads `statement` as a pass-through guard: no `else`, a lone `return p`
/// (braced or not) of the very parameter tested, and `p` a plain parameter
/// with no default value. Anything else is judged like any other statement,
/// so its `return p` refuses the factory.
fn pass_through_guard<'a>(
    statement: &'a Statement<'a>,
    params: &'a FormalParameters<'a>,
) -> Option<PassThroughGuard<'a>> {
    let Statement::IfStatement(branch) = statement else {
        return None;
    };
    if branch.alternate.is_some() {
        return None;
    }
    let Expression::BinaryExpression(test) = unwrap_type_wrappers(&branch.test) else {
        return None;
    };
    if test.operator != oxc_syntax::operator::BinaryOperator::Instanceof {
        return None;
    }
    let (Expression::Identifier(tested), Expression::Identifier(class)) = (&test.left, &test.right)
    else {
        return None;
    };
    let returned = match &branch.consequent {
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [only] => only,
            _ => return None,
        },
        other => other,
    };
    let Statement::ReturnStatement(returned) = returned else {
        return None;
    };
    let Some(Expression::Identifier(value)) = returned.argument.as_ref() else {
        return None;
    };
    let parameter = value.name.as_str();
    let is_plain_parameter = params.items.iter().any(|param| {
        param.initializer.is_none() && binding_identifier_name(&param.pattern) == Some(parameter)
    });
    (tested.name.as_str() == parameter && is_plain_parameter).then(|| PassThroughGuard {
        parameter,
        class_name: class.name.as_str(),
        test: test.span,
    })
}

/// `true` when a parameter list names the class anywhere but in a parameter's
/// own type annotation: a parameter, a destructured name or a default value
/// spelled like the class shadows or aliases it, while a type
/// (`input: number | Colord`) is erased.
fn params_mention_class(params: &FormalParameters<'_>, text: &str, class_name: &str) -> bool {
    let annotations = params
        .items
        .iter()
        .map(|param| param.type_annotation.as_ref())
        .chain([params
            .rest
            .as_ref()
            .and_then(|rest| rest.type_annotation.as_ref())])
        .flatten()
        .map(|annotation| annotation.span);
    let mut start = params.span.start;
    for annotation in annotations {
        if span_mentions_word(
            text,
            oxc_span::Span::new(start, annotation.start),
            class_name,
        ) {
            return true;
        }
        start = annotation.end;
    }
    span_mentions_word(
        text,
        oxc_span::Span::new(start, params.span.end),
        class_name,
    )
}

/// `true` when the file writes `extends Class` anywhere. A generic bound or a
/// comment spelled that way also counts, which only withholds a factory.
fn declares_subclass_of(text: &str, class_name: &str) -> bool {
    word_offsets(text, class_name).any(|at| {
        text[..at]
            .trim_end_matches(|ch: char| ch.is_whitespace() || ch == '(')
            .ends_with("extends")
    })
}

/// The one class every returned value constructs, when it is a wanted class.
fn single_class(returned: &[Option<String>], wanted: &BTreeSet<&str>) -> Option<String> {
    let first = returned.first()?.as_ref()?;
    (wanted.contains(first.as_str()) && returned.iter().all(|r| r.as_ref() == Some(first)))
        .then(|| first.clone())
}

/// `Some(Class)` for `new Class(...)` (type wrappers stripped).
fn new_class_name(expression: &Expression<'_>) -> Option<String> {
    let Expression::NewExpression(new) = unwrap_type_wrappers(expression) else {
        return None;
    };
    let Expression::Identifier(callee) = unwrap_type_wrappers(&new.callee) else {
        return None;
    };
    Some(callee.name.as_str().to_string())
}

fn ends_in_return_or_throw(statements: &[Statement<'_>]) -> bool {
    matches!(
        statements.last(),
        Some(Statement::ReturnStatement(_) | Statement::ThrowStatement(_))
    )
}

/// The class each `return` the function itself runs constructs: `None` for a
/// bare return or any other value. Nested functions and classes are not
/// entered.
fn collect_returns(statements: &[Statement<'_>], out: &mut Vec<Option<String>>) {
    for statement in statements {
        collect_statement_returns(statement, out);
    }
}

fn collect_statement_returns(statement: &Statement<'_>, out: &mut Vec<Option<String>>) {
    match statement {
        Statement::ReturnStatement(ret) => {
            out.push(ret.argument.as_ref().and_then(new_class_name));
        }
        Statement::BlockStatement(block) => collect_returns(&block.body, out),
        Statement::IfStatement(branch) => {
            collect_statement_returns(&branch.consequent, out);
            if let Some(alternate) = branch.alternate.as_ref() {
                collect_statement_returns(alternate, out);
            }
        }
        Statement::ForStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::ForInStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::ForOfStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::WhileStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::DoWhileStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::LabeledStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::WithStatement(inner) => collect_statement_returns(&inner.body, out),
        Statement::TryStatement(inner) => {
            collect_returns(&inner.block.body, out);
            if let Some(handler) = inner.handler.as_ref() {
                collect_returns(&handler.body.body, out);
            }
            if let Some(finalizer) = inner.finalizer.as_ref() {
                collect_returns(&finalizer.body, out);
            }
        }
        Statement::SwitchStatement(inner) => {
            for case in &inner.cases {
                collect_returns(&case.consequent, out);
            }
        }
        _ => {}
    }
}

fn span_text(text: &str, span: oxc_span::Span) -> &str {
    text.get(span.start as usize..span.end as usize)
        .unwrap_or_default()
}

fn word_offsets<'t>(text: &'t str, word: &'t str) -> impl Iterator<Item = usize> + 't {
    text.match_indices(word).filter_map(move |(idx, _)| {
        let before = text[..idx].chars().next_back();
        let after = text[idx + word.len()..].chars().next();
        // A member (`shop.Cart`) is another name; a spread or a rest binding
        // (`...Cart`) is this one.
        let starts = before.is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
            || text[..idx].ends_with("...");
        let ends = after.is_none_or(|ch| !is_javascript_identifier_char(ch));
        (starts && ends).then_some(idx)
    })
}

fn span_mentions_word(text: &str, span: oxc_span::Span, word: &str) -> bool {
    word_offsets(span_text(text, span), word).next().is_some()
}

/// `true` when every mention of `word` in `body` is the operand of a `new`.
fn only_new_mentions(body: &str, word: &str) -> bool {
    word_offsets(body, word).all(|idx| {
        body[..idx]
            .trim_end()
            .strip_suffix("new")
            .is_some_and(|rest| {
                rest.chars()
                    .next_back()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
            })
    })
}
