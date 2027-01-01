//! Whether RIPR can honestly say a TypeScript test has no assertion (#5524).
//!
//! An empty `TypeScriptTest::assertions` vector only means the oracle
//! extractor recognized nothing. That is a weaker fact than "this test asserts
//! nothing": a same-file helper, a test-support import, an assertion library
//! form the extractor does not model, a `throw`, a hook, a `done(err)` call or
//! a dynamic callee can all fail the test. A later related-test miss
//! (`no_assertion`, #5495) may only be claimed from
//! [`TypeScriptAssertionAdmission::NoAssertionLike`], so this scan is
//! fail-closed. Every callee and value reference in the test callback, and in
//! everything the runner runs for it, must resolve to something known not to
//! assert:
//!
//! - a binding the test itself made (a local, or a function it defines and
//!   whose body is walked here);
//! - a name imported from a relative module outside test-support paths (a
//!   production owner), whatever its name: `checkout` and `checkLimit` from
//!   `../src/cart` are equally inert, so an unrelated helper never becomes
//!   assertion-shaped by name coincidence;
//! - a Node built-in module from a short allowlist;
//! - a JavaScript built-in that cannot fail a test by itself (`Math`, `JSON`,
//!   `Object`, `console.log`, `Promise.resolve`, ...);
//! - a mock or timer control on the runner object (`vi.fn`, `jest.spyOn`,
//!   `vi.useFakeTimers`, ...);
//! - a value bound outside the test by a declaration or a hook (`let cart;
//!   beforeEach(() => { cart = new Cart() })`), used as a receiver.
//!
//! Anything else makes the state [`TypeScriptAssertionAdmission::Unresolved`]:
//! a same-file function or class (at any describe level), an import from a
//! test-support path (`tests/`, `__tests__`, `helpers`, `fixtures`, `*.spec`,
//! ...), a third-party package (testing-library queries and `supertest`'s
//! `.expect` assert), an unknown global (`fail`, a global `expect`), a direct
//! call of a parameter (`reject(err)`), a `then`/`reject` parameter passed on
//! or aliased (`const r = rej; r(err)`, `setTimeout(rej, 0, err)`), a `done`/`t`
//! context passed on or called with an argument, a context member outside a
//! tiny allowlist (`t.plan`, `t.fail`), `throw`, a dynamic callee
//! (`handlers[k]()`, `make()()`), `import()`, JSX, a method whose name or
//! receiver path reads as an assertion on a local (`result.verify()`,
//! `x.should.equal`), a custom test registration (`const it = base.extend(...)`),
//! a nested test registration inside the test body, an AVA test (the runner
//! fails a test with no assertions by default), or a describe parameter that
//! shadows a production import.
//!
//! The runner also runs code the test does not name. Every statement at file
//! level and in every `describe` callback that is not a test registration is
//! scanned with the same rules: hooks (`beforeEach`, `afterAll`, mocha
//! `before`, AVA `test.beforeEach`), top-level calls (`expect.extend(...)`),
//! variable initializers, side-effect imports (`import './setup'`) and any
//! import from a test-support module (whose own top level can register hooks).
//! When anything there is assertion-like, every test in the file is
//! `Unresolved`. This is per file, not per describe block: a hook in one
//! `describe` withholds the established state from tests in its siblings too,
//! which only ever errs toward `Unresolved`.
//!
//! A file the parser refuses yields no `TypeScriptTest` at all (see
//! `extract_tests`), so an extracted test is never "partially parsed": the
//! parse-limited state is carried by the absence of the row and the file's
//! parse limitation, not by a value here. A construct inside an extracted
//! body that this scan does not model is `Unresolved`, which is how an
//! incomplete extraction stays distinct from an established absence.
//!
//! Known remaining blind spots for a later `no_assertion` miss (#5495): the
//! scan sees one file. Project setup files (`setupFiles`,
//! `setupFilesAfterEach`, Vitest `setupFiles`, a global
//! `afterEach(() => expect.hasAssertions())`) and runner plugins can still fail
//! a `NoAssertionLike` test. A relative import outside test-support paths is
//! treated as production even when it is a test-only helper with a neutral
//! name (`./utils` beside a colocated `src/cart.test.ts`). A sibling test that
//! assigns an enclosing name withholds the established state; a write that is
//! not an assignment (a mutation through a method) is still not traced. A
//! `no_assertion` miss must account for the remaining one-file limits before
//! it is emitted (#6889).
//!
//! Test activation (skip / todo / Vitest `fails` / Node `expectFailure`,
//! #3506, #4638, #5433) is a separate fact and is not folded into this state.

use super::vitest_reexport::EFFECT_ADAPTER;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Assertion admission for one extracted TypeScript test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TypeScriptAssertionAdmission {
    /// The extractor recognized at least one assertion whose oracle kind it
    /// can grade (anything other than `OracleKind::Unknown`).
    #[serde(rename = "recognized_assertion_present")]
    Recognized,
    /// The whole test and everything the runner runs around it were walked
    /// and nothing assertion-like exists.
    #[serde(rename = "extraction_complete_no_assertion")]
    NoAssertionLike,
    /// Something assertion-like is present that RIPR cannot admit or resolve.
    #[serde(rename = "assertion_like_present_but_unresolved")]
    Unresolved,
}

impl TypeScriptAssertionAdmission {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Recognized => "recognized_assertion_present",
            Self::NoAssertionLike => "extraction_complete_no_assertion",
            Self::Unresolved => "assertion_like_present_but_unresolved",
        }
    }
}

/// File-wide facts the per-test scan needs.
#[derive(Clone, Debug, Default)]
pub(crate) struct TypeScriptAdmissionContext {
    /// Functions and classes declared outside test callbacks (at file level,
    /// in a `describe` callback or a setup-level block), including `const f =
    /// () => ...`. A test that calls or references one may assert through it.
    helpers: BTreeSet<String>,
    /// Other names bound outside test callbacks: variables, `describe.each`
    /// and loop parameters. Their initializers and hook writes are scanned as
    /// setup, so a member call on one acts on a value RIPR has seen.
    enclosing: BTreeSet<String>,
    imports: Vec<TypeScriptImport>,
    /// Actual local imports, excluding re-exports recorded for owner graphs.
    registration_imports: Vec<TypeScriptImport>,
    /// The imports the reader of Effect's added test methods resolves names
    /// by. The adapter has its own name here; every other list holds it as
    /// `vitest`, whose API it hands on.
    effect_imports: Vec<TypeScriptImport>,
    /// A Layer callback supplies the non-live adapter methods only.
    effect_layer_locals: BTreeSet<String>,
    /// An enclosing Layer provider may fail before any registered test runs.
    effect_layer_unresolved: bool,
    /// Graph-only re-export spellings (`export { x } from './y'`). Test files
    /// no longer record these as imports (#7507), but a callee spelled like a
    /// file re-export is still graph-visible: it binds nothing here, so it
    /// must not fall back to an ambient global runner registration either.
    reexport_names: BTreeSet<String>,
    /// Directory segments of the test file, relative to the analysis root.
    test_dir: Vec<String>,
    /// Something the runner runs for every test in the file is
    /// assertion-like (see the module docs).
    setup_assertion_like: bool,
    /// Modules and strict scripts keep block functions inside their block.
    pub(super) block_functions_are_lexical: bool,
    /// Locals of ES default imports (`import check from 'tape'`), the only
    /// non-namespace `default` records that are the module's own default
    /// export. A CommonJS `{ default: check } = require(...)` reads a
    /// property that may be absent (#16431 review).
    esm_default_locals: BTreeSet<String>,
    /// Locals of verified `const alias = test` runner aliases (#18016): the
    /// default `test` function of the runner their import names.
    runner_alias_locals: BTreeSet<String>,
    /// Runner aliases whose initializer may pick `.skip` at run time
    /// (`cond ? test.skip : test` with an unresolved `cond`), keyed by the
    /// alias local, with the initializer text as the registration guard
    /// (#18016 review): their tests reach the owner but earn no oracle credit.
    conditional_runner_aliases: BTreeMap<String, String>,
    tap_test_receivers: BTreeSet<String>,
}

impl TypeScriptAdmissionContext {
    pub(crate) fn of_program(
        program: &oxc_ast::ast::Program<'_>,
        imports: &[TypeScriptImport],
        file: &Path,
    ) -> Self {
        let statements = program.body.as_slice();
        let block_functions_are_lexical =
            program.source_type.is_module() || program.has_use_strict_directive();
        let esm_imports: Vec<_> = statements
            .iter()
            .filter(|statement| matches!(statement, Statement::ImportDeclaration(_)))
            .flat_map(|statement| extract_imports_from_statements(std::slice::from_ref(statement)))
            .collect();
        let known_require =
            program_require_is_known(statements, &esm_imports, block_functions_are_lexical);
        // Only a non-`const` declaration holding a `require()` needs the scan.
        let scan = statements
            .iter()
            .any(|statement| {
                matches!(statement, Statement::VariableDeclaration(declaration)
                    if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                        && declaration.declarations.iter().any(require_declarator))
            })
            .then(|| BindingScan::of_source(program.source_text, program.source_type))
            .flatten();
        let mut context = Self {
            block_functions_are_lexical,
            imports: imports.to_vec(),
            registration_imports: statements
                .iter()
                .filter(|statement| {
                    matches!(statement, Statement::ImportDeclaration(_))
                        // `import test = require('tape')` compiles to a `const`
                        // `require()` binding and TypeScript refuses writes to
                        // it (#16370).
                        || (known_require
                            && super::export_equals::import_equals_require(statement).is_some())
                        || matches!(statement, Statement::VariableDeclaration(declaration)
                            if known_require && !declaration.declare
                                && (declaration.kind == oxc_ast::ast::VariableDeclarationKind::Const
                                    || !unwritten_declarator_locals(declaration, scan.as_ref()).is_empty()))
                })
                .flat_map(|statement| {
                    let mut imports = super::owners::direct_declaration_imports(statement);
                    if let Statement::VariableDeclaration(declaration) = statement {
                        for declarator in &declaration.declarations {
                            let Some(Expression::StaticMemberExpression(member)) = declarator
                                .init
                                .as_ref()
                                .map(Expression::get_inner_expression)
                            else {
                                continue;
                            };
                            if let Some(source) = require_string_literal_source(&member.object)
                                && let Some(local) =
                                    super::owners::binding_identifier_name(&declarator.id)
                            {
                                imports.push(TypeScriptImport {
                                    source,
                                    imported: Some(member.property.name.to_string()),
                                    local: local.to_string(),
                                    namespace: false,
                                });
                            }
                        }
                        if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
                            let kept = unwritten_declarator_locals(declaration, scan.as_ref());
                            imports.retain(|import| kept.contains(&import.local));
                        }
                    }
                    imports
                })
                .collect(),
            reexport_names: reexport_spellings(statements),
            tap_test_receivers: super::tap::esm_test_receivers(program, &esm_imports, imports),
            esm_default_locals: esm_imports
                .iter()
                .filter(|import| !import.namespace && import.imported.as_deref() == Some("default"))
                .map(|import| import.local.clone())
                .collect(),
            // Callers pass a workspace-relative path (the analysis loop's
            // `relative`). An absolute path whose ancestors contain `test` /
            // `spec` over-withholds every relative import as test support;
            // that is fail-closed, not a grant (#6889).
            test_dir: file
                .parent()
                .map(|dir| {
                    dir.components()
                        .filter_map(|component| match component {
                            std::path::Component::Normal(segment) => {
                                Some(segment.to_string_lossy().into_owned())
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            ..Self::default()
        };
        context.effect_imports = effect_imports(program, &context.registration_imports);
        context.registration_imports.retain(|import| {
            !is_effect_api(&import.source)
                || context
                    .effect_imports
                    .iter()
                    .any(|kept| kept.local == import.local)
        });
        context
            .registration_imports
            .extend(verified_extended_registrations(program, &esm_imports));
        let namespace_picks = verified_namespace_member_registrations(program, &context);
        context.registration_imports.extend(namespace_picks);
        let aliases = verified_registration_aliases(program, &context);
        context
            .esm_default_locals
            .extend(aliases.iter().map(|(alias, _)| alias.local.clone()));
        context.runner_alias_locals = aliases
            .iter()
            .map(|(alias, _)| alias.local.clone())
            .collect();
        context.conditional_runner_aliases = aliases
            .iter()
            .filter_map(|(alias, guard)| Some((alias.local.clone(), guard.clone()?)))
            .collect();
        context
            .registration_imports
            .extend(aliases.into_iter().map(|(alias, _)| alias));
        // #11137: `const Dates = suite("Date")` registers like uvu's `test`.
        context.registration_imports.extend(
            super::uvu_suites::run_suites(statements)
                .into_iter()
                .flatten()
                .map(|local| TypeScriptImport {
                    source: "uvu".to_string(),
                    imported: Some("test".to_string()),
                    local,
                    namespace: false,
                }),
        );
        let mut helpers = BTreeSet::new();
        let mut enclosing = BTreeSet::new();
        let file_import_locals = context
            .imports
            .iter()
            .map(|import| import.local.clone())
            .collect();
        let describe_aliases = describe_binding_names(&esm_imports, &context.registration_imports);
        let runner_roots = runner_test_roots(&esm_imports, &context.registration_imports);
        collect_setup_names(
            statements,
            &mut helpers,
            &mut enclosing,
            &describe_aliases,
            &runner_roots,
            &file_import_locals,
            false,
        );
        context.helpers = helpers;
        context.enclosing = enclosing;
        // Names are complete only after the whole file is seen.
        let mut scan = Scan::new(&context, false);
        scan.setup_program(statements);
        context.setup_assertion_like = scan.assertion_like;
        context
    }

    /// The guard of a registration made through a conditional runner alias
    /// (`const t = cond ? test.skip : test; t('x', ...)`, #18016 review): the
    /// alias initializer, since `cond` may select the skipped branch.
    pub(crate) fn conditional_alias_guard(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
    ) -> Option<&str> {
        let mut callee = call.callee.get_inner_expression();
        loop {
            callee = match callee {
                Expression::Identifier(id) => {
                    return self
                        .conditional_runner_aliases
                        .get(id.name.as_str())
                        .map(String::as_str);
                }
                Expression::StaticMemberExpression(member) => member.object.get_inner_expression(),
                Expression::ComputedMemberExpression(member) => {
                    member.object.get_inner_expression()
                }
                Expression::CallExpression(inner) => inner.callee.get_inner_expression(),
                _ => return None,
            };
        }
    }

    /// The admission state of the test registered by `call`, whose
    /// recognized assertions are `assertions`.
    pub(crate) fn admission_of(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        assertions: &[TypeScriptAssertion],
    ) -> TypeScriptAssertionAdmission {
        if assertions
            .iter()
            .any(|assertion| assertion.oracle_kind != OracleKind::Unknown)
        {
            return TypeScriptAssertionAdmission::Recognized;
        }
        // An extracted assertion of unknown kind (a custom matcher such as
        // `expect(x).toBeEven()`) is assertion-like but not gradable.
        if !assertions.is_empty() || self.setup_assertion_like {
            return TypeScriptAssertionAdmission::Unresolved;
        }
        let mut scan = Scan::new(self, true);
        scan.test_registration(call);
        if scan.assertion_like || self.runner_withholds_assertion_absence() {
            TypeScriptAssertionAdmission::Unresolved
        } else {
            TypeScriptAssertionAdmission::NoAssertionLike
        }
    }

    /// AVA fails a test that makes no assertions (`failWithoutAssertions`,
    /// default true), and so does ubq. The body may contain only production
    /// calls and still fail, so the established absence is not honest
    /// (#6889). Tap also has
    /// completion/plan requirements outside our bounded oracle profile; a
    /// pure production call with no end is not an established absence.
    fn runner_withholds_assertion_absence(&self) -> bool {
        self.imports
            .iter()
            .chain(&self.registration_imports)
            .any(|import| {
                let source = import.source.as_str();
                source == "ava" || source.starts_with("ava/") || matches!(source, "tap" | "ubqtest")
            })
    }

    /// Root admission for bare and awaited registrations. Reuse the
    /// scanner's runner binding decision before a recognized assertion can
    /// take the shortcut in `admission_of`. The extractor supplies visible
    /// bindings and marks file-level declarations. File-wide setup uncertainty
    /// is not lexical authority: a sibling suite's helper cannot shadow this
    /// call. Only an actual file import can exempt a declaration from shadowing.
    pub(crate) fn registration_is_known(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        expected_describe: bool,
        bindings: impl Iterator<Item = (String, bool)>,
    ) -> bool {
        let context = self.registration_context();
        let names = RegistrationNames::new(bindings);
        context.registration_is_known_in(call, expected_describe, &names)
    }

    /// Whether `local` is bound by this context's imports to a member `family`
    /// accepts: the renamed spelling of a registration root (`const { test: t
    /// } = runner`, `import { test as t }`, #10987). A namespace object's own
    /// name (`runner`) and imports of members outside `family` read as
    /// nothing. The caller still decides the registration itself through
    /// `registration_is_known_in`, which keeps the runner-source and
    /// shadowing gates.
    pub(crate) fn binds_renamed_registration_root(
        &self,
        local: &str,
        family: impl Fn(&str) -> bool,
    ) -> bool {
        (family("test") && self.runner_alias_locals.contains(local))
            || self.imports.iter().any(|import| {
                import.local == local
                    && ((!import.namespace && import.imported.as_deref().is_some_and(&family))
                    // A runner whose default export is its `test` function
                    // registers under any local name (`const check =
                    // require('tape')`, `import check from 'ava'`, #16431).
                    // Only the whole module (`require()`, import-equals) or
                    // an ES default import is that function.
                    || (family("test") && self.import_is_default_test_runner(import)))
            })
    }

    /// Whether `local` is bound to the default export of a runner whose
    /// default export is its `test` function: the whole module (`require()`,
    /// import-equals) or an ES default import of `tape`, `ava`, `node:test`
    /// or `test` (#16431, #16436).
    pub(crate) fn binds_default_test_runner(&self, local: &str) -> bool {
        self.runner_alias_locals.contains(local)
            || self
                .imports
                .iter()
                .any(|import| import.local == local && self.import_is_default_test_runner(import))
    }

    fn import_is_default_test_runner(&self, import: &TypeScriptImport) -> bool {
        import.imported.as_deref() == Some("default")
            && (import.namespace || self.esm_default_locals.contains(&import.local))
            && DEFAULT_TEST_RUNNERS.contains(&import.source.as_str())
    }

    /// The context a registration is resolved in: the runner imports only,
    /// with every other import and re-export carried as an enclosing name.
    /// Built once per statement list, not once per registration.
    pub(crate) fn registration_context(&self) -> Self {
        let imports: Vec<_> = self
            .registration_imports
            .iter()
            // ESM namespace objects are not callable runner registrations.
            // A literal CommonJS require has imported = Some("default").
            .filter(|import| {
                import.imported.is_some()
                    || self.tap_test_receivers.contains(&import.local)
                    || self
                        .effect_imports
                        .iter()
                        .any(|effect| effect.local == import.local)
            })
            .cloned()
            .collect();
        Self {
            // A graph-only re-export or namespace object must not fall back
            // to an ambient global registration with the same spelling. Test
            // files no longer record re-exports as imports (#7507), so their
            // spellings are carried separately in `reexport_names`.
            enclosing: self
                .imports
                .iter()
                .filter(|import| !imports.iter().any(|local| local.local == import.local))
                .map(|import| import.local.clone())
                .chain(self.reexport_names.iter().cloned())
                .collect(),
            imports,
            effect_imports: self.effect_imports.clone(),
            effect_layer_locals: self.effect_layer_locals.clone(),
            effect_layer_unresolved: self.effect_layer_unresolved,
            test_dir: self.test_dir.clone(),
            esm_default_locals: self.esm_default_locals.clone(),
            runner_alias_locals: self.runner_alias_locals.clone(),
            conditional_runner_aliases: self.conditional_runner_aliases.clone(),
            tap_test_receivers: self.tap_test_receivers.clone(),
            ..Self::default()
        }
    }

    /// `registration_is_known` against a context from `registration_context`
    /// and an indexed set of visible bindings. Only the callee's root name is
    /// ever resolved, so only that name's bindings are put in scope.
    pub(crate) fn registration_is_known_in(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        expected_describe: bool,
        names: &RegistrationNames,
    ) -> bool {
        if !expected_describe && self.effect_test_execution_in(call, names).is_some() {
            return true;
        }
        let mut scan = Scan::new(self, false);
        let root = self.tap_test_member(call).or_else(|| {
            let (Expression::Identifier(id), _, _) = registration_shape(call)? else {
                return None;
            };
            Some(id.name.as_str())
        });
        if let Some(root) = root.filter(|name| names.binds(name, &self.imports)) {
            scan.scopes
                .push(BTreeMap::from([(root.to_string(), Bound::Local)]));
        } else {
            scan.scopes.push(BTreeMap::new());
        }
        let expected = if expected_describe {
            RegistrationKind::Describe
        } else {
            RegistrationKind::Test
        };
        scan.registration(call)
            .is_some_and(|registration| registration.kind == expected)
    }

    /// An enhanced Effect test is callable only through its real package
    /// binding, with the same lexical-shadow fence as ordinary registrations.
    pub(super) fn effect_test_execution_in(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        names: &RegistrationNames,
    ) -> Option<TypeScriptEffectTestExecution> {
        let (root, execution) = super::effect_vitest::registration(call, &self.effect_imports)?;
        if self.effect_layer_locals.contains(root) && super::effect_vitest::uses_live_method(call) {
            return None;
        }
        (!names.binds(root, &self.imports)).then_some(if self.effect_layer_unresolved {
            TypeScriptEffectTestExecution::Unresolved
        } else {
            execution
        })
    }

    pub(super) fn effect_layer_is_known(&self, root: &str, names: &RegistrationNames) -> bool {
        !names.binds(root, &self.imports)
            && self
                .effect_imports
                .iter()
                .any(|import| import.local == root && import.source == EFFECT_ADAPTER)
    }

    pub(super) fn effect_layer_provider_is_known(
        &self,
        layer: &super::effect_vitest::LayerBody<'_, '_>,
        names: &RegistrationNames,
    ) -> bool {
        !self.effect_layer_unresolved
            && layer
                .empty_layer_root
                .is_some_and(|root| !names.binds(root, &self.imports))
    }

    pub(super) fn effect_layer_is_unresolved(&self) -> bool {
        self.effect_layer_unresolved
    }

    pub(super) fn with_effect_layer_tester(
        &self,
        local: &str,
        body: &str,
        provider_known: bool,
    ) -> Option<Self> {
        if !local_uses_are_calls(body, local, oxc_span::Span::new(0, 0)) {
            return None;
        }
        let mut context = self.clone();
        context.effect_layer_unresolved |= !provider_known;
        context.effect_layer_locals.insert(local.to_string());
        context.enclosing.remove(local);
        context.imports.retain(|import| import.local != local);
        context
            .registration_imports
            .retain(|import| import.local != local);
        context
            .effect_imports
            .retain(|import| import.local != local);
        let import = TypeScriptImport {
            source: "vitest".to_string(),
            imported: Some("it".to_string()),
            local: local.to_string(),
            namespace: false,
        };
        context.imports.push(import.clone());
        context.registration_imports.push(import.clone());
        context.effect_imports.push(TypeScriptImport {
            source: EFFECT_ADAPTER.to_string(),
            ..import
        });
        Some(context)
    }

    pub(super) fn effect_imports(&self) -> &[TypeScriptImport] {
        &self.effect_imports
    }

    /// Whether `root` is bound, in a context from `registration_context`, by
    /// a named `test` / `it` import from `vitest`: the only runner whose
    /// whole-row `.for` factory the extractor reads (#10760).
    pub(crate) fn root_is_vitest_test(&self, root: &str) -> bool {
        self.imports.iter().any(|import| {
            import.local == root
                && import.source == "vitest"
                && !import.namespace
                && matches!(import.imported.as_deref(), Some("test" | "it"))
        })
    }

    /// Whether every import in the file that binds `name` is a named or
    /// default ES/CommonJS import from a relative module (`'..'`, `'./x'`),
    /// and at least one does: the name is then a workspace helper, never an
    /// ambient runner global (#18335). A graph-only re-export spelled `name`
    /// (`export { helper as test } from './h'`) binds nothing here, so it
    /// never counts as that evidence.
    pub(crate) fn name_bound_only_by_relative_import(&self, name: &str) -> bool {
        if self.reexport_names.contains(name) {
            return false;
        }
        let mut bindings = self
            .imports
            .iter()
            .chain(&self.registration_imports)
            .filter(|import| import.local == name)
            .peekable();
        bindings.peek().is_some()
            && bindings.all(|import| {
                !import.namespace
                    && (import.source.starts_with('.') || import.source.starts_with('/'))
            })
    }

    /// Whether `name` is imported only from modules admission does not model
    /// as a test runner (`import { test } from "@japa/runner"`, #21703). A
    /// relative module is a workspace helper, which the caller words itself.
    pub(super) fn name_bound_by_unmodelled_package(&self, name: &str) -> bool {
        let mut bindings = self
            .imports
            .iter()
            .chain(&self.registration_imports)
            .filter(|import| import.local == name)
            .peekable();
        bindings.peek().is_some()
            && bindings.all(|import| {
                classify_source(&import.source, &self.test_dir) == ImportClass::Package
                    && !models_runner_source(&import.source)
            })
    }

    /// Validated runner imports shared by registration disclosure (#10169).
    pub(super) fn runner_declaration_imports(&self) -> impl Iterator<Item = &TypeScriptImport> {
        self.registration_imports
            .iter()
            .filter(|import| self.import_class(import) == ImportClass::Runner)
    }

    fn import_class(&self, import: &TypeScriptImport) -> ImportClass {
        // node-tap's namespace is an assertion package, not a callable test
        // registration. Only its named test export gains runner authority.
        if import.source == "tap" && !import.namespace && import.imported.as_deref() == Some("test")
        {
            return ImportClass::Runner;
        }
        classify_source(&import.source, &self.test_dir)
    }

    pub(super) fn tap_test_member<'a>(
        &self,
        call: &'a oxc_ast::ast::CallExpression<'_>,
    ) -> Option<&'a str> {
        super::tap::test_member_receiver(call)
            .filter(|name| self.tap_test_receivers.contains(*name))
    }

    pub(super) fn binds_tap_test(&self, local: Option<&str>) -> bool {
        self.imports.iter().any(|import| {
            Some(import.local.as_str()) == local
                && import.source == "tap"
                && !import.namespace
                && import.imported.as_deref() == Some("test")
        })
    }
}

/// The names the enclosing scopes of a registration bind, indexed by name.
/// A name is kept per kind of binding: one a file-level declaration makes
/// (exempt from shadowing only when an import supplies the same name) and one
/// any other level makes (always shadows).
#[derive(Default)]
pub(crate) struct RegistrationNames {
    by_name: std::collections::HashMap<String, (bool, bool)>,
}

impl RegistrationNames {
    pub(crate) fn new(bindings: impl Iterator<Item = (String, bool)>) -> Self {
        let mut by_name: std::collections::HashMap<String, (bool, bool)> =
            std::collections::HashMap::new();
        for (name, file_declaration) in bindings {
            let kinds = by_name.entry(name).or_default();
            if file_declaration {
                kinds.1 = true;
            } else {
                kinds.0 = true;
            }
        }
        Self { by_name }
    }

    /// Whether `name` is a local binding that shadows a runner import of the
    /// same name: any non-file binding, or a file-level declaration no
    /// runner import supplies.
    fn binds(&self, name: &str, runner_imports: &[TypeScriptImport]) -> bool {
        self.by_name.get(name).is_some_and(|&(local, file)| {
            local || (file && !runner_imports.iter().any(|import| import.local == name))
        })
    }
}

/// The writes and function-declaration names of one file, computed once.
/// `None` when the masked source is unreadable (parse-width mismatch,
/// `eval`, `with`, `\u` escapes), so nothing qualifies.
struct BindingScan {
    writes: Vec<(String, usize)>,
    functions: Vec<(String, usize)>,
}

impl BindingScan {
    fn of_source(source: &str, source_type: SourceType) -> Option<Self> {
        let code =
            super::tests_extract::byte_preserving_code_mask_for_source_type(source, source_type)
                .filter(|code| !super::tests_extract::file_is_opaque(code))?;
        Some(Self {
            writes: super::tests_extract::strict_identifier_writes(&code),
            functions: super::tests_extract::function_declaration_names(&code),
        })
    }

    /// `name` is written, or re-bound by a function declaration, outside the
    /// declarator spanning `span`.
    fn writes_outside(&self, name: &str, span: oxc_span::Span) -> bool {
        let outside =
            |offset: &usize| (*offset as u32) < span.start || (*offset as u32) >= span.end;
        self.writes
            .iter()
            .any(|(written, offset)| written == name && outside(offset))
            || self
                .functions
                .iter()
                .any(|(declared, offset)| declared == name && outside(offset))
    }
}

/// A declarator initialized by `require("...")` or a member of it.
fn require_declarator(declarator: &oxc_ast::ast::VariableDeclarator<'_>) -> bool {
    let Some(init) = declarator
        .init
        .as_ref()
        .map(Expression::get_inner_expression)
    else {
        return false;
    };
    let call = match init {
        Expression::StaticMemberExpression(member) => &member.object,
        other => other,
    };
    require_string_literal_source(call.get_inner_expression()).is_some()
}

/// The binding names of the declarators of a `var`/`let` declaration whose own
/// bindings the file never writes (RIPR-SPEC-0243 rule 1; pre-ES2015 CommonJS
/// binds `var test = require('tape')`), so each is as immutable as a `const`.
/// Only `require()`-initialized declarators can yield a runner import, so only
/// they are judged; an unrelated written declarator
/// (`var counter = 0, test = require('tape'); counter++`) does not withdraw
/// the runner declarator. A reassignment, update, loop target, wrapped target
/// or block-level function declaration of the name refuses.
fn unwritten_declarator_locals(
    declaration: &oxc_ast::ast::VariableDeclaration<'_>,
    scan: Option<&BindingScan>,
) -> Vec<String> {
    use oxc_ast::ast::VariableDeclarationKind::{Let, Var};
    let Some(scan) = scan else {
        return Vec::new();
    };
    if !matches!(declaration.kind, Var | Let) {
        return Vec::new();
    }
    let mut locals = Vec::new();
    for declarator in declaration
        .declarations
        .iter()
        .filter(|d| require_declarator(d))
    {
        let names = declarator.id.get_binding_identifiers();
        if names
            .iter()
            .all(|id| !scan.writes_outside(id.name.as_str(), declarator.span))
        {
            locals.extend(names.iter().map(|id| id.name.to_string()));
        }
    }
    locals
}

/// A bounded fixture-extension registration: one immutable top-level result
/// of a named Vitest/Playwright test import's `.extend(...)`. Other uses of
/// that imported receiver remain unresolved: they could replace or expose
/// its mutable `extend` member. Arbitrary factory results are never trusted.
fn verified_extended_registrations(
    program: &oxc_ast::ast::Program<'_>,
    imports: &[TypeScriptImport],
) -> Vec<TypeScriptImport> {
    let Some(code) = super::tests_extract::byte_preserving_code_mask_for_source_type(
        program.source_text,
        program.source_type,
    ) else {
        return Vec::new();
    };
    if super::tests_extract::file_is_opaque(&code) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for import in imports.iter().filter(|import| {
        matches!(import.source.as_str(), "vitest" | "@playwright/test")
            && (import.imported.as_deref() == Some("test")
                || (import.source == "vitest" && import.imported.as_deref() == Some("it")))
            && !import.namespace
    }) {
        let mut allowed = Vec::new();
        let mut candidates = Vec::new();
        for statement in &program.body {
            if let Statement::ImportDeclaration(declaration) = statement {
                allowed.push(declaration.span.start as usize..declaration.span.end as usize);
            }
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            if declaration.declare
                || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
            {
                continue;
            }
            for declarator in &declaration.declarations {
                let BindingPattern::BindingIdentifier(local) = &declarator.id else {
                    continue;
                };
                let Some(Expression::CallExpression(call)) = declarator
                    .init
                    .as_ref()
                    .map(Expression::get_inner_expression)
                else {
                    continue;
                };
                let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
                else {
                    continue;
                };
                let Expression::Identifier(receiver) = member.object.get_inner_expression() else {
                    continue;
                };
                if receiver.name.as_str() != import.local
                    || member.property.name != "extend"
                    || call.optional
                    || member.optional
                {
                    continue;
                }
                allowed.push(receiver.span.start as usize..receiver.span.end as usize);
                // Exclude only this declaration's initializing write. A later
                // assignment must not acquire the synthetic import exemption.
                let outside = format!(
                    "{}{}",
                    &code[..declarator.span.start as usize],
                    &code[declarator.span.end as usize..]
                );
                if super::tests_extract::identifier_written_in(&outside, local.name.as_str()) {
                    continue;
                }
                candidates.push(TypeScriptImport {
                    source: import.source.clone(),
                    imported: Some("test".to_string()),
                    local: local.name.to_string(),
                    namespace: false,
                });
            }
        }
        if super::tests_extract::identifier_occurrences(&code, &import.local).all(|at| {
            allowed.iter().any(|range| range.contains(&at))
                // Calling the genuine imported test does not expose its mutable
                // extension method. Other value escapes/member uses stay refused.
                || code[at + import.local.len()..].trim_start().starts_with('(')
        }) {
            result.extend(candidates);
        }
    }
    result
}

/// Top-level aliases of a default-exported runner registration (#18016):
/// `const testX = cond ? test.skip : test;` binds `testX` to the same `test`
/// function the ES default import of `ava`, `tape` or `node:test` provides,
/// so `testX('title', ...)` registers a test. Each initializer is the runner's
/// local, or a conditional of the local and its `.skip`. A literal condition
/// selects its branch (`true ? test.skip : test` is the skip and records
/// nothing). An unresolved condition with a `.skip` branch may skip at run
/// time, so the alias carries its initializer as a registration guard: its
/// tests reach the owner but earn no oracle credit, like an `if` guard
/// (#18016 review). The alias is a single `const`
/// declarator that nothing else writes, and the alias is recorded as one more
/// import of the same runner, so the usual runner-source and shadowing gates
/// still decide the registration. Anything else (a call, `.extend`, a member
/// outside the skip modifier, a `let`) records nothing and stays unrecognized.
fn verified_registration_aliases(
    program: &oxc_ast::ast::Program<'_>,
    context: &TypeScriptAdmissionContext,
) -> Vec<(TypeScriptImport, Option<String>)> {
    let runners: Vec<&TypeScriptImport> = context
        .registration_imports
        .iter()
        .filter(|import| {
            !import.namespace
                && import.imported.as_deref() == Some("default")
                && context.esm_default_locals.contains(&import.local)
                && DEFAULT_TEST_RUNNERS.contains(&import.source.as_str())
        })
        .collect();
    if runners.is_empty() {
        return Vec::new();
    }
    let Some(code) = super::tests_extract::byte_preserving_code_mask_for_source_type(
        program.source_text,
        program.source_type,
    ) else {
        return Vec::new();
    };
    if super::tests_extract::file_is_opaque(&code) {
        return Vec::new();
    }
    // `Some(true)` for the plain runner local, `Some(false)` for its `.skip`.
    fn branch(expression: &Expression<'_>, runner: &str) -> Option<bool> {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => (id.name == runner).then_some(true),
            Expression::StaticMemberExpression(member) => {
                let Expression::Identifier(id) = member.object.get_inner_expression() else {
                    return None;
                };
                (id.name == runner && member.property.name == "skip" && !member.optional)
                    .then_some(false)
            }
            _ => None,
        }
    }
    let mut result = Vec::new();
    for statement in &program.body {
        let Statement::VariableDeclaration(declaration) = statement else {
            continue;
        };
        if declaration.declare
            || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
            || declaration.declarations.len() != 1
        {
            continue;
        }
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(local) = &declarator.id else {
                continue;
            };
            let Some(init) = declarator.init.as_ref() else {
                continue;
            };
            // `Some(None)`: always the plain runner; `Some(Some(guard))`: the
            // plain runner or its skip, chosen at run time.
            let admitted = |runner: &TypeScriptImport| -> Option<Option<String>> {
                match init.get_inner_expression() {
                    Expression::ConditionalExpression(conditional) => {
                        let consequent = branch(&conditional.consequent, &runner.local)?;
                        let alternate = branch(&conditional.alternate, &runner.local)?;
                        match super::oracle::constant_condition_value(
                            conditional.test.get_inner_expression(),
                        ) {
                            Some(true) => consequent.then_some(None),
                            Some(false) => alternate.then_some(None),
                            None if consequent && alternate => Some(None),
                            None if consequent || alternate => Some(Some(
                                program
                                    .source_text
                                    .get(init.span().start as usize..init.span().end as usize)
                                    .unwrap_or("conditional runner alias")
                                    .to_string(),
                            )),
                            None => None,
                        }
                    }
                    other => (branch(other, &runner.local) == Some(true)).then_some(None),
                }
            };
            let Some((runner, guard)) = runners
                .iter()
                .find_map(|runner| admitted(runner).map(|guard| (runner, guard)))
            else {
                continue;
            };
            // Only the declaration itself may write the alias (a textual scan
            // of the rest of the file). A callback parameter, inner `const` or
            // inner function that rebinds the name is not scanned for here:
            // the recorded import goes through the same shadowing gate as any
            // runner import, which refuses a registration the name no longer
            // reaches (pinned by `a_shadowing_binding_of_the_alias_name_...`).
            let outside = format!(
                "{}{}",
                &code[..declarator.span.start as usize],
                &code[declarator.span.end as usize..]
            );
            if super::tests_extract::identifier_written_in(&outside, local.name.as_str()) {
                continue;
            }
            result.push((
                TypeScriptImport {
                    source: runner.source.clone(),
                    imported: Some("default".to_string()),
                    local: local.name.to_string(),
                    namespace: false,
                },
                guard,
            ));
        }
    }
    result
}

/// Registrations picked off a whole-module `require()` namespace
/// (`const runner = require('node:test'); const test = runner.test;`, also
/// `const { test } = runner`) (#10477). The whole-file import extractor owns
/// the source/member/local identity and namespace mutation checks (#10600).
/// Registration additionally restricts how that namespace and local are used:
///
/// * the namespace has exactly one top-level declaration, every other use of it
///   is a `const` pick declared after it (a forward pick, a write, a direct
///   call, an alias, an escape, a tagged or interpolated use refuse all picks);
/// * `.default`, computed, nested, defaulted and rest picks are not read, nor
///   is a member that is not an active registration root (`xit`, `xdescribe`);
/// * the picked local is declared before any use, is never written (wrapped
///   targets, member assignment, update, compound and loop targets included),
///   and is only ever called, optionally through a member chain;
/// * a file that can reach a name without spelling it (`eval`, `with`, an
///   identifier escape such as `\u0072unner`) hides uses from the text scan,
///   so it reads nothing.
///
/// The usual runner-source and shadowing gates still decide whether the
/// resulting import is a known registration.
fn verified_namespace_member_registrations(
    program: &oxc_ast::ast::Program<'_>,
    context: &TypeScriptAdmissionContext,
) -> Vec<TypeScriptImport> {
    use oxc_ast::ast::{BindingPattern, PropertyKey};
    let namespaces: Vec<&TypeScriptImport> = context
        .registration_imports
        .iter()
        .filter(|import| import.imported.as_deref() == Some("default") && import.namespace)
        .collect();
    if namespaces.is_empty() {
        return Vec::new();
    }
    let Some(code) = super::tests_extract::byte_preserving_code_mask_for_source_type(
        program.source_text,
        program.source_type,
    ) else {
        return Vec::new();
    };
    if super::tests_extract::file_is_opaque(&code) {
        return Vec::new();
    }
    // Use the import the whole-file extractor actually emitted. A local with
    // conflicting named imports from the same module has no unique identity.
    let mut named_imports = std::collections::HashMap::new();
    for import in context.imports.iter().filter(|import| !import.namespace) {
        named_imports
            .entry((import.source.as_str(), import.local.as_str()))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(import));
    }
    // Scanned on the first pick only, so a file with no pick scans no writes.
    let writes = std::cell::OnceCell::new();
    let mut result = Vec::new();
    for namespace in namespaces {
        // The one declaration of the namespace.
        let mut declarations = Vec::new();
        for statement in &program.body {
            // `import runner = require('node:test')` declares it too (#16370).
            if let Statement::TSImportEqualsDeclaration(declaration) = statement
                && declaration.id.name.as_str() == namespace.local
            {
                declarations.push((declaration.span.start, declaration.id.span));
                continue;
            }
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id
                    && id.name.as_str() == namespace.local
                {
                    declarations.push((declarator.span.start, id.span));
                }
            }
        }
        let [(declared_at, declared_id)] = declarations.as_slice() else {
            continue;
        };
        let mut allowed: Vec<std::ops::Range<usize>> = Vec::new();
        allowed.push(declared_id.start as usize..declared_id.end as usize);
        let mut picks = Vec::new();
        for statement in &program.body {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            if declaration.declare
                || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
            {
                continue;
            }
            for declarator in &declaration.declarations {
                // A pick before the namespace exists reads it in its dead zone.
                if declarator.span.start <= *declared_at {
                    continue;
                }
                let Some(init) = declarator
                    .init
                    .as_ref()
                    .map(Expression::get_inner_expression)
                else {
                    continue;
                };
                match (&declarator.id, init) {
                    (
                        BindingPattern::BindingIdentifier(local),
                        Expression::StaticMemberExpression(member),
                    ) if !member.optional => {
                        let Expression::Identifier(receiver) = member.object.get_inner_expression()
                        else {
                            continue;
                        };
                        if receiver.name.as_str() == namespace.local {
                            // A member read is a use of the namespace whatever the
                            // member; only an active registration root is picked.
                            allowed.push(receiver.span.start as usize..receiver.span.end as usize);
                            picks.push((local.name.as_str(), declarator.span));
                        }
                    }
                    (BindingPattern::ObjectPattern(pattern), Expression::Identifier(receiver))
                        if receiver.name.as_str() == namespace.local && pattern.rest.is_none() =>
                    {
                        let mut group = Vec::new();
                        let mut key_spans: Vec<std::ops::Range<usize>> = Vec::new();
                        for property in &pattern.properties {
                            let (
                                PropertyKey::StaticIdentifier(key),
                                BindingPattern::BindingIdentifier(local),
                            ) = (&property.key, &property.value)
                            else {
                                group.clear();
                                key_spans.clear();
                                break;
                            };
                            if property.computed {
                                group.clear();
                                key_spans.clear();
                                break;
                            }
                            group.push((local.name.as_str(), declarator.span));
                            // The key names an export; it is not a use of the
                            // namespace even when the namespace is spelled alike.
                            key_spans.push(key.span.start as usize..key.span.end as usize);
                        }
                        if !key_spans.is_empty() {
                            allowed.push(receiver.span.start as usize..receiver.span.end as usize);
                            allowed.append(&mut key_spans);
                            picks.extend(group);
                        }
                    }
                    _ => {}
                }
            }
        }
        if !super::tests_extract::identifier_occurrences(&code, &namespace.local)
            .all(|at| allowed.iter().any(|range| range.contains(&at)))
        {
            continue;
        }
        for (local, span) in picks {
            let Some(import) = named_imports
                .get(&(namespace.source.as_str(), local))
                .copied()
                .flatten()
            else {
                continue;
            };
            if local == namespace.local
                || !import.imported.as_deref().is_some_and(active_runner_member)
            {
                continue;
            }
            let writes = writes.get_or_init(|| FileWrites::scan(&code));
            let only_called = picked_local_is_only_called(&code, writes, local, span);
            // Equivalence control (#10646): the one-scan verdict must equal the
            // per-pick cut-and-rescan it replaced, for every pick any test makes.
            #[cfg(test)]
            assert_eq!(
                only_called,
                picked_local_is_only_called_by_recut(&code, local, span),
                "namespace pick `{local}` diverged from the cut-and-rescan reference"
            );
            if !only_called {
                continue;
            }
            result.push(import.clone());
        }
    }
    result
}

/// A runner member a pick may rename. The extraction guards judge the local
/// spelling, so a renamed inactive member (`runner.xit`, `{ xdescribe: describe }`)
/// would read as an active registration; those, `default` and every name that
/// is not a registration root are not picked.
fn active_runner_member(name: &str) -> bool {
    (TEST_ROOTS.contains(&name) || DESCRIBE_ROOTS.contains(&name)) && !name.starts_with('x')
}

/// Every write the loose and strict scans find in a whole masked file, indexed
/// by name. One scan serves every pick: a pick's own declarator is the only
/// text its verdict excludes, and cutting a balanced declarator out of a
/// statement list never creates or hides a write, so a write counts when its
/// offset lies outside the declarator. (#10646; the per-pick cut-and-rescan
/// reference is kept under test as the equivalence control.)
struct FileWrites {
    offsets: std::collections::HashMap<String, Vec<usize>>,
}

impl FileWrites {
    fn scan(code: &str) -> Self {
        let mut offsets: std::collections::HashMap<String, Vec<usize>> =
            std::collections::HashMap::new();
        for (name, at) in super::tests_extract::identifier_writes(code)
            .into_iter()
            .chain(super::tests_extract::strict_identifier_writes(code))
        {
            offsets.entry(name).or_default().push(at);
        }
        Self { offsets }
    }

    fn written_outside(&self, name: &str, declarator: std::ops::Range<usize>) -> bool {
        self.offsets
            .get(name)
            .is_some_and(|at| at.iter().any(|at| !declarator.contains(at)))
    }
}

/// A picked local is trustworthy as a runner only when its declarator comes
/// first, nothing writes it (strictly: wrapped, update, compound, loop and
/// destructuring targets, or an assignment to one of its members), and every
/// other use calls it, optionally through a member chain (`test.only(...)`).
/// A bare value use could hand it to code that replaces it, so it refuses.
fn picked_local_is_only_called(
    code: &str,
    writes: &FileWrites,
    local: &str,
    declarator: oxc_span::Span,
) -> bool {
    let (start, end) = (declarator.start as usize, declarator.end as usize);
    if writes.written_outside(local, start..end) {
        return false;
    }
    local_uses_are_calls(code, local, declarator)
}

/// Every use of `local` outside its declarator comes after it and calls it.
fn local_uses_are_calls(code: &str, local: &str, declarator: oxc_span::Span) -> bool {
    let (start, end) = (declarator.start as usize, declarator.end as usize);
    super::tests_extract::identifier_occurrences(code, local)
        .filter(|at| !(start..end).contains(at))
        .all(|at| {
            // Declared before any use.
            if at < end {
                return false;
            }
            let before = code[..at].trim_end();
            if before.ends_with("delete") || before.ends_with("typeof") {
                return false;
            }
            let mut rest = &code[at + local.len()..];
            // A member chain: `.only`, `.skip`, `?.x`, `["x"]` (bracket bodies are masked).
            loop {
                let trimmed = rest.trim_start();
                let Some(after_dot) = trimmed
                    .strip_prefix("?.")
                    .or_else(|| trimmed.strip_prefix('.'))
                else {
                    rest = trimmed;
                    break;
                };
                let name_len = after_dot
                    .find(|ch: char| {
                        !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
                    })
                    .unwrap_or(after_dot.len());
                if name_len == 0 {
                    return false;
                }
                rest = &after_dot[name_len..];
            }
            // Called, and the call is not itself an assignment target.
            rest.starts_with('(')
        })
}

/// The pre-#10646 write check: cut the declarator out of the file and rescan
/// the remainder for this one local. Kept only as the equivalence reference.
#[cfg(test)]
fn picked_local_is_only_called_by_recut(
    code: &str,
    local: &str,
    declarator: oxc_span::Span,
) -> bool {
    let (start, end) = (declarator.start as usize, declarator.end as usize);
    let outside = format!("{}{}", &code[..start], &code[end..]);
    let written = super::tests_extract::identifier_written_in(&outside, local)
        || super::tests_extract::identifier_written_strictly(&outside, local);
    !written && local_uses_are_calls(code, local, declarator)
}

/// Visible spellings of top-level re-exports (`export { x } from './y'`),
/// mirroring the `local` name owners.rs records for owner graphs. A re-export
/// binds nothing in this file, so it never makes a registration known; the
/// spelling only blocks the ambient-global fallback for the same name.
fn reexport_spellings(statements: &[Statement<'_>]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for statement in statements {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        if export.declaration.is_some() || export.source.is_none() {
            continue;
        }
        for specifier in &export.specifiers {
            if specifier.export_kind == ImportOrExportKind::Type {
                continue;
            }
            if let Some(exported) = module_export_name_text(&specifier.exported) {
                names.insert(exported);
            }
        }
    }
    names
}

/// Loader identity for the bounded awaited-root import exemption. Mutable
/// loaders and same-spelled helpers cannot establish a callable runner. The
/// ambient `require` syntax contract does not prove runtime module resolution.
pub(super) fn program_require_is_known(
    statements: &[Statement<'_>],
    imports: &[TypeScriptImport],
    block_functions_are_lexical: bool,
) -> bool {
    let mut names = Vec::new();
    super::tests_extract::collect_registration_scope_names(
        statements,
        &mut names,
        block_functions_are_lexical,
    );
    if !names.iter().any(|name| name == "require") {
        return true;
    }
    statements.iter().any(|statement| {
        let Statement::VariableDeclaration(declaration) = statement else {
            return false;
        };
        if declaration.declare
            || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
        {
            return false;
        }
        declaration.declarations.iter().any(|declarator| {
            if !matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == "require") {
                return false;
            }
            let Some(Expression::CallExpression(call)) = &declarator.init else {
                return false;
            };
            matches!(&call.callee, Expression::Identifier(factory) if imports.iter().any(|import|
                node_create_require_import(import) && import.local == factory.name.as_str()))
                && current_module_loader_base(call)
        })
    })
}

/// Named runtime import of Node's createRequire factory.
pub(super) fn node_create_require_import(import: &TypeScriptImport) -> bool {
    matches!(import.source.as_str(), "node:module" | "module")
        && import.imported.as_deref() == Some("createRequire")
}

/// The loader resolves relative paths from the importing file.
pub(super) fn current_module_loader_base(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    matches!(call.arguments.as_slice(), [Argument::StaticMemberExpression(member)]
        if member.property.name == "url"
            && matches!(&member.object, Expression::MetaProperty(meta)
                if meta.meta.name == "import" && meta.property.name == "meta"))
}

/// What a module specifier is, for admission purposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImportClass {
    /// A relative module outside test-support paths.
    Production,
    /// A Node built-in that cannot fail a test by itself.
    NodeBuiltin,
    /// A test runner module (`vitest`, `@jest/globals`, `node:test`, ...).
    Runner,
    /// A relative module under a test-support path.
    TestSupport,
    /// Any other package: an assertion library, a testing utility, or a
    /// dependency RIPR cannot see into.
    Package,
}

/// Runner modules whose default export (and CommonJS `module.exports`) is
/// the `test` registration function itself (#16431).
const DEFAULT_TEST_RUNNERS: &[&str] = &["tape", "ava", "node:test", "test"];

/// Whether admission models `source` (a package name) as a test runner whose
/// registrations it reads: its runner modules, the default-export runners and
/// the `tap` family (#16962; the one list the unrecognised-runner downgrade
/// consults).
pub(super) fn models_runner_source(source: &str) -> bool {
    RUNNER_MODULES.contains(&source)
        || DEFAULT_TEST_RUNNERS.contains(&source)
        || source == "tap"
        || source.starts_with("@tapjs/")
}

const RUNNER_MODULES: &[&str] = &[
    "vitest",
    "@playwright/test",
    "@jest/globals",
    "bun:test",
    "node:test",
    "test",
    "ava",
    "tape",
    "mocha",
    "uvu",
    "ubqtest",
];

/// Node built-ins whose members compute values or perform I/O. `assert`,
/// `test`, `process` and the subprocess module (whose sync calls throw on a failing
/// command) are deliberately absent.
pub(super) const NODE_BUILTINS: &[&str] = &[
    "buffer",
    "crypto",
    "events",
    "fs",
    "fs/promises",
    "os",
    "path",
    "path/posix",
    "path/win32",
    "perf_hooks",
    "querystring",
    "stream",
    "stream/promises",
    "string_decoder",
    "timers",
    "timers/promises",
    "url",
    "util",
    "zlib",
];

/// Whether `source` names a test runner module (vitest, mocha, playwright, …).
pub(crate) fn is_runner_module_source(source: &str) -> bool {
    matches!(classify_source(source, &[]), ImportClass::Runner)
}

/// The modules of Effect itself that a test's registration can name.
fn is_effect_api(source: &str) -> bool {
    matches!(source, "effect" | "effect/Effect" | "effect/Layer")
}

/// The imports of the Effect test adapter and of Effect's own API whose names
/// the file only calls or reads. A name it writes to no longer means what the
/// package exports.
fn effect_imports(
    program: &oxc_ast::ast::Program<'_>,
    imports: &[TypeScriptImport],
) -> Vec<TypeScriptImport> {
    let text = program.source_text;
    let mut code = None;
    let mut kept = Vec::new();
    for statement in &program.body {
        let Statement::ImportDeclaration(declaration) = statement else {
            continue;
        };
        let adapter = super::vitest_reexport::names_effect_adapter(
            text,
            declaration.source.span.end as usize,
        );
        if !adapter && !is_effect_api(&declaration.source.value) {
            continue;
        }
        let Some(code) = code
            .get_or_insert_with(|| super::effect_vitest::registration_use_code(&program.body, text))
            .as_deref()
        else {
            break;
        };
        for specifier in declaration.specifiers.iter().flatten() {
            let local = specifier.local().name.as_str();
            let Some(import) = imports.iter().find(|import| import.local == local) else {
                continue;
            };
            if adapter && local_uses_are_calls(code, local, declaration.span) {
                kept.push(TypeScriptImport {
                    source: EFFECT_ADAPTER.to_string(),
                    ..import.clone()
                });
            } else if !adapter
                && super::effect_vitest::api_root_is_read_only(code, import, declaration.span)
            {
                kept.push(import.clone());
            }
        }
    }
    kept
}

fn classify_source(source: &str, test_dir: &[String]) -> ImportClass {
    if source.starts_with('.') || source.starts_with('/') {
        return if is_test_support_path(&resolve_relative(test_dir, source)) {
            ImportClass::TestSupport
        } else {
            ImportClass::Production
        };
    }
    if RUNNER_MODULES.contains(&source) {
        return ImportClass::Runner;
    }
    if NODE_BUILTINS.contains(&source.strip_prefix("node:").unwrap_or(source)) {
        return ImportClass::NodeBuiltin;
    }
    ImportClass::Package
}

#[cfg(test)]
pub(super) fn classify_for_test(source: &str, test_dir: &[String]) -> &'static str {
    match classify_source(source, test_dir) {
        ImportClass::Production => "production",
        ImportClass::NodeBuiltin => "node_builtin",
        ImportClass::Runner => "runner",
        ImportClass::TestSupport => "test_support",
        ImportClass::Package => "package",
    }
}

/// The locals a file's require() namespaces pick into known registrations,
/// in source order (#10646 regression subject).
#[cfg(test)]
pub(super) fn namespace_pick_locals_for_test(source: &str, file: &Path) -> Vec<String> {
    let allocator = oxc_allocator::Allocator::default();
    let ret = oxc_parser::Parser::new(&allocator, source, super::source_type_for(file)).parse();
    let imports = super::extract_imports_for_test_file(&ret.program.body);
    let context = TypeScriptAdmissionContext::of_program(&ret.program, &imports, file);
    context
        .registration_imports
        .into_iter()
        .filter(|import| !import.namespace && import.source == "node:test")
        .map(|import| import.local)
        .collect()
}

/// Enclosing names collected from describe-like setup (#6889). Used to pin
/// aliased / awaited / peeled suite forms the extractor does not yet turn
/// into tests.
#[cfg(test)]
pub(super) fn enclosing_names_for_test(source: &str, file: &Path) -> BTreeSet<String> {
    let allocator = oxc_allocator::Allocator::default();
    let ret = oxc_parser::Parser::new(&allocator, source, super::source_type_for(file)).parse();
    let imports = super::extract_imports_for_test_file(&ret.program.body);
    TypeScriptAdmissionContext::of_program(&ret.program, &imports, file).enclosing
}

/// The segments of `specifier` resolved against the test file's directory.
fn resolve_relative(test_dir: &[String], specifier: &str) -> Vec<String> {
    let mut segments: Vec<String> = if specifier.starts_with('/') {
        Vec::new()
    } else {
        test_dir.to_vec()
    };
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_string()),
        }
    }
    segments
}

/// A resolved module path any of whose segments reads as test support. A
/// module there may be an assertion helper with any name, and its top level
/// may register hooks. False positives (`latest`, `inspect`) only withhold
/// the established state.
fn is_test_support_path(segments: &[String]) -> bool {
    segments.iter().any(|segment| {
        segment
            .to_ascii_lowercase()
            .split(['.', '-', '_'])
            .any(|token| {
                token.contains("test")
                    || token.contains("spec")
                    || token.contains("helper")
                    || token.contains("fixture")
                    || token.contains("mock")
                    || matches!(
                        token,
                        "support"
                            | "stub"
                            | "stubs"
                            | "fake"
                            | "fakes"
                            | "e2e"
                            | "harness"
                            | "setup"
                    )
            })
    })
}

/// Member names that read as an assertion or a failure. They only ever
/// withhold the established state for a member of a local or computed value
/// (`result.verify()`, `x.should.equal(1)`), never grant it, and are not
/// applied to production imports.
const ASSERTION_LIKE_PREFIXES: &[&str] = &[
    "assert", "check", "ensure", "expect", "fail", "must", "reject", "require", "should", "throw",
    "validate", "verify",
];

fn has_assertion_like_prefix(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    ASSERTION_LIKE_PREFIXES
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
}

/// Global objects whose members compute values and cannot fail a test by
/// themselves, except the members `denied_global_member` lists.
const SAFE_GLOBAL_OBJECTS: &[&str] = &[
    "AbortController",
    "AbortSignal",
    "Array",
    "ArrayBuffer",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "Buffer",
    "DataView",
    "Date",
    "Float32Array",
    "Float64Array",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Intl",
    "JSON",
    "Map",
    "Math",
    "Number",
    "Object",
    "Promise",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "TextDecoder",
    "TextEncoder",
    "URL",
    "URLSearchParams",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakSet",
    "console",
    "performance",
    "process",
];

/// Global functions that compute values or schedule callbacks (which are
/// walked where they are written).
const SAFE_GLOBAL_FUNCTIONS: &[&str] = &[
    "Array",
    "BigInt",
    "Boolean",
    "Date",
    "Number",
    "Object",
    "String",
    "Symbol",
    "clearImmediate",
    "clearInterval",
    "clearTimeout",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "queueMicrotask",
    "setImmediate",
    "setInterval",
    "setTimeout",
    "structuredClone",
];

/// Plain global values.
const SAFE_GLOBAL_VALUES: &[&str] = &["undefined", "NaN", "Infinity"];

/// Members of a safe global that can fail a test: a rejected promise, an
/// assertion, or a process exit.
fn denied_global_member(object: &str, member: &str) -> bool {
    match object {
        // `Promise.any` rejects when every input rejects, or none is given.
        "Promise" => matches!(member, "any" | "reject" | "withResolvers"),
        "console" => member == "assert",
        "process" => matches!(
            member,
            "abort" | "binding" | "dlopen" | "emit" | "exit" | "exitCode" | "kill" | "reallyExit"
        ),
        _ => false,
    }
}

/// `vi.*` / `jest.*` members that build mocks or drive timers. `waitFor`,
/// `waitUntil`, module loaders and every other member are absent.
const RUNNER_OBJECT_SAFE_MEMBERS: &[&str] = &[
    "advanceTimersByTime",
    "advanceTimersByTimeAsync",
    "advanceTimersToNextTimer",
    "clearAllMocks",
    "clearAllTimers",
    "doMock",
    "doUnmock",
    "fn",
    "getTimerCount",
    "hoisted",
    "isMockFunction",
    "mock",
    "mocked",
    "resetAllMocks",
    "resetModules",
    "restoreAllMocks",
    "runAllTicks",
    "runAllTimers",
    "runAllTimersAsync",
    "runOnlyPendingTimers",
    "runOnlyPendingTimersAsync",
    "setSystemTime",
    "spyOn",
    "stubEnv",
    "stubGlobal",
    "unmock",
    "unstubAllEnvs",
    "unstubAllGlobals",
    "useFakeTimers",
    "useRealTimers",
];

/// `node:test` `mock` members that build mocks.
const NODE_MOCK_SAFE_MEMBERS: &[&str] =
    &["fn", "getter", "method", "reset", "restoreAll", "setter"];

/// Hook registrations. Their callbacks are walked like any other callback.
const HOOKS: &[&str] = &[
    "after",
    "afterAll",
    "afterEach",
    "before",
    "beforeAll",
    "beforeEach",
];

const TEST_ROOTS: &[&str] = &[
    "bench", "fit", "it", "specify", "test", "xit", "xspecify", "xtest",
];
const DESCRIBE_ROOTS: &[&str] = &[
    "context",
    "describe",
    "fdescribe",
    "suite",
    "xcontext",
    "xdescribe",
    "xsuite",
];

/// Registration modifiers that keep a member chain a registration
/// (`it.only`, `describe.skip`). `extend`, hook members (`test.beforeEach`)
/// and anything unknown are not.
const REGISTRATION_MODIFIERS: &[&str] = &[
    "concurrent",
    "failing",
    "fails",
    "only",
    "sequential",
    "serial",
    "skip",
    "todo",
];

/// Modifiers that take arguments and return the registration function
/// (`test.each(table)('name', fn)`, `test.skipIf(cond)(...)`).
const REGISTRATION_FACTORIES: &[&str] = &["each", "for", "runIf", "skipIf"];

/// Members a test callback's context parameter may use without asserting:
/// `node:test`'s `t.diagnostic` / `t.mock.fn`, mocha's `this.timeout`.
const CONTEXT_SAFE_MEMBERS: &[&str] = &[
    "diagnostic",
    "mock.fn",
    "mock.getter",
    "mock.method",
    "mock.setter",
    "retries",
    "slow",
    "timeout",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegistrationKind {
    Test,
    Describe,
}

/// A registration callee's root, its factory call (`.each(table)`) and the
/// member it reaches through.
type RegistrationShape<'a, 'b> = (
    &'b Expression<'a>,
    Option<(&'b str, &'b [Argument<'a>])>,
    RootMember,
);

/// The member of the root a registration callee reaches through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RootMember {
    /// The root itself, optionally with modifiers (`test(..)`, `it.only(..)`).
    None,
    /// Playwright's `test.describe(...)`, a suite.
    PlaywrightDescribe,
    /// `runner.test(...)` / `runner.it(...)` with no modifier: a test only
    /// when `runner` is `node:test`'s default export (#20187).
    NodeTestMember,
}

/// The root, factory call and Playwright-suite flag of a registration callee,
/// or `None` when the callee is not a registration chain.
fn registration_shape<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
) -> Option<RegistrationShape<'a, 'b>> {
    // Playwright's `test.describe(...)`: a suite spelled as a member of the
    // `test` root rather than as a `describe` root of its own.
    let mut member = RootMember::None;
    let (root, factory) = match call.callee.get_inner_expression() {
        // `test.each(table)(...)`, `test.skipIf(cond)(...)`.
        Expression::CallExpression(factory) => {
            let (root, segments) = static_chain(factory.callee.get_inner_expression())?;
            let (last, modifiers) = segments.split_last()?;
            if !REGISTRATION_FACTORIES.contains(last)
                || !modifiers
                    .iter()
                    .all(|segment| REGISTRATION_MODIFIERS.contains(segment))
            {
                return None;
            }
            (root, Some((*last, factory.arguments.as_slice())))
        }
        Expression::Identifier(_) => (call.callee.get_inner_expression(), None),
        other => {
            let (root, segments) = static_chain(other)?;
            let modifiers = match segments.split_first() {
                Some((&"describe", rest)) => {
                    member = RootMember::PlaywrightDescribe;
                    rest
                }
                // `node:test`'s `t.test(...)` / `t.it(...)`, bare only.
                Some((&("test" | "it"), [])) => {
                    member = RootMember::NodeTestMember;
                    &[][..]
                }
                _ => &segments[..],
            };
            if !modifiers.iter().all(|segment| {
                REGISTRATION_MODIFIERS.contains(segment)
                    || (member == RootMember::PlaywrightDescribe && *segment == "parallel")
            }) {
                return None;
            }
            (root, None)
        }
    };
    Some((root, factory, member))
}

/// A recognized `test`/`describe` registration call.
struct Registration<'a, 'b> {
    kind: RegistrationKind,
    /// Arguments of a factory in the callee (`.each(table)`, `.skipIf(c)`).
    factory_args: &'b [Argument<'a>],
    /// The factory is `.each` / `.for`, so callback parameters take rows.
    table: bool,
}

/// How a name bound inside a scanned function is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    /// A declaration: its initializer or body is walked where it is written.
    Local,
    /// A function parameter: its value comes from the caller, so calling it
    /// directly (`reject(err)`, `fn(x)`) is assertion-like.
    Param,
    /// A test callback's context parameter (`done`, AVA / `node:test` `t`):
    /// only a bare `done()` and `CONTEXT_SAFE_MEMBERS` are inert.
    Context,
}

enum Name<'c> {
    Bound(Bound),
    Helper,
    Import(&'c TypeScriptImport),
    Enclosing,
    Global,
}

/// Bounds the recursive walk; anything deeper is not established.
const MAX_DEPTH: usize = 256;

/// Walks a test callback, or the file's setup, looking for anything
/// assertion-like.
struct Scan<'c> {
    context: &'c TypeScriptAdmissionContext,
    scopes: Vec<BTreeMap<String, Bound>>,
    /// Scanning a test callback (a nested registration then fails the test)
    /// rather than setup (where other tests' callbacks are skipped).
    in_test: bool,
    /// Set while dispatching a statement that sits directly in the program
    /// body, so `setup_variables` knows its `require()` bindings are file
    /// imports (see `extract_imports_from_statements`).
    program_statement: bool,
    depth: usize,
    assertion_like: bool,
}

impl<'c> Scan<'c> {
    fn new(context: &'c TypeScriptAdmissionContext, in_test: bool) -> Self {
        Self {
            context,
            scopes: Vec::new(),
            in_test,
            program_statement: false,
            depth: 0,
            assertion_like: false,
        }
    }

    fn flag(&mut self) {
        self.assertion_like = true;
    }

    fn resolve(&self, name: &str) -> Name<'c> {
        if let Some(bound) = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
        {
            return Name::Bound(bound);
        }
        if self.context.helpers.contains(name) {
            return Name::Helper;
        }
        // A describe/loop parameter shadows an import of the same name
        // (`describe.each([[1]])('d', (checkout) => ...)`). File-level
        // `require()` bindings stay imports: they are omitted from
        // `enclosing` so a production owner used as a callee stays inert
        // (#6889).
        if self.context.enclosing.contains(name) {
            return Name::Enclosing;
        }
        if let Some(import) = self
            .context
            .imports
            .iter()
            .find(|import| import.local == name)
        {
            return Name::Import(import);
        }
        Name::Global
    }

    // ---- registrations -------------------------------------------------

    /// Which registration `call` is, if its callee is an unshadowed runner
    /// `test`/`it`/`describe` chain, with the arguments of any factory call
    /// in the callee (`.each(table)`).
    fn registration<'a, 'b>(
        &self,
        call: &'b oxc_ast::ast::CallExpression<'a>,
    ) -> Option<Registration<'a, 'b>> {
        if let Some((root, _)) =
            super::effect_vitest::registration(call, &self.context.effect_imports)
            && matches!(self.resolve(root), Name::Import(_))
        {
            return Some(Registration {
                kind: RegistrationKind::Test,
                factory_args: &[],
                table: false,
            });
        }
        if let Some(root) = self.context.tap_test_member(call) {
            return matches!(self.resolve(root), Name::Import(_)).then_some(Registration {
                kind: RegistrationKind::Test,
                factory_args: &[],
                table: false,
            });
        }
        let (root, factory, member) = registration_shape(call)?;
        let Expression::Identifier(root) = root else {
            return None;
        };
        let kind = match self.resolve(root.name.as_str()) {
            Name::Global if member != RootMember::NodeTestMember => {
                registration_kind(root.name.as_str())?
            }
            // `t.test(...)` registers a test only on `node:test`'s default
            // export, `require('node:test')` or `import t from 'node:test'`.
            Name::Import(import) if member == RootMember::NodeTestMember => (import.source
                == "node:test"
                && matches!(import.imported.as_deref(), Some("default") | None))
            .then_some(RegistrationKind::Test)?,
            Name::Import(import) if self.context.import_class(import) == ImportClass::Runner => {
                if import.namespace
                    && self
                        .context
                        .effect_imports
                        .iter()
                        .any(|effect| effect.local == import.local)
                {
                    return None;
                }
                // tap.test has no Jest-style .only/.each registration API.
                if import.source == "tap"
                    && !matches!(
                        call.callee.get_inner_expression(),
                        Expression::Identifier(_)
                    )
                {
                    return None;
                }
                match import.imported.as_deref() {
                    // `import test from 'ava'` / `'node:test'` / `'tape'`.
                    Some("default") | None => RegistrationKind::Test,
                    Some(imported) => registration_kind(imported)?,
                }
            }
            _ => return None,
        };
        let kind = if member == RootMember::PlaywrightDescribe {
            (kind == RegistrationKind::Test).then_some(RegistrationKind::Describe)?
        } else {
            kind
        };
        let (factory_args, table) = match factory {
            Some((name, arguments)) => (arguments, matches!(name, "each" | "for")),
            None => (&[][..], false),
        };
        Some(Registration {
            kind,
            factory_args,
            table,
        })
    }

    /// The test registered by `call`: its root must be a runner registration,
    /// its non-callback arguments (title, options, `.each` table) are values,
    /// and its callback is walked with its parameters bound.
    fn test_registration(&mut self, call: &oxc_ast::ast::CallExpression<'_>) {
        let Some(Registration {
            kind: RegistrationKind::Test,
            factory_args,
            table,
        }) = self.registration(call)
        else {
            // A custom registration (`const it = base.extend({...})`) runs
            // fixtures RIPR cannot see.
            self.flag();
            return;
        };
        self.arguments(factory_args);
        let callback_index = super::tests_extract::declaration_callback_index(call);
        for (index, argument) in call.arguments.iter().enumerate() {
            if index != callback_index {
                self.argument(argument);
            }
        }
        let width = if table {
            table_row_width(factory_args)
        } else {
            Some(0)
        };
        match call.arguments.get(callback_index) {
            Some(Argument::ArrowFunctionExpression(arrow)) => {
                self.test_callback(&arrow.params, &arrow.body.statements, width);
            }
            Some(Argument::FunctionExpression(function)) => match &function.body {
                Some(body) => self.test_callback(&function.params, &body.statements, width),
                None => self.flag(),
            },
            _ => self.flag(),
        }
    }

    /// `width` is how many leading parameters are table data (`Some(0)` for
    /// an ordinary test, `None` when an `.each` table's row width is not
    /// literal: then only the last parameter is treated as a possible `done`).
    fn test_callback(
        &mut self,
        params: &FormalParameters<'_>,
        statements: &[Statement<'_>],
        width: Option<usize>,
    ) {
        let count = params.items.len();
        let data = width.unwrap_or(count.saturating_sub(1));
        let mut scope = BTreeMap::new();
        for (index, param) in params.items.iter().enumerate() {
            let bound = if index < data {
                Bound::Param
            } else {
                Bound::Context
            };
            match (&param.pattern, bound) {
                (BindingPattern::BindingIdentifier(identifier), _) => {
                    scope.insert(identifier.name.to_string(), bound);
                }
                // A destructured context (`({ expect, task }) =>`) can pull
                // Vitest fixtures, including custom ones that assert.
                (_, Bound::Context) => {
                    self.flag();
                    return;
                }
                (pattern, _) => {
                    let mut names = Vec::new();
                    pattern_names(pattern, &mut names);
                    scope.extend(names.into_iter().map(|name| (name, Bound::Param)));
                }
            }
        }
        if params.rest.is_some() {
            self.flag();
            return;
        }
        self.push_function_scope(scope, statements);
        self.parameter_defaults(params);
        self.statements(statements);
        self.scopes.pop();
    }

    // ---- setup ---------------------------------------------------------

    /// The program body: setup statements, marking which declarations
    /// `extract_imports_from_statements` reads as file imports.
    fn setup_program(&mut self, statements: &[Statement<'_>]) {
        // A name bound by two different imports (`var` redeclaration, or an
        // `import` plus a `require`) resolves to whichever entry is found
        // first, while its runtime value depends on execution order.
        if has_conflicting_import_binding(&self.context.imports) {
            self.flag();
            return;
        }
        for statement in statements {
            if self.assertion_like {
                return;
            }
            self.program_statement = matches!(statement, Statement::VariableDeclaration(_));
            self.setup_statement(statement);
            self.program_statement = false;
        }
    }

    /// File-level and `describe`-level statements. Their declarations are
    /// the context's helpers and enclosing names, so no scope is pushed;
    /// helper bodies run only when called and are judged where referenced.
    fn setup_statements(&mut self, statements: &[Statement<'_>]) {
        for statement in statements {
            if self.assertion_like {
                return;
            }
            self.setup_statement(statement);
        }
    }

    fn setup_statement(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::ImportDeclaration(import) => {
                if import.import_kind == ImportOrExportKind::Type {
                    return;
                }
                // A side-effect import runs a module RIPR cannot see; a
                // test-support module's top level can register hooks.
                if import
                    .specifiers
                    .as_ref()
                    .is_none_or(|specifiers| specifiers.is_empty())
                    || classify_source(import.source.value.as_str(), &self.context.test_dir)
                        == ImportClass::TestSupport
                {
                    self.flag();
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                if let Some(source) = &export.source
                    && classify_source(source.value.as_str(), &self.context.test_dir)
                        != ImportClass::Production
                {
                    self.flag();
                }
                if let Some(declaration) = &export.declaration {
                    self.setup_declaration(declaration);
                }
            }
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(_)
                | ExportDefaultDeclarationKind::TSInterfaceDeclaration(_) => {}
                ExportDefaultDeclarationKind::ClassDeclaration(class) => self.setup_class(class),
                other => match other.as_expression() {
                    Some(expression) => self.expr(expression),
                    None => self.flag(),
                },
            },
            Statement::ExportAllDeclaration(_)
            | Statement::TSExportAssignment(_)
            | Statement::TSNamespaceExportDeclaration(_)
            | Statement::WithStatement(_)
            | Statement::ThrowStatement(_) => self.flag(),
            Statement::ExpressionStatement(statement) => {
                self.setup_expression_statement(&statement.expression);
            }
            Statement::BlockStatement(block) => self.setup_statements(&block.body),
            Statement::IfStatement(statement) => {
                self.expr(&statement.test);
                self.setup_statement(&statement.consequent);
                if let Some(alternate) = &statement.alternate {
                    self.setup_statement(alternate);
                }
            }
            Statement::ForStatement(statement) => {
                match &statement.init {
                    Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) => {
                        self.setup_variables(declaration);
                    }
                    Some(init) => {
                        if let Some(expression) = init.as_expression() {
                            self.expr(expression);
                        }
                    }
                    None => {}
                }
                self.opt_expr(statement.test.as_ref());
                self.opt_expr(statement.update.as_ref());
                self.setup_statement(&statement.body);
            }
            Statement::ForInStatement(statement) => {
                self.setup_for_left(&statement.left);
                self.expr(&statement.right);
                self.setup_statement(&statement.body);
            }
            Statement::ForOfStatement(statement) => {
                self.setup_for_left(&statement.left);
                self.expr(&statement.right);
                self.setup_statement(&statement.body);
            }
            Statement::WhileStatement(statement) => {
                self.expr(&statement.test);
                self.setup_statement(&statement.body);
            }
            Statement::DoWhileStatement(statement) => {
                self.setup_statement(&statement.body);
                self.expr(&statement.test);
            }
            Statement::TryStatement(statement) => {
                self.setup_statements(&statement.block.body);
                if let Some(handler) = &statement.handler {
                    self.setup_statements(&handler.body.body);
                }
                if let Some(finalizer) = &statement.finalizer {
                    self.setup_statements(&finalizer.body);
                }
            }
            Statement::LabeledStatement(statement) => self.setup_statement(&statement.body),
            Statement::SwitchStatement(statement) => {
                self.expr(&statement.discriminant);
                for case in &statement.cases {
                    self.opt_expr(case.test.as_ref());
                    self.setup_statements(&case.consequent);
                }
            }
            Statement::ReturnStatement(statement) => self.opt_expr(statement.argument.as_ref()),
            Statement::EmptyStatement(_)
            | Statement::DebuggerStatement(_)
            | Statement::BreakStatement(_)
            | Statement::ContinueStatement(_) => {}
            other => match other.as_declaration() {
                Some(declaration) => self.setup_declaration(declaration),
                None => self.flag(),
            },
        }
    }

    fn setup_declaration(&mut self, declaration: &Declaration<'_>) {
        match declaration {
            Declaration::VariableDeclaration(declaration) => self.setup_variables(declaration),
            Declaration::FunctionDeclaration(_)
            | Declaration::TSTypeAliasDeclaration(_)
            | Declaration::TSInterfaceDeclaration(_) => {}
            Declaration::ClassDeclaration(class) => self.setup_class(class),
            Declaration::TSEnumDeclaration(declaration) => {
                for member in &declaration.body.members {
                    self.opt_expr(member.initializer.as_ref());
                }
            }
            Declaration::TSModuleDeclaration(declaration) if declaration.declare => {}
            Declaration::TSGlobalDeclaration(_) => {}
            Declaration::TSModuleDeclaration(_) | Declaration::TSImportEqualsDeclaration(_) => {
                self.flag();
            }
        }
    }

    fn setup_variables(&mut self, declaration: &VariableDeclaration<'_>) {
        let program_statement = std::mem::take(&mut self.program_statement);
        for declarator in &declaration.declarations {
            self.pattern(&declarator.id);
            let Some(init) = &declarator.init else {
                continue;
            };
            // A function body runs only when called, but a class
            // expression's heritage, decorators, computed keys, static
            // blocks and static fields run when the binding is created.
            if let Expression::ClassExpression(class) = init.get_inner_expression() {
                self.setup_class(class);
                continue;
            }
            if is_function_like(init) {
                continue;
            }
            if let Some(source) = require_source(init) {
                // A test-support module's top level can register hooks, as its
                // `import` can. A package or runner bound by a program-level
                // `require` is a file import, judged where its members are
                // used; bound anywhere else it is an enclosing name whose
                // members read as inert, so it is flagged here. Production
                // and Node built-in modules are inert receivers.
                match classify_source(source, &self.context.test_dir) {
                    ImportClass::TestSupport => self.flag(),
                    ImportClass::Package | ImportClass::Runner
                        if !(program_statement && require_is_file_import(&declarator.id, init)) =>
                    {
                        self.flag();
                    }
                    _ => {}
                }
                continue;
            }
            self.expr(init);
        }
    }

    fn setup_for_left(&mut self, left: &oxc_ast::ast::ForStatementLeft<'_>) {
        match left {
            oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    self.pattern(&declarator.id);
                }
            }
            other => match other.as_assignment_target() {
                Some(target) => self.assignment_target(target),
                None => self.flag(),
            },
        }
    }

    /// A setup-level class runs its decorators, `extends` clause, computed
    /// keys, static blocks and static field initializers when declared.
    fn setup_class(&mut self, class: &Class<'_>) {
        if !class.decorators.is_empty() {
            self.flag();
            return;
        }
        self.opt_expr(class.super_class.as_ref());
        for element in &class.body.body {
            match element {
                ClassElement::StaticBlock(_) => self.flag(),
                ClassElement::MethodDefinition(method) => {
                    if !method.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&method.key, method.computed);
                }
                ClassElement::PropertyDefinition(property) => {
                    if !property.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&property.key, property.computed);
                    if property.r#static {
                        self.opt_expr(property.value.as_ref());
                    }
                }
                ClassElement::AccessorProperty(property) => {
                    if !property.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&property.key, property.computed);
                    if property.r#static {
                        self.opt_expr(property.value.as_ref());
                    }
                }
                ClassElement::TSIndexSignature(_) => {}
            }
        }
    }

    /// A setup-level expression statement: a `describe` callback is more
    /// setup, a test callback is another test (only its title, options and
    /// table run now), and anything else (a hook, `expect.extend(...)`,
    /// `vi.mock(...)`) is walked as code that runs for every test.
    fn setup_expression_statement(&mut self, expression: &Expression<'_>) {
        let Expression::CallExpression(call) = expression.get_inner_expression() else {
            self.expr(expression);
            return;
        };
        match self.registration(call) {
            Some(registration) => self.setup_registration(call, &registration),
            None => {
                // `cases.forEach((c) => { it(c.name, ...) })` registers tests
                // from a callback; its body is setup too.
                if let Some((params, body)) = for_each_callback(call) {
                    self.expr(&call.callee);
                    // Parameter defaults run before the body on each call.
                    self.parameter_defaults(params);
                    self.setup_statements(body);
                } else {
                    self.call(call);
                }
            }
        }
    }

    /// A registration met while scanning setup: a `describe` callback is
    /// more setup; of another test only its title, options and table run
    /// now.
    fn setup_registration(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'_>,
        registration: &Registration<'_, '_>,
    ) {
        self.arguments(registration.factory_args);
        for argument in &call.arguments {
            match (registration.kind, argument) {
                (RegistrationKind::Describe, Argument::ArrowFunctionExpression(arrow)) => {
                    self.parameter_defaults(&arrow.params);
                    self.setup_statements(&arrow.body.statements);
                }
                (RegistrationKind::Describe, Argument::FunctionExpression(function)) => {
                    self.parameter_defaults(&function.params);
                    if let Some(body) = &function.body {
                        self.setup_statements(&body.statements);
                    }
                }
                (RegistrationKind::Test, Argument::ArrowFunctionExpression(arrow)) => {
                    self.sibling_test_enclosing_writes(&arrow.params, &arrow.body.statements);
                }
                (RegistrationKind::Test, Argument::FunctionExpression(function)) => {
                    if let Some(body) = &function.body {
                        self.sibling_test_enclosing_writes(&function.params, &body.statements);
                    }
                }
                (_, other) => self.argument(other),
            }
        }
    }

    // ---- scopes --------------------------------------------------------

    /// Push a function scope: `params` plus every `var` in the body and the
    /// body's own lexical declarations.
    fn push_function_scope(
        &mut self,
        mut scope: BTreeMap<String, Bound>,
        statements: &[Statement<'_>],
    ) {
        let mut names = Vec::new();
        var_names(statements, &mut names);
        lexical_names(statements, &mut names);
        for name in names {
            scope.entry(name).or_insert(Bound::Local);
        }
        self.scopes.push(scope);
    }

    fn push_block_scope(&mut self, statements: &[Statement<'_>]) {
        let mut names = Vec::new();
        lexical_names(statements, &mut names);
        self.scopes
            .push(names.into_iter().map(|name| (name, Bound::Local)).collect());
    }

    fn function(&mut self, params: &FormalParameters<'_>, statements: &[Statement<'_>]) {
        self.function_with_params(params, statements, Bound::Param);
    }

    /// Promise `then` / thenable callbacks: every parameter can reject the
    /// awaited test, including after aliasing (`const r = rej; r(err)`).
    fn thenable_value(&mut self, expression: &Expression<'_>) {
        match expression.get_inner_expression() {
            Expression::ArrowFunctionExpression(arrow) => {
                self.function_with_params(&arrow.params, &arrow.body.statements, Bound::Context);
            }
            Expression::FunctionExpression(function) => {
                if let Some(body) = &function.body {
                    self.function_with_params(&function.params, &body.statements, Bound::Context);
                }
            }
            other => self.expr(other),
        }
    }

    fn function_with_params(
        &mut self,
        params: &FormalParameters<'_>,
        statements: &[Statement<'_>],
        bound: Bound,
    ) {
        let mut names = Vec::new();
        for param in &params.items {
            pattern_names(&param.pattern, &mut names);
        }
        if let Some(rest) = &params.rest {
            pattern_names(&rest.rest.argument, &mut names);
        }
        let scope = names.into_iter().map(|name| (name, bound)).collect();
        self.push_function_scope(scope, statements);
        self.parameter_defaults(params);
        self.statements(statements);
        self.scopes.pop();
    }

    /// A sibling test that writes an enclosing name can install a helper the
    /// current test then calls as a receiver (`shared.add(...)`). Hook writes
    /// are scanned as setup; only another test's assignment is the gap (#6889).
    fn sibling_test_enclosing_writes(
        &mut self,
        params: &FormalParameters<'_>,
        statements: &[Statement<'_>],
    ) {
        let mut names = Vec::new();
        for param in &params.items {
            pattern_names(&param.pattern, &mut names);
        }
        if let Some(rest) = &params.rest {
            pattern_names(&rest.rest.argument, &mut names);
        }
        let scope = names.into_iter().map(|name| (name, Bound::Local)).collect();
        self.push_function_scope(scope, statements);
        self.enclosing_writes_in_statements(statements);
        self.scopes.pop();
    }

    fn enclosing_writes_in_statements(&mut self, statements: &[Statement<'_>]) {
        for statement in statements {
            if self.assertion_like {
                return;
            }
            self.enclosing_writes_in_statement(statement);
        }
    }

    fn enclosing_writes_in_statement(&mut self, statement: &Statement<'_>) {
        if self.assertion_like {
            return;
        }
        match statement {
            Statement::BlockStatement(block) => self.enclosing_writes_in_statements(&block.body),
            Statement::ExpressionStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.expression);
            }
            Statement::IfStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.test);
                self.enclosing_writes_in_statement(&statement.consequent);
                if let Some(alternate) = &statement.alternate {
                    self.enclosing_writes_in_statement(alternate);
                }
            }
            Statement::ForStatement(statement) => {
                if let Some(init) = &statement.init
                    && let Some(expression) = init.as_expression()
                {
                    self.enclosing_writes_in_expr(expression);
                }
                self.opt_enclosing_writes_in_expr(statement.test.as_ref());
                self.opt_enclosing_writes_in_expr(statement.update.as_ref());
                self.enclosing_writes_in_statement(&statement.body);
            }
            Statement::ForInStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.right);
                self.enclosing_writes_in_statement(&statement.body);
            }
            Statement::ForOfStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.right);
                self.enclosing_writes_in_statement(&statement.body);
            }
            Statement::WhileStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.test);
                self.enclosing_writes_in_statement(&statement.body);
            }
            Statement::DoWhileStatement(statement) => {
                self.enclosing_writes_in_statement(&statement.body);
                self.enclosing_writes_in_expr(&statement.test);
            }
            Statement::ReturnStatement(statement) => {
                self.opt_enclosing_writes_in_expr(statement.argument.as_ref());
            }
            Statement::LabeledStatement(statement) => {
                self.enclosing_writes_in_statement(&statement.body);
            }
            Statement::TryStatement(statement) => {
                self.enclosing_writes_in_statements(&statement.block.body);
                if let Some(handler) = &statement.handler {
                    self.enclosing_writes_in_statements(&handler.body.body);
                }
                if let Some(finalizer) = &statement.finalizer {
                    self.enclosing_writes_in_statements(&finalizer.body);
                }
            }
            Statement::SwitchStatement(statement) => {
                self.enclosing_writes_in_expr(&statement.discriminant);
                for case in &statement.cases {
                    self.opt_enclosing_writes_in_expr(case.test.as_ref());
                    self.enclosing_writes_in_statements(&case.consequent);
                }
            }
            other => {
                if let Some(Declaration::VariableDeclaration(declaration)) = other.as_declaration()
                {
                    for declarator in &declaration.declarations {
                        self.opt_enclosing_writes_in_expr(declarator.init.as_ref());
                    }
                }
            }
        }
    }

    fn opt_enclosing_writes_in_expr(&mut self, expression: Option<&Expression<'_>>) {
        if let Some(expression) = expression {
            self.enclosing_writes_in_expr(expression);
        }
    }

    fn enclosing_writes_in_expr(&mut self, expression: &Expression<'_>) {
        if self.assertion_like {
            return;
        }
        match expression.get_inner_expression() {
            Expression::AssignmentExpression(assignment) => {
                if let Some(id) = assignment_target_identifier(&assignment.left)
                    && matches!(self.resolve(id), Name::Enclosing)
                {
                    self.flag();
                    return;
                }
                self.enclosing_writes_in_expr(&assignment.right);
            }
            Expression::SequenceExpression(sequence) => {
                for expression in &sequence.expressions {
                    self.enclosing_writes_in_expr(expression);
                }
            }
            Expression::ConditionalExpression(conditional) => {
                self.enclosing_writes_in_expr(&conditional.test);
                self.enclosing_writes_in_expr(&conditional.consequent);
                self.enclosing_writes_in_expr(&conditional.alternate);
            }
            Expression::AwaitExpression(awaited) => {
                self.enclosing_writes_in_expr(&awaited.argument)
            }
            Expression::ParenthesizedExpression(inner) => {
                self.enclosing_writes_in_expr(&inner.expression);
            }
            Expression::CallExpression(call) => {
                for argument in &call.arguments {
                    if let Some(expression) = argument.as_expression() {
                        self.enclosing_writes_in_expr(expression);
                    }
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                self.enclosing_writes_in_statements(&arrow.body.statements);
            }
            Expression::FunctionExpression(function) => {
                if let Some(body) = &function.body {
                    self.enclosing_writes_in_statements(&body.statements);
                }
            }
            _ => {}
        }
    }

    fn parameter_defaults(&mut self, params: &FormalParameters<'_>) {
        for param in &params.items {
            if !param.decorators.is_empty() {
                self.flag();
            }
            self.pattern(&param.pattern);
            if let Some(initializer) = &param.initializer {
                self.expr(initializer);
            }
        }
        if let Some(rest) = &params.rest {
            self.pattern(&rest.rest.argument);
        }
    }

    // ---- statements ----------------------------------------------------

    fn statements(&mut self, statements: &[Statement<'_>]) {
        for statement in statements {
            if self.assertion_like {
                return;
            }
            self.statement(statement);
        }
    }

    fn block(&mut self, statements: &[Statement<'_>]) {
        self.push_block_scope(statements);
        self.statements(statements);
        self.scopes.pop();
    }

    fn statement(&mut self, statement: &Statement<'_>) {
        if self.assertion_like {
            return;
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.flag();
        } else {
            self.statement_inner(statement);
        }
        self.depth -= 1;
    }

    fn statement_inner(&mut self, statement: &Statement<'_>) {
        match statement {
            // A `throw` fails the test exactly like an assertion.
            Statement::ThrowStatement(_) | Statement::WithStatement(_) => self.flag(),
            Statement::BlockStatement(block) => self.block(&block.body),
            Statement::ExpressionStatement(statement) => self.expr(&statement.expression),
            Statement::IfStatement(statement) => {
                self.expr(&statement.test);
                self.statement(&statement.consequent);
                if let Some(alternate) = &statement.alternate {
                    self.statement(alternate);
                }
            }
            Statement::ForStatement(statement) => {
                let mut names = Vec::new();
                // `var` is function-scoped and already bound by the enclosing
                // function scope; only `let`/`const` belong to the loop scope.
                if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                    &statement.init
                    && declaration.kind != oxc_ast::ast::VariableDeclarationKind::Var
                {
                    declaration_names(declaration, &mut names);
                }
                self.scopes
                    .push(names.into_iter().map(|name| (name, Bound::Local)).collect());
                match &statement.init {
                    Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) => {
                        self.variables(declaration);
                    }
                    Some(init) => {
                        if let Some(expression) = init.as_expression() {
                            self.expr(expression);
                        }
                    }
                    None => {}
                }
                self.opt_expr(statement.test.as_ref());
                self.opt_expr(statement.update.as_ref());
                self.statement(&statement.body);
                self.scopes.pop();
            }
            Statement::ForInStatement(statement) => {
                self.for_each_loop(&statement.left, &statement.right, &statement.body);
            }
            Statement::ForOfStatement(statement) => {
                self.for_each_loop(&statement.left, &statement.right, &statement.body);
            }
            Statement::WhileStatement(statement) => {
                self.expr(&statement.test);
                self.statement(&statement.body);
            }
            Statement::DoWhileStatement(statement) => {
                self.statement(&statement.body);
                self.expr(&statement.test);
            }
            Statement::ReturnStatement(statement) => self.opt_expr(statement.argument.as_ref()),
            Statement::LabeledStatement(statement) => self.statement(&statement.body),
            Statement::SwitchStatement(statement) => {
                self.expr(&statement.discriminant);
                let mut names = Vec::new();
                for case in &statement.cases {
                    lexical_names(&case.consequent, &mut names);
                }
                self.scopes
                    .push(names.into_iter().map(|name| (name, Bound::Local)).collect());
                for case in &statement.cases {
                    self.opt_expr(case.test.as_ref());
                    self.statements(&case.consequent);
                }
                self.scopes.pop();
            }
            Statement::TryStatement(statement) => {
                self.block(&statement.block.body);
                if let Some(handler) = &statement.handler {
                    let mut names = Vec::new();
                    if let Some(param) = &handler.param {
                        pattern_names(&param.pattern, &mut names);
                    }
                    self.scopes
                        .push(names.into_iter().map(|name| (name, Bound::Local)).collect());
                    if let Some(param) = &handler.param {
                        self.pattern(&param.pattern);
                    }
                    self.block(&handler.body.body);
                    self.scopes.pop();
                }
                if let Some(finalizer) = &statement.finalizer {
                    self.block(&finalizer.body);
                }
            }
            Statement::EmptyStatement(_)
            | Statement::DebuggerStatement(_)
            | Statement::BreakStatement(_)
            | Statement::ContinueStatement(_) => {}
            other => match other.as_declaration() {
                Some(declaration) => self.declaration(declaration),
                None => self.flag(),
            },
        }
    }

    fn for_each_loop(
        &mut self,
        left: &oxc_ast::ast::ForStatementLeft<'_>,
        right: &Expression<'_>,
        body: &Statement<'_>,
    ) {
        self.expr(right);
        let mut names = Vec::new();
        if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = left
            && declaration.kind != oxc_ast::ast::VariableDeclarationKind::Var
        {
            declaration_names(declaration, &mut names);
        }
        self.scopes
            .push(names.into_iter().map(|name| (name, Bound::Local)).collect());
        match left {
            oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    self.pattern(&declarator.id);
                }
            }
            other => match other.as_assignment_target() {
                Some(target) => self.assignment_target(target),
                None => self.flag(),
            },
        }
        self.statement(body);
        self.scopes.pop();
    }

    fn declaration(&mut self, declaration: &Declaration<'_>) {
        match declaration {
            Declaration::VariableDeclaration(declaration) => self.variables(declaration),
            Declaration::FunctionDeclaration(function) => self.function_value(function),
            Declaration::ClassDeclaration(class) => self.class(class),
            Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_) => {}
            Declaration::TSEnumDeclaration(declaration) => {
                for member in &declaration.body.members {
                    self.opt_expr(member.initializer.as_ref());
                }
            }
            _ => self.flag(),
        }
    }

    fn variables(&mut self, declaration: &VariableDeclaration<'_>) {
        for declarator in &declaration.declarations {
            self.pattern(&declarator.id);
            self.opt_expr(declarator.init.as_ref());
        }
    }

    fn function_value(&mut self, function: &Function<'_>) {
        let Some(body) = &function.body else {
            return;
        };
        // A named function expression binds its own name inside.
        let mut scope = BTreeMap::new();
        if let Some(id) = &function.id {
            scope.insert(id.name.to_string(), Bound::Local);
        }
        self.scopes.push(scope);
        self.function(&function.params, &body.statements);
        self.scopes.pop();
    }

    fn class(&mut self, class: &Class<'_>) {
        if !class.decorators.is_empty() {
            self.flag();
            return;
        }
        self.opt_expr(class.super_class.as_ref());
        let mut scope = BTreeMap::new();
        if let Some(id) = &class.id {
            scope.insert(id.name.to_string(), Bound::Local);
        }
        self.scopes.push(scope);
        for element in &class.body.body {
            match element {
                ClassElement::StaticBlock(block) => {
                    self.push_function_scope(BTreeMap::new(), &block.body);
                    self.statements(&block.body);
                    self.scopes.pop();
                }
                ClassElement::MethodDefinition(method) => {
                    if !method.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&method.key, method.computed);
                    self.function_value(&method.value);
                }
                ClassElement::PropertyDefinition(property) => {
                    if !property.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&property.key, property.computed);
                    self.opt_expr(property.value.as_ref());
                }
                ClassElement::AccessorProperty(property) => {
                    if !property.decorators.is_empty() {
                        self.flag();
                    }
                    self.computed_key(&property.key, property.computed);
                    self.opt_expr(property.value.as_ref());
                }
                ClassElement::TSIndexSignature(_) => {}
            }
        }
        self.scopes.pop();
    }

    fn computed_key(&mut self, key: &PropertyKey<'_>, computed: bool) {
        if computed && let Some(expression) = key.as_expression() {
            self.expr(expression);
        }
    }

    /// Defaults and computed keys inside a binding pattern.
    fn pattern(&mut self, pattern: &BindingPattern<'_>) {
        match pattern {
            BindingPattern::BindingIdentifier(_) => {}
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    self.computed_key(&property.key, property.computed);
                    self.pattern(&property.value);
                }
                if let Some(rest) = &object.rest {
                    self.pattern(&rest.argument);
                }
            }
            BindingPattern::ArrayPattern(array) => {
                for element in array.elements.iter().flatten() {
                    self.pattern(element);
                }
                if let Some(rest) = &array.rest {
                    self.pattern(&rest.argument);
                }
            }
            BindingPattern::AssignmentPattern(assignment) => {
                self.pattern(&assignment.left);
                self.expr(&assignment.right);
            }
        }
    }

    // ---- expressions ---------------------------------------------------

    fn opt_expr(&mut self, expression: Option<&Expression<'_>>) {
        if let Some(expression) = expression {
            self.expr(expression);
        }
    }

    fn arguments(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments {
            self.argument(argument);
        }
    }

    fn argument(&mut self, argument: &Argument<'_>) {
        match argument {
            Argument::SpreadElement(spread) => self.expr(&spread.argument),
            other => match other.as_expression() {
                Some(expression) => self.expr(expression),
                None => self.flag(),
            },
        }
    }

    fn expr(&mut self, expression: &Expression<'_>) {
        if self.assertion_like {
            return;
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.flag();
        } else {
            self.expr_inner(expression);
        }
        self.depth -= 1;
    }

    fn expr_inner(&mut self, expression: &Expression<'_>) {
        match expression {
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::RegExpLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::MetaProperty(_) => {}
            Expression::TemplateLiteral(template) => {
                for expression in &template.expressions {
                    self.expr(expression);
                }
            }
            Expression::Identifier(identifier) => self.value_name(identifier.name.as_str()),
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        oxc_ast::ast::ArrayExpressionElement::SpreadElement(spread) => {
                            self.expr(&spread.argument);
                        }
                        oxc_ast::ast::ArrayExpressionElement::Elision(_) => {}
                        other => match other.as_expression() {
                            Some(expression) => self.expr(expression),
                            None => self.flag(),
                        },
                    }
                }
            }
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) => {
                            self.computed_key(&property.key, property.computed);
                            // A thenable's `reject` parameter fails the awaited
                            // test wherever it is aliased or passed on (#6889).
                            if !property.computed && property_key_is_then(&property.key) {
                                self.thenable_value(&property.value);
                            } else {
                                self.expr(&property.value);
                            }
                        }
                        ObjectPropertyKind::SpreadProperty(spread) => self.expr(&spread.argument),
                    }
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                self.function(&arrow.params, &arrow.body.statements);
            }
            Expression::FunctionExpression(function) => self.function_value(function),
            Expression::ClassExpression(class) => self.class(class),
            Expression::AssignmentExpression(assignment) => {
                self.assignment_target(&assignment.left);
                self.expr(&assignment.right);
            }
            Expression::AwaitExpression(await_expression) => self.expr(&await_expression.argument),
            Expression::BinaryExpression(binary) => {
                self.expr(&binary.left);
                self.expr(&binary.right);
            }
            Expression::LogicalExpression(logical) => {
                self.expr(&logical.left);
                self.expr(&logical.right);
            }
            Expression::PrivateInExpression(private_in) => self.expr(&private_in.right),
            Expression::ConditionalExpression(conditional) => {
                self.expr(&conditional.test);
                self.expr(&conditional.consequent);
                self.expr(&conditional.alternate);
            }
            Expression::SequenceExpression(sequence) => {
                for expression in &sequence.expressions {
                    self.expr(expression);
                }
            }
            Expression::UnaryExpression(unary) => self.expr(&unary.argument),
            Expression::UpdateExpression(update) => self.simple_target(&update.argument),
            Expression::YieldExpression(yield_expression) => {
                self.opt_expr(yield_expression.argument.as_ref());
            }
            Expression::ParenthesizedExpression(parenthesized) => {
                self.expr(&parenthesized.expression);
            }
            Expression::TSAsExpression(inner) => self.expr(&inner.expression),
            Expression::TSSatisfiesExpression(inner) => self.expr(&inner.expression),
            Expression::TSTypeAssertion(inner) => self.expr(&inner.expression),
            Expression::TSNonNullExpression(inner) => self.expr(&inner.expression),
            Expression::TSInstantiationExpression(inner) => self.expr(&inner.expression),
            Expression::CallExpression(call) => self.call(call),
            Expression::NewExpression(new) => self.new_expression(new),
            Expression::TaggedTemplateExpression(tagged) => {
                if !self.callee_is_inert(tagged.tag.get_inner_expression(), 1) {
                    self.flag();
                    return;
                }
                self.callee_parts(tagged.tag.get_inner_expression());
                for expression in &tagged.quasi.expressions {
                    self.expr(expression);
                }
            }
            Expression::ChainExpression(chain) => match &chain.expression {
                oxc_ast::ast::ChainElement::CallExpression(call) => self.call(call),
                oxc_ast::ast::ChainElement::TSNonNullExpression(inner) => {
                    self.expr(&inner.expression);
                }
                other => match other.as_member_expression() {
                    Some(member) => self.member_value(member),
                    None => self.flag(),
                },
            },
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_) => match expression.as_member_expression() {
                Some(member) => self.member_value(member),
                None => self.flag(),
            },
            // `this` as a value reaches a mocha context or an instance;
            // `import()`, JSX, `super` and V8 intrinsics run code RIPR does
            // not model.
            Expression::ThisExpression(_)
            | Expression::Super(_)
            | Expression::ImportExpression(_)
            | Expression::JSXElement(_)
            | Expression::JSXFragment(_)
            | Expression::V8IntrinsicExpression(_) => self.flag(),
        }
    }

    /// A name used as a value, not called here.
    fn value_name(&mut self, name: &str) {
        let inert = match self.resolve(name) {
            Name::Bound(Bound::Local | Bound::Param) | Name::Enclosing => true,
            // Passing `done` / `t` on lets the receiver fail the test.
            Name::Bound(Bound::Context) | Name::Helper => false,
            Name::Import(import) => matches!(
                self.context.import_class(import),
                ImportClass::Production | ImportClass::NodeBuiltin
            ),
            // A bare `Promise`, `console` or `process` value can be
            // destructured or aliased past `denied_global_member`.
            Name::Global => {
                SAFE_GLOBAL_VALUES.contains(&name)
                    || SAFE_GLOBAL_FUNCTIONS.contains(&name)
                    || (SAFE_GLOBAL_OBJECTS.contains(&name)
                        && !matches!(name, "process" | "Promise" | "console"))
                    || is_error_constructor(name)
            }
        };
        if !inert {
            self.flag();
        }
    }

    /// A member read (or the target of a write), not called here.
    fn member_value(&mut self, member: &oxc_ast::ast::MemberExpression<'_>) {
        match member {
            oxc_ast::ast::MemberExpression::StaticMemberExpression(first) => {
                let (root, segments) = static_member_chain(first);
                match root {
                    Expression::Identifier(identifier) => {
                        if !self.member_path_inert(identifier.name.as_str(), &segments, false) {
                            self.flag();
                        }
                    }
                    Expression::ThisExpression(_) | Expression::Super(_) => self.flag(),
                    // A member of a computed value acts on that value, which
                    // is walked; an assertion-like path (`x.should`) is not
                    // inert.
                    other => {
                        if segments
                            .iter()
                            .any(|segment| has_assertion_like_prefix(segment))
                        {
                            self.flag();
                            return;
                        }
                        self.expr(other);
                    }
                }
            }
            oxc_ast::ast::MemberExpression::ComputedMemberExpression(computed) => {
                self.expr(&computed.object);
                self.expr(&computed.expression);
            }
            oxc_ast::ast::MemberExpression::PrivateFieldExpression(private) => {
                self.expr(&private.object);
            }
        }
    }

    /// Whether `root.segments...` is inert, as a callee (`called`) or a
    /// value.
    fn member_path_inert(&self, root: &str, segments: &[&str], called: bool) -> bool {
        match self.resolve(root) {
            Name::Bound(Bound::Local | Bound::Param) | Name::Enclosing => !segments
                .iter()
                .any(|segment| has_assertion_like_prefix(segment)),
            Name::Bound(Bound::Context) => {
                called && CONTEXT_SAFE_MEMBERS.contains(&segments.join(".").as_str())
            }
            Name::Helper => false,
            Name::Import(import) => match self.context.import_class(import) {
                // A production owner's member is inert whatever its name.
                ImportClass::Production | ImportClass::NodeBuiltin => true,
                ImportClass::Runner => called && runner_member_inert(import, segments),
                ImportClass::TestSupport | ImportClass::Package => false,
            },
            Name::Global => {
                if matches!(root, "vi" | "jest") {
                    return called
                        && segments.len() == 1
                        && RUNNER_OBJECT_SAFE_MEMBERS.contains(&segments[0]);
                }
                SAFE_GLOBAL_OBJECTS.contains(&root)
                    && segments
                        .first()
                        .is_none_or(|member| !denied_global_member(root, member))
            }
        }
    }

    fn assignment_target(&mut self, target: &oxc_ast::ast::AssignmentTarget<'_>) {
        if let Some(simple) = target.as_simple_assignment_target() {
            self.simple_target(simple);
            return;
        }
        match target.as_assignment_target_pattern() {
            Some(oxc_ast::ast::AssignmentTargetPattern::ArrayAssignmentTarget(array)) => {
                for element in array.elements.iter().flatten() {
                    self.maybe_default_target(element);
                }
                if let Some(rest) = &array.rest {
                    self.assignment_target(&rest.target);
                }
            }
            Some(oxc_ast::ast::AssignmentTargetPattern::ObjectAssignmentTarget(object)) => {
                for property in &object.properties {
                    match property {
                        oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                            property,
                        ) => {
                            self.target_name(property.binding.name.as_str());
                            self.opt_expr(property.init.as_ref());
                        }
                        oxc_ast::ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(
                            property,
                        ) => {
                            self.computed_key(&property.name, property.computed);
                            self.maybe_default_target(&property.binding);
                        }
                    }
                }
                if let Some(rest) = &object.rest {
                    self.assignment_target(&rest.target);
                }
            }
            None => self.flag(),
        }
    }

    fn maybe_default_target(&mut self, target: &oxc_ast::ast::AssignmentTargetMaybeDefault<'_>) {
        match target {
            oxc_ast::ast::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(default) => {
                self.assignment_target(&default.binding);
                self.expr(&default.init);
            }
            other => match other.as_assignment_target() {
                Some(target) => self.assignment_target(target),
                None => self.flag(),
            },
        }
    }

    fn simple_target(&mut self, target: &oxc_ast::ast::SimpleAssignmentTarget<'_>) {
        match target {
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                self.target_name(identifier.name.as_str());
            }
            oxc_ast::ast::SimpleAssignmentTarget::TSAsExpression(inner) => {
                self.expr(&inner.expression);
            }
            oxc_ast::ast::SimpleAssignmentTarget::TSSatisfiesExpression(inner) => {
                self.expr(&inner.expression);
            }
            oxc_ast::ast::SimpleAssignmentTarget::TSNonNullExpression(inner) => {
                self.expr(&inner.expression);
            }
            oxc_ast::ast::SimpleAssignmentTarget::TSTypeAssertion(inner) => {
                self.expr(&inner.expression);
            }
            other => match other.as_member_expression() {
                Some(member) => self.member_value(member),
                None => self.flag(),
            },
        }
    }

    /// A plain name written to. Only a local, a parameter or an enclosing
    /// binding may be written; anything else installs a global or rebinds a
    /// helper.
    fn target_name(&mut self, name: &str) {
        if !matches!(
            self.resolve(name),
            Name::Bound(Bound::Local | Bound::Param) | Name::Enclosing
        ) {
            self.flag();
        }
    }

    fn call(&mut self, call: &oxc_ast::ast::CallExpression<'_>) {
        if let Some(registration) = self.registration(call) {
            // Inside a test body a nested registration throws at runtime; in
            // setup, another test's callback is not this test's code.
            if self.in_test {
                self.flag();
            } else {
                self.setup_registration(call, &registration);
            }
            return;
        }
        let callee = call.callee.get_inner_expression();
        if is_module_mock_without_factory(callee, &call.arguments)
            || !self.callee_is_inert(callee, call.arguments.len())
        {
            self.flag();
            return;
        }
        self.callee_parts(callee);
        if !self.is_hook(callee) {
            self.arguments(&call.arguments);
            return;
        }
        // A hook callback receives the same context a test does (`done`,
        // AVA's `t`), so its parameters are bound like a test's.
        for argument in &call.arguments {
            match argument {
                Argument::ArrowFunctionExpression(arrow) => {
                    self.test_callback(&arrow.params, &arrow.body.statements, Some(0));
                }
                Argument::FunctionExpression(function) => match &function.body {
                    Some(body) => self.test_callback(&function.params, &body.statements, Some(0)),
                    None => self.flag(),
                },
                other => self.argument(other),
            }
        }
    }

    /// `beforeEach` / mocha `before` / AVA `test.beforeEach` /
    /// `test.after.always`, unshadowed or from a runner module.
    fn is_hook(&self, callee: &Expression<'_>) -> bool {
        match callee {
            Expression::Identifier(identifier) => {
                let name = identifier.name.as_str();
                match self.resolve(name) {
                    Name::Global => HOOKS.contains(&name),
                    Name::Import(import) => {
                        self.context.import_class(import) == ImportClass::Runner
                            && import
                                .imported
                                .as_deref()
                                .is_some_and(|imported| HOOKS.contains(&imported))
                    }
                    _ => false,
                }
            }
            Expression::StaticMemberExpression(member) => {
                let (root, segments) = static_member_chain(member);
                let Expression::Identifier(root) = root else {
                    return false;
                };
                segments.len() <= 2
                    && segments.first().is_some_and(|first| HOOKS.contains(first))
                    && segments.get(1).is_none_or(|second| *second == "always")
                    && self.is_registration_root(root.name.as_str())
            }
            _ => false,
        }
    }

    fn new_expression(&mut self, new: &oxc_ast::ast::NewExpression<'_>) {
        let callee = new.callee.get_inner_expression();
        // A promise executor's `reject` parameter fails an awaited test
        // wherever it ends up; only a resolve-only executor is inert.
        if let Expression::Identifier(identifier) = callee
            && identifier.name == "Promise"
            && matches!(self.resolve("Promise"), Name::Global)
            && new
                .arguments
                .first()
                .is_some_and(|argument| match argument {
                    Argument::ArrowFunctionExpression(arrow) => {
                        arrow.params.items.len() > 1 || arrow.params.rest.is_some()
                    }
                    Argument::FunctionExpression(function) => {
                        function.params.items.len() > 1 || function.params.rest.is_some()
                    }
                    _ => true,
                })
        {
            self.flag();
            return;
        }
        let inert = match callee {
            Expression::Identifier(identifier) => {
                let name = identifier.name.as_str();
                match self.resolve(name) {
                    Name::Bound(Bound::Local) => true,
                    Name::Bound(Bound::Param | Bound::Context) | Name::Helper | Name::Enclosing => {
                        false
                    }
                    Name::Import(import) => matches!(
                        self.context.import_class(import),
                        ImportClass::Production | ImportClass::NodeBuiltin
                    ),
                    Name::Global => {
                        (SAFE_GLOBAL_OBJECTS.contains(&name) && name != "process")
                            || SAFE_GLOBAL_FUNCTIONS.contains(&name)
                            || is_error_constructor(name)
                    }
                }
            }
            other => self.callee_is_inert(other, new.arguments.len()),
        };
        if !inert {
            self.flag();
            return;
        }
        if !matches!(callee, Expression::Identifier(_)) {
            self.callee_parts(callee);
        }
        self.arguments(&new.arguments);
    }

    /// Whether calling `callee` with `argument_count` arguments is inert.
    /// The callee's own subexpressions are walked by `callee_parts`.
    fn callee_is_inert(&self, callee: &Expression<'_>, argument_count: usize) -> bool {
        match callee {
            Expression::Identifier(identifier) => {
                let name = identifier.name.as_str();
                match self.resolve(name) {
                    Name::Bound(Bound::Local) => true,
                    // `done()` ends the test; `done(err)` fails it.
                    Name::Bound(Bound::Context) => argument_count == 0,
                    Name::Bound(Bound::Param) | Name::Helper | Name::Enclosing => false,
                    Name::Import(import) => match self.context.import_class(import) {
                        ImportClass::Production | ImportClass::NodeBuiltin => true,
                        ImportClass::Runner => import
                            .imported
                            .as_deref()
                            .is_some_and(|imported| HOOKS.contains(&imported)),
                        ImportClass::TestSupport | ImportClass::Package => false,
                    },
                    Name::Global => {
                        SAFE_GLOBAL_FUNCTIONS.contains(&name)
                            || HOOKS.contains(&name)
                            || is_error_constructor(name)
                    }
                }
            }
            // An immediately invoked function is walked like any other.
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
            Expression::StaticMemberExpression(member) => {
                let (root, segments) = static_member_chain(member);
                match root {
                    Expression::Identifier(identifier) => {
                        // AVA hooks hang off the registration root
                        // (`test.beforeEach(t => ...)`).
                        self.is_hook(callee)
                            || self.member_path_inert(identifier.name.as_str(), &segments, true)
                    }
                    // Mocha's `this.timeout(5000)`.
                    Expression::ThisExpression(_) => {
                        matches!(segments.as_slice(), ["timeout" | "slow" | "retries"])
                    }
                    // A method reached through a computed member, a private
                    // field or `super` can be any callable.
                    Expression::ComputedMemberExpression(_)
                    | Expression::PrivateFieldExpression(_)
                    | Expression::Super(_) => false,
                    // A method on a computed value (`make().run()`,
                    // `[1, 2].map(f)`): the receiver is walked separately.
                    _ => !segments
                        .iter()
                        .any(|segment| has_assertion_like_prefix(segment)),
                }
            }
            // `handlers[kind]()`, `this.#run()`, `make()()`, and the rest.
            _ => false,
        }
    }

    /// Walk the receiver of a member callee whose root is a computed value.
    fn callee_parts(&mut self, callee: &Expression<'_>) {
        match callee {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                self.expr(callee);
            }
            Expression::StaticMemberExpression(member) => {
                let (root, _) = static_member_chain(member);
                if !matches!(
                    root,
                    Expression::Identifier(_) | Expression::ThisExpression(_)
                ) {
                    self.expr(root);
                }
            }
            _ => {}
        }
    }

    fn is_registration_root(&self, name: &str) -> bool {
        match self.resolve(name) {
            Name::Global => registration_kind(name) == Some(RegistrationKind::Test),
            Name::Import(import) => self.context.import_class(import) == ImportClass::Runner,
            _ => false,
        }
    }
}

fn registration_kind(name: &str) -> Option<RegistrationKind> {
    if TEST_ROOTS.contains(&name) {
        Some(RegistrationKind::Test)
    } else if DESCRIBE_ROOTS.contains(&name) {
        Some(RegistrationKind::Describe)
    } else {
        None
    }
}

/// `vi.mock(path)` / `jest.doMock(path, options)`: without a factory the
/// runner substitutes a manual mock from `__mocks__/`, test-support code that
/// can fail the test under the production module's name.
fn is_module_mock_without_factory(callee: &Expression<'_>, arguments: &[Argument<'_>]) -> bool {
    let Expression::StaticMemberExpression(member) = callee else {
        return false;
    };
    let is_runner_object = matches!(
        member.object.get_inner_expression(),
        Expression::Identifier(object) if matches!(object.name.as_str(), "vi" | "jest")
    );
    if !is_runner_object || !matches!(member.property.name.as_str(), "mock" | "doMock") {
        return false;
    }
    !matches!(
        arguments.get(1),
        Some(Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_))
    )
}

/// Whether a runner-module import's member chain is a mock or timer control:
/// `vi.fn()`, `jest.spyOn(...)`, `node:test`'s `mock.fn()`.
fn runner_member_inert(import: &TypeScriptImport, segments: &[&str]) -> bool {
    let Some(first) = segments.first() else {
        return false;
    };
    match import.imported.as_deref() {
        Some("vi" | "jest") => segments.len() == 1 && RUNNER_OBJECT_SAFE_MEMBERS.contains(first),
        Some("mock") if import.source == "node:test" => {
            segments.len() == 1 && NODE_MOCK_SAFE_MEMBERS.contains(first)
        }
        _ => false,
    }
}

fn is_error_constructor(name: &str) -> bool {
    name.ends_with("Error") && SAFE_ERROR_CONSTRUCTORS.contains(&name)
}

const SAFE_ERROR_CONSTRUCTORS: &[&str] = &[
    "AggregateError",
    "Error",
    "EvalError",
    "RangeError",
    "ReferenceError",
    "SyntaxError",
    "TypeError",
    "URIError",
];

/// The root and member names of a plain static member chain (`a.b.c`), or
/// `None` when `expression` is not a static member expression.
fn static_chain<'b, 'a>(
    expression: &'b Expression<'a>,
) -> Option<(&'b Expression<'a>, Vec<&'b str>)> {
    let Expression::StaticMemberExpression(_) = expression else {
        return None;
    };
    let mut segments = Vec::new();
    let mut current = expression;
    while let Expression::StaticMemberExpression(member) = current {
        segments.push(member.property.name.as_str());
        current = member.object.get_inner_expression();
    }
    segments.reverse();
    Some((current, segments))
}

fn static_member_chain<'b, 'a>(
    first: &'b oxc_ast::ast::StaticMemberExpression<'a>,
) -> (&'b Expression<'a>, Vec<&'b str>) {
    let mut segments = vec![first.property.name.as_str()];
    let mut current = first.object.get_inner_expression();
    while let Expression::StaticMemberExpression(next) = current {
        segments.push(next.property.name.as_str());
        current = next.object.get_inner_expression();
    }
    segments.reverse();
    (current, segments)
}

/// How many leading callback parameters an `.each` table fills: the common
/// length of literal array rows, `1` for literal non-array rows, `None` when
/// the table is not a literal array.
fn table_row_width(factory_args: &[Argument<'_>]) -> Option<usize> {
    let [table] = factory_args else {
        return None;
    };
    let table = super::table_rows::table_array(table)?;
    let mut width = None;
    for element in &table.elements {
        let row = match element {
            oxc_ast::ast::ArrayExpressionElement::ArrayExpression(row) => {
                if row.elements.iter().any(|element| {
                    matches!(
                        element,
                        oxc_ast::ast::ArrayExpressionElement::SpreadElement(_)
                    )
                }) {
                    return None;
                }
                row.elements.len()
            }
            oxc_ast::ast::ArrayExpressionElement::SpreadElement(_)
            | oxc_ast::ast::ArrayExpressionElement::Elision(_) => return None,
            _ => 1,
        };
        match width {
            None => width = Some(row),
            Some(existing) if existing == row => {}
            Some(_) => return None,
        }
    }
    width
}

fn is_function_like(expression: &Expression<'_>) -> bool {
    matches!(
        expression.get_inner_expression(),
        Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ClassExpression(_)
    )
}

/// Two import entries binding the same local name to different modules or
/// exports.
fn has_conflicting_import_binding(imports: &[TypeScriptImport]) -> bool {
    imports.iter().enumerate().any(|(index, import)| {
        imports.iter().skip(index + 1).any(|other| {
            other.local == import.local
                && (other.source != import.source || other.imported != import.imported)
        })
    })
}

/// A program-level `require()` declarator that `extract_imports_from_statements`
/// records as an import for every name it binds: an unwrapped literal
/// `require` call bound to a plain identifier, or to an object pattern of
/// static keys and identifier values with no rest element.
fn require_is_file_import(pattern: &BindingPattern<'_>, init: &Expression<'_>) -> bool {
    if super::owners::require_string_literal_source(init).is_none() {
        return false;
    }
    match pattern {
        BindingPattern::BindingIdentifier(_) => true,
        BindingPattern::ObjectPattern(object) => {
            object.rest.is_none()
                && object.properties.iter().all(|property| {
                    super::owners::object_binding_key_name(property).is_some()
                        && matches!(property.value, BindingPattern::BindingIdentifier(_))
                })
        }
        _ => false,
    }
}

/// `require("<literal>")`.
fn require_source<'a>(expression: &'a Expression<'_>) -> Option<&'a str> {
    let Expression::CallExpression(call) = expression.get_inner_expression() else {
        return None;
    };
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if callee.name != "require" || call.arguments.len() != 1 {
        return None;
    }
    match call.arguments.first() {
        Some(Argument::StringLiteral(literal)) => Some(literal.value.as_str()),
        _ => None,
    }
}

/// The parameters and body of a setup-level `<receiver>.forEach(callback)` call.
fn for_each_callback<'b, 'a>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
) -> Option<(&'b FormalParameters<'a>, &'b [Statement<'a>])> {
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return None;
    };
    if member.property.name != "forEach" || call.arguments.len() != 1 {
        return None;
    }
    match call.arguments.first() {
        Some(Argument::ArrowFunctionExpression(arrow)) => {
            Some((&arrow.params, &arrow.body.statements))
        }
        Some(Argument::FunctionExpression(function)) => function
            .body
            .as_ref()
            .map(|body| (&*function.params, body.statements.as_slice())),
        _ => None,
    }
}

/// Names that can open a describe callback: literal `describe`/`suite`
/// roots plus runner imports renamed from those (`import { describe as d }`).
fn describe_binding_names(
    esm_imports: &[TypeScriptImport],
    registration_imports: &[TypeScriptImport],
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = DESCRIBE_ROOTS
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    for import in esm_imports.iter().chain(registration_imports) {
        if import
            .imported
            .as_deref()
            .is_some_and(|imported| DESCRIBE_ROOTS.contains(&imported))
        {
            names.insert(import.local.clone());
        }
    }
    names
}

/// Locals bound to a runner `test`/`it` (including default imports) so
/// `test.describe` / `spec.describe` is recognized as a suite.
fn runner_test_roots(
    esm_imports: &[TypeScriptImport],
    registration_imports: &[TypeScriptImport],
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = TEST_ROOTS.iter().map(|name| (*name).to_string()).collect();
    for import in esm_imports.iter().chain(registration_imports) {
        if import.imported.as_deref().is_some_and(|imported| {
            matches!(imported, "test" | "it" | "default") || TEST_ROOTS.contains(&imported)
        }) {
            names.insert(import.local.clone());
        }
    }
    names
}

/// The inner `describe(...)` call of a setup expression, including
/// `await describe(...)` and `describe(...).timeout(ms)`.
fn describe_suite_call<'a, 'b>(
    expression: &'b Expression<'a>,
    describe_aliases: &BTreeSet<String>,
    runner_roots: &BTreeSet<String>,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    let expression = match expression.get_inner_expression() {
        Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
        other => other,
    };
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    if callee_is_describe_like(
        call.callee.get_inner_expression(),
        describe_aliases,
        runner_roots,
    ) || for_each_callback(call).is_some()
    {
        return Some(call);
    }
    if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() {
        return describe_suite_call(&member.object, describe_aliases, runner_roots);
    }
    None
}

fn callee_is_describe_like(
    callee: &Expression<'_>,
    describe_aliases: &BTreeSet<String>,
    runner_roots: &BTreeSet<String>,
) -> bool {
    match callee.get_inner_expression() {
        Expression::Identifier(identifier) => describe_aliases.contains(identifier.name.as_str()),
        Expression::CallExpression(factory) => callee_is_describe_like(
            factory.callee.get_inner_expression(),
            describe_aliases,
            runner_roots,
        ),
        other => static_chain(other).is_some_and(|(root, segments)| {
            let Expression::Identifier(identifier) = root else {
                return false;
            };
            let name = identifier.name.as_str();
            describe_aliases.contains(name)
                || (segments.first().copied() == Some("describe") && runner_roots.contains(name))
        }),
    }
}

fn property_key_is_then(key: &PropertyKey<'_>) -> bool {
    match key {
        PropertyKey::StaticIdentifier(identifier) => identifier.name == "then",
        PropertyKey::StringLiteral(literal) => literal.value == "then",
        _ => false,
    }
}

fn assignment_target_identifier<'a>(
    target: &'a oxc_ast::ast::AssignmentTarget<'_>,
) -> Option<&'a str> {
    target
        .as_simple_assignment_target()
        .and_then(|simple| match simple {
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                Some(identifier.name.as_str())
            }
            _ => None,
        })
}

/// Names bound outside test callbacks, split into helpers (functions and
/// classes) and other enclosing bindings.
fn collect_setup_names(
    statements: &[Statement<'_>],
    helpers: &mut BTreeSet<String>,
    enclosing: &mut BTreeSet<String>,
    describe_aliases: &BTreeSet<String>,
    runner_roots: &BTreeSet<String>,
    file_import_locals: &BTreeSet<String>,
    nested: bool,
) {
    for statement in statements {
        collect_setup_statement_names(
            statement,
            helpers,
            enclosing,
            describe_aliases,
            runner_roots,
            file_import_locals,
            nested,
        );
    }
}

fn collect_setup_statement_names(
    statement: &Statement<'_>,
    helpers: &mut BTreeSet<String>,
    enclosing: &mut BTreeSet<String>,
    describe_aliases: &BTreeSet<String>,
    runner_roots: &BTreeSet<String>,
    file_import_locals: &BTreeSet<String>,
    nested: bool,
) {
    match statement {
        Statement::ExportNamedDeclaration(export) => {
            if let Some(declaration) = &export.declaration {
                collect_declaration_names(
                    declaration,
                    helpers,
                    enclosing,
                    file_import_locals,
                    nested,
                );
            }
        }
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    helpers.insert(id.name.to_string());
                }
            }
            ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                if let Some(id) = &class.id {
                    helpers.insert(id.name.to_string());
                }
            }
            _ => {}
        },
        Statement::ExpressionStatement(statement) => {
            let Some(call) =
                describe_suite_call(&statement.expression, describe_aliases, runner_roots)
            else {
                return;
            };
            for argument in &call.arguments {
                let (params, body) = match argument {
                    Argument::ArrowFunctionExpression(arrow) => {
                        (&arrow.params, Some(&arrow.body.statements))
                    }
                    Argument::FunctionExpression(function) => (
                        &function.params,
                        function.body.as_ref().map(|body| &body.statements),
                    ),
                    _ => continue,
                };
                let mut names = Vec::new();
                for param in &params.items {
                    pattern_names(&param.pattern, &mut names);
                }
                enclosing.extend(names);
                if let Some(body) = body {
                    collect_setup_names(
                        body,
                        helpers,
                        enclosing,
                        describe_aliases,
                        runner_roots,
                        file_import_locals,
                        true,
                    );
                }
            }
        }
        Statement::BlockStatement(block) => collect_setup_names(
            &block.body,
            helpers,
            enclosing,
            describe_aliases,
            runner_roots,
            file_import_locals,
            nested,
        ),
        Statement::IfStatement(statement) => {
            collect_setup_statement_names(
                &statement.consequent,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                nested,
            );
            if let Some(alternate) = &statement.alternate {
                collect_setup_statement_names(
                    alternate,
                    helpers,
                    enclosing,
                    describe_aliases,
                    runner_roots,
                    file_import_locals,
                    nested,
                );
            }
        }
        Statement::ForStatement(statement) => {
            if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                &statement.init
            {
                collect_variable_names(declaration, helpers, enclosing, file_import_locals, true);
            }
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                true,
            );
        }
        Statement::ForInStatement(statement) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) =
                &statement.left
            {
                collect_variable_names(declaration, helpers, enclosing, file_import_locals, true);
            }
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                true,
            );
        }
        Statement::ForOfStatement(statement) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) =
                &statement.left
            {
                collect_variable_names(declaration, helpers, enclosing, file_import_locals, true);
            }
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                true,
            );
        }
        Statement::WhileStatement(statement) => {
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                nested,
            );
        }
        Statement::DoWhileStatement(statement) => {
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                nested,
            );
        }
        Statement::LabeledStatement(statement) => {
            collect_setup_statement_names(
                &statement.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                nested,
            );
        }
        Statement::TryStatement(statement) => {
            collect_setup_names(
                &statement.block.body,
                helpers,
                enclosing,
                describe_aliases,
                runner_roots,
                file_import_locals,
                nested,
            );
            if let Some(handler) = &statement.handler {
                if let Some(param) = &handler.param {
                    let mut names = Vec::new();
                    pattern_names(&param.pattern, &mut names);
                    enclosing.extend(names);
                }
                collect_setup_names(
                    &handler.body.body,
                    helpers,
                    enclosing,
                    describe_aliases,
                    runner_roots,
                    file_import_locals,
                    nested,
                );
            }
            if let Some(finalizer) = &statement.finalizer {
                collect_setup_names(
                    &finalizer.body,
                    helpers,
                    enclosing,
                    describe_aliases,
                    runner_roots,
                    file_import_locals,
                    nested,
                );
            }
        }
        Statement::SwitchStatement(statement) => {
            for case in &statement.cases {
                collect_setup_names(
                    &case.consequent,
                    helpers,
                    enclosing,
                    describe_aliases,
                    runner_roots,
                    file_import_locals,
                    nested,
                );
            }
        }
        other => {
            if let Some(declaration) = other.as_declaration() {
                collect_declaration_names(
                    declaration,
                    helpers,
                    enclosing,
                    file_import_locals,
                    nested,
                );
            }
        }
    }
}

fn collect_declaration_names(
    declaration: &Declaration<'_>,
    helpers: &mut BTreeSet<String>,
    enclosing: &mut BTreeSet<String>,
    file_import_locals: &BTreeSet<String>,
    nested: bool,
) {
    match declaration {
        Declaration::VariableDeclaration(declaration) => {
            collect_variable_names(declaration, helpers, enclosing, file_import_locals, nested);
        }
        Declaration::FunctionDeclaration(function) => {
            if let Some(id) = &function.id {
                helpers.insert(id.name.to_string());
            }
        }
        Declaration::ClassDeclaration(class) => {
            if let Some(id) = &class.id {
                helpers.insert(id.name.to_string());
            }
        }
        Declaration::TSEnumDeclaration(declaration) => {
            enclosing.insert(declaration.id.name.to_string());
        }
        _ => {}
    }
}

fn collect_variable_names(
    declaration: &VariableDeclaration<'_>,
    helpers: &mut BTreeSet<String>,
    enclosing: &mut BTreeSet<String>,
    file_import_locals: &BTreeSet<String>,
    nested: bool,
) {
    for declarator in &declaration.declarations {
        let mut names = Vec::new();
        pattern_names(&declarator.id, &mut names);
        if declarator.init.as_ref().is_some_and(is_function_like) {
            helpers.extend(names);
        } else if nested {
            enclosing.extend(names);
        } else {
            enclosing.extend(
                names
                    .into_iter()
                    .filter(|name| !file_import_locals.contains(name)),
            );
        }
    }
}

fn declaration_names(declaration: &VariableDeclaration<'_>, out: &mut Vec<String>) {
    for declarator in &declaration.declarations {
        pattern_names(&declarator.id, out);
    }
}

fn pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => out.push(identifier.name.to_string()),
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                pattern_names(&property.value, out);
            }
            if let Some(rest) = &object.rest {
                pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                pattern_names(element, out);
            }
            if let Some(rest) = &array.rest {
                pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assignment) => pattern_names(&assignment.left, out),
    }
}

/// Lexical declarations made directly in `statements` (`let`, `const`,
/// `var`, functions, classes, enums).
fn lexical_names(statements: &[Statement<'_>], out: &mut Vec<String>) {
    for statement in statements {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            other => other.as_declaration(),
        };
        match declaration {
            // `var` is hoisted to the function scope by `var_names`.
            Some(Declaration::VariableDeclaration(declaration))
                if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Var =>
            {
                declaration_names(declaration, out);
            }
            Some(Declaration::FunctionDeclaration(function)) => {
                if let Some(id) = &function.id {
                    out.push(id.name.to_string());
                }
            }
            Some(Declaration::ClassDeclaration(class)) => {
                if let Some(id) = &class.id {
                    out.push(id.name.to_string());
                }
            }
            Some(Declaration::TSEnumDeclaration(declaration)) => {
                out.push(declaration.id.name.to_string());
            }
            _ => {}
        }
    }
}

/// `var` declarations anywhere in a function body outside nested functions.
fn var_names(statements: &[Statement<'_>], out: &mut Vec<String>) {
    for statement in statements {
        var_names_in(statement, out);
    }
}

fn var_names_in(statement: &Statement<'_>, out: &mut Vec<String>) {
    match statement {
        Statement::VariableDeclaration(declaration)
            if declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var =>
        {
            declaration_names(declaration, out);
        }
        Statement::BlockStatement(block) => var_names(&block.body, out),
        Statement::IfStatement(statement) => {
            var_names_in(&statement.consequent, out);
            if let Some(alternate) = &statement.alternate {
                var_names_in(alternate, out);
            }
        }
        Statement::ForStatement(statement) => {
            if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                &statement.init
                && declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var
            {
                declaration_names(declaration, out);
            }
            var_names_in(&statement.body, out);
        }
        Statement::ForInStatement(statement) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) =
                &statement.left
                && declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var
            {
                declaration_names(declaration, out);
            }
            var_names_in(&statement.body, out);
        }
        Statement::ForOfStatement(statement) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) =
                &statement.left
                && declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var
            {
                declaration_names(declaration, out);
            }
            var_names_in(&statement.body, out);
        }
        Statement::WhileStatement(statement) => var_names_in(&statement.body, out),
        Statement::DoWhileStatement(statement) => var_names_in(&statement.body, out),
        Statement::LabeledStatement(statement) => var_names_in(&statement.body, out),
        Statement::TryStatement(statement) => {
            var_names(&statement.block.body, out);
            if let Some(handler) = &statement.handler {
                var_names(&handler.body.body, out);
            }
            if let Some(finalizer) = &statement.finalizer {
                var_names(&finalizer.body, out);
            }
        }
        Statement::SwitchStatement(statement) => {
            for case in &statement.cases {
                var_names(&case.consequent, out);
            }
        }
        _ => {}
    }
}
