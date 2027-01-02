//! Shared data types for the TypeScript preview adapter.

use super::*;

/// Owner extracted from a TypeScript / JavaScript source file.
///
/// Covers the syntax-first owner kinds accepted for the preview surface.
///
/// The serialized field spellings are on-disk cache content (#10725): the
/// per-file fact store persists owners across runs. A field rename or type
/// change needs no `TYPESCRIPT_FILE_FACT_SCHEMA_VERSION` bump, because an
/// entry is keyed by the build identity as well (see that constant in
/// `fact_store.rs` for the rule and its one exception, #20594).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptOwner {
    pub(crate) name: String,
    pub(crate) file: PathBuf,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) owner_kind: OwnerKind,
    pub(crate) class_name: Option<String>,
    pub(crate) decorated: bool,
    /// `true` when the owner declaration is the module's default export
    /// (`export default function name(...)`, `export default const name = ...`).
    /// A default import (`import local from './owner'`) binds exactly this
    /// declaration, so the relation gate may credit a call through `local`
    /// only when this fact is recorded (#4103 under-credit: a named default
    /// export imported under a different local name was previously
    /// unreachable from every relation arm).
    pub(crate) exported_as_default: bool,
    pub(crate) imports: Shared<TypeScriptImport>,
    /// Positional parameter names of the owner function, in signature order
    /// (issue #4102). The single parameter-name list shared by the boundary
    /// witness, shadow guards, and relation guards. Empty means the adapter
    /// recorded no parameter facts: either the owner is not a callable with a
    /// fixed positional signature (module initializer, computed method) or
    /// the signature uses patterns the syntax-first extractor refuses to
    /// summarize (destructuring, rest). Fail-closed pairing with `arity`:
    /// non-empty exactly when `arity` is `Some`, with `params.len()` equal to
    /// it; with no facts the position checks keep the position-blind
    /// behaviour.
    pub(crate) params: Vec<String>,
    /// Method-shape refinement for `OwnerKind::Method` owners: a getter is
    /// invoked by property READS on a receiver, and the constructor runs on
    /// every `new ClassName(...)` — both change which relation needle is
    /// honest for the owner (#4104-B).
    pub(crate) method_kind: TypeScriptMethodKind,
    /// `true` when the owner's CONTAINING CLASS is the module's default
    /// export (`export default class Cart { ... }`). A class default export
    /// has no class-level owner entry — only its methods are indexed — so
    /// each method carries this marker instead, and `exported_as_default`
    /// stays false for them: a method is not itself the module's default
    /// export. Constructor matching uses it to credit
    /// `new <default-import local>(...)` (#4104-B, review #4138).
    pub(crate) class_default_export: bool,
    /// Statically bound property names through which a default import can call this owner
    /// (RIPR-SPEC-0243 rule 5). Empty when the export object or binding is unresolved.
    /// `api.run` is the key `run` of an object exported as `api` (#22827).
    pub(crate) default_object_keys: Vec<String>,
    /// Other members of the same default object whose declaration could
    /// replace this owner before the test calls it (uses `this`, `require`,
    /// `exports`, a relative import, ...). A test that calls any of them as
    /// `local.sibling(...)` gets no rule-5 credit for this owner. Written as
    /// the keys are.
    #[serde(default)]
    pub(crate) default_object_unsafe_siblings: Vec<String>,
    /// `true` when the owner is the whole value of a CommonJS
    /// `module.exports = <function>` assignment (an anonymous or named
    /// function expression, an arrow, or a plain reference to a top-level
    /// function declaration). A `require()` of such a module IS the
    /// function, so the test's binding is called directly; the `require()`
    /// of an ES module's default export is a namespace object and is not.
    /// RIPR-SPEC-0243 rule 19.
    pub(crate) commonjs_default_export: bool,
    /// `module.exports = <function>` as the file's whole export, independent of
    /// the file-level gate that licenses `commonjs_default_export`: a named
    /// import or member of such a module (`const { f } = require(...)`,
    /// `k.f`) is a property of the function, never the owner. Also set on the
    /// other top-level functions of a module whose whole export is one
    /// identifier and that adds no named property (#16366): a named import
    /// or member reads a property of that export, never the sibling. Also
    /// set on a top-level declaration whose export name the module binds to
    /// another value (#17992, `module.exports = { price: flat }`). Not set
    /// when the function is also a property of itself under its own name
    /// (`module.exports.f = f`): both readings then name the owner.
    pub(crate) commonjs_whole_function: bool,
    /// Public export names the module binds to another value. A test that
    /// imports one of these names does not reach the same-named declaration
    /// unless blocked only by [`commonjs_whole_function`] would also cut
    /// barrel and wrapper paths for an aliased local (#19408).
    #[serde(default)]
    pub(crate) rebound_export_slots: Vec<String>,
    /// `true` for a `ModuleFunction` owner whose declarator initializer is a
    /// call with a function-valued argument (`export const X =
    /// factory("X", (inst, def) => { ... })`). The callback body runs when the
    /// constructed value is used, not as a module-level constant, so a
    /// constant observer cannot reach it (#13588). Wording-only fact: it never
    /// changes classification.
    #[serde(default)]
    pub(crate) constructor_callback: bool,
    /// Exported names of the owner's module whose code reaches this
    /// top-level function through a bounded same-module call graph (an
    /// exported wrapper, or a value a same-module factory built). Empty for
    /// methods and for owners no other export reaches. See `module_entries`.
    pub(crate) module_entries: Vec<TypeScriptModuleEntry>,
    /// `Some(n)` only when every parameter is a plain binding identifier and
    /// there is no rest parameter; `None` when the list could not be resolved
    /// (destructuring, rest, or extraction unavailable). A boundary witness
    /// may only credit an argument position a parameter could actually read.
    pub(crate) arity: Option<usize>,
    /// The owner's own source text from its declaration start to its end, when
    /// extraction had the containing source. Enables expected-semantics checks
    /// that need the owner body (predicate expected-side liveness, #4102).
    pub(crate) source_text: Option<String>,
}

/// The object that `import x from` binds.
pub(crate) const DEFAULT_OBJECT: &str = "default";

/// How `default_object_keys` spells `key` of the exported `object`: no static
/// key holds a dot.
pub(crate) fn exported_key(object: &str, key: &str) -> String {
    if object == DEFAULT_OBJECT {
        key.to_owned()
    } else {
        format!("{object}.{key}")
    }
}

/// The object and the key of one entry.
fn object_and_key(entry: &str) -> (&str, &str) {
    entry.split_once('.').unwrap_or((DEFAULT_OBJECT, entry))
}

impl TypeScriptOwner {
    /// The exported objects that hold this owner, each with its key.
    pub(crate) fn object_keys(&self) -> impl Iterator<Item = (&str, &str)> {
        self.default_object_keys
            .iter()
            .map(|entry| object_and_key(entry))
    }

    /// The keys through which a default import can call this owner.
    pub(crate) fn default_keys(&self) -> impl Iterator<Item = &str> {
        self.object_keys()
            .filter(|(object, _)| *object == DEFAULT_OBJECT)
            .map(|(_, key)| key)
    }

    /// The members of those objects that may replace this owner.
    pub(crate) fn unsafe_siblings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.default_object_unsafe_siblings
            .iter()
            .map(|entry| object_and_key(entry))
    }

    /// The 1-indexed line `source_text` starts on. `start_line` is the
    /// declaration's first line, which for an arrow owner can be the line
    /// before the arrow (`export const dir =` then `(n) => ...`), so a
    /// changed line must be offset from the text's own origin, not from
    /// `start_line`. `end_line` is the text's last line, so the origin is
    /// that line minus the text's own line breaks.
    pub(crate) fn source_start_line(&self) -> usize {
        match self.source_text.as_deref() {
            Some(text) => self.end_line.saturating_sub(text.matches('\n').count()),
            None => self.start_line,
        }
    }
}

/// Syntactic method-shape refinement recorded during owner extraction.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub(crate) enum TypeScriptMethodKind {
    /// An ordinary callable method — invoked only by member CALLS.
    #[default]
    Ordinary,
    /// `get total()` — invoked by property reads (`cart.total`).
    Getter,
    /// `set total(v)` — invoked by property writes (`cart.total = v`).
    Setter,
    /// `constructor(...)` — invoked by `new ClassName(...)`.
    Constructor,
    /// A method, getter or setter that a later member of the same class with
    /// the same key and placement replaces (#16261, RIPR-SPEC-0243 rule 26):
    /// its body never runs, so it relates to no test.
    Overwritten,
    /// A method, getter or setter that a field of the same key and placement
    /// shadows (#16306, RIPR-SPEC-0243 rule 28): calls on an instance (or the
    /// class, for a static field) reach the field, so it relates to no test.
    FieldShadowed,
    /// An ordinary instance method that an unconditional `this.NAME = ...`
    /// of its class constructor replaces (#16314, RIPR-SPEC-0243 rule 29):
    /// calls reach the assigned value, so it relates to no test.
    ReplacedInConstructor,
    /// An ordinary method that a top-level `Class.prototype.NAME = ...` or
    /// `Class.NAME = ...` of the same file replaces (#16314, RIPR-SPEC-0243
    /// rule 29): calls reach the assigned value, so it relates to no test.
    ReplacedByAssignment,
    /// An instance method, getter or setter of a class whose file writes to a
    /// prototype in a form that names no single statement ripr reads
    /// (`Object.assign(Class.prototype, {...})`, a computed key,
    /// `Object.getPrototypeOf(...)[k] = ...`, a write through an alias of a
    /// prototype; #19460, RIPR-SPEC-0243 rule 29): a call may reach the
    /// written value, so it relates to no test.
    PrototypeWritten,
}

impl TypeScriptOwner {
    pub(crate) fn symbol_id(&self) -> SymbolId {
        SymbolId(format!(
            "{}:{}::{}",
            output_language_for(&self.file).as_str(),
            normalized_path(&self.file),
            self.name
        ))
    }
}

/// One member a test file calls on an ES namespace import of a barrel, with
/// the declaration the member binds (#15923): `lib.member` is `name` as
/// declared by `module` (a normalized module path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBarrelNamespaceMember {
    pub(crate) local: String,
    pub(crate) member: String,
    pub(crate) module: String,
    pub(crate) name: String,
}

/// A module one binding in a test file can reach through the workspace's
/// re-export graph (a barrel), not by naming the module itself (#14083 A4).
/// `local` is the import's local name, or `None` for a dynamic load
/// (`require('../src')`, `import('../src')`) that has no import record.
/// `module` is a normalized module path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptBarrelReach {
    pub(crate) local: Option<String>,
    pub(crate) module: String,
}

/// One syntactic `vi.mock` / `jest.mock` registration discovered in a file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TypeScriptMockRegistration {
    pub(crate) specifier: String,
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
}

impl TypeScriptMockRegistration {
    pub(crate) fn new(specifier: impl Into<String>, file: PathBuf, line: usize) -> Self {
        Self {
            specifier: specifier.into(),
            file,
            line,
        }
    }

    pub(crate) fn specifier(&self) -> &str {
        &self.specifier
    }

    #[cfg(test)]
    pub(crate) fn for_test_specifier(specifier: impl Into<String>) -> Self {
        Self {
            specifier: specifier.into(),
            file: PathBuf::new(),
            line: 0,
        }
    }
}

impl serde::Serialize for TypeScriptMockRegistration {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("TypeScriptMockRegistration", 3)?;
        state.serialize_field("specifier", &self.specifier)?;
        state.serialize_field("file", &self.file)?;
        state.serialize_field("line", &self.line)?;
        state.end()
    }
}

impl<'de> serde::Deserialize<'de> for TypeScriptMockRegistration {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Legacy(String),
            Full {
                specifier: String,
                #[serde(default)]
                file: PathBuf,
                #[serde(default)]
                line: usize,
            },
        }
        match Wire::deserialize(deserializer)? {
            Wire::Legacy(specifier) => Ok(Self {
                specifier,
                file: PathBuf::new(),
                line: 0,
            }),
            Wire::Full {
                specifier,
                file,
                line,
            } => Ok(Self {
                specifier,
                file,
                line,
            }),
        }
    }
}

/// Test block extracted from a TypeScript / JavaScript test file.
///
/// Covers syntax-first Jest/Vitest `test('name', fn)`, `it('name', fn)`,
/// and array-form `.each(...)('name', fn)` expression statements, including
/// nested `describe(...)` blocks.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptTest {
    /// Qualified display name. Nested `describe(...)` names are joined with the
    /// local `test(...)` / `it(...)` name so user surfaces can show context.
    pub(crate) name: String,
    /// The local `test(...)` / `it(...)` string before describe qualification.
    pub(crate) local_name: String,
    /// Nested describe names in outer-to-inner order.
    pub(crate) describe_names: Vec<String>,
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    pub(crate) body_text: String,
    /// Execution view with unused functions masked and direct callees normalized.
    /// The original body remains available for snippets and oracle evidence.
    pub(crate) reach_body_text: Option<String>,
    pub(crate) assertions: Vec<TypeScriptAssertion>,
    /// Module mocks referenced by syntactic `vi.mock("...")` /
    /// `jest.mock("...")` calls discovered in the containing test file
    /// (or merged from a runner setup file). Populated once per file and
    /// cloned into every `TypeScriptTest` parsed from that file so the
    /// classifier can surface the `mocked_module` static-limit without
    /// re-parsing. Empty when no syntactic mock indirection is present.
    pub(crate) mocks_in_file: Shared<TypeScriptMockRegistration>,
    /// Runtime imports discovered at the top level of the containing test
    /// file. Used only to map relative named or namespace imports back to a
    /// source owner before considering alias calls related.
    pub(crate) imports_in_file: Shared<TypeScriptImport>,
    /// Comment- and string-masked whole test file text for file-level reach
    /// (#20491: default-export plugins passed to `extend(plugin, Cls)`).
    #[serde(default)]
    pub(crate) masked_file_text: Shared<String>,
    /// Explicitly erased import locals cannot supply a callable for repair.
    #[serde(default)]
    pub(crate) type_only_import_locals: Shared<String>,
    /// Imported roots whose whole-file uses can rebind, mutate or escape
    /// their member value. Rule 15 cannot infer enum identity through them.
    pub(crate) unstable_member_roots_in_file: Shared<String>,
    /// Named value imports whose uses preserve the identity of static methods.
    #[serde(default)]
    pub(crate) stable_static_class_imports: Shared<String>,
    /// Names the enclosing scopes bind for this test (declarations,
    /// `beforeEach`/`beforeAll` assignments, callback parameters), each
    /// resolved to its innermost scope. Used only to find receivers built
    /// outside the test body and to detect shadowed constructor names; owner
    /// calls and assertions must still sit in `body_text`.
    pub(crate) scope_bindings: ScopeBindings,
    /// Test-local identity helpers of the containing test file
    /// (RIPR-SPEC-0249 / RIPR-SPEC-0250, amended 2026-10-15): top-level
    /// `function f(p) { return p; }` or `const f = (p) => p;` declarations
    /// whose name appears nowhere else in the file except as a direct call
    /// `f(`. Populated once per file by `extract_tests`; empty when anything
    /// could rebind or replace the name.
    pub(crate) identity_helpers_in_file: Shared<String>,
    /// `(local, member)` pairs for default imports of the containing test
    /// file whose local appears nowhere in the whole file (setup hooks and
    /// file-level code included) except as its own import binding and as
    /// direct calls `local.member(`; one pair per directly called member, so
    /// calls of several members credit each of them (RIPR-SPEC-0243 rule 5).
    /// Also holds, for each ES namespace import (`import * as local`) the
    /// whole file uses only as a member receiver it never writes, one pair
    /// per directly called member (#15923); read those through
    /// [`TypeScriptTest::namespace_member_calls_in_file`].
    /// Populated once per file by `extract_tests`.
    /// Named imports whose namespace object retains its identity also carry
    /// the `(local, member)` pairs they call directly (#18443).
    pub(crate) default_member_only_locals_in_file: Shared<(String, String)>,
    /// Top-level `const h = (params) => expression;` helpers of the test file
    /// whose name the whole file uses only as that declaration and as direct
    /// calls `h(` (#23750): the name, and the names its expression calls as
    /// bare identifiers that nothing inside the helper binds. Populated once
    /// per file by `extract_tests`.
    #[serde(default)]
    pub(crate) expression_helpers_in_file: Shared<(String, Vec<String>)>,
    /// What each member the file calls on an ES namespace import of a BARREL
    /// (`import * as lib from '../src'; lib.f()`) resolves to through the
    /// bounded re-export chain (#15923). Derived from the workspace's
    /// re-export index after extraction, once per run, by
    /// `ReExportIndex::record_barrel_namespace_members`; never persisted.
    #[serde(skip)]
    pub(crate) barrel_namespace_members_in_file: Shared<TypeScriptBarrelNamespaceMember>,
    /// Modules each binding in the file reaches only through a barrel's
    /// re-exports (#14083 A4), so RIPR-SPEC-0243 rule 5 can count a second
    /// binding of the owner's module that names a barrel. Derived from the
    /// workspace's re-export index once per run by
    /// `ReExportIndex::record_barrel_reached_modules`; never persisted.
    #[serde(skip)]
    pub(crate) barrel_reached_modules_in_file: Shared<TypeScriptBarrelReach>,
    /// Names the containing test file writes more than once (their
    /// declaration initializer plus a reassignment, update or loop target),
    /// so a binding such as `let f = require('./owner')` may no longer hold
    /// the owner function. Populated once per file by `extract_tests`.
    pub(crate) written_locals_in_file: Shared<String>,
    /// Whether the containing test file calls a render-like function
    /// (`render(`, `renderWithProviders(`) anywhere outside its test bodies:
    /// a setup hook, a helper or module scope. Such a render can put text on
    /// screen that no test body shows, so Testing Library screen-query pins
    /// (#17571) are not credited in that file. `true` also when a test body
    /// cannot be located in the file source, or when code outside the
    /// imports rebinds `screen` or `render`, names `document`, or runs an
    /// unknown call in a hook or at suite scope. Populated once per file by
    /// `extract_tests`.
    #[serde(default)]
    pub(crate) screen_query_unsafe_in_file: bool,
    /// Identifier tokens the containing test file passes to a replacement
    /// call (`spyOn`, `mock`, `doMock`, `stubGlobal`, `stub`, `replace`,
    /// `mockImplementation`, `mockReturnValue`) or assigns as a member
    /// (`.name =`). A getter, class or factory named here may be replaced, so
    /// a relation that credits it refuses (#10402). The single entry `"*"`
    /// refuses every name: it is recorded when the file mentions
    /// `defineProperty`, `defineProperties`, `setPrototypeOf`,
    /// `replaceProperty`, `__proto__`, `replaceGetter`, `replaceSetter`,
    /// `proxyquire`, `rewire` or `createStubInstance`, or `td.replace`, has a
    /// `spyOn` without a plain string-literal member name, a `mocked` of
    /// anything but an identifier path, an index assignment, or an argument
    /// list past 8 KB. Populated once per file by `extract_tests`.
    pub(crate) member_replacements_in_file: Shared<String>,
    /// Members the containing test file replaces with a substitute
    /// implementation through a stub, a three-argument `replace`,
    /// `replaceProperty`, `defineProperty`, an implemented `mock.method`, a
    /// fabricated `spyOn` or a member assignment (#15939).
    /// Entry forms are documented on
    /// `function_replacement::replaced_function_member_names`. A function
    /// owner named here is not credited through this file. Populated once per
    /// file by `extract_tests`.
    #[serde(default)]
    pub(crate) function_replacements_in_file: Shared<String>,
    /// Members whose every spy in the containing test file leaves a class
    /// method running (#22372), see
    /// `method_replacement_guard::harmless_spy_members`. Populated once per
    /// file by `extract_tests`.
    #[serde(default)]
    pub(crate) harmless_spies_in_file: Shared<String>,
    /// Whether the containing test file binds or writes the `require`
    /// identifier itself (see `inline_require::file_binds_require`), so a
    /// literal `require("...")` there may not reach the module system.
    /// Populated once per file by `extract_tests`.
    #[serde(default)]
    pub(crate) require_rebound_in_file: bool,
    /// Locals the test body declares as `const name = <module>.get(X)` (or
    /// `await <module>.resolve(X)`) from a NestJS testing module the same
    /// body compiles, each paired with `X` (#18085 body form; read by
    /// `nest_testing_module::body_receivers`), or takes from a function of the
    /// file that builds an `X` (`class_helpers`, #22417). Each name is bound once in
    /// the callback and written only at its declaration.
    #[serde(default)]
    pub(crate) testing_module_receivers: Vec<(String, String)>,
    /// Literal specifiers of every `import("...")`, `require("...")`,
    /// `requireActual("...")` or `importActual("...")` anywhere in the
    /// containing test file (hooks, describe bodies, top level and sibling
    /// tests included). Textual, so it can only over-collect; a non-literal
    /// or `${}` template argument is not recorded. Populated once per file by
    /// `extract_tests` (RIPR-SPEC-0243 rule 5, #13750).
    pub(crate) dynamic_load_specifiers_in_file: Shared<String>,
    /// Test-local mock factories of the containing test file
    /// (RIPR-SPEC-0247 rule 1, amended 2026-10-15): top-level
    /// `function f() { return { ... }; }` or `const f = () => ({ ... });`
    /// declarations without parameters whose name appears nowhere else in
    /// the file except as a direct call `f(`, each paired with the source of
    /// the object literal it returns. Every call builds a fresh object, so a
    /// test-body `const p = f();` is read as that literal. Empty when
    /// anything could rebind or replace the name.
    pub(crate) mock_factories_in_file: Shared<(String, String)>,
    /// Test-file spread sources (RIPR-SPEC-0247 rule 1, amended 2026-10-18):
    /// top-level `const defaults = { key: value, ... };` declarations whose
    /// name appears nowhere else in the file except after a `...` spread,
    /// each paired with the source of its object literal. Nothing can write
    /// the object before a spread copies it, so `{ m: jest.fn(), ...defaults }`
    /// keeps its mock when the literal has no `m` key. Empty when anything
    /// could rebind or replace the name.
    pub(crate) mock_spread_sources_in_file: Shared<(String, String)>,
    /// Whether the test's assertion state is established: a recognized
    /// assertion, an established absence of anything assertion-like, or
    /// something assertion-like RIPR cannot resolve (#5524). An empty
    /// `assertions` vector alone is never authority for "no assertion".
    pub(crate) assertion_admission: TypeScriptAssertionAdmission,
    /// RIPR-SPEC-0243 rule 13: the line of the suite-factory call this test
    /// was expanded from. `line` and each assertion's `line` stay offsets
    /// from that call (the classifier indexes `body_text` by their
    /// difference), so a rendered pointer reads this instead: the lines
    /// after the call hold other statements, not the assertion. `None` for a
    /// test written out in the file.
    pub(crate) factory_call_line: Option<usize>,
    /// #22352: vitest/jest `beforeEach`/`beforeAll` top-level statements in
    /// registration order across this test's describe chain, when imported
    /// from a trusted runner; read for exported object-literal replacement.
    #[serde(default)]
    pub(crate) runner_setup_hook_bodies: Vec<String>,
    /// RIPR-SPEC-0246 rule 7: the body source of every synchronous mocha
    /// `before`/`beforeEach`/`beforeAll` hook in this test's describe chain
    /// (the file's top level and each enclosing `describe`), outermost first.
    /// Recorded only for a file with mocha provenance (a `mocha` import or a
    /// mocha-style assertion import, and no jest/vitest signal) whose hook
    /// identifier is the runner's global. A hook that is `async`, a generator,
    /// takes a parameter (`done`), has an expression body, or returns is not
    /// recorded. Internal: it feeds one abstention and never a relation or
    /// credit.
    pub(crate) setup_hook_bodies: Vec<String>,
    /// #10438: the unevaluated `if` condition(s), outermost first and joined
    /// with `&&`, that this test's registration sits under (a platform or
    /// environment guard such as `if (isWindows) { test(...) }`). The test
    /// is indexed so it reaches its owner, but it may never be registered at
    /// runtime, so its assertions are not credited (fail-closed) and a
    /// finding that consults it carries the
    /// `typescript_conditional_registration` limitation. `None` for a test
    /// registered unconditionally.
    pub(crate) conditional_registration: Option<String>,
    /// The body as the test file spells it, when a pass over the extracted
    /// tests rewrote `body_text` (RIPR-SPEC-0243 rule 30). Rules that find a
    /// test's text in its file read [`TypeScriptTest::file_body`]. Never
    /// stored: the pass runs after the fact cache is read.
    #[serde(skip)]
    pub(crate) file_body_text: Option<String>,
}

impl TypeScriptTest {
    /// `(local, member)` for each member the file calls on an ES namespace
    /// import (`import * as local`) that it uses only as a never-written
    /// member receiver (#15923). Held in `default_member_only_locals_in_file`
    /// beside the default-import pairs; the two never share a local.
    pub(crate) fn namespace_member_calls_in_file(
        &self,
    ) -> impl Iterator<Item = &(String, String)> + '_ {
        self.default_member_only_locals_in_file
            .iter()
            .filter(|(local, _)| {
                self.imports_in_file.iter().any(|import| {
                    import.namespace && import.imported.is_none() && import.local == *local
                })
            })
    }

    /// The file line a rendered pointer to `assertion` should name.
    pub(crate) fn evidence_line(&self, assertion: &TypeScriptAssertion) -> usize {
        self.factory_call_line.unwrap_or(assertion.line)
    }
}

impl TypeScriptTest {
    /// The body text as it occurs in the test file.
    pub(crate) fn file_body(&self) -> &str {
        self.file_body_text.as_deref().unwrap_or(&self.body_text)
    }

    /// Use the same call spelling for relation discovery and for confirming
    /// an imported alias or reading call arguments after that discovery.
    pub(crate) fn execution_body(&self) -> &str {
        self.reach_body_text.as_deref().unwrap_or(&self.body_text)
    }

    /// Relation decisions use the admitted execution surface without changing
    /// the source/oracle object retained in a related-test candidate.
    pub(crate) fn reach_view(&self) -> Option<Self> {
        let body = self.reach_body_text.as_ref()?;
        let mut view = self.clone();
        view.body_text = body.clone();
        view.reach_body_text = None;
        Some(view)
    }
}

/// One name an enclosing test scope binds, resolved to its innermost scope.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptScopeBinding {
    pub(crate) name: String,
    /// The constructor (`Cart`, `shop.Cart`) `name` holds when a test in the
    /// scope starts: the last hook write in its innermost scope, or else every
    /// declaration there. `None` when that value is anything else, is
    /// ambiguous (a conditional write, or a write that can run between
    /// tests), is only declared, or anything else in the file could rebind
    /// the name or the class.
    pub(crate) constructed_by: Option<String>,
    /// The namespace imports supplying this same-named destructured binding:
    /// a direct ES namespace pick, an enumerated string tag selecting between
    /// two imports (#18985), or a namespace implementation table (#13592).
    /// Empty for every other binding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) namespace_member_of: Vec<String>,
    /// `true` when the innermost binding of `name` is a file-level
    /// declaration. Such a name cannot shadow an import (redeclaring an
    /// imported name is a syntax error); it is the owner itself in a
    /// same-file test. Any other level (a `describe` body or parameter, a
    /// loop header, a hook write, a test callback parameter) shadows an
    /// import or owner of the same name for the test.
    pub(crate) file_level: bool,
    /// Where the callback's parameter list ends in the test's `body_text`,
    /// when `name` is a destructured fixture parameter. The destructuring is
    /// the binding itself, so a shadow scan of the body starts after it.
    pub(crate) parameter_end: Option<usize>,
}

/// A list several tests of one file hold in common. A file with thousands of
/// tests would otherwise carry one copy of each file-wide list per test, which
/// is quadratic in the file's size (#10017).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shared<T>(std::sync::Arc<Vec<T>>);

impl<T: serde::Serialize> serde::Serialize for Shared<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        // Inside a wire scope (the persisted envelope) a list that several
        // entries hold is written once and referenced by id afterwards, so the
        // file stays linear in its size instead of carrying one copy per test
        // or owner. Outside a scope, and for an empty list, it is a plain
        // sequence.
        let placement = if self.0.is_empty() {
            None
        } else {
            SHARED_WIRE.with(|wire| {
                let mut wire = wire.borrow_mut();
                let wire = wire.as_mut()?;
                let key = std::sync::Arc::as_ptr(&self.0) as usize;
                if let Some(id) = wire.ids.get(&key) {
                    return Some((*id, false));
                }
                let id = wire.ids.len();
                wire.ids.insert(key, id);
                Some((id, true))
            })
        };
        match placement {
            None => serializer.collect_seq(self.iter()),
            Some((id, first)) => {
                let mut map = serializer.serialize_map(Some(if first { 2 } else { 1 }))?;
                map.serialize_entry("shared", &id)?;
                if first {
                    map.serialize_entry("items", &SharedItems(&self.0))?;
                }
                map.end()
            }
        }
    }
}

struct SharedItems<'a, T>(&'a [T]);

impl<T: serde::Serialize> serde::Serialize for SharedItems<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter())
    }
}

impl<'de, T: serde::Deserialize<'de> + 'static> serde::Deserialize<'de> for Shared<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor<T>(std::marker::PhantomData<T>);

        impl<'de, T: serde::Deserialize<'de> + 'static> serde::de::Visitor<'de> for ListVisitor<T> {
            type Value = Shared<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a list or a shared-list reference")
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Shared(std::sync::Arc::new(items)))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::Error;
                match map.next_key::<String>()?.as_deref() {
                    Some("shared") => {}
                    _ => return Err(A::Error::custom("expected a `shared` list id")),
                }
                let id: usize = map.next_value()?;
                let list = match map.next_key::<String>()?.as_deref() {
                    Some("items") => {
                        let items: Vec<T> = map.next_value()?;
                        let list = std::sync::Arc::new(items);
                        SHARED_WIRE.with(|wire| {
                            let mut wire = wire.borrow_mut();
                            let wire = wire.as_mut().ok_or_else(|| {
                                A::Error::custom("shared list outside a wire scope")
                            })?;
                            wire.lists
                                .insert(id, Box::new(std::sync::Arc::clone(&list)));
                            Ok(list)
                        })?
                    }
                    None => SHARED_WIRE.with(|wire| {
                        let wire = wire.borrow();
                        let wire = wire
                            .as_ref()
                            .ok_or_else(|| A::Error::custom("shared list outside a wire scope"))?;
                        wire.lists
                            .get(&id)
                            .and_then(|list| list.downcast_ref::<std::sync::Arc<Vec<T>>>())
                            .cloned()
                            .ok_or_else(|| A::Error::custom("unknown shared list id"))
                    })?,
                    Some(_) => return Err(A::Error::custom("unexpected shared-list field")),
                };
                Ok(Shared(list))
            }
        }

        deserializer.deserialize_any(ListVisitor(std::marker::PhantomData))
    }
}

/// Per-thread identity table of the shared lists one persisted envelope
/// writes or reads. Opened around exactly one encode, decode, or digest pass:
/// the first sight of a list gets the next id, so the same graph always
/// produces the same bytes.
#[derive(Default)]
struct SharedWire {
    ids: std::collections::HashMap<usize, usize>,
    lists: std::collections::HashMap<usize, Box<dyn std::any::Any>>,
}

thread_local! {
    static SHARED_WIRE: std::cell::RefCell<Option<SharedWire>> =
        const { std::cell::RefCell::new(None) };
}

/// Guard for one wire pass; restores the previous table on drop.
pub(crate) struct SharedWireScope {
    previous: Option<SharedWire>,
}

impl SharedWireScope {
    pub(crate) fn open() -> Self {
        let previous = SHARED_WIRE.with(|wire| wire.replace(Some(SharedWire::default())));
        Self { previous }
    }
}

impl Drop for SharedWireScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SHARED_WIRE.with(|wire| *wire.borrow_mut() = previous);
    }
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(std::sync::Arc::new(Vec::new()))
    }
}

impl<T: PartialEq> Shared<T> {
    /// Point at `previous`'s list when it holds the same items. Serialization
    /// writes each test's copy, so a decoded file would otherwise hold one
    /// list per test again.
    fn share_with(&mut self, previous: &Self) {
        if !std::sync::Arc::ptr_eq(&self.0, &previous.0) && self.0 == previous.0 {
            self.0 = std::sync::Arc::clone(&previous.0);
        }
    }
}

/// Restore the sharing of one file's file-wide lists after decoding its
/// tests: each list is compared with the previous test's only, so the pass is
/// linear in the file's tests.
pub(crate) fn reshare_file_lists(tests: &mut [TypeScriptTest]) {
    let mut tests = tests.iter_mut();
    let Some(mut previous) = tests.next() else {
        return;
    };
    for test in tests {
        test.mocks_in_file.share_with(&previous.mocks_in_file);
        test.imports_in_file.share_with(&previous.imports_in_file);
        test.type_only_import_locals
            .share_with(&previous.type_only_import_locals);
        test.unstable_member_roots_in_file
            .share_with(&previous.unstable_member_roots_in_file);
        test.stable_static_class_imports
            .share_with(&previous.stable_static_class_imports);
        test.identity_helpers_in_file
            .share_with(&previous.identity_helpers_in_file);
        test.default_member_only_locals_in_file
            .share_with(&previous.default_member_only_locals_in_file);
        test.expression_helpers_in_file
            .share_with(&previous.expression_helpers_in_file);
        test.written_locals_in_file
            .share_with(&previous.written_locals_in_file);
        test.member_replacements_in_file
            .share_with(&previous.member_replacements_in_file);
        test.function_replacements_in_file
            .share_with(&previous.function_replacements_in_file);
        test.harmless_spies_in_file
            .share_with(&previous.harmless_spies_in_file);
        test.dynamic_load_specifiers_in_file
            .share_with(&previous.dynamic_load_specifiers_in_file);
        test.mock_factories_in_file
            .share_with(&previous.mock_factories_in_file);
        test.mock_spread_sources_in_file
            .share_with(&previous.mock_spread_sources_in_file);
        previous = test;
    }
}

/// Point every owner of one file at a single import list. Owners are built
/// one at a time from the file's imports, so each would otherwise hold its own
/// copy: quadratic in the file's size in memory and on disk.
pub(crate) fn reshare_owner_imports(owners: &mut [TypeScriptOwner]) {
    let mut previous: Option<Shared<TypeScriptImport>> = None;
    for owner in owners {
        if let Some(previous) = &previous {
            owner.imports.share_with(previous);
        }
        previous = Some(owner.imports.clone());
    }
}

#[cfg(test)]
impl<T> Shared<T> {
    pub(crate) fn same_list(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> From<Vec<T>> for Shared<T> {
    fn from(items: Vec<T>) -> Self {
        Self(std::sync::Arc::new(items))
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(test)]
impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        std::sync::Arc::make_mut(&mut self.0).as_mut_slice()
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for Shared<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.0.as_slice() == other.as_slice()
    }
}

impl<'a, T> IntoIterator for &'a Shared<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<T: Clone> Shared<T> {
    /// Identity of the shared list, so a pass over many tests can handle each
    /// distinct list once.
    pub(crate) fn identity(&self) -> *const Vec<T> {
        std::sync::Arc::as_ptr(&self.0)
    }

    pub(crate) fn to_vec(&self) -> Vec<T> {
        self.0.as_ref().clone()
    }

    #[cfg(test)]
    pub(crate) fn push(&mut self, item: T) {
        std::sync::Arc::make_mut(&mut self.0).push(item);
    }
}

/// The bindings of one test's scope; tests that see the same scope share one
/// list.
pub(crate) type ScopeBindings = Shared<TypeScriptScopeBinding>;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptImport {
    pub(crate) source: String,
    pub(crate) imported: Option<String>,
    pub(crate) local: String,
    pub(crate) namespace: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptParseLimit {
    pub(crate) file: PathBuf,
    pub(crate) reason: String,
}

/// A workspace file that could not be read at all (permissions, encoding,
/// transient I/O). Unlike a parse limit the adapter has no syntax facts at
/// all for this path; the file silently vanished from both the owner index
/// and the test index before this record existed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptReadFailure {
    pub(crate) file: PathBuf,
    pub(crate) error: String,
}

/// One concrete, observed gap between the tests a recognized test file
/// registers and the tests the syntax-first extractor actually indexed.
/// Produced by `detect_partial_test_extraction`; consumed by the
/// `typescript_test_extraction_partial` named-limitation producer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptTestExtractionGap {
    pub(crate) file: PathBuf,
    pub(crate) sample_line: usize,
    /// Detected shape, one of `template-literal title`, `tagged-template .each`,
    /// `test.for registration`, or `test/it call in loop/callback/nested body`.
    pub(crate) shape: &'static str,
    /// Source snippet (single-line, bounded) of the unextracted registration.
    pub(crate) snippet: String,
}

/// A test file's partial-extraction verdict as persisted beside its facts.
/// `gap` is `None` for a fully extracted file; the record exists so a warm run
/// can tell "checked, nothing dropped" from "never checked".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PersistedPartialExtraction {
    pub(crate) gap: Option<PersistedExtractionGap>,
}

/// [`TypeScriptTestExtractionGap`] without the file (the envelope's own path)
/// and with the shape as text (the in-memory shape is a `&'static str`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PersistedExtractionGap {
    pub(crate) sample_line: usize,
    pub(crate) shape: String,
    pub(crate) snippet: String,
}

impl PersistedPartialExtraction {
    pub(crate) fn of(gap: Option<&TypeScriptTestExtractionGap>) -> Self {
        Self {
            gap: gap.map(|gap| PersistedExtractionGap {
                sample_line: gap.sample_line,
                shape: gap.shape.to_string(),
                snippet: gap.snippet.clone(),
            }),
        }
    }

    /// The verdict for `file`. `None` when the recorded shape is not one this
    /// build produces, so the caller recomputes instead of trusting it.
    pub(crate) fn restore(
        &self,
        file: &std::path::Path,
    ) -> Option<Option<TypeScriptTestExtractionGap>> {
        let Some(gap) = &self.gap else {
            return Some(None);
        };
        let shape = [
            "template-literal title",
            "tagged-template .each",
            "test.for registration",
            "test/it call in loop/callback/nested body",
            "runner registration kind mismatch",
            super::tests_extract::UNMODELLED_RUNNER_IMPORT_SHAPE,
            "test runner passed to a callback",
        ]
        .into_iter()
        .find(|known| *known == gap.shape)?;
        Some(Some(TypeScriptTestExtractionGap {
            file: file.to_path_buf(),
            sample_line: gap.sample_line,
            shape,
            snippet: gap.snippet.clone(),
        }))
    }
}

/// Owner-shaped construct the syntax-first owner extractor does not index
/// (#4104-A). One per affected changed file (the first detected shape).
pub(crate) struct TypeScriptOwnerExtractionGap {
    pub(crate) file: PathBuf,
    pub(crate) sample_line: usize,
    /// Detected shape, one of `arrow-function class field`,
    /// `class field initializer`,
    /// `class method with unsupported key`, `class static block`,
    /// `accessor auto-accessor`, `enum declaration`,
    /// `module/namespace declaration`, or `module-scope loop or branch`.
    pub(crate) shape: &'static str,
    /// Source snippet (single-line, bounded) of the unextracted owner shape.
    pub(crate) snippet: String,
}

/// One concrete, observed conditional or loop branch that holds an extracted
/// assertion under a condition static analysis cannot evaluate (#8714).
/// Produced by `detect_conditional_assertion_credit`; consumed by the
/// `typescript_conditional_assertion_credit` named-limitation producer.
/// Classification-neutral, additive disclosure only: the branch recursion is
/// deliberate, and this record carries the caveat so a credited oracle is
/// known to possibly never execute.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptConditionalCreditGap {
    pub(crate) file: PathBuf,
    pub(crate) sample_line: usize,
    /// Bounded single-line source text of the unevaluated condition.
    pub(crate) condition: String,
    /// Every unevaluated branch in the file holding a credited assertion,
    /// with the calls enclosing it. Empty means the sites are unknown, so the
    /// whole file counts (fail-closed); the sample above is the first site.
    #[serde(default)]
    pub(crate) sites: Vec<TypeScriptCreditSite>,
}

/// One unevaluated branch holding a credited assertion, and where it sits.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptCreditSite {
    pub(crate) line: usize,
    /// Bounded single-line source text of the unevaluated condition.
    pub(crate) condition: String,
    /// Start lines of the calls enclosing the branch, outermost first. A
    /// registered test reports its call's start line as its own line.
    pub(crate) enclosing_call_lines: Vec<usize>,
    /// #17987: the assertions under this site were withheld from credit (an
    /// environment condition or a loop over an empty array literal,
    /// `environment_gate`). `false` for a site that keeps its credit.
    #[serde(default)]
    pub(crate) withheld: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeScriptRelationKind {
    DirectOwnerCall,
    /// Test imports the owner under an explicit `{ OriginalName as local }`
    /// renaming alias from the owner file and calls `local(...)` in the body.
    /// Syntactically equivalent certainty to `DirectOwnerCall`: the rename is
    /// explicit and the body verifiably calls the local alias.
    /// Shadow guard applied: if `local` is re-declared inside the test body,
    /// falls through (not credited at High).
    ImportAliasOwnerCall,
    ImportedOwnerCall,
    ModuleValueReference,
    ReceiverOwnerCall,
    ClassMethodCall,
    /// Test imports a name from a barrel whose explicit in-source
    /// `export { N } from` / `export * from` chain (at most
    /// `MAX_REEXPORT_HOPS` hops, directory specifiers resolved to `index`)
    /// lands on the owner's own export. Deeper, cyclic or ambiguous chains
    /// fail closed.
    ReExportChainFollowed,
    /// Test calls an exported name of the owner's module whose code reaches
    /// the owner through a bounded same-module call graph: an exported
    /// wrapper, or a value a same-module factory built (`export const defu =
    /// createDefu()` whose returned closure calls the changed `_defu`). The
    /// entry call passes the same identity gates as a direct owner call.
    /// Admitted only when no test calls the owner itself. Reach is real but
    /// indirect, so the classifier never promotes it to `exposed`.
    ModuleEntryCall,
    /// Test calls an instance method that a bare `@owner` method decorator
    /// wraps, where the owner is a straight-line pass-through decorator
    /// (RIPR-SPEC-0243 rule 21, #10189). Unlike `ModuleEntryCall`, the
    /// decorated method's call result *is* the wrapper's return value, so
    /// the classifier may lend `exposed` when the changed line is that
    /// return. Entries only exist for shapes `decorated_entries` proves.
    DecoratedMethodCall,
    /// Test imports a module-level value (`export const stop =
    /// Symbol('stop')`) from the owner's module and uses it as a value
    /// outside a direct `expect(...)` subject (#8568). Heuristic: the use
    /// shows the test consumes the binding, not that an assertion observes
    /// its initializer, so it never lends oracle credit.
    ModuleValueUse,
    /// Direct call through the manifest source of an unread package build.
    /// The runtime bundle may be stale, so this never lends oracle credit.
    PackageBuildSource,
    /// The test calls a known exported key, but other uses of the object leave
    /// the runtime member unverified. Its assertions supply no oracle evidence.
    UnresolvedDefaultObjectCall,
    /// The test calls a helper that its own file declares as one arrow
    /// expression that references the owner (`const setUp = (n) =>
    /// renderHook(() => useCounter(n))`, #23750). The test runs the owner; its
    /// assertions lend no oracle credit through this link.
    TestHelperCall,
    SameFileProximity,
    DescribeName,
    TestName,
}

impl TypeScriptRelationKind {
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::DirectOwnerCall | Self::ImportAliasOwnerCall => 5,
            Self::ImportedOwnerCall => 4,
            Self::ModuleValueReference => 4,
            Self::ReceiverOwnerCall => 4,
            Self::ClassMethodCall => 4,
            // Re-export chain: same rank as other imported calls — the test
            // genuinely exercises the owner, just via an intermediate file.
            Self::ReExportChainFollowed => 4,
            // Below every relation that calls the owner itself.
            Self::ModuleEntryCall | Self::DecoratedMethodCall => 3,
            Self::TestHelperCall | Self::SameFileProximity => 3,
            Self::ModuleValueUse | Self::PackageBuildSource | Self::UnresolvedDefaultObjectCall => {
                2
            }
            Self::DescribeName => 2,
            Self::TestName => 1,
        }
    }

    pub(crate) fn uses_oracle(self) -> bool {
        matches!(
            self,
            Self::DirectOwnerCall
                | Self::ImportAliasOwnerCall
                | Self::ImportedOwnerCall
                | Self::ModuleValueReference
                | Self::ReceiverOwnerCall
                | Self::ClassMethodCall
                | Self::ReExportChainFollowed
                | Self::ModuleEntryCall
                | Self::DecoratedMethodCall
        )
    }

    pub(crate) fn is_uncertain(self) -> bool {
        !self.uses_oracle()
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::DirectOwnerCall => "direct_owner_call",
            Self::ImportAliasOwnerCall => "import_alias_owner_call",
            Self::ImportedOwnerCall => "imported_owner_call",
            Self::ModuleValueReference => "module_value_reference",
            Self::ReceiverOwnerCall => "receiver_owner_call",
            Self::ClassMethodCall => "class_method_call",
            Self::ReExportChainFollowed => "re_export_chain_followed",
            Self::ModuleEntryCall => "module_entry_call",
            Self::DecoratedMethodCall => "decorated_method_call",
            Self::ModuleValueUse => "module_value_use",
            Self::PackageBuildSource => "package_build_source",
            Self::UnresolvedDefaultObjectCall => "unresolved_default_object_call",
            Self::TestHelperCall => "test_helper_call",
            Self::SameFileProximity => "same_file_proximity",
            Self::DescribeName => "describe_name",
            Self::TestName => "test_name",
        }
    }
}

/// What one related candidate establishes about the path from its test to
/// the changed owner (#5523).
///
/// [`TypeScriptRelationKind`] stays the relation's provenance: why the test
/// was linked at all. This disposition records what the same relation and
/// identity gates found about whether the test's apparent owner call reaches
/// the changed owner. It is computed once, when the candidate is built, by
/// `owner_path_disposition` in `related_tests.rs`, and consumers read it
/// instead of re-running shadow, import, mock, spy or source-text checks.
///
/// Three groups keep their meaning apart:
///
/// - established or present paths: [`Self::TrustedOwnerPath`] and
///   [`Self::ModuleEntryPath`];
/// - unknown: [`Self::OwnerNameCallUnanchored`], [`Self::HeuristicOnly`] and
///   [`Self::UnresolvedAliasOrReexport`] say nothing about a mismatch;
/// - affirmative mismatch: the four `Rejected*` states are positive evidence
///   that the apparent call does not reach the changed owner.
///
/// The disposition never promotes a relation and never changes its rank or
/// confidence; it only names what the gates already decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeScriptOwnerPathDisposition {
    /// A trusted relation calls (or reads) the owner itself.
    TrustedOwnerPath,
    /// The test calls a same-module entry that reaches the owner: the path is
    /// present, but whether each test's assertions observe the owner's effect
    /// stays unresolved.
    ModuleEntryPath,
    /// A heuristic-linked test calls a function of the owner's name, none of
    /// the disposition's gates found a mismatch, and no declaration anchors
    /// the name to the owner.
    OwnerNameCallUnanchored,
    /// Proximity or name evidence only: the test does not call the owner name.
    HeuristicOnly,
    /// A declaration of the owner name in the test body or an enclosing
    /// `describe` scope shadows the call (#6940).
    RejectedLocalShadow,
    /// An import or body-local destructure binds the owner name to a source
    /// that resolves to a different module or binding.
    RejectedUnrelatedImportOrDestructure,
    /// The test mocks the owner's own module.
    RejectedOwnerModuleMock,
    /// The test spies on the owner name and fabricates the spy's value.
    RejectedSpyFabrication,
    /// The owner name is bound through an import or `require` specifier the
    /// resolver cannot place: neither the owner nor an established other module.
    UnresolvedAliasOrReexport,
}

impl TypeScriptOwnerPathDisposition {
    /// Whether the candidate's assertions may be read as observing an
    /// owner-name call (the legacy `candidate_observes_owner_call` answer).
    ///
    /// Present and unanchored paths are readable; heuristic-only, every
    /// affirmative rejection, and an unresolved binding are not — the
    /// unresolved case keeps today's withheld reading (#5523 changes no
    /// result).
    pub(crate) fn observes_owner_call(self) -> bool {
        match self {
            Self::TrustedOwnerPath | Self::ModuleEntryPath | Self::OwnerNameCallUnanchored => true,
            Self::HeuristicOnly
            | Self::RejectedLocalShadow
            | Self::RejectedUnrelatedImportOrDestructure
            | Self::RejectedOwnerModuleMock
            | Self::RejectedSpyFabrication
            | Self::UnresolvedAliasOrReexport => false,
        }
    }
}

/// Whether one related test exercises a changed predicate boundary (#5527).
///
/// Computed per candidate from the same parsing, owner-call identity,
/// constant resolution and position rules as the finding-wide boundary
/// witness, which is the reduction "any row is `Witnessed`". One row's
/// witness never stands in for another row: a mixed finding keeps a
/// `MissedBoundary` row beside a `Witnessed` one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeScriptPredicateActivation {
    /// The changed line is not a predicate, so there is no boundary to hit.
    NotApplicable,
    /// A strong, pinned, family-matching assertion observes an owner call
    /// that carries the boundary input, and its expected side is live: the
    /// row's share of the RIPR-SPEC-0027 boundary witness.
    Witnessed,
    /// An owner call in the test carries the boundary input, but no
    /// assertion that could discriminate the change witnesses it (weak or
    /// unpinned, self-comparing, dead expected side, or unobserved call).
    /// The input is present, so this is never a missing input.
    ReachedWithoutDiscriminator,
    /// The owner module pins the boundary input statically (the
    /// `typescript_boundary_input` / `_parameters` fact), and every owner
    /// call the test makes passes a plain integer input off it. The only
    /// state that may support a row-owned missing input.
    MissedBoundary,
    /// Static evidence cannot place the test relative to the boundary: an
    /// untrusted or shadowed owner path, an unparsed or underived boundary,
    /// a computed or absent input, or an owner reference that is not a
    /// plain call. Never a missing input.
    Unresolved,
}

/// Whether one row's family-relevant assertion observes the changed sink,
/// another resolved sink, or cannot be confirmed (#5528).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypeScriptChangedSinkObservation {
    /// A strong, family-matching assertion witnesses the changed sink.
    ConfirmedChangedSink,
    /// Positive evidence that the assertion observes a different sink or target.
    AffirmativelyOtherSink,
    /// Observation cannot be established (missing metadata, unresolved flow).
    Unresolved,
    /// The observation guard does not apply to this probe family.
    NotApplicable,
}

impl TypeScriptChangedSinkObservation {
    pub(crate) fn confirms(self) -> bool {
        matches!(self, Self::ConfirmedChangedSink)
    }

    /// Combine assertion-level states for one candidate scan.
    pub(crate) fn merge(self, other: Self) -> Self {
        use TypeScriptChangedSinkObservation as S;
        match (self, other) {
            (S::ConfirmedChangedSink, _) | (_, S::ConfirmedChangedSink) => S::ConfirmedChangedSink,
            (S::AffirmativelyOtherSink, _) | (_, S::AffirmativelyOtherSink) => {
                S::AffirmativelyOtherSink
            }
            (S::Unresolved, _) | (_, S::Unresolved) => S::Unresolved,
            _ => S::NotApplicable,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TypeScriptRelatedCandidate<'a> {
    pub(crate) test: &'a TypeScriptTest,
    /// Prefix registered in the test file. The remaining mocks come from runner setup.
    pub(super) local_mock_count: usize,
    pub(crate) relation: TypeScriptRelationKind,
    /// Set only by `related_tests::related_candidate`, from the same gates
    /// that assigned `relation`.
    owner_path: TypeScriptOwnerPathDisposition,
    /// For a module-entry candidate: the owner's `module_entries` positions
    /// the test reaches, as a bit set, recorded once when it was related so
    /// per-line classification never rescans every entry (#13592). `None`
    /// when not recorded; consumers then recompute through the same gates.
    reached_entries: Option<u64>,
    /// Names other than the owner's own that the test calls it by through a
    /// re-export chain or a second export of its module (#21415).
    second_names: [Option<&'a str>; 2],
}

impl<'a> TypeScriptRelatedCandidate<'a> {
    /// The same relation read against `test`, a per-change copy of this
    /// candidate's test (`ts_loose_literal_demotions`).
    pub(crate) fn with_test(self, test: &'a TypeScriptTest) -> Self {
        Self { test, ..self }
    }

    pub(super) fn with_owner_path(
        test: &'a TypeScriptTest,
        relation: TypeScriptRelationKind,
        owner_path: TypeScriptOwnerPathDisposition,
    ) -> Self {
        Self {
            test,
            relation,
            owner_path,
            local_mock_count: test.mocks_in_file.len(),
            reached_entries: None,
            second_names: [None; 2],
        }
    }

    pub(super) fn with_second_names(mut self, names: impl IntoIterator<Item = &'a str>) -> Self {
        for (place, name) in self.second_names.iter_mut().zip(names) {
            *place = Some(name);
        }
        self
    }

    pub(super) fn second_names(self) -> impl Iterator<Item = &'a str> {
        self.second_names.into_iter().flatten()
    }

    pub(super) fn with_reached_entries(mut self, reached_entries: Option<u64>) -> Self {
        self.reached_entries = reached_entries;
        self
    }

    pub(crate) fn reached_entries(&self) -> Option<u64> {
        self.reached_entries
    }

    /// What this candidate establishes about the changed owner (#5523).
    pub(crate) fn owner_path(&self) -> TypeScriptOwnerPathDisposition {
        self.owner_path
    }
}

/// Assertion shape extracted from a single `expect(actual).matcher(...)`
/// chain inside a test body.
///
/// `matcher` is the canonical matcher name (`toBe`, `toEqual`, `toThrow`,
/// `toMatchSnapshot`, `toHaveBeenCalledWith`, ...). The full Jest/Vitest
/// matcher surface is large; this preview slice maps the most common
/// matchers to oracle vocabulary and tags the rest as `Unknown`.
/// Async-aware (`.resolves` / `.rejects`) chains are recognised by syntax;
/// custom matchers stay `Unknown`.
///
/// Oracle metadata fields (RIPR-SPEC-0085 §PR5):
/// - `observed_expression` — the `expect(<expr>)` argument as source text.
/// - `expected_value_or_variant` — the matcher argument as source text, only
///   when the argument is a concrete resolvable literal (not dynamic).
///   `None` when the matcher argument is a variable, function call, or other
///   non-literal expression; those cases emit `typescript_dynamic_assertion_unresolved`.
/// - `oracle_confidence` — derived from `oracle_strength` plus whether the
///   expected value is a concrete literal.
/// - `raw_evidence_ref` — `file:line` back to the `expect(...)` call site,
///   i.e. `<file>:<assertion_line>`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptAssertion {
    pub(crate) matcher: String,
    pub(crate) argument_count: usize,
    pub(crate) line: usize,
    pub(crate) oracle_kind: OracleKind,
    pub(crate) oracle_strength: OracleStrength,
    pub(crate) mock_payload: Option<TypeScriptMockPayload>,
    pub(crate) error_payload: Option<TypeScriptErrorPayload>,
    /// The `expect(<expr>)` argument as source text (RIPR-SPEC-0085 §PR5).
    pub(crate) observed_expression: Option<String>,
    /// Byte offset of the selected actual argument in the original test file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observed_start: Option<u32>,
    /// Byte length of that argument in the file when it differs from
    /// [`observed_expression`] (substituted table rows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observed_file_len: Option<u32>,
    /// The matcher argument as source text when it is a concrete literal
    /// (RIPR-SPEC-0085 §PR5). `None` for dynamic/non-literal arguments.
    pub(crate) expected_value_or_variant: Option<String>,
    /// Whether the matcher argument is a non-literal dynamic expression
    /// (RIPR-SPEC-0085 §PR5). When `true` and `expected_value_or_variant`
    /// is `None`, the `typescript_dynamic_assertion_unresolved` limitation is emitted.
    pub(crate) has_dynamic_matcher_arg: bool,
    /// The dynamic matcher argument as written (`normalize(text)` in
    /// `assert.equal(normalize(normalize(text)), normalize(text))`), so the
    /// classifier can ask whether the expected side is built from the owner
    /// alone. `None` when the argument is a literal or absent.
    pub(crate) dynamic_expected_text: Option<String>,
    /// Confidence derived from oracle_strength + literal concreteness
    /// (RIPR-SPEC-0085 §PR5).
    pub(crate) oracle_confidence: OracleConfidence,
    /// Rendered oracle text for assertion libraries whose call shape is not
    /// the Jest `expect(...).matcher(...)` form (`assert.strictEqual(...)`,
    /// `expect(...).to.equal(...)`, #4547). `None` keeps the Jest/AVA
    /// rendering in `assertion_oracle_text`.
    pub(crate) rendered_call: Option<String>,
    /// RIPR-SPEC-0247 rule 2 (typed amendment): loose `==` equality
    /// (`equal`, legacy `deepEqual`) left `relational_check` / weak whose
    /// expected argument is a finite number literal such as `0` or `1`.
    /// Only a non-number coerces to such a literal, so the classifier
    /// credits it against an owner declared to return `number`
    /// (`ts_typed_loose_number_facts`).
    pub(crate) loose_number_expected: bool,
    /// RIPR-SPEC-0247 rule 2: this `exact_value` / strong reading comes from
    /// loose `==` equality (`equal`, legacy `deepEqual`) against a literal
    /// that only its own type's values equal, apart from a value of another
    /// type that coerces to it (`"8080" == 8080`, `["ann"] == "ann"`). The
    /// classifier keeps the reading only for a change that keeps the value's
    /// type (`ts_loose_literal_demotions`, #17991).
    pub(crate) loose_literal_pin: bool,
    /// The chain holds `.resolves` or `.rejects`, or the subject is the
    /// parameter of a `.then(..)` callback, so the matcher compares what the
    /// promise settles to, not the promise itself (RIPR-SPEC-0243 rule 9c).
    #[serde(default)]
    pub(crate) settles_subject: bool,
    /// Whether this matcher compares objects by reference identity
    /// (`===` / `Object.is`), so RIPR-SPEC-0246 rule 1 can pin a
    /// copy-for-identity change. Built-in `toBe`, `strictEqual`, and AVA
    /// `is` are true. A RIPR-SPEC-0262 credited custom matcher is true
    /// because its `pass` requires `received === expected`. `toEqual` and
    /// other `exact_value` matchers stay false: sharing a kind is not
    /// identity. A refused or non-strict custom matcher stays false.
    pub(crate) compares_reference_identity: bool,
    /// RIPR-SPEC-0250 rule 1 (amended 2026-10-15): the flat literal object a
    /// `toMatchObject(<name>)` argument stands for, when `<name>` is a
    /// test-body `const` the body names only in its binding and that
    /// argument ([`match_object_consts`]). Read only by
    /// `ts_match_object_facts`; `expected_value_or_variant` stays `None`.
    pub(crate) expected_object_const: Option<String>,
}

impl TypeScriptAssertion {
    /// Jest/Vitest `expect(...).<name>` identity matcher. AVA `is` and
    /// `node:assert` `strictEqual` are not included: `expect.extend` can
    /// register those names with a non-identity body.
    pub(crate) fn jest_expect_compares_reference_identity(matcher: &str) -> bool {
        matcher == "toBe"
    }

    /// Receiver assertions that compare objects by identity: AVA `t.is`
    /// (`Object.is`) and tape / node-style `t.strictEqual` (`===`).
    /// `t.equal` and `t.deepEqual` stay false.
    pub(crate) fn ava_compares_reference_identity(matcher: &str) -> bool {
        matches!(matcher, "is" | "strictEqual")
    }

    /// `node:assert` `strictEqual` compares with `===`.
    pub(crate) fn node_assert_compares_reference_identity(matcher: &str) -> bool {
        matcher == "strictEqual"
    }
}

/// Oracle confidence level derived from `oracle_strength` plus whether the
/// expected value is a concrete literal (RIPR-SPEC-0085 §PR5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum OracleConfidence {
    /// Strong oracle strength with a concrete literal expected value.
    High,
    /// Strong oracle strength but no resolvable literal expected value.
    Medium,
    /// Weak or smoke oracle strength.
    Low,
    /// Unknown oracle kind or no expected value evidence.
    Unknown,
}

impl OracleConfidence {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptMockPayload {
    pub(crate) target: String,
    pub(crate) expected: String,
    pub(crate) kind: TypeScriptMockPayloadKind,
}

impl TypeScriptMockPayload {
    pub(crate) fn oracle_text(&self) -> String {
        match self.kind {
            TypeScriptMockPayloadKind::CalledWith => {
                format!(
                    "expect({}).toHaveBeenCalledWith({})",
                    self.target, self.expected
                )
            }
            TypeScriptMockPayloadKind::CalledTimes => {
                format!(
                    "expect({}).toHaveBeenCalledTimes({})",
                    self.target, self.expected
                )
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TypeScriptMockPayloadKind {
    CalledWith,
    CalledTimes,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TypeScriptErrorPayload {
    pub(crate) expected: String,
    pub(crate) kind: TypeScriptErrorPayloadKind,
}

impl TypeScriptErrorPayload {
    pub(crate) fn oracle_text(&self) -> String {
        match self.kind {
            TypeScriptErrorPayloadKind::ThrowsLiteral
            | TypeScriptErrorPayloadKind::ThrowsObject
            | TypeScriptErrorPayloadKind::ThrowsRegex
            | TypeScriptErrorPayloadKind::ThrowsClass => {
                format!("expect(...).toThrow({})", self.expected)
            }
            TypeScriptErrorPayloadKind::RejectsThrowLiteral
            | TypeScriptErrorPayloadKind::RejectsThrowObject
            | TypeScriptErrorPayloadKind::RejectsThrowRegex
            | TypeScriptErrorPayloadKind::RejectsThrowClass => {
                format!("await expect(...).rejects.toThrow({})", self.expected)
            }
            TypeScriptErrorPayloadKind::RejectsMatchObject => {
                format!("await expect(...).rejects.toMatchObject({})", self.expected)
            }
            TypeScriptErrorPayloadKind::ChaiThrowLiteral
            | TypeScriptErrorPayloadKind::ChaiThrowClass
            | TypeScriptErrorPayloadKind::ChaiThrowClassLiteral => {
                format!("expect(...).to.throw({})", self.expected)
            }
            TypeScriptErrorPayloadKind::AssertThrowsRegex
            | TypeScriptErrorPayloadKind::AssertThrowsContainsRegex
            | TypeScriptErrorPayloadKind::AssertThrowsObject => {
                format!("assert.throws(..., {})", self.expected)
            }
            TypeScriptErrorPayloadKind::AssertRejectsRegex
            | TypeScriptErrorPayloadKind::AssertRejectsContainsRegex
            | TypeScriptErrorPayloadKind::AssertRejectsObject => {
                format!("await assert.rejects(..., {})", self.expected)
            }
            TypeScriptErrorPayloadKind::AvaThrowsObject => {
                format!("t.throws(..., {})", self.expected)
            }
            TypeScriptErrorPayloadKind::AvaThrowsAsyncObject => {
                format!("await t.throwsAsync(..., {})", self.expected)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TypeScriptErrorPayloadKind {
    /// `.toThrow("exact message")` — string literal payload.
    ThrowsLiteral,
    /// `.toThrow({ code: "X" })` — object literal payload with only
    /// literal-valued keys (fail-closed: shorthand / spread / dynamic
    /// computed properties are rejected).
    ThrowsObject,
    /// `.toThrow(/^exact message$/)` or `.toThrow(/plain text/)`
    /// (RIPR-SPEC-0243 rule 16).
    ThrowsRegex,
    /// `.toThrow(SomeError)` or `.toThrow(SomeError.SubClass)` — class /
    /// constructor reference as a safe member path.
    ThrowsClass,
    /// `await expect(...).rejects.toThrow("exact message")`.
    RejectsThrowLiteral,
    /// `await expect(...).rejects.toThrow({ code: "X" })`.
    RejectsThrowObject,
    /// `await expect(...).rejects.toThrow(/^exact message$/)`.
    RejectsThrowRegex,
    /// `await expect(...).rejects.toThrow(SomeError)`.
    RejectsThrowClass,
    /// `await expect(...).rejects.toMatchObject({ code: "X" })`.
    RejectsMatchObject,
    /// chai `expect(...).to.throw("message")` (RIPR-SPEC-0243 rule 10).
    ChaiThrowLiteral,
    /// chai `expect(...).to.throw(SomeError)` (RIPR-SPEC-0243 rule 10).
    ChaiThrowClass,
    /// chai `expect(...).to.throw(SomeError, "message")`: both the class and
    /// the message substring must match (RIPR-SPEC-0243 rule 10).
    ChaiThrowClassLiteral,
    /// `node:assert` `throws(fn, /^...$/)` (RIPR-SPEC-0243 rule 10).
    AssertThrowsRegex,
    /// `node:assert` `throws(fn, /text/)`: an unanchored regex of plain text,
    /// a substring test of `String(err)` (RIPR-SPEC-0243 rule 20).
    AssertThrowsContainsRegex,
    /// `node:assert` `throws(fn, { message: "..." })` (RIPR-SPEC-0243 rule 10).
    AssertThrowsObject,
    /// `node:assert` `rejects(p, /^...$/)` (RIPR-SPEC-0243 rule 10).
    AssertRejectsRegex,
    /// `node:assert` `rejects(p, /text/)` (RIPR-SPEC-0243 rule 20).
    AssertRejectsContainsRegex,
    /// `node:assert` `rejects(p, { message: "..." })` (RIPR-SPEC-0243 rule 10).
    AssertRejectsObject,
    /// AVA `t.throws(fn, { message: "..." })` (RIPR-SPEC-0243 rule 10, AVA).
    AvaThrowsObject,
    /// AVA `t.throwsAsync(fn, { message: "..." })` (RIPR-SPEC-0243 rule 10, AVA).
    AvaThrowsAsyncObject,
}
