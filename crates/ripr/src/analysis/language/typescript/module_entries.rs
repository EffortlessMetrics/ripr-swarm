//! Same-module entry points that reach a changed top-level function.
//!
//! A test cannot call a module-private helper, and it often calls an exported
//! function only through a value a same-module factory built:
//!
//! ```ts
//! function _defu(base, defaults) { /* changed */ }
//! export function createDefu(merger) {
//!   return (...args) => args.reduce((p, c) => _defu(p, c, "", merger), {});
//! }
//! export const defu = createDefu();
//! ```
//!
//! A test calling `defu(...)` runs `_defu` through the factory's returned
//! closure. This module records, per top-level function owner, the exported
//! names whose code reaches it through a bounded same-module call graph, so the
//! relation layer can relate tests of those entries to the owner. The graph is
//! syntax-only and fail-closed: an edge exists only for a bare call to a
//! top-level declaration name whose every mention in the enclosing function is
//! a bare call, a function's own edges exclude the functions it returns, and a
//! factory product reaches only what the factory's directly returned function
//! calls. Reach through an entry is weaker than a direct owner call: it is
//! admitted only when no test calls the owner itself, and the classifier never
//! promotes it to `exposed`.
//!
//! Cross-module reach (#13592): the same bounded graph also records, per
//! exported entry, the imported bindings its code bare-calls
//! ([`OutboundImportCall`]); rendering one, `<Svg />`, is such a call (#20984).
//! `ReExportIndex::cross_module_entries` resolves
//! those bindings through the existing import / re-export identity and adds
//! the importer's exports as entries of the imported module's owners, under
//! the same three-hop total bound and the same weaker-than-direct contract.

mod callback_decorator;
use callback_decorator::{MatcherKey, decorated_keys, decorator, matcher_key};

use super::exported_class_members::{ExportedClass, ExportedClassMember, exported_class_members};
use super::module_class_nodes::{
    ModuleClass, constructed_method_calls, method_nodes, module_class, this_method_calls,
};
use super::module_value_reads::{
    byte_preserving_mask, never_mutated_in_module, past_type_arguments, reads_unshadowed_value,
};
use super::*;
use oxc_ast::ast::{
    AssignmentTargetPropertyIdentifier, BindingIdentifier, IdentifierReference, JSXElementName,
    JSXOpeningElement, SimpleAssignmentTarget, TSType,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod function_members;

/// Maximum call edges followed from an exported entry to the owner. Matches
/// the Rust helper-owner graph bound (`HELPER_OWNER_CALL_GRAPH_MAX_HOPS`).
pub(crate) const MODULE_ENTRY_MAX_HOPS: usize = 3;

/// Maximum edges followed from an exported entry to the owner when the path
/// passes at least one closure edge (#13592). Combinator-built code is deep:
/// unjs/pathe `matchGlob` reaches `int2alpha` only through `compileGlob`,
/// the `Grammar` constant, `Range`, `RangeValue`, `RangeAlphaUpper` and
/// `makeRangeAlpha`. Reach along such a path is never more than unknown.
pub(crate) const MODULE_CLOSURE_MAX_HOPS: usize = 8;

/// Closure entries kept per owner; an owner past it keeps none (#13592).
pub(crate) const MAX_CLOSURE_ENTRIES_PER_OWNER: usize = 32;

/// The stable local factory and how its product can consume a callback (#18334).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct CallbackFactory {
    pub(crate) name: String,
    pub(crate) result: CallbackProductKind,
    /// A local wrapper proved to return the original callback product.
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub(crate) decorator: Option<CallbackDecorator>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct CallbackDecorator {
    pub(crate) name: String,
    /// Module specifier and exported name when the matcher's key is computed.
    pub(crate) symbol_import: Option<(String, String)>,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum CallbackProductKind {
    Callback,
    MatcherObject,
}

/// An exported name of the owner's module whose code reaches the owner.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptModuleEntry {
    /// Exported name a test imports (`default` for the default export).
    pub(crate) name: String,
    /// `true` when this entry is the module's default export, so a default
    /// import under any local name binds it.
    pub(crate) exported_as_default: bool,
    /// `Some(kind)` when the entry is a method of the owner's own class
    /// that reaches the owner through `this.method(...)` calls
    /// (`class_entries`), not an exported top-level name. `name` is then the
    /// method name (`constructor` for a constructor).
    pub(crate) class_member: Option<TypeScriptMethodKind>,
    /// `Some` when the entry is an instance method that a bare `@owner`
    /// decorator wraps (`decorated_entries`, RIPR-SPEC-0243 rule 21). `name`
    /// is the method name.
    pub(crate) decorated: Option<TypeScriptDecoratedMethod>,
    /// `true` when the entry is an exported factory that returns a fresh
    /// instance of the owner's own class (`instance_factories`, #10402). It is
    /// not a callable entry of the owner: a test reaches a getter owner only by
    /// reading the property on a receiver the factory built, so the entry call
    /// relation ignores it.
    #[serde(default)]
    pub(crate) instance_factory: bool,
    /// How an `instance_factory` entry yields the instance (#15924), or that
    /// the entry is a rendered component; meaningless on any other entry.
    #[serde(default)]
    pub(crate) instance_kind: TypeScriptInstanceKind,
    /// Call edges from this entry's code to the owner (same-module entries),
    /// or across the whole import chain (cross-module entries). `0` for
    /// entries that are not call-graph reach (class members, decorated
    /// methods, instance factories). Bounded by `MODULE_ENTRY_MAX_HOPS`.
    #[serde(default)]
    pub(crate) hops: u8,
    /// `Some` when the entry is an export of ANOTHER module that reaches the
    /// owner through an imported binding (#13592); `None` for an export of
    /// the owner's own module.
    #[serde(default)]
    pub(crate) cross_module: Option<TypeScriptCrossModuleLink>,
    /// `true` when every path from the entry to the owner passes a closure
    /// edge (#13592): the owner is passed as a value (`JSON.parse(text,
    /// reviver)`, `keys.sort(compare)`), referenced by a value that is
    /// invoked later (`parse(input, Grammar)`), or is the factory or a
    /// callback argument of a call-built constant (`const Rule =
    /// match(re, () => regex(...))`). Whether and when the value runs is not
    /// modeled, so such reach is never more than unknown.
    #[serde(default)]
    pub(crate) closure: bool,
    /// The local factory in `export const entry = factory(owner)` (#18334).
    /// A test can pass the product on without ever calling it by name.
    // A null field records a checked non-product. Missing metadata is stale.
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub(crate) callback_factory: Option<CallbackFactory>,
    /// `true` when the entry is the module's CommonJS whole export
    /// (`module.exports = other`, `export = other`, #16369): a test binds it
    /// with `const other = require(...)`, so its stand-in is a CommonJS whole
    /// function. The owner side keeps such an entry only when it proved the
    /// named function is the whole export.
    #[serde(default)]
    pub(crate) commonjs_whole: bool,
    /// `Some(property)` when the entry is an arrow/function value stored as
    /// `property` of the exported `const` object literal `name` (#18333):
    /// `export const util = { dbl: (n) => twice(n) }` gives `twice` the entry
    /// `util` with property `dbl`. A test reaches it only by calling
    /// `util.dbl(...)` on a named import of `util` whose object its file
    /// never writes or lets escape; `name` itself is no callable entry.
    #[serde(default)]
    pub(crate) object_property: Option<String>,
    /// `Some` when the entry is a constructor, plain method or getter of an
    /// exported class whose code reaches the owner (#17560). `name` is the
    /// member name (`constructor` for a constructor); a test reaches it
    /// through a receiver it constructs, like any member of that class.
    #[serde(default)]
    pub(crate) exported_class: Option<TypeScriptExportedClassMember>,
}

impl TypeScriptModuleEntry {
    /// The entry as finding text names it: `Class.member` for a member of an
    /// exported class, `object.property` for an object property entry
    /// (#18333), the exported name otherwise.
    pub(crate) fn display_name(&self) -> String {
        if let Some(member) = self.exported_class.as_ref() {
            return format!("{}.{}", member.class_name, self.name);
        }
        match self.object_property.as_deref() {
            Some(property) => format!("{}.{property}", self.name),
            None => self.name.clone(),
        }
    }
}

/// The exported class a member entry belongs to (#17560).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptExportedClassMember {
    pub(crate) class_name: String,
    /// The class is its module's `export default class`, so a test names it
    /// through a default import under any local name.
    pub(crate) default_export: bool,
    /// Constructor, ordinary method or getter.
    pub(crate) method_kind: TypeScriptMethodKind,
}

impl TypeScriptModuleEntry {
    /// `true` for a same-module call entry whose chain to the owner is longer
    /// than [`MODULE_ENTRY_MAX_HOPS`] (#17562). Such reach reads unknown.
    pub(crate) fn beyond_call_bound(&self) -> bool {
        !self.closure
            && self.cross_module.is_none()
            && usize::from(self.hops) > MODULE_ENTRY_MAX_HOPS
    }
}

/// What an `instance_factory` entry names (#15924).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub(crate) enum TypeScriptInstanceKind {
    /// An exported function of the owner's module whose every return is
    /// `new Class(...)` (#10402). `name` is the exported name.
    #[default]
    ExportedFactory,
    /// A static method of the owner's own class whose every return is `new
    /// Class(...)`, called through the class binding (`Cart.make()`). `name`
    /// is the static method's name.
    StaticFactory,
    /// A class that inherits the owner's member unchanged; a test builds the
    /// instance with `new Subclass(...)`. `name` is the subclass's name,
    /// `exported_as_default` its default-export state and `cross_module`
    /// its file with every module on the `extends` chain.
    Subclass,
    /// Not a factory: the entry is the owner's own React component class, or
    /// an export built from it (`memo(Greeting)`), which a test renders
    /// (#20703).
    Component,
}

/// Receiver required to reach the calling export. An ordinary export
/// with the same spelling does not imply the same binding.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) enum TypeScriptImportReceiver {
    StaticClass(String),
    /// The entry already holds the full `Namespace.member` name.
    Namespace,
    /// Not a receiver: the export is built from an imported component. Read
    /// only for a class component the import binds (#20703).
    Component,
}

/// Where a cross-module entry lives and which modules and bindings its reach
/// to the owner passes through, so a test that mocks or fabricates any of them
/// is refused per test.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptCrossModuleLink {
    /// The file that exports the entry name.
    pub(crate) file: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receiver: Option<TypeScriptImportReceiver>,
    /// Canonical modules the chain imports through: every imported module and
    /// every re-export barrel resolved on the way (sorted, deduplicated).
    pub(crate) via_modules: Vec<String>,
    /// Binding names the chain calls (the owner and each intermediate export),
    /// for the spy-fabrication guard.
    pub(crate) chain_names: Vec<String>,
}

/// An imported binding that code reachable from exported entries of a module
/// bare-calls (#13592). Persisted in the module's export facts so the
/// workspace-level resolution never re-parses the importer.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct OutboundImportCall {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) receiver: Option<TypeScriptImportReceiver>,
    pub(crate) import: TypeScriptImport,
    /// Exports of the importing module whose code reaches the call, each with
    /// the call edges from the export to the calling function.
    pub(crate) entries: Vec<TypeScriptModuleEntry>,
    /// The code references the binding without bare-calling it (#12950). It
    /// relates only to an imported module value, and only as closure reach.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) value_read: bool,
}

/// The decorated method a pass-through decorator owner reaches, with the
/// lines of the wrapper's final return, the only line whose change the
/// method's call result carries.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptDecoratedMethod {
    pub(crate) class_name: String,
    /// The class is its module's `export default class`, so a test names it
    /// through a default import under any local name.
    pub(crate) default_export: bool,
    pub(crate) return_start_line: usize,
    pub(crate) return_end_line: usize,
}

/// One top-level declaration of the module.
#[derive(Default)]
struct ModuleNode<'s> {
    /// Function texts whose bare calls count as this node's calls.
    call_texts: Vec<CallText<'s>>,
    /// Factory whose returned function this node's value is (`const p = f()`).
    /// Borrowed from an AST atom — no per-node allocation (#10087).
    factory: Option<&'s str>,
    /// Sole bare argument of a call that initializes a constant.
    callback_argument: Option<&'s str>,
    /// The inner factory and its argument in `outer(inner(callback))`.
    wrapped_callback: Option<(&'s str, &'s str)>,
    /// A synchronous decorator returning Object.assign(input, methods).
    decorated_keys: Option<Vec<&'s str>>,
    /// Sole property of a matcher object, for checking whether decoration replaces it.
    matcher_key: Option<MatcherKey<'s>>,
    /// Form of the callback-bearing value returned by this factory.
    callback_result: Option<CallbackProductKind>,
    /// Function texts the declaration returns directly, when it is a factory.
    returned_texts: Vec<CallText<'s>>,
    /// Names the declaration's code references (#13592): every identifier
    /// read anywhere in the function, its returned closures and nested
    /// callbacks, or the whole initializer of a call-built constant (its
    /// callee included), minus every name the code binds itself. A reference
    /// to another top-level declaration is a closure edge: the value may run
    /// whenever this code runs, but when (or whether) is not modeled. A
    /// function's directly returned functions are left out, as for its calls.
    references: Vec<&'s str>,
    /// References of the functions this declaration returns directly: closure
    /// edges of a value it builds (`const p = f()`), never its own.
    returned_references: Vec<&'s str>,
    /// The names among `references` that the code renders as an element
    /// (`<Svg />`). React calls the component whenever this code renders, so
    /// an imported one is a call across modules (#20984).
    rendered: Vec<&'s str>,
}

/// Code whose bare calls count, plus the enclosing function text that decides
/// whether a name is rebound there. `calls` is borrowed for a directly
/// returned function (nothing blanked) and owned only when the node's own
/// text had its returned functions blanked out — large modules otherwise copy
/// every returned closure body (#10087).
struct CallText<'s> {
    /// The calling code. For a function's own node, the directly returned
    /// functions are blanked out: they run only when the product is called.
    calls: std::borrow::Cow<'s, str>,
    /// The whole enclosing function (the factory, for a returned closure), so
    /// its parameters and locals shadow the top-level binding too.
    scope: &'s str,
}

/// Module-level non-function `const` bindings the graph may follow.
#[derive(Default)]
struct ModuleValues<'s> {
    names: BTreeSet<&'s str>,
    /// Parsed offset of each binding identifier.
    decl_starts: BTreeMap<&'s str, usize>,
    /// Values an immediately invoked function builds (#15928).
    built: BTreeMap<&'s str, BuiltValue<'s>>,
    /// Top-level class declarations whose methods may be nodes (#15928).
    classes: Vec<ModuleClass<'s>>,
    /// Exported `const` object literals whose function-valued properties may
    /// be entries (#18333).
    objects: Vec<ObjectExport<'s>>,
    /// Exported class declarations whose members may be entries (#17560).
    exported_classes: Vec<ExportedClass<'s>>,
}

/// `export const NAME = { key: (..) => .., other() { .. } }` (#18333): an
/// exported `const` object literal made only of plain, uniquely keyed
/// `key: value` and method entries, with its function-valued properties.
struct ObjectExport<'s> {
    name: &'s str,
    /// Parsed offset of the binding identifier.
    decl_start: usize,
    /// The whole initializer, for the `this` refusal.
    span: oxc_span::Span,
    properties: Vec<(&'s str, PropertyFunction<'s>)>,
}

/// The function stored as one property of an [`ObjectExport`].
#[derive(Clone, Copy)]
enum PropertyFunction<'s> {
    Arrow(&'s ArrowFunctionExpression<'s>),
    Function(&'s Function<'s>),
}

/// `const X = (function () { ... })()`: the function that builds the value.
struct BuiltValue<'s> {
    /// The whole function text. Its bare calls are the value's calls: the
    /// function runs when the module loads, and what it declares (the methods
    /// of a class it returns) runs through the value.
    text: &'s str,
    /// The function's body block, from the parsed span.
    body: &'s str,
    /// The function's byte range when its body declares the binding's own
    /// name (`class X {}` then `return X`): every mention of the name inside
    /// is the inner binding, not the module-level one.
    shadow: Option<std::ops::Range<usize>>,
}

/// Exported entries per top-level owner name, plus the imported bindings the
/// entries' code bare-calls. `imports` are the file's ES/CommonJS import
/// bindings (never re-export hops); only a named, non-namespace binding whose
/// local name is unique and not a top-level declaration of the module can
/// become an outbound edge. Also returns the module-level non-function `const`
/// names that are followable value nodes (#13592 B2); only those may carry
/// entries for a `ModuleFunction` owner.
pub(crate) fn module_entries_and_outbound<'a>(
    statements: &'a [Statement<'a>],
    source: &'a str,
    imports: &[TypeScriptImport],
) -> (
    BTreeMap<String, Vec<TypeScriptModuleEntry>>,
    Vec<OutboundImportCall>,
    BTreeSet<String>,
) {
    // Node keys and factories are AST atoms or string literals, so the graph
    // borrows them instead of owning a String per node (#10087 follow-up).
    let mut nodes: BTreeMap<&'a str, ModuleNode<'a>> = BTreeMap::new();
    let mut exports: BTreeMap<String, BTreeSet<TypeScriptModuleEntry>> = BTreeMap::new();
    let mut module_values = ModuleValues::default();
    let mut exported_values: BTreeSet<&'a str> = BTreeSet::new();
    for statement in statements {
        collect_statement(
            statement,
            source,
            imports,
            &mut nodes,
            &mut exports,
            &mut module_values,
            &mut exported_values,
        );
    }
    // CommonJS export writes are entries too (#16369). They never become
    // outbound edges: cross-module reach stays with ES exports.
    let commonjs_locals = record_commonjs_exports(
        statements,
        source,
        &mut nodes,
        &mut exports,
        &mut exported_values,
    );
    // `fn.member = (...) => ...` on a function of this module (#20609).
    let reassigned = reassigned_names(statements);
    let function_members =
        function_members::collect_function_members(statements, source, &reassigned, &mut nodes);
    let ModuleValues {
        names: mut values,
        decl_starts,
        built,
        classes,
        mut objects,
        exported_classes,
    } = module_values;
    // A value is followable only while nothing in the file writes it; a name
    // that is also a function/factory node keeps its bare-call edges only.
    // Only values some node's code actually mentions are scanned (the mutation
    // scan is whole-module), and an exported value is never followed: another
    // module may import and mutate it.
    let mentioned: std::collections::HashSet<&str> = nodes
        .values()
        .flat_map(|node| node.call_texts.iter().chain(node.returned_texts.iter()))
        .map(|text| &*text.calls)
        // A building function and a module-private class read values too.
        .chain(built.values().map(|value| value.text))
        .chain(classes.iter().map(|class| class.text))
        .chain(exported_classes.iter().map(ExportedClass::text))
        .flat_map(|text| {
            text.split(|ch: char| !is_javascript_identifier_char(ch))
                .filter(|token| !token.is_empty())
        })
        .collect();
    // A value a function references outside the read-only allowlist below may
    // still be observed by that function (in its body or a default
    // parameter): an exported value another module may import and mutate
    // (#18431), or a module-private one the function aliases
    // (`a ?? DEFAULT`, `const r = X`), casts, computes with or passes along
    // (#11137, #18675). Such a value is a closure target only, so its
    // readers' entries read unknown and never more. A mutation through the
    // value or an alias leaves that reading unknown too, so no mutation scan
    // is needed: `extract_owners` (owners.rs) reads every entry of an owner
    // outside `value_names` as a closure entry, and a followable value
    // reached only along a closure edge gets a closure entry from
    // `reachable_through_closures`. A bare rebinding of the name anywhere in
    // the module (`reassigned`) removes the edge, so the reading falls back
    // to `no_static_path`. A call-built value is a node of its own. An export
    // list or `export default y` records the local name in the export map
    // without marking its declaration as exported; such a name stays with
    // the read-only rule.
    let mut referenced_values: BTreeSet<&str> = values
        .iter()
        .copied()
        .filter(|name| {
            (exported_values.contains(name) || !exports.contains_key(*name))
                && !nodes.contains_key(name)
                && !built.contains_key(name)
                && mentioned.contains(name)
        })
        .collect();
    values.retain(|name| {
        !nodes.contains_key(name) && !exported_values.contains(name) && mentioned.contains(name)
    });
    // The whole-module mask is built only when a value or class needs it.
    let mut method_nodes_of_classes = Vec::new();
    if !values.is_empty() || !classes.is_empty() || !objects.is_empty() {
        let masked_source = byte_preserving_mask(source, &ts_mask_literals_and_comments(source));
        // Dynamic code (`eval`, `Function(...)`) or an identifier spelled with
        // a unicode escape can write any value or class under a spelling the
        // text scan cannot see, so the module follows none of them.
        if runs_dynamic_or_escaped_code(&masked_source) {
            values.clear();
            objects.clear();
            referenced_values.retain(|name| exported_values.contains(name));
        }
        // The object checks read parsed offsets in the mask.
        if masked_source.len() != source.len() {
            objects.clear();
        }
        // An exported object's properties are entries only while nothing in
        // the module can replace one (#18333): every mention of the name past
        // its declaration is a read (no `util.dbl = ...`, no
        // `Object.assign(util, ...)`, no alias or argument), and no property
        // code reaches the object through `this`.
        objects.retain(|object| {
            never_mutated_in_module(
                source,
                &masked_source,
                object.name,
                Some(object.decl_start),
                None,
            ) && !mentions_this(&masked_source, object.span)
        });
        values.retain(|name| {
            never_mutated_in_module(
                source,
                &masked_source,
                name,
                decl_starts.get(name).copied(),
                built.get(name).and_then(|value| value.shadow.as_ref()),
            ) && built.get(name).is_none_or(|value| {
                built_value_stays_inside(
                    source,
                    &masked_source,
                    name,
                    decl_starts.get(name).copied(),
                    value,
                )
            })
        });
        let classes: &[ModuleClass<'_>] = if runs_dynamic_or_escaped_code(&masked_source) {
            &[]
        } else {
            &classes
        };
        method_nodes_of_classes = method_nodes(classes, source, &masked_source, |name| {
            nodes.contains_key(name)
                || decl_starts.contains_key(name)
                || imports.iter().any(|import| import.local == name)
        });
    }
    let method_nodes_of_classes = method_nodes_of_classes;
    // Members of exported classes as entries (#17560). A name the module
    // reassigns may hold another class.
    let exported_members: Vec<ExportedClassMember<'a>> = if exported_classes.is_empty() {
        Vec::new()
    } else {
        let masked_source = byte_preserving_mask(source, &ts_mask_literals_and_comments(source));
        exported_class_members(&exported_classes, source, &masked_source, |name| {
            reassigned.contains(name)
        })
    };
    // A class component renders what its `render` returns (#20984). Its node
    // joins the graph only now: the class rules above read `nodes` as names
    // that are no class.
    for component in component_class_entries::rendering_classes(statements, imports) {
        if reassigned.contains(component.name) || nodes.contains_key(component.name) {
            continue;
        }
        let node = nodes.entry(component.name).or_default();
        node.references.extend(&component.rendered);
        node.rendered.extend(&component.rendered);
        if let Some(exported) = component.exported_as {
            record_export(&mut exports, component.name, exported);
        }
    }
    // Imported bindings a node may bare-call: named, value, bound once, and
    // not also a top-level declaration of this module.
    let bindings: BTreeMap<&str, &TypeScriptImport> = imports
        .iter()
        .filter(|import| {
            !import.namespace
                && import.imported.is_some()
                && !nodes.contains_key(import.local.as_str())
                && imports
                    .iter()
                    .filter(|other| other.local == import.local)
                    .count()
                    == 1
        })
        .map(|import| (import.local.as_str(), import))
        .collect();
    let names: std::collections::HashSet<&str> = nodes
        .keys()
        .copied()
        .chain(bindings.keys().copied())
        .collect();
    // A name the module ever reassigns (`reassigned`, above) may hold some
    // other value: a reference to it (`keys.sort(compare)`) is no call edge,
    // and no closure edge targets it.
    let built_names: BTreeSet<&str> = built.keys().copied().collect();
    // One node per function-valued property of a qualifying exported object
    // (#18333), keyed `object#property`: no identifier, class method key
    // (`Class.method`) or bare call can spell it, so only the entry walk
    // below starts from it.
    let property_nodes: Vec<(String, &str, &str, ModuleNode<'_>)> = objects
        .iter()
        .flat_map(|object| {
            object.properties.iter().filter_map(|(property, function)| {
                let mut node = BTreeMap::new();
                let built = match function {
                    PropertyFunction::Arrow(arrow) => {
                        collect_arrow_as(arrow, object.name, source, &mut node);
                        true
                    }
                    PropertyFunction::Function(func) => {
                        collect_function_as(func, object.name, source, &mut node)
                    }
                };
                let node = node.remove(object.name).filter(|_| built)?;
                Some((
                    format!("{}#{property}", object.name),
                    object.name,
                    *property,
                    node,
                ))
            })
        })
        .collect();
    let mut callees: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut import_callees: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, node) in &nodes {
        let (top_level, imported): (BTreeSet<&str>, BTreeSet<&str>) =
            node_callees(node, &nodes, &names, &values, &reassigned, &built_names)
                .into_iter()
                .partition(|callee| nodes.contains_key(callee) || values.contains(callee));
        let mut top_level = top_level;
        top_level.extend(function_members::member_calls(
            node,
            &nodes,
            &function_members,
        ));
        callees.insert(*name, top_level);
        let rendered = node
            .rendered
            .iter()
            .copied()
            .filter(|local| bindings.contains_key(local) && !reassigned.contains(local));
        import_callees.entry(*name).or_default().extend(rendered);
        if !imported.is_empty() {
            // A local function declaration can look like a bare call in the
            // text scan, for instance `function* decode()`. Require a free
            // reference from the same AST. A factory product uses the
            // factory's returned body, whose calls are already separated.
            let imported = if node.factory.is_some() {
                imported
            } else {
                node.references
                    .iter()
                    .copied()
                    .filter(|local| imported.contains(*local))
                    .collect()
            };
            import_callees.entry(*name).or_default().extend(imported);
        }
    }
    // A built value calls what its building function calls (#15928). A name
    // the function also declares as a member (`compare(a, b) { ... }`) reads
    // as a call in text, so it is no edge.
    for (name, value) in &built {
        if !values.contains(name) {
            continue;
        }
        let node = ModuleNode {
            call_texts: vec![CallText {
                calls: std::borrow::Cow::Borrowed(value.text),
                scope: value.text,
            }],
            ..ModuleNode::default()
        };
        let top_level: BTreeSet<&str> =
            node_callees(&node, &nodes, &names, &values, &reassigned, &built_names)
                .into_iter()
                .filter(|callee| *callee != *name)
                .filter(|callee| nodes.contains_key(callee) || values.contains(callee))
                .filter(|callee| !declares_member_named(value.text, callee))
                .collect();
        callees.insert(*name, top_level);
    }
    // A method of a module-private class is a node `Class.method` (#15928):
    // it calls what its text bare-calls, the siblings it calls on `this`, and
    // any method it runs on a class it constructs. A function reaches it by
    // `new Class(...).method(`.
    for method in &method_nodes_of_classes {
        let node = ModuleNode {
            call_texts: vec![CallText {
                calls: std::borrow::Cow::Borrowed(method.text),
                scope: method.text,
            }],
            ..ModuleNode::default()
        };
        let mut edges: BTreeSet<&str> =
            node_callees(&node, &nodes, &names, &values, &reassigned, &built_names)
                .into_iter()
                .filter(|callee| nodes.contains_key(callee) || values.contains(callee))
                .filter(|callee| !declares_member_named(method.text, callee))
                .collect();
        edges.extend(this_method_calls(method, &method_nodes_of_classes));
        edges.extend(constructed_method_calls(
            method.text,
            method.text,
            &method_nodes_of_classes,
        ));
        callees.insert(method.key.as_str(), edges);
    }
    // A member of an exported class is an entry node `Class::member`
    // (#17560): it calls what its text bare-calls, any method it runs on a
    // module-private class it constructs, and the imported bindings it
    // bare-calls, like an exported function.
    for member in &exported_members {
        let node = ModuleNode {
            call_texts: vec![CallText {
                calls: std::borrow::Cow::Borrowed(member.calls.as_ref()),
                scope: member.text,
            }],
            ..ModuleNode::default()
        };
        let (top_level, imported): (BTreeSet<&str>, BTreeSet<&str>) =
            node_callees(&node, &nodes, &names, &values, &reassigned, &built_names)
                .into_iter()
                .filter(|callee| !declares_member_named(member.shadow_scope.as_ref(), callee))
                .partition(|callee| nodes.contains_key(callee) || values.contains(callee));
        let mut edges = top_level;
        edges.extend(constructed_method_calls(
            &member.calls,
            member.text,
            &method_nodes_of_classes,
        ));
        callees.insert(member.key.as_str(), edges);
        if !imported.is_empty() {
            import_callees.insert(member.key.as_str(), imported);
        }
        exports
            .entry(member.key.clone())
            .or_default()
            .insert(member.entry.clone());
    }
    if !method_nodes_of_classes.is_empty() {
        for (name, node) in &nodes {
            if node.factory.is_some() {
                continue;
            }
            for text in &node.call_texts {
                let constructed =
                    constructed_method_calls(&text.calls, text.scope, &method_nodes_of_classes);
                if !constructed.is_empty() {
                    callees.entry(*name).or_default().extend(constructed);
                }
            }
        }
    }
    // Closure edges (#13592): a reference to another top-level declaration
    // that the bare-call graph does not already record. A name the module
    // ever reassigns may hold some other value, so it is never a target.
    let closure_callees: BTreeMap<&str, BTreeSet<&str>> = nodes
        .iter()
        .map(|(name, node)| {
            let calls = callees.get(name);
            // A built value also reaches what its factory's returned
            // functions reference.
            // A factory the module reassigns may no longer be the declared
            // one, so its returned functions' references are not inherited.
            let built = node
                .factory
                .filter(|factory| !reassigned.contains(factory))
                .and_then(|factory| nodes.get(factory))
                .map(|factory| factory.returned_references.as_slice())
                .unwrap_or_default();
            let targets: BTreeSet<&str> = node
                .references
                .iter()
                .chain(built)
                .copied()
                .filter(|target| {
                    target != name
                        && (nodes.contains_key(target) || referenced_values.contains(target))
                        && !reassigned.contains(target)
                        && !calls.is_some_and(|calls| calls.contains(target))
                })
                .collect();
            (*name, targets)
        })
        .collect();
    // A property node calls what its function bare-calls, like any function
    // node; the walk from it never leaves the module and takes no closure
    // edge (#18333).
    for (key, _, _, node) in &property_nodes {
        let edges: BTreeSet<&str> =
            node_callees(node, &nodes, &names, &values, &reassigned, &built_names)
                .into_iter()
                .filter(|callee| nodes.contains_key(callee) || values.contains(callee))
                .collect();
        callees.insert(key.as_str(), edges);
    }
    // Imported bindings each function, or member of an exported class,
    // references without bare-calling them (#12950): a constant another module
    // exports, read by code here.
    let mut import_reads: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let node_references = nodes.iter().flat_map(|(name, node)| {
        // A built value also reads what its factory's returned functions do.
        let built = node
            .factory
            .filter(|factory| !reassigned.contains(factory))
            .and_then(|factory| nodes.get(factory))
            .map(|factory| factory.returned_references.as_slice())
            .unwrap_or_default();
        node.references
            .iter()
            .chain(built)
            .map(|target| (*name, *target))
    });
    let member_references = exported_members.iter().flat_map(|member| {
        member
            .references
            .iter()
            .map(|target| (member.key.as_str(), *target))
    });
    for (reader, target) in node_references.chain(member_references) {
        let called = import_callees
            .get(reader)
            .is_some_and(|called| called.contains(target));
        if bindings.contains_key(target) && !called {
            import_reads.entry(reader).or_default().insert(target);
        }
    }
    let mut entries: BTreeMap<String, Vec<TypeScriptModuleEntry>> = BTreeMap::new();
    // (import local) -> exports of this module that reach a call of it.
    let mut outbound: BTreeMap<&str, BTreeMap<String, TypeScriptModuleEntry>> = BTreeMap::new();
    for (local, exported) in &exports {
        for (reached, hops) in reachable_within_hops(local, &callees) {
            if reached != local.as_str() {
                let owner_entries = entries.entry(reached.to_string()).or_default();
                for entry in exported {
                    let entry = TypeScriptModuleEntry {
                        hops: u8::try_from(hops).unwrap_or(u8::MAX),
                        ..entry.clone()
                    };
                    if !owner_entries.contains(&entry) {
                        owner_entries.push(entry);
                    }
                }
            }
            // The import edge itself is one more hop.
            if hops >= MODULE_ENTRY_MAX_HOPS || commonjs_locals.contains(local.as_str()) {
                continue;
            }
            for &binding in import_callees.get(reached).into_iter().flatten() {
                let by_name = outbound.entry(binding).or_default();
                for entry in exported {
                    let entry = TypeScriptModuleEntry {
                        hops: u8::try_from(hops).unwrap_or(u8::MAX),
                        ..entry.clone()
                    };
                    by_name
                        .entry(entry.display_name())
                        .and_modify(|seen| {
                            if entry.hops < seen.hops {
                                *seen = entry.clone();
                            }
                        })
                        .or_insert(entry);
                }
            }
        }
    }
    // Owners reached from an export only along a path with a closure edge:
    // an entry of their own, marked so it reads unknown and never chains
    // like a call (#13592).
    let intrinsic_assign = std::cell::OnceCell::new();
    for (local, exported) in &exports {
        for (reached, hops) in reachable_through_closures(local, &callees, &closure_callees) {
            if reached == local.as_str() {
                continue;
            }
            // `reachable_through_closures` leaves out every owner this
            // export already reaches by calls, and each export is visited
            // once, so no entry here duplicates another.
            let owner_entries = entries.entry(reached.to_string()).or_default();
            let callback_factory = nodes.get(local.as_str()).and_then(|node| {
                let outer = node.factory?;
                if reassigned.contains(outer) || reassigned.contains(local.as_str()) {
                    return None;
                }
                let (factory, decorator) = if node.callback_argument == Some(reached) {
                    (outer, None)
                } else {
                    let (inner, callback) = node.wrapped_callback?;
                    if callback != reached
                        || reassigned.contains(inner)
                        || !*intrinsic_assign
                            .get_or_init(|| intrinsic_only_called(source, "Object", "assign"))
                    {
                        return None;
                    }
                    let wrapper = decorator(outer, nodes.get(outer)?, nodes.get(inner)?, imports)?;
                    (inner, Some(wrapper))
                };
                Some(CallbackFactory {
                    name: factory.to_owned(),
                    result: nodes.get(factory)?.callback_result?,
                    decorator,
                })
            });
            owner_entries.extend(exported.iter().map(|entry| TypeScriptModuleEntry {
                hops: u8::try_from(hops).unwrap_or(u8::MAX),
                closure: true,
                callback_factory: callback_factory.clone(),
                ..entry.clone()
            }));
        }
    }
    // Owners a function-valued property of an exported object reaches by
    // bare calls (#18333): the entry is the object with that property.
    for (key, object, property, _) in &property_nodes {
        for (reached, hops) in reachable_within_hops(key.as_str(), &callees) {
            if reached == key.as_str() {
                continue;
            }
            let entry = TypeScriptModuleEntry {
                hops: u8::try_from(hops).unwrap_or(u8::MAX),
                object_property: Some((*property).to_string()),
                ..export_entry(object)
            };
            let owner_entries = entries.entry(reached.to_string()).or_default();
            if !owner_entries.contains(&entry) {
                owner_entries.push(entry);
            }
        }
    }
    // Owners a plain call chain reaches only past `MODULE_ENTRY_MAX_HOPS`
    // (#17562): an entry whose `hops` exceeds that bound, so the reach reads
    // unknown with the depth disclosed instead of "no related test". Like a
    // closure entry it never chains across modules (only the call loop above
    // feeds `outbound`).
    for (local, exported) in &exports {
        for (reached, hops) in reachable_beyond_call_bound(local, &callees) {
            let owner_entries = entries.entry(reached.to_string()).or_default();
            for entry in exported {
                // A closure entry of the same export already makes the owner
                // reachable-unknown; keep one entry per export.
                if owner_entries
                    .iter()
                    .any(|seen| seen.name == entry.name && seen.class_member == entry.class_member)
                {
                    continue;
                }
                owner_entries.push(TypeScriptModuleEntry {
                    hops: u8::try_from(hops).unwrap_or(u8::MAX),
                    ..entry.clone()
                });
            }
        }
    }
    let outbound_reads = outbound_value_reads(
        &exports,
        &callees,
        &closure_callees,
        &import_reads,
        |local| commonjs_locals.contains(local),
    );
    for owner_entries in entries.values_mut() {
        // A densely connected module (a combinator grammar with many
        // exports) could give an owner a closure entry per export, and every
        // related test rechecks them all. Past the cap the owner keeps only
        // its call entries: the reading before closure reach, which may be
        // `no_static_path` though the analysis saw the reach. Entries past
        // the call bound (#17562) share the budget but go first, so they
        // never cost an owner the closure entries it kept before them.
        let closures = owner_entries.iter().filter(|entry| entry.closure).count();
        let beyond = owner_entries
            .iter()
            .filter(|entry| entry.beyond_call_bound())
            .count();
        if closures + beyond > MAX_CLOSURE_ENTRIES_PER_OWNER {
            owner_entries.retain(|entry| !entry.beyond_call_bound());
        }
        if closures > MAX_CLOSURE_ENTRIES_PER_OWNER {
            owner_entries.retain(|entry| !entry.closure);
        }
        owner_entries.sort();
    }
    let outbound = outbound
        .into_iter()
        .filter_map(|(binding, by_name)| {
            Some(OutboundImportCall {
                receiver: None,
                import: (*bindings.get(binding)?).clone(),
                entries: by_name.into_values().collect(),
                value_read: false,
            })
        })
        .chain(outbound_reads.into_iter().filter_map(|(binding, by_name)| {
            Some(OutboundImportCall {
                receiver: None,
                import: (*bindings.get(binding)?).clone(),
                entries: by_name.into_values().collect(),
                value_read: true,
            })
        }))
        .collect();
    (
        entries,
        outbound,
        values.into_iter().map(str::to_string).collect(),
    )
}

/// The exports of this module that reach a function reading an imported
/// binding (#12950), per binding. Every entry is a closure entry: what the
/// code does with the value is not modeled, so the reach reads unknown.
fn outbound_value_reads<'a>(
    exports: &BTreeMap<String, BTreeSet<TypeScriptModuleEntry>>,
    callees: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    closure_callees: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    import_reads: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    is_commonjs: impl Fn(&str) -> bool,
) -> BTreeMap<&'a str, BTreeMap<String, TypeScriptModuleEntry>> {
    let mut outbound: BTreeMap<&str, BTreeMap<String, TypeScriptModuleEntry>> = BTreeMap::new();
    if import_reads.is_empty() {
        return outbound;
    }
    for (local, exported) in exports {
        if is_commonjs(local) {
            continue;
        }
        let reached = reachable_within_hops(local, callees)
            .into_iter()
            .chain(reachable_through_closures(local, callees, closure_callees));
        for (reached, hops) in reached {
            for &binding in import_reads.get(reached).into_iter().flatten() {
                let by_name = outbound.entry(binding).or_default();
                for entry in exported {
                    let entry = TypeScriptModuleEntry {
                        hops: u8::try_from(hops).unwrap_or(u8::MAX),
                        closure: true,
                        ..entry.clone()
                    };
                    by_name
                        .entry(entry.display_name())
                        .and_modify(|seen| {
                            if entry.hops < seen.hops {
                                *seen = entry.clone();
                            }
                        })
                        .or_insert(entry);
                }
            }
        }
    }
    outbound
}

fn collect_statement<'a>(
    statement: &'a Statement<'a>,
    source: &'a str,
    imports: &[TypeScriptImport],
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
    exports: &mut BTreeMap<String, BTreeSet<TypeScriptModuleEntry>>,
    values: &mut ModuleValues<'a>,
    exported_values: &mut BTreeSet<&'a str>,
) {
    match statement {
        Statement::FunctionDeclaration(func) => {
            collect_function(func, source, nodes);
        }
        Statement::VariableDeclaration(decl) => {
            collect_variables(decl, source, imports, nodes, values);
        }
        // A module-private class is reached through the exported entries
        // that construct it (#15928); an exported class's own members are
        // entries (#17560).
        Statement::ClassDeclaration(class) => {
            values.classes.extend(module_class(class, source));
        }
        Statement::ExportNamedDeclaration(export) => {
            if export.export_kind == ImportOrExportKind::Type {
                return;
            }
            match export.declaration.as_ref() {
                Some(Declaration::FunctionDeclaration(func)) => {
                    if let Some(name) = collect_function(func, source, nodes) {
                        record_export(exports, name, name);
                    }
                }
                Some(Declaration::VariableDeclaration(decl)) => {
                    for name in collect_variables(decl, source, imports, nodes, values) {
                        record_export(exports, name, name);
                    }
                    if decl.kind == oxc_ast::ast::VariableDeclarationKind::Const {
                        values
                            .objects
                            .extend(decl.declarations.iter().filter_map(exported_object));
                    }
                    // An exported value may be imported and mutated by another
                    // module, which this file cannot see: never followed.
                    // A `const` primitive literal holds no state to mutate and
                    // cannot be reassigned through an import (#12950).
                    let is_const = decl.kind == oxc_ast::ast::VariableDeclarationKind::Const;
                    for declarator in &decl.declarations {
                        if let Some(name) = binding_identifier_name(&declarator.id) {
                            let primitive = is_const
                                && declarator
                                    .init
                                    .as_ref()
                                    .is_some_and(|init| is_primitive_literal(init));
                            if !primitive {
                                exported_values.insert(name);
                            }
                        }
                    }
                }
                Some(Declaration::ClassDeclaration(class)) => {
                    values
                        .exported_classes
                        .push(ExportedClass::new(class, source, false));
                }
                Some(_) => {}
                // `export { local as exported }` without a source names local
                // bindings; a re-export from another module (`from "./x"`)
                // binds nothing of this module.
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
                // An anonymous default function is a node of its own; no
                // declaration can be named `default`, so the key is free.
                let name = func.id.as_ref().map_or("default", |id| id.name.as_str());
                if collect_function_as(func, name, source, nodes) {
                    record_export(exports, name, "default");
                }
            }
            ExportDefaultDeclarationKind::ArrowFunctionExpression(arrow) => {
                collect_arrow_as(arrow, "default", source, nodes);
                record_export(exports, "default", "default");
            }
            ExportDefaultDeclarationKind::Identifier(ident) => {
                record_export(exports, ident.name.as_str(), "default");
            }
            // `export default memo(() => <Svg />)`
            ExportDefaultDeclarationKind::CallExpression(call)
                if component_class_entries::is_react_wrapper(call, imports) =>
            {
                add_call_references(call, "default", nodes);
                record_export(exports, "default", "default");
            }
            ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                values
                    .exported_classes
                    .push(ExportedClass::new(class, source, true));
            }
            _ => {}
        },
        _ => {}
    }
}

/// Record the file's CommonJS exports as entries (#16369), adding the node
/// of an inline whole-export function. Returns the exported locals.
fn record_commonjs_exports<'a>(
    statements: &'a [Statement<'a>],
    source: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
    exports: &mut BTreeMap<String, BTreeSet<TypeScriptModuleEntry>>,
    exported_values: &mut BTreeSet<&'a str>,
) -> BTreeSet<&'a str> {
    use super::commonjs_entries::{InlineWhole, commonjs_exports};
    let (commonjs, inline, inline_named) = commonjs_exports(statements, source);
    // An inline function whose key a declaration already holds is not a node
    // of its own, so it is no entry either.
    let inline_key = match inline {
        Some(InlineWhole::Function(func, key)) if !nodes.contains_key(key) => {
            collect_function_as(func, key, source, nodes).then_some(key)
        }
        Some(InlineWhole::Arrow(arrow)) if !nodes.contains_key("default") => {
            collect_arrow_as(arrow, "default", source, nodes);
            Some("default")
        }
        _ => None,
    };
    // A local the file rebinds may hold another value when it is exported.
    let reassigned = reassigned_names(statements);
    let mut locals = BTreeSet::new();
    for export in commonjs {
        if reassigned.contains(export.local) {
            continue;
        }
        let whole = export.property.is_none();
        // A named export references a module binding, while this key belongs
        // to the inline whole-export expression.
        if !whole && inline_key == Some(export.local) {
            continue;
        }
        if whole && inline.is_some() && inline_key != Some(export.local) {
            continue;
        }
        // Another module may write an exported value through `require`.
        exported_values.insert(export.local);
        locals.insert(export.local);
        let name = export.property.unwrap_or_else(|| export.local.to_string());
        exports
            .entry(export.local.to_string())
            .or_default()
            .insert(TypeScriptModuleEntry {
                name,
                exported_as_default: whole,
                commonjs_whole: whole,
                ..export_entry("")
            });
    }
    // #17783: `exports.parse = function parse(s) {...}` is a node keyed by the
    // property it is written to, and an entry under that name, unless a
    // declaration already holds the key.
    for inline in inline_named {
        let key = inline.property;
        if nodes.contains_key(key) || reassigned.contains(key) || inline_key == Some(key) {
            continue;
        }
        let collected = match inline.value {
            InlineWhole::Function(func, _) => collect_function_as(func, key, source, nodes),
            InlineWhole::Arrow(arrow) => {
                collect_arrow_as(arrow, key, source, nodes);
                true
            }
        };
        if !collected {
            continue;
        }
        exported_values.insert(key);
        locals.insert(key);
        exports
            .entry(key.to_string())
            .or_default()
            .insert(TypeScriptModuleEntry {
                name: key.to_string(),
                ..export_entry("")
            });
    }
    locals
}

fn record_export(
    exports: &mut BTreeMap<String, BTreeSet<TypeScriptModuleEntry>>,
    local: &str,
    exported: &str,
) {
    exports
        .entry(local.to_string())
        .or_default()
        .insert(export_entry(exported));
}

/// A plain call-graph entry for the exported name `exported`.
pub(super) fn export_entry(exported: &str) -> TypeScriptModuleEntry {
    TypeScriptModuleEntry {
        name: exported.to_string(),
        exported_as_default: exported == "default",
        class_member: None,
        decorated: None,
        instance_factory: false,
        instance_kind: TypeScriptInstanceKind::default(),
        hops: 0,
        cross_module: None,
        closure: false,
        callback_factory: None,
        commonjs_whole: false,
        object_property: None,
        exported_class: None,
    }
}

fn collect_function<'a>(
    func: &'a Function<'a>,
    source: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) -> Option<&'a str> {
    let name = func.id.as_ref()?.name.as_str();
    collect_function_as(func, name, source, nodes).then_some(name)
}

/// Record `func` as node `name`; `false` for an overload signature, which
/// carries no body.
fn collect_function_as<'a>(
    func: &'a Function<'a>,
    name: &'a str,
    source: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) -> bool {
    // Calling a generator runs none of its body; its body starts only when
    // the returned iterator is advanced, which this entry graph does not model.
    if func.generator {
        return false;
    }
    let Some(body) = func.body.as_ref() else {
        return false;
    };
    let returned = returned_functions(&body.statements);
    let dormant = returned_generators(&body.statements);
    add_function_node(name, func.span, &returned, &dormant, source, nodes);
    if !func.r#async
        && let Some(node) = nodes.get_mut(name)
    {
        let result = single_return(&body.statements);
        node.callback_result = callback_result(&func.params, result);
        node.decorated_keys = decorated_keys(&func.params, result);
        node.matcher_key = matcher_key(&func.params, result);
    }
    add_function_references(name, &func.params, body, &returned, &dormant, nodes);
    // A named function expression binds its own name inside its body
    // (`const label = function helper() { return helper.name; }`): a
    // reference to that name is the function itself, never a top-level
    // declaration of the same name.
    if let Some(own) = func.id.as_ref().map(|id| id.name.as_str())
        && own != name
        && let Some(node) = nodes.get_mut(name)
    {
        node.references.retain(|target| *target != own);
        node.returned_references.retain(|target| *target != own);
    }
    true
}

fn collect_arrow_as<'a>(
    arrow: &'a ArrowFunctionExpression<'a>,
    name: &'a str,
    source: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) {
    let (returned, dormant) = if arrow.expression {
        // `(m) => (...args) => ...`: the expression body is the returned value.
        let body = arrow_expression_body(arrow);
        (
            body.and_then(function_span).into_iter().collect(),
            body.and_then(generator_span).into_iter().collect(),
        )
    } else {
        (
            returned_functions(&arrow.body.statements),
            returned_generators(&arrow.body.statements),
        )
    };
    add_function_node(name, arrow.span, &returned, &dormant, source, nodes);
    if !arrow.r#async
        && let Some(node) = nodes.get_mut(name)
    {
        let result = if arrow.expression {
            arrow_expression_body(arrow)
        } else {
            single_return(&arrow.body.statements)
        };
        node.callback_result = callback_result(&arrow.params, result);
        node.decorated_keys = decorated_keys(&arrow.params, result);
        node.matcher_key = matcher_key(&arrow.params, result);
    }
    add_function_references(name, &arrow.params, &arrow.body, &returned, &dormant, nodes);
}

/// Accept a global intrinsic only while every use in this module is a direct
/// call to its expected method. Aliasing, shadowing or writing it refuses.
pub(super) fn intrinsic_only_called(source: &str, builtin: &str, method: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    !runs_dynamic_or_escaped_code(&masked)
        && !masked
            .split(|ch: char| !is_javascript_identifier_char(ch))
            .any(|token| matches!(token, "globalThis" | "global" | "window" | "self"))
        && super::mock_payload_guard::identifier_offsets(&masked, builtin)
            .into_iter()
            .all(|at| {
                masked[at + builtin.len()..]
                    .trim_start()
                    .strip_prefix('.')
                    .and_then(|tail| tail.trim_start().strip_prefix(method))
                    .is_some_and(|tail| tail.trim_start().starts_with('('))
            })
}

fn single_return<'a>(statements: &'a [Statement<'a>]) -> Option<&'a Expression<'a>> {
    let [Statement::ReturnStatement(ret)] = statements else {
        return None;
    };
    ret.argument.as_ref()
}

fn sole_parameter<'a>(params: &'a FormalParameters<'a>) -> Option<&'a str> {
    let [param] = params.items.as_slice() else {
        return None;
    };
    if params.rest.is_some() || param.initializer.is_some() {
        return None;
    }
    binding_identifier_name(&param.pattern)
}

/// An array method can invoke a returned callback, but an object retaining
/// that callback needs a pattern consumer. Ignore a factory that discarded it.
fn callback_result<'a>(
    params: &'a FormalParameters<'a>,
    result: Option<&'a Expression<'a>>,
) -> Option<CallbackProductKind> {
    let param = sole_parameter(params)?;
    let result = unwrap_type_wrappers(result?);
    if matches!(result, Expression::Identifier(id) if id.name == param) {
        return Some(CallbackProductKind::Callback);
    }
    if !matches!(result, Expression::ObjectExpression(_)) {
        return None;
    }
    struct Invocation<'p> {
        parameter: &'p str,
        called: bool,
        rebound: bool,
    }
    impl<'a> Visit<'a> for Invocation<'_> {
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            self.called |=
                matches!(&call.callee, Expression::Identifier(id) if id.name == self.parameter);
            walk::walk_call_expression(self, call);
        }

        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            self.rebound |= id.name == self.parameter;
        }

        // A matcher may replace the captured callback before invoking it.
        // Only writes to the binding count, not writes to a same-named field.
        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            self.rebound |= match target {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => id.name == self.parameter,
                _ => matches!(
                    target.get_expression().map(Expression::get_inner_expression),
                    Some(Expression::Identifier(id)) if id.name == self.parameter
                ),
            };
            walk::walk_simple_assignment_target(self, target);
        }

        fn visit_assignment_target_property_identifier(
            &mut self,
            target: &AssignmentTargetPropertyIdentifier<'a>,
        ) {
            self.rebound |= target.binding.name == self.parameter;
            walk::walk_assignment_target_property_identifier(self, target);
        }

        fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    }
    let mut invocation = Invocation {
        parameter: param,
        called: false,
        rebound: false,
    };
    invocation.visit_expression(result);
    (invocation.called && !invocation.rebound).then_some(CallbackProductKind::MatcherObject)
}

/// A function node: its own calls exclude the functions it returns, which
/// become the calls of any value it builds.
fn add_function_node<'a>(
    name: &'a str,
    span: oxc_span::Span,
    returned: &[oxc_span::Span],
    dormant: &[oxc_span::Span],
    source: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) {
    let scope = span_text(source, span);
    let calls = blank_spans(scope, span.start, returned.iter().chain(dormant));
    let node = nodes.entry(name).or_default();
    node.call_texts.push(CallText { calls, scope });
    node.returned_texts
        .extend(returned.iter().map(|inner| CallText {
            calls: std::borrow::Cow::Borrowed(span_text(source, *inner)),
            scope,
        }));
}

/// Top-level `const`/`let`/`var` declarators this module can follow; returns
/// the bound names that became graph nodes.
/// A string, number, bigint, boolean or `null` literal, or a template without
/// interpolation (#12950).
fn is_primitive_literal(init: &Expression<'_>) -> bool {
    match unwrap_type_wrappers(init) {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        _ => false,
    }
}

fn collect_variables<'a>(
    decl: &'a VariableDeclaration<'a>,
    source: &'a str,
    imports: &[TypeScriptImport],
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
    values: &mut ModuleValues<'a>,
) -> Vec<&'a str> {
    let mut names = Vec::new();
    let is_const = decl.kind == oxc_ast::ast::VariableDeclarationKind::Const;
    for declarator in &decl.declarations {
        let Some(name) = binding_identifier_name(&declarator.id) else {
            continue;
        };
        let Some(init) = declarator.init.as_ref() else {
            continue;
        };
        // The parsed binding offset: the declaration is recognised from the
        // AST, not from the text before it (`const A = 0, TABLE = {}`).
        let start = match &declarator.id {
            BindingPattern::BindingIdentifier(identifier) => identifier.span.start as usize,
            _ => continue,
        };
        // A `let`/`var` value is followed like a `const` (#17783): the
        // whole-module scan below drops any binding that some other mention
        // (an assignment, a second declaration, an update) can rebind.
        let add_value = |values: &mut ModuleValues<'a>| {
            values.names.insert(name);
            values.decl_starts.insert(name, start);
        };
        match unwrap_type_wrappers(init) {
            Expression::ArrowFunctionExpression(arrow) => {
                collect_arrow_as(arrow, name, source, nodes);
                names.push(name);
            }
            Expression::FunctionExpression(func) => {
                names.extend(collect_function_as(func, name, source, nodes).then_some(name));
            }
            Expression::CallExpression(call) => {
                let Expression::Identifier(callee) = unwrap_type_wrappers(&call.callee) else {
                    // `React.memo(...)` builds a component like `memo(...)`.
                    if component_class_entries::is_react_wrapper(call, imports) {
                        add_call_references(call, name, nodes);
                        names.push(name);
                        continue;
                    }
                    add_value(values);
                    if is_const && let Some(value) = built_value(call, name, source) {
                        values.built.insert(name, value);
                    }
                    continue;
                };
                // `Symbol("x")` builds a value, not a factory product.
                if callee.name == "Symbol" {
                    add_value(values);
                    continue;
                }
                let node = nodes.entry(name).or_default();
                node.factory = Some(callee.name.as_str());
                if is_const && !call.optional {
                    match call.arguments.as_slice() {
                        [Argument::Identifier(id)] => {
                            node.callback_argument = Some(id.name.as_str())
                        }
                        [Argument::CallExpression(inner)] if !inner.optional => {
                            if let Expression::Identifier(factory) = &inner.callee
                                && let [Argument::Identifier(callback)] = inner.arguments.as_slice()
                            {
                                node.wrapped_callback =
                                    Some((factory.name.as_str(), callback.name.as_str()));
                            }
                        }
                        _ => {}
                    }
                }
                // The callee and every argument (callbacks included) are
                // closure references of the built value (#13592).
                add_call_references(call, name, nodes);
                names.push(name);
            }
            // A non-function `const` value (regex, string, object, array,
            // symbol, `new X()`): never an export entry itself, but a node a
            // reading function can reach (#13592 B2).
            _ => add_value(values),
        }
    }
    names
}

/// The names a call that builds a component or another value uses, callee and
/// arguments, as closure references of the value `name`.
fn add_call_references<'a>(
    call: &oxc_ast::ast::CallExpression<'a>,
    name: &'a str,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) {
    let mut references = References::default();
    references.visit_call_expression(call);
    let References {
        referenced,
        bound,
        rendered,
    } = references;
    let node = nodes.entry(name).or_default();
    push_unbound(&mut node.rendered, rendered, &bound);
    push_unbound(&mut node.references, referenced, &bound);
}

/// An exported `const` object literal whose function-valued properties may be
/// entries (#18333). Fail-closed: a spread, computed key, getter, setter,
/// `__proto__` key or repeated key can replace or hide a property, so any of
/// them disqualifies the whole object. A generator property runs none of its
/// body when called and is no entry; a non-function property is no entry.
fn exported_object<'a>(declarator: &'a VariableDeclarator<'a>) -> Option<ObjectExport<'a>> {
    use oxc_ast::ast::PropertyKind;
    let BindingPattern::BindingIdentifier(identifier) = &declarator.id else {
        return None;
    };
    let init = declarator.init.as_ref()?;
    let Expression::ObjectExpression(object) = unwrap_type_wrappers(init) else {
        return None;
    };
    let mut keys: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut properties = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.kind != PropertyKind::Init || property.computed {
            return None;
        }
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => return None,
        };
        if key == "__proto__" || !keys.insert(key) {
            return None;
        }
        match unwrap_type_wrappers(&property.value) {
            Expression::ArrowFunctionExpression(arrow) => {
                properties.push((key, PropertyFunction::Arrow(arrow)));
            }
            Expression::FunctionExpression(func) if !func.generator => {
                properties.push((key, PropertyFunction::Function(func)));
            }
            _ => {}
        }
    }
    (!properties.is_empty()).then(|| ObjectExport {
        name: identifier.name.as_str(),
        decl_start: identifier.span.start as usize,
        span: init.span(),
        properties,
    })
}

/// `true` when the masked text of `span` mentions `this`: a method of the
/// object can then rebind a sibling property (`this.dbl = stub`).
fn mentions_this(masked: &str, span: oxc_span::Span) -> bool {
    masked
        .get(span.start as usize..span.end as usize)
        .is_none_or(|text| {
            text.split(|ch: char| !is_javascript_identifier_char(ch))
                .any(|token| token == "this")
        })
}

/// Identifier references and bindings of one declaration's code (#13592).
/// Type positions are skipped: a `typeof f` annotation runs nothing.
#[derive(Default)]
pub(super) struct References<'a> {
    referenced: Vec<&'a str>,
    bound: std::collections::HashSet<&'a str>,
    /// Names rendered as an element, `<Svg />` (#20984).
    rendered: Vec<&'a str>,
}

impl<'a> References<'a> {
    /// The names the code renders as an element and does not bind itself.
    pub(super) fn unbound_rendered(&self) -> impl Iterator<Item = &'a str> {
        self.rendered
            .iter()
            .copied()
            .filter(|name| !self.bound.contains(name))
    }

    /// The names the code reads and does not bind itself.
    pub(super) fn unbound(self) -> BTreeSet<&'a str> {
        let Self {
            referenced, bound, ..
        } = self;
        referenced
            .into_iter()
            .filter(|name| !bound.contains(name))
            .collect()
    }
}

impl<'a> Visit<'a> for References<'a> {
    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        if let JSXElementName::IdentifierReference(component) = &it.name {
            self.rendered.push(component.name.as_str());
        }
        walk::walk_jsx_opening_element(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.referenced.push(it.name.as_str());
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.bound.insert(it.name.as_str());
    }

    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
}

/// All value references, including those captured by a nested closure.
/// A shadowed occurrence can only keep a possibly unused binding live.
pub(super) fn referenced_names<'a>(
    body: &oxc_ast::ast::FunctionBody<'a>,
) -> std::collections::HashSet<&'a str> {
    let mut names = References::default();
    names.visit_function_body(body);
    names.referenced.into_iter().collect()
}

/// Record a function node's references: its own code minus the functions it
/// returns directly, and, apart, those returned functions' references, which
/// a value the function builds reaches (like `returned_texts`). Fail-closed:
/// a name the function binds anywhere, returned closures included (a
/// parameter, a local, a nested callback's parameter, a catch binding), may
/// shadow the top-level declaration at any of its references, so none of
/// its references counts.
fn add_function_references<'a>(
    name: &'a str,
    params: &'a FormalParameters<'a>,
    body: &'a oxc_ast::ast::FunctionBody<'a>,
    returned: &[oxc_span::Span],
    dormant: &[oxc_span::Span],
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) {
    let mut all = References::default();
    all.visit_formal_parameters(params);
    if dormant.is_empty() {
        all.visit_function_body(body);
    } else {
        // A returned generator's body runs for neither the factory nor its
        // product (#16249): skip its references but keep its bindings, which
        // stay fail-closed shadows.
        for statement in &body.statements {
            if returns_one_of(statement, generator_span, dormant) {
                let mut skipped = References::default();
                skipped.visit_statement(statement);
                all.bound.extend(skipped.bound);
            } else {
                all.visit_statement(statement);
            }
        }
    }
    if returned.is_empty() {
        let node = nodes.entry(name).or_default();
        push_unbound(&mut node.references, all.referenced, &all.bound);
        push_unbound(&mut node.rendered, all.rendered, &all.bound);
        return;
    }
    // The same statements, minus each top-level `return` of a function the
    // node returns directly (an arrow's expression body is such a return).
    let mut own = References::default();
    own.visit_formal_parameters(params);
    for statement in &body.statements {
        if !returns_one_of(statement, function_span, returned)
            && !returns_one_of(statement, generator_span, dormant)
        {
            own.visit_statement(statement);
        }
    }
    let own_names: std::collections::HashSet<&str> = own.referenced.iter().copied().collect();
    let returned_references: Vec<&'a str> = all
        .referenced
        .iter()
        .copied()
        .filter(|target| !own_names.contains(target))
        .collect();
    let node = nodes.entry(name).or_default();
    push_unbound(&mut node.references, own.referenced, &all.bound);
    push_unbound(&mut node.rendered, own.rendered, &all.bound);
    push_unbound(
        &mut node.returned_references,
        returned_references,
        &all.bound,
    );
}

/// Names a function's parameters and body read and nothing in it binds.
pub(super) fn function_references<'a>(function: &oxc_ast::ast::Function<'a>) -> Vec<&'a str> {
    let mut all = References::default();
    all.visit_formal_parameters(&function.params);
    if let Some(body) = &function.body {
        all.visit_function_body(body);
    }
    let mut references = Vec::new();
    push_unbound(&mut references, all.referenced, &all.bound);
    references
}

fn push_unbound<'a>(
    into: &mut Vec<&'a str>,
    referenced: Vec<&'a str>,
    bound: &std::collections::HashSet<&'a str>,
) {
    let mut seen: std::collections::HashSet<&'a str> = into.iter().copied().collect();
    for target in referenced {
        if !bound.contains(target) && seen.insert(target) {
            into.push(target);
        }
    }
}

/// Names the module assigns or updates anywhere (`x = ...`, `x++`, a
/// destructuring or `for (x of ...)` target), so a closure edge never
/// follows a binding that may hold some other value.
pub(super) fn reassigned_names<'a>(
    statements: &'a [Statement<'a>],
) -> std::collections::HashSet<&'a str> {
    #[derive(Default)]
    struct Reassigned<'a> {
        names: std::collections::HashSet<&'a str>,
    }
    // Only a bare identifier target rebinds a name: `obj.prop = 1` and
    // `obj[key]++` mutate `obj` and read `key`, they rebind neither.
    impl<'a> Visit<'a> for Reassigned<'a> {
        fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
            // Type wrappers disappear at runtime. Only the bare binding
            // beneath them counts, never a property with the same name.
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
                self.names.insert(id.name.as_str());
            } else if let Some(Expression::Identifier(id)) =
                it.get_expression().map(Expression::get_inner_expression)
            {
                self.names.insert(id.name.as_str());
            }
            walk::walk_simple_assignment_target(self, it);
        }

        fn visit_assignment_target_property_identifier(
            &mut self,
            it: &AssignmentTargetPropertyIdentifier<'a>,
        ) {
            // `({ name } = value)` rebinds `name`.
            self.names.insert(it.binding.name.as_str());
            walk::walk_assignment_target_property_identifier(self, it);
        }
    }
    let mut visitor = Reassigned::default();
    for statement in statements {
        visitor.visit_statement(statement);
    }
    visitor.names
}

/// `(function () { ... })()` or `(() => { ... })()` with no arguments.
fn built_value<'a>(
    call: &'a oxc_ast::ast::CallExpression<'a>,
    name: &str,
    source: &'a str,
) -> Option<BuiltValue<'a>> {
    if !call.arguments.is_empty() || call.optional {
        return None;
    }
    let (span, body, statements) = match unwrap_type_wrappers(&call.callee) {
        Expression::FunctionExpression(func) if !func.generator && !func.r#async => {
            let body = func.body.as_ref()?;
            (func.span, body.span, &body.statements)
        }
        Expression::ArrowFunctionExpression(arrow) if !arrow.expression && !arrow.r#async => {
            (arrow.span, arrow.body.span, &arrow.body.statements)
        }
        _ => return None,
    };
    let declares_name = statements.iter().any(|statement| match statement {
        Statement::ClassDeclaration(class) => {
            class.id.as_ref().is_some_and(|id| id.name.as_str() == name)
        }
        Statement::FunctionDeclaration(func) => {
            func.id.as_ref().is_some_and(|id| id.name.as_str() == name)
        }
        Statement::VariableDeclaration(decl) => decl
            .declarations
            .iter()
            .any(|declarator| binding_identifier_name(&declarator.id) == Some(name)),
        _ => false,
    });
    Some(BuiltValue {
        text: span_text(source, span),
        body: span_text(source, body),
        shadow: declares_name.then_some(span.start as usize..span.end as usize),
    })
}

/// `eval`, `Function` as a word (other than `Function.prototype.toString.call(`,
/// which only reads a function's source), or a `\\` in code (outside comments and literals, so a
/// unicode-escaped identifier) anywhere in `masked`.
fn runs_dynamic_or_escaped_code(masked: &str) -> bool {
    masked.contains('\\')
        || ["eval", "Function"].iter().any(|word| {
            masked.match_indices(word).any(|(idx, _)| {
                word_at(masked, idx, word)
                    && !(*word == "Function"
                        && masked[idx + word.len()..].starts_with(".prototype.toString.call("))
            })
        })
}

fn word_at(text: &str, idx: usize, word: &str) -> bool {
    !text[..idx]
        .chars()
        .next_back()
        .is_some_and(is_javascript_identifier_char)
        && !text[idx + word.len()..]
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char)
}

/// Whether module code outside the function that builds `name` only
/// constructs it and never reaches a prototype. The allowlisted value reads
/// admit `NAME.prototype` and passing it on (`patch(NAME.prototype)`), and an
/// instance a method hands back reaches the same prototype
/// (`Object.getPrototypeOf(new NAME().self())`): either can replace a method
/// every later instance runs. So outside the building function every mention
/// of `name` is `new NAME(`, and no code names `prototype`, `__proto__`,
/// `constructor`, `getPrototypeOf`, `setPrototypeOf` or `Reflect`.
fn built_value_stays_inside(
    source: &str,
    masked: &str,
    name: &str,
    declaration: Option<usize>,
    value: &BuiltValue<'_>,
) -> bool {
    // A value whose building function body has no block (so no class,
    // nested function, method or arrow body) made all its calls at load
    // time; nothing a later write does can undo them.
    let inner = value
        .body
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(value.body);
    let body_masked = ts_mask_literals_and_comments(inner);
    if !body_masked.contains('{') && !body_masked.contains("=>") {
        return true;
    }
    // A method may hand the instance back (`return this`,
    // `this.valueOf()`) or give it to code outside (`helper(this)`,
    // `helper.call(this)`).
    if hands_this_out(&body_masked) {
        return false;
    }
    let outside = |idx: usize| {
        value
            .shadow
            .as_ref()
            .is_none_or(|range| !range.contains(&idx))
    };
    // Every outside mention is `new NAME(...).method(`: the instance goes
    // straight into one of its own calls, never `new NAME()["__proto__"]`.
    let only_constructed = masked.match_indices(name).all(|(idx, _)| {
        !outside(idx)
            || declaration == Some(idx)
            || !word_at(masked, idx, name)
            || constructed_and_called_at(masked, idx, name)
    });
    only_constructed
        && [
            "prototype",
            "__proto__",
            "constructor",
            "getPrototypeOf",
            "setPrototypeOf",
            "Reflect",
        ]
        .iter()
        .all(|word| {
            // The source, not the masked text: `Object["getPrototypeOf"]`
            // names the word inside a literal.
            source.match_indices(word).all(|(idx, _)| !outside(idx))
        })
}

/// `new NAME(...).method(` at `idx`, the mention of `name` in `masked`.
fn constructed_and_called_at(masked: &str, idx: usize, name: &str) -> bool {
    let before = masked[..idx].trim_end();
    if !before.strip_suffix("new").is_some_and(|rest| {
        !rest.ends_with(|ch: char| is_javascript_identifier_char(ch) || ch == '.')
    }) {
        return false;
    }
    let rest = past_type_arguments(&masked[idx + name.len()..]);
    let Some(close) = balanced_paren_close(rest) else {
        return false;
    };
    let Some(member) = rest[close..].trim_start().strip_prefix('.') else {
        return false;
    };
    let member = member.trim_start();
    let end = member
        .find(|ch: char| !is_javascript_identifier_char(ch))
        .unwrap_or(member.len());
    end > 0
        && !matches!(
            &member[..end],
            "constructor" | "valueOf" | "toString" | "toLocaleString" | "__proto__"
        )
        && past_type_arguments(&member[end..]).starts_with('(')
}

/// Offset just past the `)` closing the `(` that `text` starts with.
fn balanced_paren_close(text: &str) -> Option<usize> {
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (offset, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `rest`, the right side of `NAME =`, is `this[...]` or a member
/// `this.x` the body declares (`this.valueOf` hands the instance back).
fn bound_from_this(code: &str, rest: &str) -> bool {
    let Some(after) = rest.trim_start().strip_prefix("this") else {
        return false;
    };
    let after = after.trim_start();
    if after.starts_with('[') {
        return true;
    }
    let Some(member) = after.strip_prefix('.') else {
        return false;
    };
    let member = member.trim_start();
    let end = member
        .find(|ch: char| !is_javascript_identifier_char(ch))
        .unwrap_or(member.len());
    end > 0 && declares_member_named(code, &member[..end])
}

/// Whether masked code may hand the instance on: any `this` other than
/// `this.x`, `this?.x` or `this[...]`, a call `this.x(` of a member the body
/// does not declare (`this.valueOf()` returns the instance), or a receiver
/// `NAME.call(this` / `NAME.apply(this` unless the body binds `NAME` from
/// `this` (`const handler = this["$" + type]`).
pub(super) fn hands_this_out(code: &str) -> bool {
    code.match_indices("this").any(|(idx, _)| {
        if !word_at(code, idx, "this") || code[..idx].ends_with('.') {
            return false;
        }
        let after = code[idx + 4..].trim_start();
        if let Some(member) = after.strip_prefix("?.").or_else(|| after.strip_prefix('.')) {
            let member = member.trim_start();
            // `this.#name` is a private member.
            let end = member
                .char_indices()
                .find(|&(offset, ch)| {
                    !(is_javascript_identifier_char(ch) || (offset == 0 && ch == '#'))
                })
                .map_or(member.len(), |(offset, _)| offset);
            let name = &member[..end];
            if name == "#" {
                return true;
            }
            let called = past_type_arguments(member[end..].trim_start()).starts_with('(');
            return name.is_empty() || (called && !declares_member_named(code, name));
        }
        if after.starts_with('[') {
            return false;
        }
        let before = code[..idx].trim_end();
        let Some(callee) = before
            .strip_suffix(".call(")
            .or_else(|| before.strip_suffix(".apply("))
        else {
            return true;
        };
        let start = callee.trim_end_matches(is_javascript_identifier_char).len();
        let callee = &callee[start..];
        callee.is_empty()
            || callee.starts_with(|ch: char| ch.is_ascii_digit())
            || !code.match_indices(callee).any(|(at, _)| {
                word_at(code, at, callee)
                    && code[at + callee.len()..]
                        .trim_start()
                        .strip_prefix('=')
                        .is_some_and(|rest| {
                            !rest.starts_with(['=', '>']) && bound_from_this(code, rest)
                        })
            })
    })
}

/// `name(...) {` or `name(...): T {` in `text`: a method or shorthand member
/// declaration of that name. Fail-closed for the caller: a call followed by
/// `:` in a conditional expression also answers `true`.
fn declares_member_named(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(idx, _)| {
        let before = &text[..idx];
        // `name (a) {` and `name<T>(a: T) {` declare the same member.
        let after = past_type_arguments(&text[idx + name.len()..]);
        if before
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
            || before.trim_end().ends_with('.')
            || !after.starts_with('(')
        {
            return false;
        }
        let mut depth = 0usize;
        for (offset, ch) in after.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let tail = after[offset + 1..].trim_start();
                        return tail.starts_with('{') || tail.starts_with(':');
                    }
                }
                _ => {}
            }
        }
        true
    })
}

/// `scope` (which starts at source byte `base`) with each of `spans` blanked
/// to spaces, borrowed when nothing is blanked. Shared by function nodes and
/// exported class members (#17560), whose returned functions run only when
/// the caller calls what they return.
pub(super) fn blank_spans<'a, 'b>(
    scope: &'a str,
    base: u32,
    spans: impl Iterator<Item = &'b oxc_span::Span>,
) -> std::borrow::Cow<'a, str> {
    // Blank the returned functions by building the owned text once from
    // sorted span segments — clipping overlaps so the blanked region is
    // exactly the union of the segments, matching copy-then-`replace_range`
    // for any overlap shape — instead of copying the whole scope and
    // allocating a throwaway blank string per returned function (#10087).
    // Functions with no directly returned functions (the common case) borrow
    // the scope instead of copying it at all (#10096 review).
    // A returned generator (#16249) is blanked too: neither the factory nor
    // its product runs that body.
    let mut blanks: Vec<(usize, usize)> = spans
        .map(|inner| {
            (
                inner.start.saturating_sub(base) as usize,
                inner.end.saturating_sub(base) as usize,
            )
        })
        .filter(|(start, end)| {
            *start <= *end
                && *end <= scope.len()
                && scope.is_char_boundary(*start)
                && scope.is_char_boundary(*end)
        })
        .collect();
    blanks.sort_unstable();
    if blanks.is_empty() {
        std::borrow::Cow::Borrowed(scope)
    } else {
        let mut own = String::with_capacity(scope.len());
        let mut cursor = 0usize;
        for (start, end) in blanks {
            // Clip to the cursor: a segment overlapping the previous one only
            // contributes its tail, so the blanked region is the union — the
            // same result the old per-range `replace_range` produced.
            let start = start.max(cursor);
            if start >= end {
                continue;
            }
            own.push_str(&scope[cursor..start]);
            own.extend(std::iter::repeat_n(' ', end - start));
            cursor = end;
        }
        own.push_str(&scope[cursor..]);
        std::borrow::Cow::Owned(own)
    }
}

/// Spans of the function expressions the body returns from its own top-level
/// `return` statements. Nested returns (inside `if` or loops) are not followed.
pub(super) fn returned_functions(statements: &[Statement<'_>]) -> Vec<oxc_span::Span> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::ReturnStatement(ret) => ret.argument.as_ref(),
            _ => None,
        })
        .filter_map(function_span)
        .collect()
}

/// Spans of the generator function expressions the body returns from its own
/// top-level `return` statements. Calling the product runs none of their
/// bodies (#16249), so they belong to neither the factory nor the product.
pub(super) fn returned_generators(statements: &[Statement<'_>]) -> Vec<oxc_span::Span> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::ReturnStatement(ret) => ret.argument.as_ref(),
            _ => None,
        })
        .filter_map(generator_span)
        .collect()
}

fn generator_span(expression: &Expression<'_>) -> Option<oxc_span::Span> {
    match unwrap_type_wrappers(expression) {
        Expression::FunctionExpression(func) if func.generator => Some(func.span),
        _ => None,
    }
}

/// Whether the statement returns (or, for an arrow's expression body, is) a
/// function whose span `span_of` finds in `spans`.
fn returns_one_of(
    statement: &Statement<'_>,
    span_of: fn(&Expression<'_>) -> Option<oxc_span::Span>,
    spans: &[oxc_span::Span],
) -> bool {
    match statement {
        Statement::ReturnStatement(ret) => ret.argument.as_ref(),
        Statement::ExpressionStatement(expression) => Some(&expression.expression),
        _ => None,
    }
    .and_then(span_of)
    .is_some_and(|span| spans.contains(&span))
}

fn function_span(expression: &Expression<'_>) -> Option<oxc_span::Span> {
    match unwrap_type_wrappers(expression) {
        Expression::ArrowFunctionExpression(arrow) => Some(arrow.span),
        // A returned generator runs none of its body when the product is
        // called (#16249).
        Expression::FunctionExpression(func) if !func.generator => Some(func.span),
        _ => None,
    }
}

fn arrow_expression_body<'a>(arrow: &'a ArrowFunctionExpression<'a>) -> Option<&'a Expression<'a>> {
    match arrow.body.statements.first()? {
        Statement::ExpressionStatement(statement) => Some(&statement.expression),
        _ => None,
    }
}

/// Strip `as T`, `satisfies T`, `x!` and parentheses, which do not change the
/// runtime value.
pub(crate) fn unwrap_type_wrappers<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    match expression {
        Expression::TSAsExpression(inner) => unwrap_type_wrappers(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => unwrap_type_wrappers(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrap_type_wrappers(&inner.expression),
        Expression::ParenthesizedExpression(inner) => unwrap_type_wrappers(&inner.expression),
        other => other,
    }
}

fn span_text(source: &str, span: oxc_span::Span) -> &str {
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or_default()
}

/// Top-level names a node calls. A factory product calls what its factory's
/// returned function calls.
fn node_callees<'n, 'a>(
    node: &ModuleNode<'a>,
    nodes: &BTreeMap<&'a str, ModuleNode<'a>>,
    names: &std::collections::HashSet<&'n str>,
    values: &BTreeSet<&'n str>,
    reassigned: &std::collections::HashSet<&str>,
    built: &BTreeSet<&str>,
) -> BTreeSet<&'n str> {
    let texts: Vec<&CallText<'_>> = match node.factory {
        Some(factory) => nodes
            .get(factory)
            .map(|factory_node| factory_node.returned_texts.iter().collect())
            .unwrap_or_default(),
        None => node.call_texts.iter().collect(),
    };
    // Tokenize each text once and confirm only top-level names it mentions,
    // so a module with many declarations is not rescanned once per name.
    // Only names that are actually top-level bindings are deduped per text —
    // collecting every token (the old BTreeSet) allocated once per function
    // on large modules (#10087).
    let mut callees = BTreeSet::new();
    for text in texts {
        // Masked at most once per function text, not once per value.
        let mut masked: Option<String> = None;
        // The code that runs when the function runs, for built values.
        let mut executed: Option<Option<String>> = None;
        // The enclosing scope masked both ways, at most once per text.
        let mut scope_masks: Option<ScopeMasks> = None;
        let mut checked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for token in text
            .calls
            .split(|ch: char| !is_javascript_identifier_char(ch))
        {
            if let Some(&value) = values.get(token) {
                // Read-only use of a module-level `const` value (#13592 B2).
                // Comments and literals are masked only for the read-presence
                // check; the shadow check stays on the raw scope, so a
                // mis-masked declaration can only remove an edge.
                // A built value (a class built in an immediately invoked
                // function) is reached only from code that runs when the
                // function runs: a construction inside a stored or deferred
                // arrow (`const later = () => new X().m()`,
                // `setTimeout(() => ...)`) is no edge.
                if checked.insert(value)
                    && reads_unshadowed_value(
                        masked.get_or_insert_with(|| ts_mask_literals_and_comments(&text.calls)),
                        text.scope,
                        value,
                    )
                    && (!built.contains(value)
                        || executed
                            .get_or_insert_with(|| {
                                super::module_class_nodes::executed_body(&text.calls)
                                    .map(|code| ts_mask_literals_and_comments(&code))
                            })
                            .as_deref()
                            .is_some_and(|code| {
                                code.match_indices(value)
                                    .any(|(idx, _)| word_at(code, idx, value))
                            }))
                {
                    callees.insert(value);
                }
                continue;
            }
            // Membership first: `checked` then only ever holds top-level
            // binding names, not every distinct keyword/identifier (#10096
            // review).
            let Some(&name) = names.get(token) else {
                continue;
            };
            if !checked.insert(name) {
                continue;
            }
            // Only a declaration of this module the module never reassigns
            // is run by a reference passed to a synchronous array method.
            let stable_here = nodes.contains_key(name) && !reassigned.contains(name);
            if text_calls_top_level(text, name, stable_here, &mut scope_masks) {
                callees.insert(name);
            }
        }
    }
    callees
}

/// A bare call to `name` that the enclosing function cannot have rebound, or,
/// for a declaration of this module (`declared_here`), `name` handed by
/// reference to a synchronous array callback method (`keys.sort(name)`,
/// #15928), which calls it before returning. An imported binding passed by
/// reference is no edge: cross-module reach stays bare calls only.
/// Fail-closed: every mention of `name` in the scope must be one of those two
/// forms or name a property of it (`name.member`). Any other mention (a parameter, including destructured and
/// nested-callback parameters, an assignment, a `function name` declaration, a
/// value stored or passed to anything else, such as `setTimeout(name)` or
/// `promise.then(name)`) may bind, alias or defer it, so no edge is recorded.
/// A word inside a comment or a string/template literal body is no mention
/// (`// see \`name\``, #18983); `${...}` interpolations stay code. The scope
/// is scanned under both literal masks and each must agree, so a
/// regex-versus-division misjudgement in one mask cannot hide a real
/// non-call mention and add an edge.
fn text_calls_top_level(
    text: &CallText<'_>,
    name: &str,
    declared_here: bool,
    scope_masks: &mut Option<ScopeMasks>,
) -> bool {
    if !(contains_call_name(&text.calls, name)
        || (declared_here && runs_function_reference(&text.calls, name)))
    {
        return false;
    }
    let masks = scope_masks.get_or_insert_with(|| ScopeMasks::of(text.scope));
    every_mention_calls_or_names_a_property(&masks.regex_aware, name)
        && every_mention_calls_or_names_a_property(&masks.division_only, name)
}

/// Like [`every_mention_is_a_bare_call`], and a mention that only names a
/// property of `name` (`parse.fastpaths(input)`) is no rebinding either
/// (#20609).
fn every_mention_calls_or_names_a_property(scope: &str, name: &str) -> bool {
    every_mention(scope, name, |after| {
        after.starts_with('.') && !after.starts_with("..")
    })
}

/// A function scope with comments and literal bodies blanked, once with
/// regex literals recognized and once with every `/` read as division.
struct ScopeMasks {
    regex_aware: String,
    division_only: String,
}

impl ScopeMasks {
    fn of(scope: &str) -> Self {
        Self {
            regex_aware: ts_mask_literals_and_comments(scope),
            division_only: super::classifier::ts_mask_literals_and_comments_division_only(scope),
        }
    }
}

/// The raw scan is the cheap filter; the reference counts only when it is
/// still there with comments and literals masked, so `// keys.sort(name)`
/// after code on the same line, or inside a string, is no call.
fn runs_function_reference(calls: &str, name: &str) -> bool {
    let referenced = |code: &str| {
        code.match_indices(name)
            .any(|(idx, _)| is_sync_callback_reference(&code[..idx], &code[idx + name.len()..]))
    };
    referenced(calls) && referenced(&ts_mask_literals_and_comments(calls))
}

/// `recv.sort(NAME)` / `recv.map(NAME, ...)`: the whole first argument of a
/// synchronous array callback method.
fn is_sync_callback_reference(before: &str, after: &str) -> bool {
    let head = before.trim_end();
    let rest = after.trim_start();
    head.ends_with('(')
        && (rest.starts_with(')') || rest.starts_with(','))
        && callback_runs_synchronously(head)
}

pub(super) fn every_mention_is_a_bare_call(scope: &str, name: &str) -> bool {
    every_mention(scope, name, |_| false)
}

/// Every mention of `name` is a bare call, a reference a synchronous array
/// callback method runs, or is `allowed` by the text after it.
fn every_mention(scope: &str, name: &str, allowed: impl Fn(&str) -> bool) -> bool {
    scope.match_indices(name).all(|(idx, _)| {
        let before = &scope[..idx];
        let after = &scope[idx + name.len()..];
        let bounded_before = before
            .chars()
            .next_back()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        let bounded_after = after
            .chars()
            .next()
            .is_none_or(|ch| !is_javascript_identifier_char(ch));
        if !(bounded_before && bounded_after) {
            // Part of a longer identifier: not a mention of `name`.
            return true;
        }
        let member = before.trim_end().ends_with('.');
        let declared = before
            .trim_end()
            .strip_suffix("function")
            .is_some_and(|rest| {
                rest.chars()
                    .next_back()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
            });
        let rest = after.trim_start();
        let called = rest.starts_with('(') || rest.starts_with("?.(");
        // `x.name(...)` is a member call, which is another binding entirely.
        member
            || (called && !declared)
            || is_sync_callback_reference(before, after)
            || (!declared && allowed(rest))
    })
}

/// Names reachable from `start` only along paths that take at least one
/// closure edge, within [`MODULE_CLOSURE_MAX_HOPS`], each with its shortest
/// such distance. A path may begin with bare calls (at most
/// [`MODULE_ENTRY_MAX_HOPS`] of them before its first closure edge) and mix
/// both kinds after it. Names the bare-call graph alone reaches within its
/// own bound are left out: their call entry already stands.
fn reachable_through_closures<'n>(
    start: &'n str,
    callees: &BTreeMap<&'n str, BTreeSet<&'n str>>,
    closure_callees: &BTreeMap<&'n str, BTreeSet<&'n str>>,
) -> BTreeMap<&'n str, usize> {
    let by_call = reachable_within_hops(start, callees);
    // States are (name, took a closure edge yet).
    let mut seen: std::collections::HashSet<(&str, bool)> =
        std::collections::HashSet::from([(start, false)]);
    let mut queue: VecDeque<(&str, bool, usize)> = VecDeque::from([(start, false, 0)]);
    let mut reached: BTreeMap<&str, usize> = BTreeMap::new();
    while let Some((name, closure, hops)) = queue.pop_front() {
        if closure && !by_call.contains_key(name) {
            reached.entry(name).or_insert(hops);
        }
        if hops == MODULE_CLOSURE_MAX_HOPS {
            continue;
        }
        let call_allowed = closure || hops < MODULE_ENTRY_MAX_HOPS;
        let next_calls = callees
            .get(name)
            .into_iter()
            .flatten()
            .filter(|_| call_allowed)
            .map(|callee| (*callee, closure));
        let next_closures = closure_callees
            .get(name)
            .into_iter()
            .flatten()
            .map(|callee| (*callee, true));
        for state in next_calls.chain(next_closures).collect::<Vec<_>>() {
            if seen.insert(state) {
                queue.push_back((state.0, state.1, hops + 1));
            }
        }
    }
    reached
}

/// Names a plain call chain from `start` reaches only past
/// [`MODULE_ENTRY_MAX_HOPS`] and within [`MODULE_CLOSURE_MAX_HOPS`] edges,
/// each with its shortest distance (#17562).
fn reachable_beyond_call_bound<'n>(
    start: &'n str,
    callees: &BTreeMap<&'n str, BTreeSet<&'n str>>,
) -> BTreeMap<&'n str, usize> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::from([(start, 0)]);
    let mut queue: VecDeque<(&str, usize)> = VecDeque::from([(start, 0)]);
    while let Some((name, hops)) = queue.pop_front() {
        if hops == MODULE_CLOSURE_MAX_HOPS {
            continue;
        }
        for &callee in callees.get(name).into_iter().flatten() {
            if !seen.contains_key(callee) {
                seen.insert(callee, hops + 1);
                queue.push_back((callee, hops + 1));
            }
        }
    }
    seen.retain(|_, hops| *hops > MODULE_ENTRY_MAX_HOPS);
    seen
}

/// Names reachable from `start` within the hop bound, each with its shortest
/// call-edge distance (`start` itself at `0`).
fn reachable_within_hops<'n>(
    start: &'n str,
    callees: &BTreeMap<&'n str, BTreeSet<&'n str>>,
) -> BTreeMap<&'n str, usize> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::from([(start, 0)]);
    let mut queue: VecDeque<(&str, usize)> = VecDeque::from([(start, 0)]);
    while let Some((name, hops)) = queue.pop_front() {
        if hops == MODULE_ENTRY_MAX_HOPS {
            continue;
        }
        for &callee in callees.get(name).into_iter().flatten() {
            if !seen.contains_key(callee) {
                seen.insert(callee, hops + 1);
                queue.push_back((callee, hops + 1));
            }
        }
    }
    seen
}
