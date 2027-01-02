//! Test extraction for the TypeScript preview adapter.

use super::angular_test_bed::ModuleSetups;
use super::registration_tables::{
    Enumeration, TableUses, TableValue, Truthiness, bind_pattern, condition_name, iterated,
    may_exit_early, may_leave_loop, object_enumeration, pattern_fits, pattern_throws, table_value,
    truthiness,
};
use super::*;

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "policy:6453-activation-projection: shared witness integration follows in #6391"
    )
)]
pub(super) mod activation;

#[path = "tests_extract_inline_loader.rs"]
mod inline_loader;

#[path = "tests_extract_hook_identity.rs"]
mod hook_identity;
#[path = "local_registration.rs"]
mod local_registration;
use super::declaration_bindings::DeclarationBindings;
use super::wrapped_identifier_write::wrapped_identifier_write as wrapped_write;
use hook_identity::HookCalls;

mod receiver_changes;
mod wrapped_callee;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TestDeclarationRoot {
    Test,
    Describe,
}

impl TestDeclarationRoot {
    /// Jest/Vitest `test` / `it` / `describe`, plus mocha's BDD `specify` /
    /// `context` and the TDD / Vitest / `node:test` `suite` (#4548). The
    /// skipped spellings (`xit`, `xcontext`, `.skip`) are deliberately not
    /// matched: they register no running test.
    pub(super) fn matches_identifier(self, name: &str) -> bool {
        match self {
            Self::Test => matches!(name, "test" | "it" | "specify"),
            Self::Describe => matches!(name, "describe" | "context" | "suite"),
        }
    }
}

/// Index of the callback argument of a `test` / `describe` registration.
/// `node:test` and Vitest accept an options object before the callback
/// (`it(name, { timeout }, fn)`); otherwise the callback is argument 1, which
/// keeps `test(name, fn, timeout)` working (#4548).
pub(super) fn declaration_callback_index(call: &oxc_ast::ast::CallExpression<'_>) -> usize {
    callback_index(call, false)
}

/// [`declaration_callback_index`] for a root bound to AVA's `test`
/// (`ava_macro`), where a named macro may precede the callback
/// (`test(title, macro, async (t) => {})`, #10964). Without that provenance a
/// named second argument is not a macro: `node:test` and Vitest accept an
/// options object by name, and treating its callback as running would credit a
/// skipped test.
fn callback_index(call: &oxc_ast::ast::CallExpression<'_>, ava_macro: bool) -> usize {
    let is_function = |argument: Option<&oxc_ast::ast::Argument<'_>>| {
        matches!(
            argument,
            Some(
                oxc_ast::ast::Argument::ArrowFunctionExpression(_)
                    | oxc_ast::ast::Argument::FunctionExpression(_)
            )
        )
    };
    match call.arguments.get(1) {
        Some(oxc_ast::ast::Argument::ObjectExpression(_)) if is_function(call.arguments.get(2)) => {
            2
        }
        Some(
            oxc_ast::ast::Argument::Identifier(_)
            | oxc_ast::ast::Argument::StaticMemberExpression(_),
        ) if ava_macro && is_function(call.arguments.get(2)) => 2,
        _ => 1,
    }
}

/// The call of a bare or once-awaited statement registration (SPEC-0243
/// rule 1). All registration consumers share this boundary, including the
/// option fence, callback shadows, assertion admission and title masking.
/// Initializers, nested calls and other wrappers remain outside it.
fn statement_call<'s, 'a>(stmt: &'s Statement<'a>) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = stmt else {
        return None;
    };
    let expression = match &statement.expression {
        Expression::AwaitExpression(awaited) => &awaited.argument,
        expression => expression,
    };
    match expression {
        Expression::CallExpression(call) => Some(call),
        _ => None,
    }
}

pub(crate) fn extract_tests(file: &Path, source: &str) -> Vec<TypeScriptTest> {
    extract_tests_and_conditional_credit_gap(file, source).0
}

/// Extraction plus the conditional-assertion-credit gap in ONE parse
/// (review on #8714): the deep-analysis path needs both, and re-parsing each
/// recognized test file doubles the parse cost of the run. The gap is
/// `None` whenever `detect_conditional_assertion_credit` would stay silent:
/// parse errors (the parse-error disclosure owns that case) and files where
/// no extracted assertion was credited. Other callers keep the cheap
/// `extract_tests` wrapper.
pub(crate) fn extract_tests_and_conditional_credit_gap(
    file: &Path,
    source: &str,
) -> (Vec<TypeScriptTest>, Option<TypeScriptConditionalCreditGap>) {
    let (tests, gap, _) = extract_tests_with_expansion(file, source);
    (tests, gap)
}

/// [`extract_tests_and_conditional_credit_gap`] plus the suite-factory
/// expansion the tests came from (`None` when nothing expanded). The
/// whole-file passes that read the original source (committed-snapshot
/// promotion, the partial-extraction disclosure) need it: the tests'
/// `body_text` is cut from the expanded source, not the file.
pub(crate) fn extract_tests_with_expansion(
    file: &Path,
    source: &str,
) -> (
    Vec<TypeScriptTest>,
    Option<TypeScriptConditionalCreditGap>,
    Option<super::suite_factory::SuiteFactoryExpansion>,
) {
    try_extract_tests_with_expansion(file, source).unwrap_or((Vec::new(), None, None))
}

/// [`extract_tests_with_expansion`], but a parse-worker failure (the thread
/// could not spawn, or it panicked) is an `Err` instead of an empty result.
/// Those depend on the environment, not on `(file, source)`, so the
/// content-keyed cache must not store them (#10017). The deterministic
/// nesting-budget refusal stays an empty `Ok`.
pub(crate) fn try_extract_tests_with_expansion(
    file: &Path,
    source: &str,
) -> Result<Extraction, String> {
    // #17557: a test's inline `require("<literal>").member` becomes a
    // file-level namespace binding appended after the last line, so the
    // ordinary import reader links it. No line moves.
    // #20704: a call bound in a `describe` body or at file level is copied into
    // the tests that read it, on the line that opens each test.
    // #21890: a tagged-template table and a `describe.each` table become the
    // array table of the tests they run.
    // #22426: a callback inside Angular's `fakeAsync(..)` or `waitForAsync(..)`
    // becomes the test's own.
    let table_forms = super::table_forms::may_hold_table_form(source);
    let suite_values = super::suite_value::may_bind_suite_value(source);
    let wrapped = super::zone_callbacks::may_wrap_callbacks(source);
    let hoisted = if table_forms || wrapped || suite_values || source.contains("require(") {
        match parse_on_worker(file, source, move |file, source, allocator| {
            // A rewrite that fails to parse degrades to the source before it.
            let parses = |text: &String| {
                Parser::new(allocator, text, source_type_for(file))
                    .parse()
                    .errors
                    .is_empty()
            };
            let mut tabled: Option<super::table_forms::Rewritten> = None;
            let steps: [(bool, RewriteStep); 3] = [
                (wrapped, super::zone_callbacks::unwrapped_callbacks),
                (table_forms, super::table_forms::tagged_tables_as_arrays),
                (table_forms, super::table_forms::suite_tables_as_test_tables),
            ];
            for (_, step) in steps.into_iter().filter(|(applies, _)| *applies) {
                let text = tabled
                    .as_ref()
                    .map_or(source, |tabled| tabled.text.as_str());
                let ret = Parser::new(allocator, text, source_type_for(file)).parse();
                if !ret.errors.is_empty() {
                    return None;
                }
                let next = step(&ret.program, text).filter(|next| parses(&next.text));
                tabled = match (tabled, next) {
                    (Some(tabled), Some(next)) => Some(tabled.then(next)),
                    (tabled, next) => next.or(tabled),
                };
            }
            let source = tabled
                .as_ref()
                .map_or(source, |tabled| tabled.text.as_str());
            let hoisted = hoist_suite_values_and_requires(file, source, allocator, suite_values)
                .or_else(|| tabled.as_ref().map(|tabled| tabled.text.clone()))?;
            Some((tabled, hoisted))
        }) {
            Err(reason) if super::parse::is_worker_failure(&reason) => return Err(reason),
            Ok(hoisted) => hoisted,
            Err(_) => None,
        }
    } else {
        None
    };
    let Some((tabled, hoisted)) = hoisted else {
        return try_extract_tests_without_hoisting(file, source);
    };
    let mut extraction = try_extract_tests_without_hoisting(file, &hoisted)?;
    if extraction.0.is_empty() {
        return try_extract_tests_without_hoisting(file, source);
    }
    let read = tabled
        .as_ref()
        .map_or(source, |tabled| tabled.text.as_str());
    keep_offsets_within_original_prefix(&mut extraction.0, read, &hoisted);
    if let Some(tabled) = &tabled {
        let tests = extraction.0.iter_mut();
        for assertion in tests.flat_map(|test| test.assertions.iter_mut()) {
            let len = assertion.observed_expression.as_deref().map_or(0, str::len);
            assertion.observed_start = assertion
                .observed_start
                .and_then(|start| tabled.original_offset(start as usize, len))
                .and_then(|start| u32::try_from(start).ok());
        }
    }
    // The tests' `body_text` is cut from the rewritten source, so the
    // whole-file passes must walk that source, as after helper inlining.
    if extraction.2.is_none() {
        extraction.2 = Some(super::suite_factory::SuiteFactoryExpansion {
            source: hoisted,
            call_lines: Vec::new(),
            covered: Vec::new(),
            reach_only_starts: Vec::new(),
        });
    }
    Ok(extraction)
}

/// One rewrite of a parsed file, or `None` when nothing in it applies.
type RewriteStep = fn(&oxc_ast::ast::Program<'_>, &str) -> Option<super::table_forms::Rewritten>;

/// `source` with suite values copied into their tests and in-body `require`
/// calls hoisted, when either applies.
fn hoist_suite_values_and_requires(
    file: &Path,
    source: &str,
    allocator: &Allocator,
    suite_values: bool,
) -> Option<String> {
    let requires = source.contains("require(");
    if !suite_values && !requires {
        return None;
    }
    // A rewrite that fails to parse degrades to the source before it.
    let parses = |text: &String| {
        Parser::new(allocator, text, source_type_for(file))
            .parse()
            .errors
            .is_empty()
    };
    let ret = Parser::new(allocator, source, source_type_for(file)).parse();
    if !ret.errors.is_empty() {
        return None;
    }
    let copied = suite_values
        .then(|| super::suite_value::copy_suite_values_into_tests(&ret.program, source))
        .flatten()
        .filter(parses);
    if !requires {
        return copied;
    }
    let hoisted = match &copied {
        Some(copied) => {
            let ret = Parser::new(allocator, copied, source_type_for(file)).parse();
            super::inline_require::hoist_inline_requires(&ret.program, copied)
        }
        None => super::inline_require::hoist_inline_requires(&ret.program, source),
    };
    hoisted.filter(parses).or(copied)
}

fn try_extract_tests_without_hoisting(file: &Path, source: &str) -> Result<Extraction, String> {
    // RIPR-SPEC-0243 decision 19: a same-file assertion helper's call is
    // replaced by its assertion, on the same line, before extraction. One pass
    // only, so self-referential or mutually recursive helpers cannot loop.
    // A wrapper that only rethrows its callback's failure is unwrapped the
    // same way (decision 20), first, so a helper call inside the callback is
    // still seen by the helper pass.
    let prepass = if source.contains("function ") {
        Some(parse_on_worker(
            file,
            source,
            move |file, source, allocator| {
                let ret = Parser::new(allocator, source, source_type_for(file)).parse();
                if !ret.errors.is_empty() {
                    return None;
                }
                let unwrapped =
                    super::rethrow_wrapper::expand_rethrow_wrappers(&ret.program.body, source);
                let Some(unwrapped) = unwrapped else {
                    if let Some(expanded) =
                        super::generator_yield_forward::expand_generator_yield_for_of(
                            &ret.program.body,
                            source,
                        )
                    {
                        let reparsed =
                            Parser::new(allocator, &expanded, source_type_for(file)).parse();
                        if reparsed.errors.is_empty() {
                            return super::assertion_helper::expand_assertion_helpers(
                                &reparsed.program.body,
                                &expanded,
                            )
                            .or(Some(expanded));
                        }
                        return Some(expanded);
                    }
                    return super::assertion_helper::expand_assertion_helpers(
                        &ret.program.body,
                        source,
                    );
                };
                let reparsed = Parser::new(allocator, &unwrapped, source_type_for(file)).parse();
                if !reparsed.errors.is_empty() {
                    return Some(unwrapped);
                }
                let expanded = super::generator_yield_forward::expand_generator_yield_for_of(
                    &reparsed.program.body,
                    &unwrapped,
                )
                .unwrap_or(unwrapped);
                let reparsed = Parser::new(allocator, &expanded, source_type_for(file)).parse();
                if !reparsed.errors.is_empty() {
                    return Some(expanded);
                }
                Some(
                    super::assertion_helper::expand_assertion_helpers(
                        &reparsed.program.body,
                        &expanded,
                    )
                    .unwrap_or(expanded),
                )
            },
        ))
    } else {
        None
    };
    match prepass {
        Some(Err(reason)) if super::parse::is_worker_failure(&reason) => return Err(reason),
        Some(Ok(Some(expanded))) if expanded != source => {
            let mut extraction =
                extract_tests_expanding_suite_factories(file, &expanded, true, Vec::new())?;
            if !extraction.0.is_empty() {
                // Offsets come from the rewritten text; only those inside the
                // prefix it shares with the file are original call sites.
                keep_offsets_within_original_prefix(&mut extraction.0, source, &expanded);
                return Ok(extraction);
            }
        }
        _ => {}
    }
    extract_tests_expanding_suite_factories(file, source, true, Vec::new())
}

pub(crate) type Extraction = (
    Vec<TypeScriptTest>,
    Option<TypeScriptConditionalCreditGap>,
    Option<super::suite_factory::SuiteFactoryExpansion>,
);

fn type_only_import_names(statements: &[Statement<'_>]) -> Shared<String> {
    let mut names = Vec::new();
    for statement in statements {
        // `import type rate = require('./rate')` is erased like a type-only
        // import; a value import-equals stays a runtime binding.
        if let Statement::TSImportEqualsDeclaration(import) = statement {
            if import.import_kind.is_type() {
                names.push(import.id.name.to_string());
            }
            continue;
        }
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        for specifier in import.specifiers.iter().flatten() {
            if import.import_kind.is_type()
                || matches!(specifier, ImportDeclarationSpecifier::ImportSpecifier(named) if named.import_kind.is_type())
            {
                names.push(specifier.local().name.to_string());
            }
        }
    }
    names.into()
}

/// `expand` is off for the rerun on an already-expanded source, whose
/// factory calls are still present.
fn extract_tests_expanding_suite_factories(
    file: &Path,
    source: &str,
    expand: bool,
    covered: Vec<std::ops::Range<usize>>,
) -> Result<Extraction, String> {
    // Same guard as owner extraction (#4101): a file under the nesting
    // budget can still overflow the caller stack, so the parse must
    // not run on the main thread.
    let parsed = parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            return (Vec::new(), None, None);
        }
        if expand {
            let source_type = source_type_for(file);
            if let Some(expanded) = super::generator_yield_forward::expand_generator_yield_for_of(
                &ret.program.body,
                source,
            ) {
                let reparsed = Parser::new(allocator, &expanded, source_type).parse();
                if reparsed.errors.is_empty() {
                    return (
                        Vec::new(),
                        None,
                        Some(super::suite_factory::SuiteFactoryExpansion {
                            source: expanded,
                            call_lines: Vec::new(),
                            covered: Vec::new(),
                            reach_only_starts: Vec::new(),
                        }),
                    );
                }
            }
            if let Some(inlined) =
                super::helper_inline::inline_test_helpers(&ret.program.body, source)
            {
                let ret = Parser::new(allocator, &inlined.source, source_type).parse();
                if ret.errors.is_empty() {
                    let expansion = super::suite_factory::expand_suite_factories(
                        &ret.program.body,
                        &inlined.source,
                    )
                    .filter(|expanded| {
                        Parser::new(allocator, &expanded.source, source_type)
                            .parse()
                            .errors
                            .is_empty()
                    });
                    return (Vec::new(), None, Some(expansion.unwrap_or(inlined)));
                }
            }
            if let Some(expansion) =
                super::suite_factory::expand_suite_factories(&ret.program.body, source)
            {
                return (Vec::new(), None, Some(expansion));
            }
        }
        let imports = extract_imports_for_test_file(&ret.program.body);
        let mocks = extract_mocks_from_statements(&ret.program.body, &imports, source, file);
        let mut tests = Vec::new();
        let admission = TypeScriptAdmissionContext::of_program(&ret.program, &imports, file);
        let hook_calls = HookCalls::of_program(&ret.program, &imports, &admission);
        // A Vitest whole-row factory supplies a TestContext only while the
        // imported runner is intact at the source position. Skip its lexical
        // index for files without the factory name or a named Vitest root.
        let bound_vitest = (imports.iter().any(|import| {
            import.source == "vitest" && matches!(import.imported.as_deref(), Some("test" | "it"))
        }) && source.contains("for"))
        .then(|| std::rc::Rc::new(DeclarationBindings::of_program(&ret.program, &admission)));
        let mut scope = TestScope {
            bound_vitest,
            assertion_bindings: TypeScriptAssertionBindings::from_program(
                &ret.program.body,
                &imports,
                source,
            )
            .with_strict_matchers(strict_equality_matchers(&ret.program.body, source))
            .with_registers_matchers(file_may_register_matchers(source))
            .with_unused_callbacks(&ret.program, source),
            admission,
            hook_calls,
            module_setups: std::rc::Rc::new(ModuleSetups::of_program(&ret.program, &imports)),
            tap_arguments: super::tap::RegistrationArguments::of_program(&ret.program),
            implementation_tables: super::implementation_tables::ImplementationTables::of_program(
                &ret.program.body,
                source,
                &imports,
            ),
            // Only a file with a loop can iterate a table (#18939). A
            // backslash may spell `forEach` with an escape (`forE\u0061ch`).
            table_uses: if super::match_object_guard::whole_word_count(source, "for") > 0
                || source.contains("forEach")
                || source.contains('\\')
            {
                TableUses::of_program(&ret.program)
            } else {
                TableUses::default()
            },
            file_focus: super::focused_registration::file_focus(&ret.program, &imports),
            ..TestScope::default()
        };
        scope.fixtures = super::fixture_receivers::PlaywrightFixtures::of_program(
            &ret.program.body,
            source,
            &imports,
        );
        if let Some(fixtures) = &scope.fixtures {
            scope.sites.extend(fixtures.sites.iter().copied());
        }
        // Keep the original AST and source for registration and file-wide
        // binding checks. Reach and assertion observations need the same
        // spelling for calls through transparent callee wrappers (#19168).
        let test_source = wrapped_callee::direct_call_source(&ret.program, source);
        scope.setup_hook_admission = setup_hook_admission(&imports, &test_source);
        // One line index per source; every test and assertion line is a
        // binary search against it rather than a rescan from byte 0.
        collect_tests_from_statements(
            &ret.program.body,
            file,
            &SourceText::new(&test_source).with_original(source),
            &imports,
            &mut scope,
            &mut tests,
        );
        local_registration::collect(
            &ret.program,
            file,
            &SourceText::new(source),
            &imports,
            &scope,
            &mut tests,
        );
        scope.sites.extend(scope.module_setups.helpers.own_names());
        // Comments, module specifiers and call-statement name literals are
        // the only text the rebinding check skips, each at its exact AST
        // span; every other string, template and regex stays visible, so no
        // mis-lexed quote can hide a write.
        let masked: Vec<std::ops::Range<usize>> = ret
            .program
            .comments
            .iter()
            .map(|comment| comment.span)
            .chain(ret.program.body.iter().filter_map(module_specifier_span))
            .map(|span| span.start as usize..span.end as usize)
            .chain(scope.names.iter().cloned())
            .collect();
        let replaced_on_receivers = withhold_rebound_scope_receivers(
            &ret.program,
            source,
            &masked,
            &scope.sites,
            &mut tests,
        );
        // File-wide lists are held once and shared by every test of the file.
        let shared_mocks: Shared<TypeScriptMockRegistration> = mocks.into();
        let named_imports = imports
            .iter()
            .filter(|import| !import.namespace && import.imported.is_some())
            .map(|import| import.local.as_str());
        let stable = static_class_receivers::stable_classes(&ret.program.body, named_imports);
        // Aliases of one imported class share it: when any alias escapes,
        // none of them is a stable receiver. The exported name alone is the
        // key, because a barrel hands out the same class under another
        // specifier and barrels are resolved only later. A namespace import
        // of the same module (`M.Codec`) is not read here, so it can escape
        // unseen.
        let escaped: std::collections::BTreeSet<&str> = imports
            .iter()
            .filter(|import| !import.namespace && !stable.contains(import.local.as_str()))
            .filter_map(|import| import.imported.as_deref())
            .collect();
        let namespaced: std::collections::BTreeSet<&str> = imports
            .iter()
            .filter(|import| import.namespace)
            .map(|import| import.source.as_str())
            .collect();
        let stable_classes: Shared<String> = imports
            .iter()
            .filter(|import| {
                !import.namespace
                    && stable.contains(import.local.as_str())
                    && !namespaced.contains(import.source.as_str())
                    && import
                        .imported
                        .as_deref()
                        .is_some_and(|imported| !escaped.contains(imported))
            })
            .map(|import| import.local.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .into();
        // A `let` that only ever loads one module's export is that import,
        // not a binding that hides it (#21253).
        let loaded = if source.contains("import(") {
            super::hook_import::hook_assigned_imports(&ret.program.body)
        } else {
            Vec::new()
        };
        if !loaded.is_empty() {
            let is_loaded = |binding: &TypeScriptScopeBinding| {
                loaded.iter().any(|import| import.local == binding.name)
            };
            for test in &mut tests {
                if test.scope_bindings.iter().any(is_loaded) {
                    let kept: Vec<TypeScriptScopeBinding> = test
                        .scope_bindings
                        .iter()
                        .filter(|binding| !is_loaded(binding))
                        .cloned()
                        .collect();
                    test.scope_bindings = kept.into();
                }
            }
        }
        let shared_imports: Shared<TypeScriptImport> = imports
            .iter()
            .cloned()
            .chain(loaded)
            .collect::<Vec<_>>()
            .into();
        let type_only_import_locals = type_only_import_names(&ret.program.body);
        for test in &mut tests {
            test.type_only_import_locals = type_only_import_locals.clone();
            test.mocks_in_file = shared_mocks.clone();
            test.stable_static_class_imports = stable_classes.clone();
            test.imports_in_file = shared_imports.clone();
        }
        let code = blank_ranges(source, &masked);
        let masked_file_text: Shared<String> = Shared::from(vec![code.clone()]);
        for test in &mut tests {
            test.masked_file_text = masked_file_text.clone();
        }
        let enum_use = (!imports.is_empty())
            .then(|| enum_member_guard::EnumMemberUse::new(&ret.program.body, source));
        let unstable_member_roots: Vec<String> = imports
            .iter()
            .filter(|import| {
                enum_use.as_ref().is_some_and(|enum_use| {
                    !enum_use.root_is_read_only(&import.local, import.namespace)
                })
            })
            .map(|import| import.local.clone())
            .collect();
        let unstable_member_roots: Shared<String> = unstable_member_roots.into();
        for test in &mut tests {
            test.unstable_member_roots_in_file = unstable_member_roots.clone();
        }
        let helpers = identity_helpers(&ret.program.body, &code);
        if !helpers.is_empty() {
            let helpers: Shared<_> = helpers.into();
            for test in &mut tests {
                test.identity_helpers_in_file = helpers.clone();
            }
        }
        let helpers = expression_helpers(&ret.program.body, &code);
        if !helpers.is_empty() {
            let helpers: Shared<_> = helpers.into();
            for test in &mut tests {
                test.expression_helpers_in_file = helpers.clone();
            }
        }
        let mut member_only =
            default_member_only_locals(&imports, &code, (source, source_type_for(file)));
        member_only.extend(namespace_member_call_locals(
            &imports,
            &code,
            source_type_for(file).is_jsx(),
        ));
        let named_imports = || {
            imports.iter().filter(|import| {
                !import.namespace
                    && import
                        .imported
                        .as_deref()
                        .is_some_and(|name| name != "default")
            })
        };
        let stable_calls = namespace_functions::stable_member_calls(
            &ret.program.body,
            named_imports().map(|import| import.local.as_str()),
        );
        // Aliases of one exported namespace share its object: a member
        // replaced or an escape through one alias reaches calls through every
        // other. As for classes above, the exported name alone is the key.
        let unstable_exports: std::collections::BTreeSet<&str> = named_imports()
            .filter(|import| !stable_calls.contains_key(import.local.as_str()))
            .filter_map(|import| import.imported.as_deref())
            .collect();
        for import in named_imports() {
            let stable_export = import
                .imported
                .as_deref()
                .is_some_and(|imported| !unstable_exports.contains(imported));
            if let (true, Some(members)) = (stable_export, stable_calls.get(import.local.as_str()))
            {
                member_only.extend(
                    members
                        .iter()
                        .map(|member| (import.local.clone(), member.clone())),
                );
            }
        }
        if !member_only.is_empty() {
            let member_only: Shared<_> = member_only.into();
            for test in &mut tests {
                test.default_member_only_locals_in_file = member_only.clone();
            }
        }
        // #17571: a render outside every test body (a hook, a helper, module
        // scope) can put text on screen that no test body shows, and an
        // enclosing scope can rebind `screen` or `render`.
        if super::rtl_screen_query::renders_outside_test_bodies(source, &tests)
            || super::rtl_screen_query::testing_library_names_rebound(&ret.program, source)
            || super::rtl_screen_query::unknown_code_outside_tests(&ret.program.body)
        {
            for test in &mut tests {
                test.screen_query_unsafe_in_file = true;
            }
        }
        let rewritten = rewritten_identifier_names(&code);
        if !rewritten.is_empty() {
            let rewritten: Shared<_> = rewritten.into();
            for test in &mut tests {
                test.written_locals_in_file = rewritten.clone();
            }
        }
        let replacements = member_replacement_names(source);
        if !replacements.is_empty() {
            let replacements: Shared<_> = replacements.into();
            for test in &mut tests {
                test.member_replacements_in_file = replacements.clone();
            }
        }
        let function_replacements =
            super::function_replacement::replaced_function_member_names(source, &ret.program);
        if !function_replacements.is_empty() {
            let function_replacements: Shared<_> = function_replacements.into();
            for test in &mut tests {
                test.function_replacements_in_file = function_replacements.clone();
            }
        }
        // Also in a file whose any-name marker hides the names (#22386).
        replaced_on_receivers.add_replaced_members_to(&mut tests);
        let harmless_spies =
            super::method_replacement_guard::harmless_spy_members(&ret.program, source);
        if !harmless_spies.is_empty() {
            let harmless_spies: Shared<_> = harmless_spies.into();
            for test in &mut tests {
                test.harmless_spies_in_file = harmless_spies.clone();
            }
        }
        if super::inline_require::file_binds_require(&ret.program) {
            for test in &mut tests {
                test.require_rebound_in_file = true;
            }
        }
        let mut loads = dynamic_load_specifiers(source);
        inline_loader::record(&ret.program.body, &imports, &mut loads);
        if !loads.is_empty() {
            let loads: Shared<_> = loads.into();
            for test in &mut tests {
                test.dynamic_load_specifiers_in_file = loads.clone();
            }
        }
        let factories = mock_factories(&ret.program.body, &code);
        if !factories.is_empty() {
            let factories: Shared<_> = factories.into();
            for test in &mut tests {
                test.mock_factories_in_file = factories.clone();
            }
        }
        let spread_sources = mock_spread_sources(&ret.program.body, &code);
        if !spread_sources.is_empty() {
            let spread_sources: Shared<_> = spread_sources.into();
            for test in &mut tests {
                test.mock_spread_sources_in_file = spread_sources.clone();
            }
        }
        // Same silence conditions as `detect_conditional_assertion_credit`:
        // no credited assertion means the walker cannot disclose anything.
        // A withheld site (#17987) sits in a test that may hold no credited
        // assertion at all, so any registered test is enough to walk.
        let conditional_credit_gap = if !tests.is_empty() {
            let source_text = SourceText::new(source);
            let mut sample = CreditSites {
                bindings: Some(&scope.assertion_bindings),
                covered: &covered,
                ..CreditSites::default()
            };
            find_conditional_assertion_credit(&ret.program.body, &source_text, source, &mut sample);
            sample.into_gap(file)
        } else {
            None
        };
        (tests, conditional_credit_gap, None)
    });
    let out = match parsed {
        Ok(out) => out,
        Err(reason) if super::parse::is_worker_failure(&reason) => return Err(reason),
        Err(_) => return Ok((Vec::new(), None, None)),
    };
    let (tests, gap, expansion) = out;
    let Some(expansion) = expansion else {
        return Ok((tests, gap, None));
    };
    // Rerun on the source with the factory calls expanded; a test found in
    // an appended expansion reports its call's line.
    let (mut tests, mut gap, _) = extract_tests_expanding_suite_factories(
        file,
        &expansion.source,
        false,
        expansion.covered.clone(),
    )?;
    // A substitution that lands inside a string can leave the expanded source
    // unparsable, which would drop every test the file yielded before
    // expansion; fall back to the unexpanded extraction then.
    if tests.is_empty() {
        return extract_tests_expanding_suite_factories(file, source, false, Vec::new());
    }
    // Factory expansion may append source and helper inlining may shift it.
    // Only offsets within the identical original prefix are call-site evidence.
    keep_offsets_within_original_prefix(&mut tests, source, &expansion.source);
    for test in &mut tests {
        // Assertion lines stay offsets from the test line: the classifier
        // indexes `body_text` by `assertion.line - test.line`. A rendered
        // pointer reads the call line instead (`evidence_line`).
        let expanded_start = test.line;
        if expansion.is_reach_only(expanded_start) {
            test.assertions.clear();
            test.assertion_admission = TypeScriptAssertionAdmission::Unresolved;
        }
        let reported_start = expansion.reported_line(expanded_start);
        test.factory_call_line = expansion.call_line_of(expanded_start);
        test.line = reported_start;
        for assertion in &mut test.assertions {
            assertion.line = reported_start + assertion.line.saturating_sub(expanded_start);
        }
    }
    // The disclosure was found on an appended line the file does not have.
    if let Some(gap) = &mut gap {
        gap.sites.retain(|site| !expansion.is_reach_only(site.line));
        if let Some(site) = gap.sites.first() {
            gap.sample_line = site.line;
            gap.condition.clone_from(&site.condition);
        }
        gap.sample_line = expansion.reported_line(gap.sample_line);
    }
    let gap = gap.filter(|gap| !gap.sites.is_empty());
    Ok((tests, gap, Some(expansion)))
}

/// A rewrite (helper inlining, rethrow unwrapping, factory expansion) keeps
/// byte offsets valid only up to its first changed byte. Offsets of
/// assertions extracted from `rewritten` that end past that point are
/// dropped, so no later call site is mistaken for the selected one.
fn keep_offsets_within_original_prefix(
    tests: &mut [TypeScriptTest],
    source: &str,
    rewritten: &str,
) {
    let original_prefix = source
        .bytes()
        .zip(rewritten.bytes())
        .take_while(|(original, rewritten)| original == rewritten)
        .count();
    for assertion in tests.iter_mut().flat_map(|test| test.assertions.iter_mut()) {
        assertion.observed_start = assertion.observed_start.filter(|start| {
            (*start as usize)
                .saturating_add(assertion.observed_expression.as_deref().map_or(0, str::len))
                <= original_prefix
        });
    }
}

/// Walk a list of statements and collect every syntactic owner-module mock
/// registration (`vi.mock("path")`, `jest.mock("path")`, the non-hoisted
/// `doMock`, Jest's `unstable_mockModule`/`setMock`, and `mock.module` from
/// `bun:test`/`node:test`) at ANY statement depth the runners hoist through —
/// including `describe(...)` callback bodies, where both Jest and Vitest
/// legally allow `mock`/`doMock` calls. The list is deduplicated and used by
/// the classifier to surface the `mocked_module` static-limit per
/// RIPR-SPEC-0026, and by the owner-module mock guard.
///
/// The runner object may be `vi`/`jest`, a renamed or namespace import of
/// either from a test runner module, or a `const` alias or destructured
/// method bound anywhere in the file (#4294). Aliases ignore lexical scope,
/// which only errs toward recording a mock. Parentheses,
/// type assertions, optional calls and `await` around the call are seen
/// through. A specifier the adapter cannot read is recorded as
/// [`UNRESOLVED_MOCK_SPECIFIER`] so the guard fails closed.
///
/// This is purely syntactic — the adapter does not resolve the mocked
/// module identifier through the project's import graph, so the limit
/// surfaces exactly when the test file contains the mock call shape.
pub(crate) fn extract_mocks_from_statements(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    imports: &[TypeScriptImport],
    source: &str,
    file: &Path,
) -> Vec<TypeScriptMockRegistration> {
    let source = SourceText::new(source);
    let mut runner = MockRunner::from_imports(imports);
    // A callback or hoisted function may use an alias declared after it
    // (`beforeEach(() => m.mock(...)); const m = vi;`), so a first walk binds
    // every alias in the file and the second collects with all of them.
    collect_mock_paths(&mut runner, statements, &source, file, &mut Vec::new());
    let mut out: Vec<TypeScriptMockRegistration> = Vec::new();
    collect_mock_paths(&mut runner, statements, &source, file, &mut out);
    out
}

/// Recorded in place of a mock specifier that is not a string: a variable,
/// a template with substitutions, a spread, or `import(expr)`. The mocked
/// module is unknown, so the owner-module guard treats it as the owner's
/// (#4294).
pub(crate) const UNRESOLVED_MOCK_SPECIFIER: &str = "<unresolved mock specifier>";

const RUNNER_OBJECTS: [&str; 2] = ["vi", "jest"];

/// Runner-object methods that replace a module for the importing test.
const RUNNER_MOCK_METHODS: [&str; 4] = ["mock", "doMock", "unstable_mockModule", "setMock"];

/// Runner modules whose `mock` export registers a module mock through
/// `mock.module(path, ...)`.
const MOCK_MODULE_RUNNERS: [&str; 2] = ["bun:test", "node:test"];

/// The names through which a test file reaches a runner's mock API.
#[derive(Default)]
struct MockRunner {
    /// Identifiers bound to the runner object (`vi`, `jest`, aliases).
    objects: Vec<String>,
    /// Namespace imports of a runner module (`import * as vt from "vitest"`).
    namespaces: Vec<String>,
    /// Identifiers bound to a runner mock method (`const { mock } = vi`).
    functions: Vec<String>,
    /// Identifiers bound to a `mock` export with a `module` method.
    module_mockers: Vec<String>,
}

impl MockRunner {
    fn from_imports(imports: &[TypeScriptImport]) -> Self {
        let mut runner = Self {
            objects: RUNNER_OBJECTS.iter().map(ToString::to_string).collect(),
            ..Self::default()
        };
        for import in imports {
            let source = import.source.as_str();
            if !TEST_RUNNER_MODULES.contains(&source) {
                continue;
            }
            let imported = import.imported.as_deref();
            if import.namespace {
                runner.namespaces.push(import.local.clone());
            } else if imported.is_some_and(|name| RUNNER_OBJECTS.contains(&name)) {
                runner.objects.push(import.local.clone());
            } else if imported == Some("mock") && MOCK_MODULE_RUNNERS.contains(&source) {
                runner.module_mockers.push(import.local.clone());
            }
        }
        runner
    }

    /// Record the names a declarator binds to the runner: `const m = vi`,
    /// `const { mock: m } = vi`, `const { vi: v } = vt`.
    fn bind(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'_>) {
        let Some(init) = &declarator.init else {
            return;
        };
        match &declarator.id {
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) if self.is_object(init) => {
                self.objects.push(id.name.to_string());
            }
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) if self.is_mock_method(init) => {
                self.functions.push(id.name.to_string());
            }
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) if self.is_module_mocker(init) => {
                self.module_mockers.push(id.name.to_string());
            }
            oxc_ast::ast::BindingPattern::ObjectPattern(pattern) => {
                let from_object = self.is_object(init);
                let from_namespace = self.is_namespace(init);
                for property in &pattern.properties {
                    // `{ mock = fallback }` binds `mock` through a default.
                    let value = match &property.value {
                        oxc_ast::ast::BindingPattern::AssignmentPattern(assign) => &assign.left,
                        value => value,
                    };
                    let (Some(key), oxc_ast::ast::BindingPattern::BindingIdentifier(local)) =
                        (property.key.static_name(), value)
                    else {
                        continue;
                    };
                    let local = local.name.to_string();
                    if from_object && RUNNER_MOCK_METHODS.contains(&key.as_ref()) {
                        self.functions.push(local);
                    } else if from_namespace && RUNNER_OBJECTS.contains(&key.as_ref()) {
                        self.objects.push(local);
                    } else if from_namespace && key == "mock" {
                        self.module_mockers.push(local);
                    }
                }
            }
            _ => {}
        }
    }

    fn is_namespace(&self, expression: &Expression<'_>) -> bool {
        matches!(expression.get_inner_expression(), Expression::Identifier(ident)
            if self.namespaces.iter().any(|name| name == ident.name.as_str()))
    }

    fn is_object(&self, expression: &Expression<'_>) -> bool {
        let expression = expression.get_inner_expression();
        if let Expression::Identifier(ident) = expression {
            return self.objects.iter().any(|name| name == ident.name.as_str());
        }
        member_parts(expression).is_some_and(|(object, property)| {
            RUNNER_OBJECTS.contains(&property) && self.is_namespace(object)
        })
    }

    /// `true` for `vi.mock` (or another runner mock method) read as a value,
    /// possibly through `.bind(...)`: `const doMock = vi.doMock`.
    fn is_mock_method(&self, expression: &Expression<'_>) -> bool {
        let expression = expression.get_inner_expression();
        if let Expression::CallExpression(call) = expression
            && let Some((bound, "bind")) = member_parts(call.callee.get_inner_expression())
        {
            return self.is_mock_method(bound);
        }
        member_parts(expression).is_some_and(|(object, property)| {
            RUNNER_MOCK_METHODS.contains(&property) && self.is_object(object)
        })
    }

    /// `true` for the `mock` export of `bun:test`/`node:test` (whose
    /// `module` method registers a module mock), imported, aliased, or read
    /// from a namespace import (`node.mock`).
    fn is_module_mocker(&self, expression: &Expression<'_>) -> bool {
        let expression = expression.get_inner_expression();
        if let Expression::Identifier(ident) = expression {
            return self
                .module_mockers
                .iter()
                .any(|name| name == ident.name.as_str());
        }
        member_parts(expression)
            .is_some_and(|(object, property)| property == "mock" && self.is_namespace(object))
    }

    /// `true` when calling `callee` registers a module mock.
    fn is_mock_callee(&self, callee: &Expression<'_>) -> bool {
        let mut callee = callee.get_inner_expression();
        // `(0, vi.mock)(...)` calls the last operand.
        while let Expression::SequenceExpression(sequence) = callee {
            let Some(last) = sequence.expressions.last() else {
                return false;
            };
            callee = last.get_inner_expression();
        }
        if let Expression::Identifier(ident) = callee {
            return self
                .functions
                .iter()
                .any(|name| name == ident.name.as_str());
        }
        self.is_mock_method(callee)
            || member_parts(callee).is_some_and(|(object, property)| {
                property == "module" && self.is_module_mocker(object)
            })
    }
}

/// The object and static property name of `a.b`, `a["b"]` or ``a[`b`]``.
fn member_parts<'e, 'a>(expression: &'e Expression<'a>) -> Option<(&'e Expression<'a>, &'a str)> {
    match expression {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, member.property.name.as_str()))
        }
        Expression::ComputedMemberExpression(member) => member
            .static_property_name()
            .map(|name| (&member.object, name.as_str())),
        _ => None,
    }
}

/// Recursively collect mock paths from statements. Statement containers
/// (blocks, if/else, loops, try/catch, switch, exports) and function bodies
/// (declarations, callbacks, arrow initializers) are walked; everything else
/// is ignored. Runner aliases are bound as their declarations are reached.
/// Deduplication preserves first-seen order.
fn collect_mock_paths(
    runner: &mut MockRunner,
    statements: &[Statement<'_>],
    source: &SourceText<'_>,
    file: &Path,
    out: &mut Vec<TypeScriptMockRegistration>,
) {
    for stmt in statements {
        match stmt {
            Statement::BlockStatement(block) => {
                collect_mock_paths(runner, &block.body, source, file, out)
            }
            Statement::ExpressionStatement(expr_stmt) => {
                collect_mock_path_from_expression(runner, &expr_stmt.expression, source, file, out);
            }
            Statement::IfStatement(if_stmt) => {
                collect_mock_paths(
                    runner,
                    std::slice::from_ref(&if_stmt.consequent),
                    source,
                    file,
                    out,
                );
                if let Some(alternate) = &if_stmt.alternate {
                    collect_mock_paths(runner, std::slice::from_ref(alternate), source, file, out);
                }
            }
            Statement::DoWhileStatement(do_while) => collect_mock_paths(
                runner,
                std::slice::from_ref(&do_while.body),
                source,
                file,
                out,
            ),
            Statement::WhileStatement(while_stmt) => collect_mock_paths(
                runner,
                std::slice::from_ref(&while_stmt.body),
                source,
                file,
                out,
            ),
            Statement::ForStatement(for_stmt) => collect_mock_paths(
                runner,
                std::slice::from_ref(&for_stmt.body),
                source,
                file,
                out,
            ),
            Statement::ForInStatement(for_in) => collect_mock_paths(
                runner,
                std::slice::from_ref(&for_in.body),
                source,
                file,
                out,
            ),
            Statement::ForOfStatement(for_of) => collect_mock_paths(
                runner,
                std::slice::from_ref(&for_of.body),
                source,
                file,
                out,
            ),
            Statement::LabeledStatement(labeled) => collect_mock_paths(
                runner,
                std::slice::from_ref(&labeled.body),
                source,
                file,
                out,
            ),
            Statement::TryStatement(try_stmt) => {
                collect_mock_paths(runner, &try_stmt.block.body, source, file, out);
                if let Some(handler) = &try_stmt.handler {
                    collect_mock_paths(runner, &handler.body.body, source, file, out);
                }
                if let Some(finalizer) = &try_stmt.finalizer {
                    collect_mock_paths(runner, &finalizer.body, source, file, out);
                }
            }
            Statement::SwitchStatement(switch_stmt) => {
                for case in &switch_stmt.cases {
                    collect_mock_paths(runner, &case.consequent, source, file, out);
                }
            }
            Statement::VariableDeclaration(decl) => {
                collect_mock_paths_from_variables(runner, decl, source, file, out)
            }
            Statement::FunctionDeclaration(func) => {
                if let Some(body) = &func.body {
                    collect_mock_paths(runner, &body.statements, source, file, out);
                }
            }
            Statement::ReturnStatement(ret) => {
                if let Some(argument) = &ret.argument {
                    collect_mock_path_from_expression(runner, argument, source, file, out);
                }
            }
            Statement::ClassDeclaration(class) => {
                collect_mock_paths_from_class(runner, class, source, file, out)
            }
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                    if let Some(body) = &func.body {
                        collect_mock_paths(runner, &body.statements, source, file, out);
                    }
                }
                oxc_ast::ast::ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    collect_mock_paths_from_class(runner, class, source, file, out)
                }
                other => {
                    if let Some(expression) = other.as_expression() {
                        collect_mock_path_from_expression(runner, expression, source, file, out);
                    }
                }
            },
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(decl)) => {
                    collect_mock_paths_from_variables(runner, decl, source, file, out)
                }
                Some(oxc_ast::ast::Declaration::FunctionDeclaration(func)) => {
                    if let Some(body) = &func.body {
                        collect_mock_paths(runner, &body.statements, source, file, out);
                    }
                }
                Some(oxc_ast::ast::Declaration::ClassDeclaration(class)) => {
                    collect_mock_paths_from_class(runner, class, source, file, out)
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// Class static blocks, property initializers and method bodies run test
/// code too.
fn collect_mock_paths_from_class(
    runner: &mut MockRunner,
    class: &oxc_ast::ast::Class<'_>,
    source: &SourceText<'_>,
    file: &Path,
    out: &mut Vec<TypeScriptMockRegistration>,
) {
    for element in &class.body.body {
        match element {
            oxc_ast::ast::ClassElement::StaticBlock(block) => {
                collect_mock_paths(runner, &block.body, source, file, out)
            }
            oxc_ast::ast::ClassElement::MethodDefinition(method) => {
                if let Some(body) = &method.value.body {
                    collect_mock_paths(runner, &body.statements, source, file, out);
                }
            }
            oxc_ast::ast::ClassElement::PropertyDefinition(property) => {
                if let Some(value) = &property.value {
                    collect_mock_path_from_expression(runner, value, source, file, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_mock_paths_from_variables(
    runner: &mut MockRunner,
    decl: &oxc_ast::ast::VariableDeclaration<'_>,
    source: &SourceText<'_>,
    file: &Path,
    out: &mut Vec<TypeScriptMockRegistration>,
) {
    for declarator in &decl.declarations {
        runner.bind(declarator);
        if let Some(init) = &declarator.init {
            collect_mock_path_from_expression(runner, init, source, file, out);
        }
    }
}

/// Collect a mock path from an expression: a direct mock call, possibly
/// parenthesized, awaited, optional or in a sequence, or a call or function
/// whose body may register one (so a describe-scoped or helper-built mock is
/// found). A mock call chained after another call (`jest.mock("a").mock("b")`)
/// is found by descending into a member callee's object, so chained
/// registrations stay under the owner-module mock guard.
fn collect_mock_path_from_expression(
    runner: &mut MockRunner,
    expression: &Expression<'_>,
    source: &SourceText<'_>,
    file: &Path,
    out: &mut Vec<TypeScriptMockRegistration>,
) {
    let call = match expression.get_inner_expression() {
        Expression::CallExpression(call) => call,
        Expression::ChainExpression(chain) => {
            let oxc_ast::ast::ChainElement::CallExpression(call) = &chain.expression else {
                return;
            };
            call
        }
        Expression::AwaitExpression(await_expr) => {
            return collect_mock_path_from_expression(
                runner,
                &await_expr.argument,
                source,
                file,
                out,
            );
        }
        Expression::SequenceExpression(sequence) => {
            for item in &sequence.expressions {
                collect_mock_path_from_expression(runner, item, source, file, out);
            }
            return;
        }
        Expression::ArrowFunctionExpression(arrow) => {
            return collect_mock_paths(runner, &arrow.body.statements, source, file, out);
        }
        Expression::FunctionExpression(func) => {
            if let Some(body) = &func.body {
                collect_mock_paths(runner, &body.statements, source, file, out);
            }
            return;
        }
        Expression::UnaryExpression(unary) => {
            return collect_mock_path_from_expression(runner, &unary.argument, source, file, out);
        }
        Expression::LogicalExpression(logical) => {
            collect_mock_path_from_expression(runner, &logical.left, source, file, out);
            return collect_mock_path_from_expression(runner, &logical.right, source, file, out);
        }
        Expression::ConditionalExpression(conditional) => {
            collect_mock_path_from_expression(runner, &conditional.consequent, source, file, out);
            return collect_mock_path_from_expression(
                runner,
                &conditional.alternate,
                source,
                file,
                out,
            );
        }
        Expression::AssignmentExpression(assign) => {
            // `m = vi` binds an alias like a declaration does.
            if let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(target) = &assign.left
                && runner.is_object(&assign.right)
            {
                runner.objects.push(target.name.to_string());
            }
            return collect_mock_path_from_expression(runner, &assign.right, source, file, out);
        }
        Expression::ArrayExpression(array) => {
            for element in &array.elements {
                if let Some(element) = element.as_expression() {
                    collect_mock_path_from_expression(runner, element, source, file, out);
                }
            }
            return;
        }
        Expression::ObjectExpression(object) => {
            for property in &object.properties {
                if let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property {
                    collect_mock_path_from_expression(runner, &property.value, source, file, out);
                }
            }
            return;
        }
        _ => return,
    };
    if let Some(path) = mock_path_from_call(runner, call)
        && !out.iter().any(|existing| existing.specifier == path)
    {
        out.push(TypeScriptMockRegistration::new(
            path,
            file.to_path_buf(),
            source.line_for_offset(call.span.start as usize),
        ));
    }
    if let Expression::StaticMemberExpression(member) = &call.callee {
        collect_mock_path_from_expression(runner, &member.object, source, file, out);
    }
    // Callbacks, including ones wrapped in another call
    // (`beforeEach(wrap(() => ...))`), may register a mock.
    for argument in &call.arguments {
        if let Some(argument) = argument.as_expression() {
            collect_mock_path_from_expression(runner, argument, source, file, out);
        }
    }
}

/// Extract the mocked module path from a runner mock call (see
/// [`extract_mocks_from_statements`] for the recognised callees). `doMock`
/// is the non-hoisted variant both runners expose (it affects only modules
/// loaded after the call); the adapter cannot prove the observed call
/// reaches the real module, so the owner-module mock guard treats it
/// exactly like `mock` (#4103 shape 2).
///
/// The specifier may be a string, a substitution-free template, Vitest's
/// typed `import("path")` form or Jest's `require.resolve("path")`, seen
/// through parentheses and type assertions; anything else yields
/// [`UNRESOLVED_MOCK_SPECIFIER`] (#4294).
fn mock_path_from_call(
    runner: &MockRunner,
    call: &oxc_ast::ast::CallExpression<'_>,
) -> Option<String> {
    if !runner.is_mock_callee(&call.callee) {
        return None;
    }
    // A spread first argument (`vi.mock(...args)`) is as opaque as a variable.
    let specifier = call
        .arguments
        .first()?
        .as_expression()
        .and_then(|argument| match argument.get_inner_expression() {
            Expression::ImportExpression(import) => string_value(&import.source),
            Expression::CallExpression(resolve)
                if member_parts(&resolve.callee).is_some_and(|(object, property)| {
                    property == "resolve"
                        && matches!(object, Expression::Identifier(ident) if ident.name == "require")
                }) =>
            {
                resolve
                    .arguments
                    .first()
                    .and_then(oxc_ast::ast::Argument::as_expression)
                    .and_then(string_value)
            }
            other => string_value(other),
        });
    Some(specifier.unwrap_or_else(|| UNRESOLVED_MOCK_SPECIFIER.to_string()))
}

/// The value of a string literal or a template without substitutions.
fn string_value(expression: &Expression<'_>) -> Option<String> {
    match expression.get_inner_expression() {
        Expression::StringLiteral(literal) => Some(literal.value.to_string()),
        Expression::TemplateLiteral(template) => {
            template.single_quasi().map(|quasi| quasi.to_string())
        }
        _ => None,
    }
}

/// The registration resolution inputs of one statement list, built once per
/// statement list (#10017): the admission's registration context, the names
/// visible to a registration at this level, and whether `undefined` is
/// unshadowed here. The renamed-alias gate (#10987) reads the same inputs the
/// skip gates read, so both spellings of a registration decide identically.
pub(crate) struct RegistrationScope {
    context: TypeScriptAdmissionContext,
    bound_vitest: Option<std::rc::Rc<DeclarationBindings>>,
    module_setups: std::rc::Rc<ModuleSetups>,
    names: RegistrationNames,
    unshadowed_undefined: bool,
    /// The object-row table loop this list is the body of (#11196).
    row_loop: Option<RowLoop>,
    tap_arguments: super::tap::RegistrationArguments,
}

impl RegistrationScope {
    fn of(scope: &TestScope, unshadowed_undefined: bool) -> Self {
        Self {
            row_loop: scope
                .row_loop
                .clone()
                .filter(|row_loop| row_loop.applies_at(scope.levels.len())),
            context: scope.admission.registration_context(),
            bound_vitest: scope.bound_vitest.clone(),
            module_setups: scope.module_setups.clone(),
            names: RegistrationNames::new(
                scope
                    .levels
                    .iter()
                    .enumerate()
                    .flat_map(|(depth, level)| {
                        level.iter().map(move |(name, _, phase)| {
                            (name.clone(), depth == 0 && *phase == Phase::Declaration)
                        })
                    })
                    .chain(scope.registration_levels.iter().flatten().cloned()),
            ),
            unshadowed_undefined,
            tap_arguments: scope.tap_arguments.clone(),
        }
    }
}

/// Collect the tests under each arm of `if_stmt`. A chain of nested `if`s
/// without braces is one statement of the list that holds it, so it opens no
/// level of its own: that would cost the square of its depth (#20756).
fn collect_tests_from_branches<'s, 'a>(
    if_stmt: &'s oxc_ast::ast::IfStatement<'a>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
    scope: &mut TestScope,
    tests: &mut Vec<TypeScriptTest>,
) {
    // #10438: a registration under a platform or environment guard
    // is indexed so it reaches its owner, marked conditional so its
    // assertions earn no credit. The condition is the guard for the
    // consequent; the alternate runs under its negation.
    let condition = snippet_for_span(
        source.text(),
        if_stmt.test.span().start as usize,
        if_stmt.test.span().end as usize,
    );
    // #18939: `if (todo)` over a literal table's rows. An arm some
    // row takes is known to run; the other arm stays guarded.
    let rows = scope.row_condition(&if_stmt.test);
    for (branch, guard, runs) in std::iter::once((
        &if_stmt.consequent,
        condition.clone(),
        rows.is_some_and(|rows| rows.some_truthy),
    ))
    .chain(if_stmt.alternate.iter().map(|alternate| {
        (
            alternate,
            format!("!({condition})"),
            rows.is_some_and(|rows| rows.some_falsy),
        )
    })) {
        if runs {
            scope.row_branches += 1;
        } else {
            scope.guards.push(guard);
        }
        match branch {
            Statement::BlockStatement(block) => {
                collect_tests_from_statements(&block.body, file, source, imports, scope, tests)
            }
            // Every name, hook and exit in a nested `if` was read with
            // the statement list the outer one is in.
            Statement::IfStatement(nested) if constant_condition_value(&nested.test).is_none() => {
                collect_tests_from_branches(nested, file, source, imports, scope, tests);
            }
            other => collect_tests_from_statements(
                std::slice::from_ref(other),
                file,
                source,
                imports,
                scope,
                tests,
            ),
        }
        if runs {
            scope.row_branches -= 1;
        } else {
            scope.guards.pop();
        }
    }
}

pub(crate) fn collect_tests_from_statements<'s, 'a>(
    statements: &'s [Statement<'a>],
    file: &Path,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
    scope: &mut TestScope,
    tests: &mut Vec<TypeScriptTest>,
) {
    // Zero-parameter function declarations a `test(title, name)` registration
    // in this same statement list can reference by name (RIPR-SPEC-0243).
    // Hoisted, so a declaration after the registration counts. An enclosing
    // scope's function is not resolved: the test's scope bindings come from
    // the registration's scope, not from where the body was written.
    let functions: Vec<_> = statements
        .iter()
        .filter_map(declared_callback_function)
        .collect();
    // Bindings that hold for every test in this scope: variable, function and
    // class declarations and `beforeEach`/`beforeAll` assignments at this
    // level. Collected before any test so a hook written after a test still
    // counts, as it does at runtime.
    let mut level = Vec::new();
    let mut untrusted_hook_entries = Vec::new();
    let mut sites = Vec::new();
    let mut iterables = Vec::new();
    let mut returned = false;
    let mut shared_bindings: Option<ScopeBindings> = None;
    let mut registration_scope: Option<RegistrationScope> = None;
    for stmt in statements {
        if !returned {
            collect_literal_iterables(stmt, declares_block_name, &mut iterables);
        }
        let start = level.len();
        collect_scope_bindings(
            stmt,
            source,
            &mut level,
            &mut sites,
            scope.admission.block_functions_are_lexical,
            HookFacts {
                calls: &scope.hook_calls,
                setups: &scope.module_setups,
            },
            &mut untrusted_hook_entries,
        );
        // A namespace pick declares a name in this scope. Resolve it
        // alongside ordinary declarations so other writes and shadows win.
        if let Some(members) = scope.implementation_tables.declaration_members(stmt) {
            for (name, value, _) in &mut level[start..] {
                if let Some(namespaces) = members.get(name) {
                    *value = ScopeValue::NamespaceMember(namespaces.clone());
                }
            }
        }
        // After a possible early `return`, a binding may never run.
        if returned {
            level[start..]
                .iter_mut()
                .for_each(|entry| entry.1 = ScopeValue::Other);
        }
        returned |= may_return(stmt, source);
    }
    // Keep duplicate-hook race summaries from the original collection. Only
    // actual callback contributions receive the call-identity downgrade.
    for index in untrusted_hook_entries {
        level[index].1 = ScopeValue::Other;
        level[index].2 = Phase::Interleaved;
    }
    // A destructuring or hoisted declaration can also shadow `undefined` at a
    // registration. Nested blocks contribute only names visible after them
    // (`var` and, conservatively, function declarations), so a block-local
    // `let undefined` cannot erase an ordinary registration outside it. Do not
    // enter unrelated function bodies or count test callback parameters here.
    let mut declared_names = Vec::new();
    collect_registration_scope_names(
        statements,
        &mut declared_names,
        scope.admission.block_functions_are_lexical,
    );
    if declared_names.iter().any(|name| name == "undefined")
        && !level.iter().any(|(name, _, _)| name == "undefined")
    {
        level.push((
            "undefined".to_string(),
            ScopeValue::Other,
            Phase::Declaration,
        ));
    }
    scope.sites.extend(sites);
    // A `beforeEach`/`beforeAll` the file declares, or imports from anything
    // but a test runner, is not known to run before each test: its writes are
    // only ambiguous.
    for (hook, phase) in [
        ("beforeAll", Phase::BeforeAll),
        ("beforeEach", Phase::BeforeEach),
    ] {
        let shadowed = scope
            .levels
            .iter()
            .chain(std::iter::once(&level))
            .flatten()
            .any(|(name, _, entry_phase)| name == hook && *entry_phase == Phase::Declaration)
            || imports.iter().any(|import| {
                import.local == hook
                    && (!TEST_RUNNER_MODULES.contains(&import.source.as_str())
                        || import.imported.as_deref() != Some(hook))
            });
        if shadowed {
            for entry in level
                .iter_mut()
                .filter(|(_, _, entry_phase)| *entry_phase == phase)
            {
                entry.1 = ScopeValue::Other;
                entry.2 = Phase::Interleaved;
            }
        }
    }
    scope.levels.push(level);
    scope.hook_levels.push(collect_mocha_setup_hook_bodies(
        statements, source, imports, scope,
    ));
    scope
        .runner_hook_levels
        .push(collect_runner_setup_hook_bodies(
            statements, source, imports, scope,
        ));
    scope.registration_levels.push(
        declared_names
            .into_iter()
            .map(|name| (name, scope.levels.len() == 1))
            .collect(),
    );
    scope.iterables.push(iterables);
    // Filled statement by statement below: a table is read only by what
    // follows its declaration, since a loop ahead of it throws on the
    // uninitialized `const` (review of #19085).
    scope.tables.push(Vec::new());
    // #18939: a `return`, `continue` or `break` before a registration can
    // skip it on every pass, so each later registration in this list is
    // indexed for reach without credit.
    let first_exit = statements.iter().position(may_exit_early);
    // #21749: a hook that calls a skip ends every test of this list.
    scope
        .skipping_functions
        .push(super::runtime_skip::declared_skipping_functions(statements));
    let skipping_hook =
        super::runtime_skip::skipping_hook(statements, &scope.skipping_functions, &|hook| {
            scope
                .levels
                .iter()
                .flatten()
                .any(|(name, _, phase)| name == hook && *phase == Phase::Declaration)
                || imports.iter().any(|import| {
                    import.local == hook
                        && !TEST_RUNNER_MODULES.contains(&import.source.as_str())
                        && import.source != "mocha"
                })
        });
    if let Some(guard) = skipping_hook {
        scope.guards.push(guard.to_string());
    }
    let rowless_tables = super::runtime_skip::declared_empty_tables(
        statements,
        &scope.rowless_tables,
        source.text(),
    );
    scope.rowless_tables.push(rowless_tables);
    let mut exit_guarded = false;
    let unshadowed_undefined = !scope
        .levels
        .iter()
        .flatten()
        .any(|(name, _, _)| name == "undefined");
    // `Deno.test` registers through the runtime's global namespace; a
    // declaration, parameter or import named `Deno` makes it an ordinary call
    // whose callback may never run, so it registers nothing.
    let deno_shadowed = scope
        .levels
        .iter()
        .flatten()
        .any(|(name, _, _)| name == "Deno")
        || scope
            .registration_levels
            .iter()
            .flatten()
            .any(|(name, _)| name == "Deno")
        || imports.iter().any(|import| import.local == "Deno");
    for (index, stmt) in statements.iter().enumerate() {
        if let Some(declared) = index.checked_sub(1).and_then(|at| statements.get(at))
            && let Some(tables) = scope.tables.last_mut()
        {
            collect_literal_tables(declared, tables);
            // Before its initializer runs a `var` reads as `undefined`, and
            // `for (const key in undefined)` runs no pass, so a `var` counts
            // only for the statements after it.
            if let Some(iterables) = scope.iterables.last_mut() {
                collect_literal_iterables(
                    declared,
                    |kind| kind == oxc_ast::ast::VariableDeclarationKind::Var,
                    iterables,
                );
            }
        }
        if !exit_guarded
            && let Some(exit) = first_exit.filter(|exit| index > *exit)
            && let Some(exit) = statements.get(exit)
        {
            scope.guards.push(format!(
                "no earlier exit at {}",
                snippet_for_span(
                    source.text(),
                    exit.span().start as usize,
                    exit.span().end as usize
                )
            ));
            exit_guarded = true;
        }
        if let Some(span) = name_literal_span(stmt) {
            scope.names.push(span);
        }
        if deno_shadowed && statement_call(stmt).is_some_and(|call| deno_test_callee(&call.callee))
        {
            continue;
        }
        // Both bare and awaited roots need runner provenance before an
        // assertion can receive credit. Restrict this check to registration
        // shapes so supported registration loops (including forEach) survive.
        // Keep known writes to registration globals refused as well; local
        // callback/block writes are filtered by the scope collector.
        if let Some(call) = statement_call(stmt)
            && (call_callee_is_active_declaration(call, TestDeclarationRoot::Test)
                || call_callee_is_active_each_declaration(call, TestDeclarationRoot::Test)
                || call_callee_is_active_for_declaration(call, TestDeclarationRoot::Test)
                || conditional_test_factory(call).is_some()
                || call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
                || call_callee_is_active_each_declaration(call, TestDeclarationRoot::Describe)
                || conditional_describe_factory(call).is_some())
            && !{
                // The context and the visible bindings are the same for every
                // registration in this statement list, so they are built once
                // (#10017).
                let resolved = registration_scope
                    .get_or_insert_with(|| RegistrationScope::of(scope, unshadowed_undefined));
                resolved.context.registration_is_known_in(
                    call,
                    call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
                        || call_callee_is_active_each_declaration(
                            call,
                            TestDeclarationRoot::Describe,
                        )
                        || conditional_describe_factory(call).is_some(),
                    &resolved.names,
                ) || describe_spelling_registers_a_test(call, Some(resolved))
            }
        {
            continue;
        }
        // The structural helpers recognize global `undefined`; apply this
        // declaration-scope fence before either a test or suite can donate
        // assertions. Callback-local bindings do not affect registration options.
        if !unshadowed_undefined
            && let Some(call) = statement_call(stmt)
            && (call_callee_is_active_declaration(call, TestDeclarationRoot::Test)
                || call_callee_is_active_each_declaration(call, TestDeclarationRoot::Test)
                || call_callee_is_active_for_declaration(call, TestDeclarationRoot::Test)
                || conditional_test_factory(call).is_some()
                || call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
                || call_callee_is_active_each_declaration(call, TestDeclarationRoot::Describe)
                || conditional_describe_factory(call).is_some())
            && !declaration_options_are_active_with_undefined(call, false)
        {
            continue;
        }
        // Only a call can open a suite. A chain of nested `if`s reads no names,
        // which would cost the square of its depth (#20756).
        if let Some((describe_name, body, guard)) = statement_call(stmt).and_then(|_| {
            // The context and the visible bindings are the same for every
            // registration in this statement list, so they are built once
            // (#10017); the renamed-alias gate reads the same inputs (#10987).
            let resolved = registration_scope
                .get_or_insert_with(|| RegistrationScope::of(scope, unshadowed_undefined));
            describe_body_from_statement(stmt, source, Some(resolved))
                .map(|(name, body)| (name, body, None))
                .or_else(|| {
                    conditional_describe_body(stmt, source)
                        .map(|(name, body, guard)| (name, body, Some(guard)))
                })
        }) {
            // #10629: a `describe.skipIf(cond)` / `describe.runIf(cond)` suite
            // is indexed under its factory call as the guard, like an `if`.
            // #21749: so is a `describe.each(table)` suite without a known row.
            let guard = guard
                .or_else(|| {
                    statement_call(stmt).and_then(|call| {
                        registration_option_skip_condition(call, source, unshadowed_undefined)
                    })
                })
                .or_else(|| {
                    super::runtime_skip::rowless_table(
                        statement_call(stmt)?,
                        &scope.rowless_tables,
                        source.text(),
                    )
                });
            let guarded = guard.is_some();
            if let Some(guard) = guard {
                scope.guards.push(guard);
            }
            // `describe.each(...)('x', (cart) => ...)` binds its parameters
            // for every test inside.
            scope.levels.push(
                statement_callback_parameter_names(stmt)
                    .into_iter()
                    .map(|name| (name, ScopeValue::Other, Phase::Declaration))
                    .collect(),
            );
            scope.iterables.push(Vec::new());
            scope.tables.push(Vec::new());
            scope.describe_names.push(describe_name);
            let focused_suite =
                statement_call(stmt).is_some_and(super::focused_registration::call_is_focused);
            scope.focused_suites += usize::from(focused_suite);
            let inherited_strict = scope.admission.block_functions_are_lexical;
            scope.admission.block_functions_are_lexical |= statement_callback_is_strict(stmt);
            collect_tests_from_statements(body, file, source, imports, scope, tests);
            scope.admission.block_functions_are_lexical = inherited_strict;
            scope.focused_suites -= usize::from(focused_suite);
            scope.describe_names.pop();
            scope.tables.pop();
            scope.iterables.pop();
            scope.levels.pop();
            if guarded {
                scope.guards.pop();
            }
            continue;
        }
        if let Statement::IfStatement(if_stmt) = stmt
            && constant_condition_value(&if_stmt.test).is_none()
        {
            collect_tests_from_branches(if_stmt, file, source, imports, scope, tests);
            continue;
        }
        // #10501: a loop over data static analysis cannot enumerate may run
        // zero or many times, so its registrations are indexed for reach under
        // the loop head as their guard and earn no assertion credit.
        let unprovable_loop = if loop_body_from_statement(stmt, scope).is_none() {
            unprovable_loop_body(stmt, source)
        } else {
            None
        };
        if let Some((guard, loop_bindings, body)) = unprovable_loop {
            scope.guards.push(guard);
            scope.levels.push(
                loop_bindings
                    .into_iter()
                    .map(|name| (name, ScopeValue::Other, Phase::Declaration))
                    .collect(),
            );
            scope.iterables.push(Vec::new());
            scope.tables.push(Vec::new());
            let inherited_strict = scope.admission.block_functions_are_lexical;
            scope.admission.block_functions_are_lexical |= statement_callback_is_strict(stmt);
            collect_tests_from_statements(body, file, source, imports, scope, tests);
            scope.admission.block_functions_are_lexical = inherited_strict;
            scope.tables.pop();
            scope.iterables.pop();
            scope.levels.pop();
            scope.guards.pop();
            continue;
        }
        if let Some((loop_bindings, body)) = loop_body_from_statement(stmt, scope) {
            // A `for`/`for...of`/`for...in` or `.forEach` callback body
            // registers its tests once per iteration; its loop variables or
            // callback parameters shadow every enclosing binding. A member
            // destructured from a table of namespace imports is that member
            // of each namespace (#13592).
            let loop_tables = scope.loop_tables(stmt);
            let outer_tables = scope.narrow_to_rows_that_run(stmt);
            let members = scope
                .implementation_tables
                .loop_members(stmt, source.text(), |name| {
                    // `Object` must be the global: no binding anywhere in
                    // the file, the file level included, nor an import.
                    let from = usize::from(name != "Object");
                    scope
                        .levels
                        .iter()
                        .skip(from)
                        .flatten()
                        .any(|(bound, _, _)| bound == name)
                        || (name == "Object"
                            && imports.iter().any(|import| import.local == "Object"))
                });
            scope.levels.push(
                loop_bindings
                    .into_iter()
                    .map(|name| {
                        let value = members
                            .iter()
                            .find(|(member, _)| *member == name)
                            .map_or(ScopeValue::Other, |(_, namespaces)| {
                                ScopeValue::NamespaceMember(namespaces.clone())
                            });
                        (name, value, Phase::Declaration)
                    })
                    .collect(),
            );
            scope.iterables.push(Vec::new());
            scope.tables.push(loop_tables);
            let inherited_strict = scope.admission.block_functions_are_lexical;
            scope.admission.block_functions_are_lexical |= statement_callback_is_strict(stmt);
            // #11196: a `for (const t of <object-row table>)` loop over one
            // registration reads the registration once per row.
            let inherited_row_loop = scope.row_loop.take();
            scope.row_loop = row_loop_of(stmt, statements, body, source, scope.levels.len());
            collect_tests_from_statements(body, file, source, imports, scope, tests);
            scope.row_loop = inherited_row_loop;
            scope.admission.block_functions_are_lexical = inherited_strict;
            scope.tables.pop();
            if let Some(outer_tables) = outer_tables {
                scope.tables = outer_tables;
            }
            scope.iterables.pop();
            scope.levels.pop();
            continue;
        }
        // An enclosing describe body or describe callback parameter that
        // re-declares an imported assertion binding shadows it for every test
        // inside (#4638 review). `levels[0]` is the file's own top level,
        // where the import itself lives.
        let assertion_bindings = scope
            .assertion_bindings
            .without_shadowed(|name| {
                scope
                    .levels
                    .iter()
                    .skip(1)
                    .flatten()
                    .any(|(bound, _, _)| bound == name)
            })
            .with_block_function_scope(scope.admission.block_functions_are_lexical);
        let resolved = registration_scope
            .get_or_insert_with(|| RegistrationScope::of(scope, unshadowed_undefined));
        if let Some(mut test) = test_from_statement(
            stmt,
            file,
            source,
            &scope.describe_names,
            &assertion_bindings,
            &functions,
            Some(resolved),
        ) {
            let mut alias_guard = None;
            if let Some(call) = statement_call(stmt) {
                if let Some(original) = source.original {
                    wrapped_callee::restore_registration(
                        &mut test,
                        original,
                        call,
                        referenced_callback_function(call, &functions, source),
                    );
                }
                test.assertion_admission = scope.admission.admission_of(call, &test.assertions);
                alias_guard = scope
                    .admission
                    .conditional_alias_guard(call)
                    .map(str::to_owned)
                    .or_else(|| {
                        super::runtime_skip::rowless_table(
                            call,
                            &scope.rowless_tables,
                            source.text(),
                        )
                    })
                    .or_else(|| {
                        let skips = call
                            .arguments
                            .iter()
                            .any(|argument| super::runtime_skip::skip_calls(argument).any())
                            || referenced_callback_function(call, &functions, source).is_some_and(
                                |function| super::runtime_skip::function_skip_calls(function).any(),
                            );
                        skips.then(|| super::runtime_skip::SKIPPED_IN_BODY.to_string())
                    })
                    .or_else(|| {
                        registration_option_skip_condition(call, source, unshadowed_undefined)
                    })
                    // #22919: `test.skipIf(cond)(..)`, as for a suite.
                    .or_else(|| {
                        conditional_test_factory(call).map(|factory| {
                            snippet_for_span(
                                source.text(),
                                factory.span.start as usize,
                                factory.span.end as usize,
                            )
                        })
                    });
            }
            // Test callback parameters (`it.each` rows, Vitest fixtures)
            // shadow every enclosing binding of the same name.
            let mut parameters: Vec<ScopeEntry> = statement_callback_parameter_names(stmt)
                .into_iter()
                .map(|name| (name, ScopeValue::Other, Phase::Declaration))
                .collect();
            // A destructured Playwright fixture that constructs a class binds
            // its local name to that class (SPEC-0243 rule 23).
            let mut provided_names: Vec<String> = Vec::new();
            let mut parameter_end = None;
            if let (Some(fixtures), Some(call)) = (&scope.fixtures, statement_call(stmt))
                && let Some(provided) = fixtures.parameters_of(call)
            {
                for (name, class) in provided.bindings {
                    if let Some(entry) = parameters.iter_mut().find(|entry| entry.0 == name) {
                        entry.1 = ScopeValue::Constructed(class);
                        provided_names.push(name);
                    }
                }
                parameter_end = Some(provided.parameter_end - call.span.start as usize);
                scope.sites.extend(provided.sites);
            }
            // Tests with no parameters of their own see the same scope, so
            // they share one resolved list (#10017).
            test.scope_bindings = if parameters.is_empty() {
                shared_bindings
                    .get_or_insert_with(|| scope.resolve_with(Vec::new()).into())
                    .clone()
            } else {
                let mut resolved = scope.resolve_with(parameters);
                for binding in &mut resolved {
                    if provided_names.contains(&binding.name) {
                        binding.parameter_end = parameter_end;
                    }
                }
                resolved.into()
            };
            test.setup_hook_bodies = scope.hook_levels.iter().flatten().cloned().collect();
            test.runner_setup_hook_bodies =
                scope.runner_hook_levels.iter().flatten().cloned().collect();
            // #17986: a focused registration elsewhere in the file keeps the
            // runner from running this test.
            let focused_elsewhere = scope.file_focus.filter(|_| {
                scope.focused_suites == 0
                    && !statement_call(stmt)
                        .is_some_and(super::focused_registration::call_is_focused)
            });
            if !scope.guards.is_empty() || alias_guard.is_some() || focused_elsewhere.is_some() {
                // Fail-closed cap: the test still reaches its owner, but a
                // registration that may not happen cannot credit an oracle.
                // A conditional runner alias (`cond ? test.skip : test`) is
                // one more guard (#18016 review).
                let conditions: Vec<&str> = scope
                    .guards
                    .iter()
                    .map(String::as_str)
                    .chain(alias_guard.as_deref())
                    .chain(focused_elsewhere)
                    .collect();
                test.conditional_registration = Some(conditions.join(" && "));
                test.assertions.clear();
                test.assertion_admission = TypeScriptAssertionAdmission::Unresolved;
            }
            tests.push(test);
        }
    }
    if exit_guarded {
        scope.guards.pop();
    }
    if skipping_hook.is_some() {
        scope.guards.pop();
    }
    scope.rowless_tables.pop();
    scope.skipping_functions.pop();
    scope.tables.pop();
    scope.iterables.pop();
    scope.registration_levels.pop();
    scope.hook_levels.pop();
    scope.runner_hook_levels.pop();
    scope.levels.pop();
}

fn file_has_vitest_jest_setup_provenance(imports: &[TypeScriptImport]) -> bool {
    imports.iter().any(|import| {
        import_hook_name(import).is_some_and(|hook| {
            matches!(hook, "beforeEach" | "beforeAll") && runner_module_trusts_hooks(&import.source)
        })
    })
}

/// Read the file's runner signals once, using the same projected text as
/// the hook collectors. Every arm of a top-level `else if` can open another
/// statement list, but none changes the file's imports or text (#22866).
fn setup_hook_admission(
    imports: &[TypeScriptImport],
    source: &str,
) -> Option<SetupHookBodyAdmission> {
    if file_has_mocha_provenance(imports, source) {
        Some(SetupHookBodyAdmission::Mocha)
    } else if file_has_vitest_jest_setup_provenance(imports)
        || file_has_vitest_jest_runner_signal(imports, source)
    {
        Some(SetupHookBodyAdmission::Runner)
    } else {
        None
    }
}

fn file_has_vitest_jest_runner_signal(imports: &[TypeScriptImport], source: &str) -> bool {
    imports.iter().any(|import| {
        import.source == "vitest"
            || runner_module_trusts_hooks(&import.source)
            || import.source.starts_with("@jest/")
    }) || member_use_in_text(source, "vi")
        || member_use_in_text(source, "jest")
}

fn runner_module_trusts_hooks(source: &str) -> bool {
    TEST_RUNNER_MODULES.contains(&source) || source.starts_with("@jest/") || source == "jest"
}

fn import_hook_name(import: &TypeScriptImport) -> Option<&str> {
    import.imported.as_deref().or(Some(import.local.as_str()))
}

/// `true` when `import` is the test runner's binding for setup hook `hook`.
fn trusted_runner_hook_import(import: &TypeScriptImport, hook: &str) -> bool {
    import_hook_name(import) == Some(hook) && runner_module_trusts_hooks(&import.source)
}

/// RIPR-SPEC-0246 rule 7: the body source of each synchronous mocha setup
/// hook (`before`, `beforeEach`, `beforeAll`) registered directly in this
/// statement list, in source order.
fn collect_mocha_setup_hook_bodies(
    statements: &[Statement<'_>],
    source: &str,
    imports: &[TypeScriptImport],
    scope: &TestScope,
) -> Vec<String> {
    if !matches!(
        scope.setup_hook_admission,
        Some(SetupHookBodyAdmission::Mocha)
    ) {
        return Vec::new();
    }
    collect_admitted_setup_hook_bodies(
        statements,
        source,
        imports,
        scope,
        &["before", "beforeEach", "beforeAll"],
        SetupHookBodyAdmission::Mocha,
        |import, hook| import.source == "mocha" && import.imported.as_deref() == Some(hook),
    )
}

/// #22352: vitest/jest `beforeEach`/`beforeAll` bodies for object-literal
/// member replacement. Not fed to mocha hook-owner abstention.
fn collect_runner_setup_hook_bodies(
    statements: &[Statement<'_>],
    source: &str,
    imports: &[TypeScriptImport],
    scope: &TestScope,
) -> Vec<String> {
    if !matches!(
        scope.setup_hook_admission,
        Some(SetupHookBodyAdmission::Runner)
    ) {
        return Vec::new();
    }
    collect_admitted_setup_hook_bodies(
        statements,
        source,
        imports,
        scope,
        &["beforeEach", "beforeAll"],
        SetupHookBodyAdmission::Runner,
        trusted_runner_hook_import,
    )
}

#[derive(Clone, Copy)]
enum SetupHookBodyAdmission {
    Mocha,
    Runner,
}

/// Source of a hook callback when it is admitted for extraction.
fn setup_hook_callback_text(
    argument: &oxc_ast::ast::Argument<'_>,
    source: &str,
    admission: SetupHookBodyAdmission,
) -> Option<String> {
    match (argument, admission) {
        (
            oxc_ast::ast::Argument::ArrowFunctionExpression(arrow),
            SetupHookBodyAdmission::Runner,
        ) if arrow.params.items.is_empty() && arrow.params.rest.is_none() && arrow.expression => {
            let body = &arrow.body;
            if !body.directives.is_empty() {
                return None;
            }
            let [Statement::ExpressionStatement(statement)] = body.statements.as_slice() else {
                return None;
            };
            source
                .get(statement.span.start as usize..statement.span.end as usize)
                .map(str::to_string)
        }
        (
            oxc_ast::ast::Argument::ArrowFunctionExpression(arrow),
            SetupHookBodyAdmission::Runner,
        ) if arrow.params.items.is_empty() && arrow.params.rest.is_none() && !arrow.expression => {
            hook_block_body_text(&arrow.body.statements, source, false)
        }
        (oxc_ast::ast::Argument::FunctionExpression(function), SetupHookBodyAdmission::Runner)
            if !function.generator
                && function.params.items.is_empty()
                && function.params.rest.is_none() =>
        {
            let body = function.body.as_ref()?;
            hook_block_body_text(&body.statements, source, false)
        }
        (oxc_ast::ast::Argument::ArrowFunctionExpression(arrow), SetupHookBodyAdmission::Mocha)
            if !arrow.r#async
                && !arrow.expression
                && arrow.params.items.is_empty()
                && arrow.params.rest.is_none() =>
        {
            hook_block_body_text(&arrow.body.statements, source, true)
        }
        (oxc_ast::ast::Argument::FunctionExpression(function), SetupHookBodyAdmission::Mocha)
            if !function.r#async
                && !function.generator
                && function.params.items.is_empty()
                && function.params.rest.is_none() =>
        {
            let body = function.body.as_ref()?;
            hook_block_body_text(&body.statements, source, true)
        }
        _ => None,
    }
}

/// Top-level hook callback statements, one source slice per `Statement`.
fn setup_hook_callback_statement_texts(
    argument: &oxc_ast::ast::Argument<'_>,
    source: &str,
    admission: SetupHookBodyAdmission,
) -> Option<Vec<String>> {
    match (argument, admission) {
        (
            oxc_ast::ast::Argument::ArrowFunctionExpression(arrow),
            SetupHookBodyAdmission::Runner,
        ) if arrow.params.items.is_empty() && arrow.params.rest.is_none() && arrow.expression => {
            let body = &arrow.body;
            if !body.directives.is_empty() {
                return None;
            }
            let [Statement::ExpressionStatement(statement)] = body.statements.as_slice() else {
                return None;
            };
            source
                .get(statement.span.start as usize..statement.span.end as usize)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| vec![text.to_string()])
        }
        (
            oxc_ast::ast::Argument::ArrowFunctionExpression(arrow),
            SetupHookBodyAdmission::Runner,
        ) if arrow.params.items.is_empty() && arrow.params.rest.is_none() && !arrow.expression => {
            hook_statement_texts(&arrow.body.statements, source, false)
        }
        (oxc_ast::ast::Argument::FunctionExpression(function), SetupHookBodyAdmission::Runner)
            if !function.generator
                && function.params.items.is_empty()
                && function.params.rest.is_none() =>
        {
            let body = function.body.as_ref()?;
            hook_statement_texts(&body.statements, source, false)
        }
        _ => None,
    }
}

fn hook_statement_texts(
    body: &[Statement<'_>],
    source: &str,
    reject_return: bool,
) -> Option<Vec<String>> {
    let mut statements = Vec::new();
    for statement in body {
        let text = source
            .get(statement.span().start as usize..statement.span().end as usize)
            .map(str::trim)
            .unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        if reject_return && identifier_in_text(text, "return") {
            return None;
        }
        statements.push(text.to_string());
    }
    if statements.is_empty() {
        None
    } else {
        Some(statements)
    }
}

fn hook_block_body_text(
    body: &[Statement<'_>],
    source: &str,
    reject_return: bool,
) -> Option<String> {
    let (first, last) = (body.first()?, body.last()?);
    let text = source
        .get(first.span().start as usize..last.span().end as usize)
        .unwrap_or_default();
    if text.is_empty() || (reject_return && identifier_in_text(text, "return")) {
        return None;
    }
    Some(text.to_string())
}

/// Bodies of parameterless setup hooks admitted by [`HookCalls`].
fn collect_admitted_setup_hook_bodies(
    statements: &[Statement<'_>],
    source: &str,
    imports: &[TypeScriptImport],
    scope: &TestScope,
    hook_names: &[&str],
    admission: SetupHookBodyAdmission,
    trusted_import: impl Fn(&TypeScriptImport, &str) -> bool,
) -> Vec<String> {
    let mut bodies = Vec::new();
    for stmt in statements {
        let Statement::ExpressionStatement(statement) = stmt else {
            continue;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            continue;
        };
        let Expression::Identifier(callee) = &call.callee else {
            continue;
        };
        let hook = callee.name.as_str();
        if !hook_names.contains(&hook) {
            continue;
        }
        let declared = scope
            .levels
            .iter()
            .flatten()
            .any(|(name, _, phase)| name == hook && *phase == Phase::Declaration);
        let imported_elsewhere = imports
            .iter()
            .any(|import| import.local == hook && !trusted_import(import, hook));
        if declared || imported_elsewhere {
            continue;
        }
        let Some(argument) = call.arguments.last() else {
            continue;
        };
        let runner_callback_admitted = matches!(admission, SetupHookBodyAdmission::Runner)
            && setup_hook_callback_statement_texts(argument, source, admission).is_some();
        if !scope.hook_calls.contains(call) && !runner_callback_admitted {
            continue;
        }
        match admission {
            SetupHookBodyAdmission::Runner => {
                let Some(statements) =
                    setup_hook_callback_statement_texts(argument, source, admission)
                else {
                    continue;
                };
                bodies.extend(statements);
            }
            SetupHookBodyAdmission::Mocha => {
                let Some(text) = setup_hook_callback_text(argument, source, admission) else {
                    continue;
                };
                if !text.is_empty() {
                    bodies.push(text);
                }
            }
        }
    }
    bodies
}

/// Whether the file reads as a mocha file: it imports `mocha` or `chai`
/// (mocha's usual assertion library) and shows no jest, vitest, bun, ava or
/// `node:test` signal, whether by import or by a `jest.` / `vi.` global use.
fn file_has_mocha_provenance(imports: &[TypeScriptImport], source: &str) -> bool {
    let mocha_hint = imports.iter().any(|import| {
        import.source == "mocha" || import.source == "chai" || import.source.starts_with("chai-")
    });
    let other_runner = imports.iter().any(|import| {
        TEST_RUNNER_MODULES.contains(&import.source.as_str())
            || matches!(import.source.as_str(), "jest" | "ava")
            || import.source.starts_with("@jest/")
            || import.source.starts_with("@vitest/")
    }) || ["jest", "vi"]
        .iter()
        .any(|global| member_use_in_text(source, global));
    mocha_hint && !other_runner
}

/// Whether `word` appears in `text` as a whole identifier.
fn identifier_in_text(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(idx, _)| {
        let before = text[..idx].chars().next_back();
        let after = text[idx + word.len()..].chars().next();
        !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
            && !after
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
    })
}

/// Whether `name.` appears in `text` as a whole identifier followed by a
/// member access (`jest.fn`, `vi.mock`), comments and strings included.
fn member_use_in_text(text: &str, name: &str) -> bool {
    // The scaling fixtures contain no runner signal, so every search
    // examines the full input.
    #[cfg(test)]
    RUNNER_SEARCH_BYTES.set(RUNNER_SEARCH_BYTES.get() + text.len());
    text.match_indices(name).any(|(idx, _)| {
        let before = text[..idx].chars().next_back();
        text[idx + name.len()..].starts_with('.')
            && !before.is_some_and(|ch| {
                crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.'
            })
    })
}

/// Modules whose `beforeEach`/`beforeAll` run before every test in scope.
const TEST_RUNNER_MODULES: [&str; 5] = [
    "vitest",
    "@jest/globals",
    "bun:test",
    "node:test",
    "ubqtest",
];

/// The enclosing scopes of the statements being walked.
#[derive(Default)]
pub(crate) struct TestScope {
    /// File-wide runner signals. Identity and shadowing still depend on the
    /// statement list where each hook occurs.
    setup_hook_admission: Option<SetupHookBodyAdmission>,
    /// The callable identity captured at each hook registration.
    hook_calls: HookCalls,
    /// What the file's testing modules may replace.
    module_setups: std::rc::Rc<ModuleSetups>,
    /// Describe names, outermost first.
    describe_names: Vec<String>,
    /// Name bindings of the file and each enclosing describe, outermost first.
    levels: Vec<Vec<ScopeEntry>>,
    /// Per statement list being walked (the file and each enclosing
    /// describe), outermost first: the bodies of its mocha setup hooks
    /// (RIPR-SPEC-0246 rule 7).
    hook_levels: Vec<Vec<String>>,
    /// Vitest/jest `beforeEach`/`beforeAll` bodies for the same scopes (#22352).
    runner_hook_levels: Vec<Vec<String>>,
    /// Lexical registration declarations, including hoisted block `var`
    /// names, retained while descending into suites. The flag identifies
    /// file declarations eligible for the immutable import exemption.
    registration_levels: Vec<Vec<(String, bool)>>,
    /// Per entry of `levels`: the `const` names that level binds to a
    /// non-empty array or object literal, so a loop over one of them is
    /// known to register its tests at least once.
    iterables: Vec<Vec<(String, IterableLiteral)>>,
    /// Source offsets of every declaration and hook write the walk recorded.
    sites: Vec<usize>,
    /// Spans of string literals passed first to a call statement: describe
    /// and test names, `vi.mock('../src/cart')` paths.
    names: Vec<std::ops::Range<usize>>,
    /// The file's imported assertion-library bindings (`node:assert`, chai;
    /// #4547), credited in every test body.
    assertion_bindings: TypeScriptAssertionBindings,
    bound_vitest: Option<std::rc::Rc<DeclarationBindings>>,
    /// File-wide facts for each test's assertion admission (#5524).
    admission: TypeScriptAdmissionContext,
    /// The unevaluated `if` conditions the statements being walked sit
    /// under, outermost first (#10438).
    guards: Vec<String>,
    /// The fixtures a Playwright `base.extend` constructs (SPEC-0243 rule 23).
    fixtures: Option<super::fixture_receivers::PlaywrightFixtures>,
    /// The object-row table loop whose body is being walked (#11196).
    row_loop: Option<RowLoop>,
    tap_arguments: super::tap::RegistrationArguments,
    /// File-level tables of namespace imports a loop may run a suite over
    /// (#13592, unjs/ohash).
    implementation_tables: super::implementation_tables::ImplementationTables,
    /// Per entry of `levels`: the names that level binds to literal table
    /// data and the values each takes, one per iteration for a loop binding
    /// (#18939). A name missing here is unknown.
    tables: Vec<Vec<(String, Vec<TableValue>)>>,
    /// How the file uses each name: a table the file may change is not read.
    table_uses: TableUses,
    /// Branches the walk is inside whose condition was decided from a
    /// table's rows. Inside one, only the rows that took the branch remain,
    /// so a binding with more than one value is no longer read.
    row_branches: usize,
    /// #17986: the condition text of a focused registration in the file that
    /// its runner honours, so its unfocused tests do not run.
    file_focus: Option<&'static str>,
    /// How many enclosing suites of the statements being walked are focused.
    focused_suites: usize,
    /// Per statement list being walked: the names it declares, and whether
    /// each is a parameter table that may hold no row (#21749).
    rowless_tables: Vec<Vec<(String, bool)>>,
    /// Per statement list being walked: the functions it declares, and whether
    /// each calls a skip when a runner calls it (#21749).
    skipping_functions: Vec<Vec<(String, bool)>>,
}

/// One binding a scope-level statement makes, and when it runs.
type ScopeEntry = (String, ScopeValue, Phase);

/// When a scope-level write runs relative to a test in that scope, in order:
/// declarations while the file or `describe` callback runs, then `beforeAll`
/// hooks, then writes that may run between tests (another test, an
/// `afterEach` hook, a nested `describe`), then `beforeEach` hooks, which
/// reset the name before every test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Declaration,
    BeforeAll,
    Interleaved,
    BeforeEach,
}

/// What one setup statement binds a name to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ScopeValue {
    /// `let cart: Cart;`: declared here, assigned elsewhere or never.
    Declared,
    /// `new Cart()` / `new shop.Cart()`, by constructor text.
    Constructed(String),
    /// Anything else, including a shadowing function, class or parameter.
    Other,
    /// A same-named member destructured from one or more namespace imports.
    NamespaceMember(Vec<String>),
}

impl TestScope {
    /// Resolve every bound name to its innermost scope. Within that scope the
    /// last hook write decides, since hooks run after the declarations and
    /// before every test; a `beforeAll` write is ambiguous when an enclosing
    /// `beforeEach` also writes the name. Without a hook write the name is constructed only
    /// when every declaration of it constructs the same class; a declaration
    /// without an initializer is neutral.
    fn resolve_with(&self, innermost: Vec<ScopeEntry>) -> Vec<TypeScriptScopeBinding> {
        let mut resolved: Vec<TypeScriptScopeBinding> = Vec::new();
        let levels: Vec<&Vec<ScopeEntry>> = std::iter::once(&innermost)
            .chain(self.levels.iter().rev())
            .collect();
        // Each level grouped by name once, in source order within a name, so a
        // file with thousands of top-level bindings is not rescanned per name
        // (#10017). The map is ordered, which keeps the output order that the
        // sorted, deduplicated name list gave before.
        let grouped: Vec<std::collections::BTreeMap<&str, Vec<(&ScopeValue, Phase)>>> = levels
            .iter()
            .map(|level| {
                let mut by_name: std::collections::BTreeMap<&str, Vec<(&ScopeValue, Phase)>> =
                    std::collections::BTreeMap::new();
                for (name, value, phase) in level.iter() {
                    by_name
                        .entry(name.as_str())
                        .or_default()
                        .push((value, *phase));
                }
                by_name
            })
            .collect();
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for (depth, by_name) in grouped.iter().enumerate() {
            for (&name, found) in by_name {
                if !seen.insert(name) {
                    continue;
                }
                let mut writes = found.clone();
                // Stable: source order is kept within a phase.
                writes.sort_by_key(|(_, phase)| *phase);
                let constructed_by = match writes.last() {
                    // An enclosing `beforeEach` runs after this `beforeAll`.
                    Some((_, Phase::BeforeAll))
                        if grouped[depth + 1..].iter().any(|outer| {
                            outer.get(name).is_some_and(|outer_writes| {
                                outer_writes
                                    .iter()
                                    .any(|(_, phase)| *phase == Phase::BeforeEach)
                            })
                        }) =>
                    {
                        None
                    }
                    Some((value, phase)) if *phase != Phase::Declaration => match value {
                        ScopeValue::Constructed(constructor) => Some(constructor.clone()),
                        ScopeValue::Declared
                        | ScopeValue::Other
                        | ScopeValue::NamespaceMember(_) => None,
                    },
                    _ => {
                        let mut constructors = writes.iter().filter_map(|(value, _)| match value {
                            ScopeValue::Declared => None,
                            ScopeValue::Constructed(constructor) => Some(Some(constructor)),
                            ScopeValue::Other | ScopeValue::NamespaceMember(_) => Some(None),
                        });
                        let first = constructors.next().flatten();
                        first
                            .filter(|first| constructors.all(|next| next == Some(*first)))
                            .cloned()
                    }
                };
                // Only a single, unambiguous declaration can supply a namespace member.
                let namespace_member_of = match writes.as_slice() {
                    [(ScopeValue::NamespaceMember(namespaces), Phase::Declaration)] => {
                        namespaces.clone()
                    }
                    _ => Vec::new(),
                };
                resolved.push(TypeScriptScopeBinding {
                    name: name.to_string(),
                    constructed_by,
                    namespace_member_of,
                    // `levels` is the test's own parameters, then the
                    // enclosing levels innermost first; the last is the file.
                    file_level: depth > 0 && depth == levels.len() - 1,
                    parameter_end: None,
                });
            }
        }
        resolved
    }
}

/// What the file says about its hooks, for [`collect_scope_bindings`].
#[derive(Clone, Copy)]
struct HookFacts<'a> {
    calls: &'a HookCalls,
    setups: &'a ModuleSetups,
}

/// Record the names one scope-level statement binds for every test in the
/// scope: declarations, assignments made by a `beforeEach`/`beforeAll` hook,
/// and, as ambiguous, writes made by any other callback at this level (a
/// sibling test, an `afterEach` hook, a nested `describe`). A callback's own
/// local declarations stay local.
/// `sites` receives the source offset of every write recorded here, so the
/// caller can tell them from writes this walk does not see.
fn collect_scope_bindings(
    stmt: &Statement<'_>,
    source: &str,
    out: &mut Vec<ScopeEntry>,
    sites: &mut Vec<usize>,
    block_functions_are_lexical: bool,
    hooks: HookFacts<'_>,
    untrusted_hook_entries: &mut Vec<usize>,
) {
    match stmt {
        // `declare` forms are erased before the test runs: no runtime binding.
        Statement::VariableDeclaration(declaration) if declaration.declare => {}
        Statement::FunctionDeclaration(function) if function.declare => {}
        Statement::ClassDeclaration(class) if class.declare => {}
        Statement::VariableDeclaration(declaration) => {
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(identifier) = &declarator.id {
                    let value = match &declarator.init {
                        None => ScopeValue::Declared,
                        Some(init) => match hooks.setups.helpers.instance(init) {
                            Some(class) => ScopeValue::Constructed(class),
                            None => constructed_value(init),
                        },
                    };
                    sites.push(identifier.span.start as usize);
                    out.push((identifier.name.to_string(), value, Phase::Declaration));
                } else {
                    let instances = hooks.setups.helpers.destructured(declarator);
                    for identifier in declarator.id.get_binding_identifiers() {
                        let at = identifier.span.start as usize;
                        let value = match instances.iter().find(|(_, _, taken)| *taken == at) {
                            Some((_, class, _)) => {
                                sites.push(at);
                                ScopeValue::Constructed(class.clone())
                            }
                            None => ScopeValue::Other,
                        };
                        out.push((identifier.name.to_string(), value, Phase::Declaration));
                    }
                }
            }
        }
        Statement::FunctionDeclaration(function) => {
            if let Some(identifier) = &function.id {
                out.push((
                    identifier.name.to_string(),
                    ScopeValue::Other,
                    Phase::Declaration,
                ));
            }
        }
        Statement::ClassDeclaration(class) => {
            if let Some(identifier) = &class.id {
                out.push((
                    identifier.name.to_string(),
                    ScopeValue::Other,
                    Phase::Declaration,
                ));
            }
        }
        Statement::ExpressionStatement(_) => {
            let Some(call) = statement_call(stmt) else {
                return;
            };
            let phase = match &call.callee {
                Expression::Identifier(callee) if callee.name == "beforeAll" => Phase::BeforeAll,
                Expression::Identifier(callee) if callee.name == "beforeEach" => Phase::BeforeEach,
                _ => Phase::Interleaved,
            };
            for argument in &call.arguments {
                let Some(body) = function_body_statements_from_argument(argument) else {
                    continue;
                };
                let block_functions_are_lexical =
                    block_functions_are_lexical || argument_has_use_strict(argument);
                // A generator hook's body does not run when the hook is
                // called (Vitest awaits the returned generator object).
                let phase = match argument {
                    oxc_ast::ast::Argument::FunctionExpression(function) if function.generator => {
                        Phase::Interleaved
                    }
                    _ => phase,
                };
                // Writes to the callback's own parameters and declarations
                // stay in it.
                let mut locals: Vec<ScopeEntry> = argument_parameter_names(argument)
                    .into_iter()
                    .map(|name| (name, ScopeValue::Other, Phase::Declaration))
                    .collect();
                for inner in body {
                    collect_scope_bindings(
                        inner,
                        source,
                        &mut locals,
                        &mut Vec::new(),
                        block_functions_are_lexical,
                        hooks,
                        &mut Vec::new(),
                    );
                }
                locals.retain(|(_, _, phase)| *phase == Phase::Declaration);
                let mut declared_names = Vec::new();
                collect_registration_scope_names(
                    body,
                    &mut declared_names,
                    block_functions_are_lexical,
                );
                locals.extend(
                    declared_names
                        .into_iter()
                        .map(|name| (name, ScopeValue::Other, Phase::Declaration)),
                );
                let mut writes = Vec::new();
                let mut returned = false;
                // Testing modules and component fixtures this callback makes
                // (#18085, #22401).
                let modules = super::nest_testing_module::testing_modules(body, hooks.setups);
                for inner in body {
                    // Only a runner hook's writes are recorded; any other
                    // callback's writes stay unrecorded, so they withhold.
                    let mut callback_sites = Vec::new();
                    let start = writes.len();
                    collect_hook_assignment(
                        inner,
                        source,
                        &mut writes,
                        &mut callback_sites,
                        &modules,
                        hooks.setups,
                    );
                    if phase != Phase::Interleaved {
                        sites.extend(callback_sites);
                    }
                    // A write after a possible early `return` may not run.
                    if returned {
                        writes[start..]
                            .iter_mut()
                            .for_each(|write| write.1 = ScopeValue::Other);
                    }
                    returned |= may_return(inner, source);
                }
                let writes: Vec<ScopeEntry> = writes
                    .into_iter()
                    .filter(|(name, _)| !locals.iter().any(|(local, _, _)| local == name))
                    .map(|(name, value)| match phase {
                        Phase::Interleaved => (name, ScopeValue::Other, phase),
                        _ => (name, value, phase),
                    })
                    .collect();
                // Two hooks of one kind writing the same name may run in
                // parallel (Vitest `sequence.hooks: 'parallel'`): neither
                // write is known to be last.
                let raced: Vec<String> = writes
                    .iter()
                    .filter(|(name, _, _)| {
                        phase != Phase::Interleaved
                            && out
                                .iter()
                                .any(|(bound, _, earlier)| bound == name && *earlier == phase)
                    })
                    .map(|(name, _, _)| name.clone())
                    .collect();
                let start = out.len();
                out.extend(writes);
                if phase != Phase::Interleaved && !hooks.calls.contains(call) {
                    untrusted_hook_entries.extend(start..out.len());
                }
                out.extend(
                    raced
                        .into_iter()
                        .map(|name| (name, ScopeValue::Other, phase)),
                );
            }
        }
        _ => {}
    }
}

/// A hook statement `name = <expr>;` binds `name`. Any other statement that
/// may assign a name (a nested block, a loop, a compound or destructuring
/// assignment) marks every name it assigns as ambiguous, read from its text
/// because the adapter has no nested-statement walk.
fn collect_hook_assignment(
    stmt: &Statement<'_>,
    source: &str,
    out: &mut Vec<(String, ScopeValue)>,
    sites: &mut Vec<usize>,
    modules: &[super::nest_testing_module::TestingModule],
    setups: &ModuleSetups,
) {
    match stmt {
        Statement::BlockStatement(block) => {
            let mut locals = Vec::new();
            // Every direct declaration belongs to this block; nested `var`
            // declarations also belong to the surrounding callback.
            collect_registration_scope_names(&block.body, &mut locals, true);
            let mut writes = Vec::new();
            for inner in &block.body {
                collect_hook_assignment(inner, source, &mut writes, &mut Vec::new(), &[], setups);
            }
            out.extend(
                writes
                    .into_iter()
                    .filter(|(name, _)| !locals.contains(name))
                    .map(|(name, _)| (name, ScopeValue::Other)),
            );
            return;
        }

        // A hook's own declarations are local to the hook, but an
        // initializer may still write an outer name (`const r = (cart = x)`
        // or a closure that assigns it).
        Statement::VariableDeclaration(declaration) => {
            for init in declaration
                .declarations
                .iter()
                .filter_map(|declarator| declarator.init.as_ref())
            {
                let mut strings = StringLiteralSpans::default();
                oxc_ast_visit::Visit::visit_expression(&mut strings, init);
                for name in assigned_names_outside_strings(source, init.span(), &strings) {
                    out.push((name, ScopeValue::Other));
                }
            }
            return;
        }
        Statement::ExpressionStatement(expr_stmt) => {
            if let Expression::AssignmentExpression(assignment) =
                expr_stmt.expression.without_parentheses()
                && assignment.operator == oxc_ast::ast::AssignmentOperator::Assign
                && let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(target) =
                    &assignment.left
            {
                sites.push(target.span.start as usize);
                // A NestJS testing module's `get(X)` hands back its `X`
                // instance, like `new X()` (#18085).
                let value = match super::nest_testing_module::resolved_class(
                    &assignment.right,
                    modules,
                    setups,
                ) {
                    Some(class) => ScopeValue::Constructed(class),
                    None => constructed_value(&assignment.right),
                };
                out.push((target.name.to_string(), value));
                return;
            }
            if let Some(call) = statement_call(stmt)
                && call
                    .arguments
                    .iter()
                    .any(|argument| function_body_statements_from_argument(argument).is_some())
            {
                collect_callback_call_writes(call, source, out, setups);
                return;
            }
        }
        _ => {}
    }
    // From the tree, not the text: `try { const { cart: other } = load(); }`
    // declares names and writes none (#21253).
    let written = if runs_text_as_code(source, stmt.span()) {
        let mut strings = StringLiteralSpans::default();
        oxc_ast_visit::Visit::visit_statement(&mut strings, stmt);
        assigned_names_outside_strings(source, stmt.span(), &strings)
    } else {
        let mut names: Vec<String> = super::owners::identifier_writes(std::slice::from_ref(stmt))
            .into_iter()
            .collect();
        names.sort();
        names
    };
    out.extend(written.into_iter().map(|name| (name, ScopeValue::Other)));
}

/// The writes a call statement with callback arguments makes to names outside
/// those callbacks (`describe('inner', () => { it('t', () => { const c =
/// make(); ... }) })`, #13592 neverthrow): each callback's own parameters and
/// declarations stay local to it, as a block's do, and every other write it
/// makes (an assignment to an outer name, at any depth) is still recorded as
/// ambiguous. The callee and every non-callback argument are scanned as text,
/// as before. A textual scan of the whole call read a nested test's `const c =
/// ...` as a write of `c` at this level, which shadowed a same-named receiver
/// in every sibling test.
fn collect_callback_call_writes(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
    out: &mut Vec<(String, ScopeValue)>,
    setups: &ModuleSetups,
) {
    // One string-literal walk of the call serves every textual slice of it.
    let mut strings = StringLiteralSpans::default();
    oxc_ast_visit::Visit::visit_expression(&mut strings, &call.callee);
    for argument in &call.arguments {
        if function_body_statements_from_argument(argument).is_none() {
            oxc_ast_visit::Visit::visit_argument(&mut strings, argument);
        } else if let oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) = argument {
            oxc_ast_visit::Visit::visit_formal_parameters(&mut strings, &arrow.params);
        } else if let oxc_ast::ast::Argument::FunctionExpression(function) = argument {
            oxc_ast_visit::Visit::visit_formal_parameters(&mut strings, &function.params);
        }
    }
    let textual = |span: oxc_span::Span, out: &mut Vec<(String, ScopeValue)>| {
        for name in assigned_names_outside_strings(source, span, &strings) {
            out.push((name, ScopeValue::Other));
        }
    };
    textual(call.callee.span(), out);
    for argument in &call.arguments {
        let Some(body) = function_body_statements_from_argument(argument) else {
            textual(argument.span(), out);
            continue;
        };
        let mut locals = argument_parameter_names(argument);
        collect_registration_scope_names(body, &mut locals, true);
        let mut writes = Vec::new();
        // A default parameter value may write an outer name.
        let params_span = match argument {
            oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => Some(arrow.params.span),
            oxc_ast::ast::Argument::FunctionExpression(function) => Some(function.params.span),
            _ => None,
        };
        if let Some(span) = params_span {
            textual(span, &mut writes);
        }
        for inner in body {
            // Every write leaves here as ambiguous, so a testing-module class
            // read from the callback could not be used.
            collect_hook_assignment(inner, source, &mut writes, &mut Vec::new(), &[], setups);
        }
        out.extend(
            writes
                .into_iter()
                .filter(|(name, _)| !locals.contains(name))
                .map(|(name, _)| (name, ScopeValue::Other)),
        );
    }
}

/// Spans of plain string literals. Their text is data, never code, so a
/// write-shaped substring inside one (`"?test=1"`) is not a write. Template
/// literals are left out: a `${...}` expression inside one can write.
#[derive(Default)]
struct StringLiteralSpans(Vec<std::ops::Range<usize>>);

impl<'a> oxc_ast_visit::Visit<'a> for StringLiteralSpans {
    fn visit_string_literal(&mut self, literal: &oxc_ast::ast::StringLiteral<'a>) {
        self.0
            .push(literal.span.start as usize..literal.span.end as usize);
    }
}

/// A string handed to `eval` or `Function` is code, so a write inside it must
/// stay visible (fail closed).
fn runs_text_as_code(source: &str, span: oxc_span::Span) -> bool {
    source
        .get(span.start as usize..span.end as usize)
        .is_some_and(|text| {
            ["eval", "Function"]
                .iter()
                .any(|name| identifier_occurrences(text, name).next().is_some())
        })
}

/// [`assigned_identifier_names`] over the source slice `span`, with the
/// contents of `strings` blanked (#10820): a quoted `"test=1"` argument made
/// the hook-write scan read the runner `test` as reassigned and withheld
/// every registration in the file.
fn assigned_names_outside_strings(
    source: &str,
    span: oxc_span::Span,
    strings: &StringLiteralSpans,
) -> Vec<String> {
    let (start, end) = (span.start as usize, span.end as usize);
    let Some(text) = source.get(start..end) else {
        return Vec::new();
    };
    if runs_text_as_code(source, span) {
        return assigned_identifier_names(text);
    }
    let relative: Vec<std::ops::Range<usize>> = strings
        .0
        .iter()
        .filter(|range| range.start >= start && range.end <= end)
        .map(|range| range.start - start..range.end - start)
        .collect();
    assigned_identifier_names(&blank_ranges(text, &relative))
}

/// `true` when `stmt` may leave the enclosing callback early: a `return`
/// statement, or control flow (`if`, `try`, a block or loop) containing one.
/// A `return` inside an expression or declaration belongs to a nested
/// closure and does not leave the callback.
fn may_return(stmt: &Statement<'_>, source: &str) -> bool {
    if matches!(
        stmt,
        Statement::ExpressionStatement(_)
            | Statement::VariableDeclaration(_)
            | Statement::FunctionDeclaration(_)
            | Statement::ClassDeclaration(_)
    ) {
        return false;
    }
    let span = stmt.span();
    let text = source
        .get(span.start as usize..span.end as usize)
        .unwrap_or_default();
    identifier_occurrences(text, "return").next().is_some()
}

pub(super) fn constructed_value(expression: &Expression<'_>) -> ScopeValue {
    let Expression::NewExpression(new_expression) = expression.without_parentheses() else {
        return ScopeValue::Other;
    };
    match &new_expression.callee {
        Expression::Identifier(identifier) => ScopeValue::Constructed(identifier.name.to_string()),
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::Identifier(object) => {
                ScopeValue::Constructed(format!("{}.{}", object.name, member.property.name))
            }
            _ => ScopeValue::Other,
        },
        _ => ScopeValue::Other,
    }
}

/// Withhold every scope receiver the file could rebind in a way the syntax
/// walk did not record: a parameter or another declaration of a credited
/// name, an unrecorded write to it, or a call that may put other methods on
/// the object (`receiver_changes`, #22386). The constructor must not be
/// declared or written anywhere in the file either (`class Cart {}` or
/// `function Cart()` in a hook, `const { Cart } = ...`, `shop.Cart = ...`). A
/// file with `eval` or an escaped identifier (`\u0063art`) withholds every
/// receiver. Returns the members that the file replaces one by one on a
/// receiver that is kept.
fn withhold_rebound_scope_receivers(
    program: &oxc_ast::ast::Program<'_>,
    source: &str,
    masked: &[std::ops::Range<usize>],
    sites: &[usize],
    tests: &mut [TypeScriptTest],
) -> receiver_changes::ReplacedMembers {
    let code = blank_ranges(source, masked);
    let opaque = identifier_occurrences(&code, "eval").next().is_some() || code.contains("\\u");
    let rebound: std::collections::HashSet<String> = identifier_writes(&code)
        .into_iter()
        .map(|(name, _)| name)
        .chain(declared_names(&code))
        .collect();
    let sites: std::collections::HashSet<usize> = sites.iter().copied().collect();
    let changes = receiver_changes::ReceiverChanges::of_test_program(program);
    let mut receivers = std::collections::HashSet::new();
    // Both verdicts depend on the file and the name alone, not on the test,
    // so each is computed once. A file-level binding is listed on every test,
    // and rescanning the file for it per test was cubic (#10017).
    let mut constructor_verdicts: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    let mut name_verdicts: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    // Tests that see the same scope share one list; withhold each distinct
    // list once and hand every test the result (#10017).
    let mut withheld: std::collections::HashMap<*const Vec<TypeScriptScopeBinding>, ScopeBindings> =
        std::collections::HashMap::new();
    for test in tests {
        let identity = test.scope_bindings.identity();
        if let Some(done) = withheld.get(&identity) {
            test.scope_bindings = done.clone();
            continue;
        }
        let mut bindings = test.scope_bindings.to_vec();
        for binding in &mut bindings {
            let Some(constructor) = &binding.constructed_by else {
                continue;
            };
            let root = constructor.split('.').next().unwrap_or(constructor);
            // `Cart.prototype` anywhere (a spy or method assignment in a
            // hook) may replace the method the test calls.
            let constructor_rebound = *constructor_verdicts
                .entry(constructor.clone())
                .or_insert_with(|| {
                    rebound.contains(root)
                        || identifier_occurrences(&code, root).any(|at| {
                            code[at + root.len()..]
                                .trim_start()
                                .strip_prefix('.')
                                .is_some_and(|rest| rest.trim_start().starts_with("prototype"))
                        })
                        || (constructor.contains('.') && member_assigned(&code, constructor))
                });
            if opaque
                || constructor_rebound
                || *name_verdicts
                    .entry(binding.name.clone())
                    .or_insert_with(|| {
                        changes
                            .found
                            .get(&binding.name)
                            .is_some_and(|found| found.iter().any(|at| !sites.contains(at)))
                    })
            {
                binding.constructed_by = None;
            } else {
                receivers.insert(binding.name.clone());
            }
        }
        let rewritten = ScopeBindings::from(bindings);
        withheld.insert(identity, rewritten.clone());
        test.scope_bindings = rewritten;
    }
    changes.replaced_on_receivers(receivers)
}

/// RIPR-SPEC-0249 / RIPR-SPEC-0250 (amended 2026-10-15): the test-local
/// identity helpers a pin may look through, read from the top level of the
/// test file.
///
/// A helper is a top-level, unexported `function f(p) { return p; }` or
/// `const f = (p) => p;` (block body `{ return p; }` too) with exactly one
/// plain identifier parameter (no default, rest, destructuring, decorator
/// or `this` parameter) that is neither `async` nor a generator, nor a
/// `declare` or overload signature. `code` is the file text with comments,
/// module specifiers and test names blanked, so every other string,
/// template and regex stays visible: any occurrence of `f` other than its
/// own declaration and a direct call `f(` (a second declaration or
/// overload, a reassignment, a parameter or local that shadows it, an
/// export clause, a member `x.f`, a value use, a word inside a string)
/// withholds it. A file holding `eval`, a `with (` statement or a `\u`
/// escape, any of which can rebind a name without spelling it, has none.
fn identity_helpers(statements: &[Statement<'_>], code: &str) -> Vec<String> {
    if file_is_opaque(code) {
        return Vec::new();
    }
    statements
        .iter()
        .filter_map(identity_helper_declaration)
        .filter(|(name, declared_at)| {
            word_occurrences(code, name)
                .all(|at| at == *declared_at || is_direct_call(code, at, name))
        })
        .map(|(name, _)| name)
        .collect()
}

/// What follows the type arguments `rest` starts with (`<T, U>(..)` gives
/// `(..)`), for a call such as `setUp<Row>(1)`. The `<` stands right after
/// the name, and no statement ends inside the arguments, so `h < 2` is no
/// call.
pub(super) fn after_type_arguments(rest: &str) -> Option<&str> {
    let mut depth = 0usize;
    // Brackets of an object, tuple or function type inside the arguments.
    let mut nested = 0usize;
    for (at, ch) in rest.char_indices() {
        match ch {
            '<' => depth += 1,
            // `=>` of a function type.
            '>' if rest[..at].ends_with('=') => {}
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (nested == 0).then(|| rest.get(at + 1..)).flatten();
                }
            }
            _ if depth == 0 => return None,
            '{' | '(' | '[' => nested += 1,
            '}' | ')' | ']' => nested = nested.checked_sub(1)?,
            // The members of an object type end with `;`; a statement does too.
            ';' if nested == 0 => return None,
            _ => {}
        }
    }
    None
}

/// Top-level `const h = (params) => expression;` helpers (#23750), each with
/// the names its expression calls as bare identifiers. A name that the helper
/// binds itself (a parameter, an inner parameter or local, a named function
/// expression) is left out. A helper counts only when the whole file uses its
/// name as that declaration and as direct calls `h(` or `h<T>(`, so nothing
/// rebinds, shadows, passes on or replaces it.
fn expression_helpers(statements: &[Statement<'_>], code: &str) -> Vec<(String, Vec<String>)> {
    use oxc_ast_visit::{Visit, walk};

    #[derive(Default)]
    struct Names {
        called: Vec<String>,
        bound: Vec<String>,
    }
    impl<'a> Visit<'a> for Names {
        fn visit_call_expression(&mut self, it: &oxc_ast::ast::CallExpression<'a>) {
            if let Expression::Identifier(callee) = &it.callee
                && !it.optional
            {
                self.called.push(callee.name.to_string());
            }
            walk::walk_call_expression(self, it);
        }
        fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.bound.push(it.name.to_string());
        }
    }

    if file_is_opaque(code) {
        return Vec::new();
    }
    statements
        .iter()
        .filter_map(|statement| {
            let Statement::VariableDeclaration(declaration) = statement else {
                return None;
            };
            if declaration.declare
                || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                || declaration.declarations.len() != 1
            {
                return None;
            }
            let declarator = declaration.declarations.first()?;
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let Some(Expression::ArrowFunctionExpression(arrow)) = &declarator.init else {
                return None;
            };
            if !arrow.expression || arrow.r#async || !arrow.body.directives.is_empty() {
                return None;
            }
            let name = id.name.to_string();
            let declared_at = id.span.start as usize;
            word_occurrences(code, &name)
                .all(|at| at == declared_at || is_helper_call(code, at, &name))
                .then_some(())?;
            let mut names = Names::default();
            names.visit_arrow_function_expression(arrow);
            let Names { mut called, bound } = names;
            called.retain(|name| !bound.contains(name));
            called.sort();
            called.dedup();
            (!called.is_empty()).then_some((name, called))
        })
        .collect()
}

/// Whether the occurrence of `name` at `at` is a call `name(..)` or
/// `name<T>(..)`: no member, and no definition of a method or function of
/// that name (`{ name() { .. } }`).
pub(super) fn is_helper_call(code: &str, at: usize, name: &str) -> bool {
    let Some(rest) = code.get(at + name.len()..) else {
        return false;
    };
    let arguments = if rest.starts_with('(') {
        rest
    } else {
        match after_type_arguments(rest) {
            Some(rest) if rest.starts_with('(') => rest,
            _ => return false,
        }
    };
    let before = code[..at].trim_end();
    if (before.ends_with('.') && !before.ends_with("..."))
        || before.ends_with('#')
        || before.strip_suffix("function").is_some_and(|rest| {
            !rest
                .ends_with(|ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
        })
    {
        return false;
    }
    // What follows the closing parenthesis.
    let mut depth = 0usize;
    for (end, ch) in arguments.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = match depth.checked_sub(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if depth == 0 {
                    // `{` opens a definition's body, and so does a return
                    // type (`name(): T {`); after `?` the `:` is a
                    // conditional's.
                    let after = arguments[end + 1..].trim_start();
                    return !after.starts_with('{')
                        && (!after.starts_with(':') || before.ends_with('?'));
                }
            }
            _ => {}
        }
    }
    false
}

/// Literal specifiers of dynamic `import(`, `require(`, `requireActual(` and
/// `importActual(` calls anywhere in the file (#13750), with optional ASCII
/// whitespace between the callee and `(`. Textual and whole-file, so it
/// over-collects (comments, strings, the literal prefix of a concatenation)
/// and never misses a literal load; a non-literal argument is recorded as
/// [`NON_LITERAL_LOAD`].
fn dynamic_load_specifiers(source: &str) -> Vec<String> {
    let mut specifiers: Vec<String> = Vec::new();
    for callee in ["import", "require", "requireActual", "importActual"] {
        for (at, _) in source.match_indices(callee) {
            if source[..at]
                .chars()
                .next_back()
                .is_some_and(is_javascript_identifier_char)
            {
                continue;
            }
            let after = at + callee.len();
            let rest = &source[after..];
            let trimmed = rest.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
            if !trimmed.starts_with('(') {
                continue;
            }
            let open = after + (rest.len() - trimmed.len()) + 1;
            // A load whose whole argument is not one plain literal
            // (`require(path)`, `import(`./${name}`)`, `require('./' + x)`)
            // may name any module, the owner's included; it is recorded as
            // `*` so a reader that matches specifiers fails closed (#13750).
            let specifier = quoted_literal_after(source, open)
                .filter(|specifier| !specifier.contains("${"))
                .filter(|specifier| {
                    let literal_start =
                        open + (source[open..].len() - source[open..].trim_start().len());
                    // Quote, payload, quote: the argument list continues with
                    // `)` or a second argument (import attributes).
                    source
                        .get(literal_start + specifier.len() + 2..)
                        .map(str::trim_start)
                        .is_some_and(|tail| tail.starts_with([')', ',']))
                })
                .unwrap_or_else(|| NON_LITERAL_LOAD.to_string());
            if specifiers.contains(&specifier) {
                continue;
            }
            if callee == "require"
                && specifier == NON_LITERAL_LOAD
                && ordinary_require_statement(source, at, open)
            {
                continue;
            }
            specifiers.push(specifier);
        }
    }
    specifiers
}

/// `logger.require(message);` uses a method unrelated to module loading
/// (#18679). Recognize only a discarded direct call with one identifier.
/// Keep literal loads, used results, opaque receivers and spread calls.
fn ordinary_require_statement(source: &str, at: usize, open: usize) -> bool {
    let Some(receiver) = source[..at].trim_end().strip_suffix('.') else {
        return false;
    };
    let receiver = receiver.strip_suffix('?').unwrap_or(receiver).trim_end();
    let name = receiver
        .rsplit(|c| !is_javascript_identifier_char(c))
        .next()
        .unwrap_or_default();
    if matches!(
        name,
        "" | "this" | "module" | "global" | "globalThis" | "window" | "self"
    ) {
        return false;
    }
    let head = receiver[..receiver.len() - name.len()].trim_end();
    if !head.is_empty() && !head.ends_with([';', '{', '}']) {
        return false;
    }
    // A binding or import may alias a real loader (`const loader =
    // import.meta;`). Only exempt an ambient receiver used once. With a
    // second require site retain the file's conservative load reading.
    if source.contains("\\u")
        || word_occurrences(source, "require").nth(1).is_some()
        || word_occurrences(source, name).nth(1).is_some()
    {
        return false;
    }
    let Some((argument, rest)) = source[open..].split_once(')') else {
        return false;
    };
    let argument = argument.trim();
    !argument.is_empty()
        && argument.chars().all(is_javascript_identifier_char)
        && (rest.trim_start().starts_with([';', '}']) || rest.trim().is_empty())
}

/// The entry `dynamic_load_specifiers` records for a load whose argument is
/// not one plain string literal (#13750).
pub(crate) const NON_LITERAL_LOAD: &str = "*";

/// `(local, member)` for each default import whose local is used, across the
/// whole file, only as its own `import local` binding and as direct calls
/// `local.member(` (one pair per distinct called member; axios `utils.merge`
/// beside `utils.extend`, #6653). Any other use (assignment, `spyOn`, alias,
/// argument) withholds every pair of that local, wherever it sits in the file.
fn default_member_only_locals(
    imports: &[TypeScriptImport],
    code: &str,
    (source, source_type): (&str, SourceType),
) -> Vec<(String, String)> {
    if file_is_opaque(code) {
        return Vec::new();
    }
    let ident = |ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch);
    let mut pairs = Vec::new();
    // `code` keeps the text of strings, whose brackets group nothing. Read
    // once, for the first member the file does not call.
    let unquoted = std::cell::LazyCell::new(|| {
        byte_preserving_code_mask_for_source_type(source, source_type)
            .filter(|unquoted| unquoted.len() == code.len())
    });
    for import in imports
        .iter()
        .filter(|import| !import.namespace && import.imported.as_deref() == Some("default"))
    {
        let mut members: Vec<String> = Vec::new();
        let mut reads: Vec<String> = Vec::new();
        let mut clean = true;
        for at in word_occurrences(code, &import.local) {
            let before = code[..at].trim_end();
            if before.ends_with("import") {
                continue;
            }
            let rest = &code[at + import.local.len()..];
            let after = ["?.", "!.", "."]
                .iter()
                .find_map(|dot| rest.strip_prefix(dot));
            let name = after.map(|after| {
                after
                    .chars()
                    .take_while(|ch| ident(*ch))
                    .collect::<String>()
            });
            let called = after.zip(name.as_ref()).is_some_and(|(after, name)| {
                !name.is_empty() && after[name.len()..].starts_with('(')
            });
            if !before.ends_with('.')
                && !called
                && let Some(read) = member_value_read(
                    after.and_then(|after| unquoted.as_ref()?.get(code.len() - after.len()..)),
                    name.as_deref(),
                )
            {
                reads.push(read);
                continue;
            }
            if before.ends_with('.') || !called {
                clean = false;
                break;
            }
            match name {
                Some(name) if !members.contains(&name) => members.push(name),
                Some(_) => {}
                None => {
                    clean = false;
                    break;
                }
            }
        }
        // A member passed as a value (`.map(utils.toJSONObject)`, #21212)
        // hands over the function, never the object, so it is allowed when
        // the file also calls that member: the call keeps the pair and its
        // sibling check, and the read names no member the pairs leave out.
        if clean && reads.iter().all(|read| members.contains(read)) {
            pairs.extend(
                members
                    .into_iter()
                    .map(|member| (import.local.clone(), member)),
            );
        }
    }
    pairs
}

/// The member `local.name` reads as a whole value: an argument, element,
/// property value or statement end follows it (`,` `)` `]` `}` `;`), so
/// nothing writes, indexes or calls through it. A write through parentheses
/// (`(u.merge) = fake`) or by a destructuring target (`[u.merge] = [fake]`,
/// `({ a: u.merge } = ..)`) reads as none. `after` is code without the text of
/// strings.
fn member_value_read(after: Option<&str>, name: Option<&str>) -> Option<String> {
    let (after, name) = after.zip(name)?;
    if name.is_empty() {
        return None;
    }
    let tail = after[name.len()..].trim_start();
    if !tail.starts_with([',', ')', ']', '}', ';']) {
        return None;
    }
    (!stands_in_a_target(tail)).then(|| name.to_string())
}

/// Whether a group around this point is an assignment or loop target: its
/// `)`, `]` or `}` is followed by `=` (not `==` or `=>`), another assignment
/// operator, `of` or `in`. The statement ends at a `;` outside every group
/// opened since; one inside a nested function body does not end it.
fn stands_in_a_target(tail: &str) -> bool {
    let ident = |ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric();
    let mut depth = 0_usize;
    for (at, ch) in tail.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' | ']' | '}' => {
                let next = tail[at + ch.len_utf8()..].trim_start();
                let words: &[&str] = if ch == ')' {
                    // `(u.merge) as any = fake`
                    &["of", "in", "as", "satisfies"]
                } else {
                    &["of", "in"]
                };
                let word = words.iter().any(|word| {
                    next.strip_prefix(word)
                        .is_some_and(|rest| !rest.starts_with(ident))
                });
                if word || starts_with_a_write(next) {
                    return true;
                }
            }
            ';' if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// `= x`, `||= x` or `! = x`, but no comparison and no arrow.
fn starts_with_a_write(next: &str) -> bool {
    let assigns =
        |text: &str| text.starts_with('=') && !text.starts_with("==") && !text.starts_with("=>");
    assigns(next)
        || ["&&=", "||=", "??="]
            .iter()
            .any(|operator| next.starts_with(operator))
        || next
            .strip_prefix('!')
            .is_some_and(|rest| rest.starts_with(char::is_whitespace) && assigns(rest.trim_start()))
}

/// `(local, member)` for each member the file directly calls
/// (`local.member(`) on an ES namespace import (`import * as local`) whose
/// local is used, across the whole file, only as its own import binding and
/// as a member receiver the file never writes (#15923). A member read is
/// allowed and records nothing. Any other use withholds every pair of that
/// local: a bare mention (an argument such as `spyOn(local, ..)`, a spread, a
/// destructure, a shadowing declaration or parameter), an index access, a
/// member assignment, update or `delete`, and a member of another object
/// spelled the same.
///
/// A string literal that spells the local is text, not a use of the binding
/// (#20570: radash tests hold `assert.include(id, '_')` beside
/// `import * as _`), so literal contents are masked before the search; a
/// template `${...}` interpolation stays code. A JSX file is searched
/// unmasked, because the masker does not read JSX text and an apostrophe
/// there could hide real code.
fn namespace_member_call_locals(
    imports: &[TypeScriptImport],
    code: &str,
    jsx: bool,
) -> Vec<(String, String)> {
    if file_is_opaque(code) {
        return Vec::new();
    }
    let unquoted = if jsx {
        None
    } else {
        byte_preserving_code_mask(code)
    };
    let code = unquoted.as_deref().unwrap_or(code);
    const WRITES: [&str; 17] = [
        "++", "--", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=",
        "&&=", "||=", "??=",
    ];
    let ident = |ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch);
    let mut pairs = Vec::new();
    for import in imports
        .iter()
        .filter(|import| import.namespace && import.imported.is_none())
    {
        let mut members: Vec<String> = Vec::new();
        let mut clean = true;
        for at in word_occurrences(code, &import.local) {
            let before = code[..at].trim_end();
            // The binding itself: `import * as local`.
            if before
                .strip_suffix("as")
                .is_some_and(|rest| rest.trim_end().ends_with('*'))
            {
                continue;
            }
            let rest = &code[at + import.local.len()..];
            let name = ["?.", "!.", "."]
                .iter()
                .find_map(|dot| rest.strip_prefix(dot))
                .map(|after| {
                    let name: String = after.chars().take_while(|ch| ident(*ch)).collect();
                    let tail = &after[name.len()..];
                    (name, tail)
                });
            let Some((name, tail)) = name.filter(|(name, _)| !name.is_empty()) else {
                clean = false;
                break;
            };
            // The rest of the member path (`lib.Cart.prototype.apply`): a
            // write at its end, or any reach into a prototype, is a write
            // through the namespace.
            let mut path_end = tail;
            let mut reaches_prototype = false;
            let mut chain: Vec<String> = Vec::new();
            loop {
                let rest = path_end.trim_start();
                let Some(next) = ["?.", "!.", "."]
                    .iter()
                    .find_map(|dot| rest.strip_prefix(dot))
                else {
                    break;
                };
                let segment: String = next.chars().take_while(|ch| ident(*ch)).collect();
                if segment.is_empty() {
                    break;
                }
                reaches_prototype |= segment == "prototype" || segment == "__proto__";
                path_end = &next[segment.len()..];
                chain.push(segment);
            }
            let after = path_end.trim_start();
            let assigned =
                after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
            let prefix_write = before.ends_with("++")
                || before.ends_with("--")
                || before
                    .strip_suffix("delete")
                    .is_some_and(|rest| !rest.ends_with(ident));
            if before.ends_with(['.', '#'])
                || reaches_prototype
                || after.starts_with('[')
                || assigned
                || prefix_write
                || WRITES.iter().any(|write| after.starts_with(write))
            {
                clean = false;
                break;
            }
            if tail.starts_with('(') && !members.contains(&name) {
                members.push(name);
            } else if !chain.is_empty() && after.starts_with('(') {
                // A call through a member chain (`ns.a.b.fn(`, #18086) is
                // recorded with its dotted path; consumers that read plain
                // member names never match it.
                let path = format!("{name}.{}", chain.join("."));
                if !members.contains(&path) {
                    members.push(path);
                }
            }
        }
        if clean {
            pairs.extend(
                members
                    .into_iter()
                    .map(|member| (import.local.clone(), member)),
            );
        }
    }
    pairs
}

/// Verify exceptional file-wide uses of a namespace for the selected repair.
/// A sibling declaration is not a value read. A bare framework spy calls
/// through and discards its handle. Captured handles, chains and other
/// escapes cannot establish that the changed function still runs.
pub(super) fn namespace_repair_member_in_file(
    file: &Path,
    source: &str,
    import: &TypeScriptImport,
    member: &str,
) -> bool {
    use oxc_ast_visit::{Visit, walk};
    use std::collections::HashSet;

    #[derive(Default)]
    struct Uses {
        reads: HashSet<u32>,
        allowed: HashSet<u32>,
    }
    struct Calls<'s> {
        local: &'s str,
        member: &'s str,
        framework: &'s str,
        namespace: Uses,
        provider: Uses,
        provider_bindings: usize,
        saw_spy: bool,
    }
    impl<'a> Visit<'a> for Calls<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if id.name == self.local {
                self.namespace.reads.insert(id.span.start);
            }
            if id.name == self.framework {
                self.provider.reads.insert(id.span.start);
            }
        }
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.provider_bindings += usize::from(id.name == self.framework);
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if let Expression::StaticMemberExpression(access) = &call.callee
                && !access.optional
                && !call.optional
                && let Expression::Identifier(receiver) = &access.object
            {
                if receiver.name == self.local && access.property.name == self.member {
                    self.namespace.allowed.insert(receiver.span.start);
                }
                if receiver.name == self.framework && access.property.name == "spyOn" {
                    self.provider.allowed.insert(receiver.span.start);
                }
            }
            walk::walk_call_expression(self, call);
        }
        fn visit_expression_statement(&mut self, stmt: &oxc_ast::ast::ExpressionStatement<'a>) {
            if let Expression::CallExpression(call) = &stmt.expression
                && !call.optional
                && call.type_arguments.is_none()
                && let Expression::StaticMemberExpression(access) = &call.callee
                && !access.optional
                && access.property.name == "spyOn"
                && matches!(&access.object, Expression::Identifier(id) if id.name == self.framework)
                && let [Argument::Identifier(target), Argument::StringLiteral(key)] =
                    call.arguments.as_slice()
                && target.name == self.local
                && key.value == self.member
            {
                self.namespace.allowed.insert(target.span.start);
                self.saw_spy = true;
            }
            walk::walk_expression_statement(self, stmt);
        }
    }
    let local = import.local.clone();
    let member = member.to_owned();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || file_is_opaque(source) {
            return false;
        }
        let imports = extract_imports_for_test_file(&parsed.program.body);
        [("vi", "vitest"), ("jest", "@jest/globals")]
            .iter()
            .any(|&(framework, module)| {
                let mut calls = Calls {
                    local: &local,
                    member: &member,
                    framework,
                    namespace: Uses::default(),
                    provider: Uses::default(),
                    provider_bindings: 0,
                    saw_spy: false,
                };
                calls.visit_program(&parsed.program);
                let trusted_provider = calls.provider_bindings == 0
                    || (calls.provider_bindings == 1
                        && imports.iter().any(|import| {
                            import.local == framework
                                && import.imported.as_deref() == Some(framework)
                                && import.source == module
                                && !import.namespace
                        }));
                !calls.namespace.reads.is_empty()
                    && calls.namespace.reads == calls.namespace.allowed
                    && (!calls.saw_spy
                        || (trusted_provider && calls.provider.reads == calls.provider.allowed))
            })
    })
    .unwrap_or(false)
}

/// Top-level mock factories (`function f() { return { ... }; }` or
/// `const f = () => ({ ... });`) whose name the file uses only as a direct
/// call `f(`, each with the source of its returned object literal. A file
/// that can reach a name without spelling it (`eval`, `with`, a `\u`
/// escape) has none.
fn mock_factories(statements: &[Statement<'_>], code: &str) -> Vec<(String, String)> {
    if file_is_opaque(code) {
        return Vec::new();
    }
    statements
        .iter()
        .filter_map(|stmt| mock_factory_declaration(stmt, code))
        .filter(|(name, declared_at, _)| {
            word_occurrences(code, name)
                .all(|at| at == *declared_at || is_direct_call(code, at, name))
        })
        .map(|(name, _, literal)| (name, literal))
        .collect()
}

/// Top-level `const name = { ... };` object literals the file mentions only
/// in the declaration and after a `...` spread, each with its literal
/// source. A plain `const` object nobody else names cannot change before a
/// spread copies it (RIPR-SPEC-0247 rule 1, amended 2026-10-18).
fn mock_spread_sources(statements: &[Statement<'_>], code: &str) -> Vec<(String, String)> {
    // The masker shrinks multi-byte characters inside strings and comments,
    // so each is first widened to one `_` per byte (a word character, which
    // the masker blanks inside literals and which cannot start or end a
    // spread elsewhere); offsets into `code` then index `masked`. Should the
    // lengths still disagree, nothing is recorded.
    let widened: String = code
        .chars()
        .flat_map(|c| std::iter::repeat_n(if c.is_ascii() { c } else { '_' }, c.len_utf8()))
        .collect();
    let masked = super::classifier::ts_mask_keeping_byte_offsets(&widened);
    if file_is_opaque(code) || masked.len() != code.len() {
        return Vec::new();
    }
    statements
        .iter()
        .filter_map(|stmt| {
            let Statement::VariableDeclaration(declaration) = stmt else {
                return None;
            };
            if declaration.declare
                || declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const
                || declaration.declarations.len() != 1
            {
                return None;
            }
            let declarator = declaration.declarations.first()?;
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let object = object_expression(declarator.init.as_ref()?)?;
            let literal = code
                .get(object.span.start as usize..object.span.end as usize)?
                .to_string();
            Some((id.name.to_string(), id.span.start as usize, literal))
        })
        .filter(|(name, declared_at, _)| {
            word_occurrences(code, name).all(|at| {
                at == *declared_at
                    || (masked
                        .get(at + name.len()..)
                        .is_some_and(|after| after.trim_start().starts_with([',', '}']))
                        && masked.get(..at).is_some_and(|before| {
                            before.trim_end().strip_suffix("...").is_some_and(|before| {
                                !before.ends_with('.') && inside_expression_literal(before)
                            })
                        }))
            })
        })
        .map(|(name, _, literal)| (name, literal))
        .collect()
}

/// `true` when the `...` that ends `before` sits in an object literal that
/// is the right side of an `=` (`const db = { m: jest.fn(), ...name }`), not
/// a rest binding in a destructuring pattern or parameter list
/// (`const { a, ...name } = cfg()`), which would shadow the name.
fn inside_expression_literal(before: &str) -> bool {
    let mut depth = 0usize;
    for (at, c) in before.char_indices().rev() {
        match c {
            '}' | ')' | ']' => depth += 1,
            '(' | '[' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            '{' => {
                if depth > 0 {
                    depth -= 1;
                    continue;
                }
                let head = before[..at].trim_end();
                return head
                    .strip_suffix('=')
                    .is_some_and(|rest| !rest.ends_with(['=', '!', '<', '>']));
            }
            _ => {}
        }
    }
    false
}

/// The name, name offset and returned literal source of one top-level
/// parameterless factory that returns an object literal and does nothing
/// else.
fn mock_factory_declaration(stmt: &Statement<'_>, code: &str) -> Option<(String, usize, String)> {
    let literal = |object: &oxc_ast::ast::ObjectExpression<'_>| {
        code.get(object.span.start as usize..object.span.end as usize)
            .map(str::to_string)
    };
    match stmt {
        Statement::FunctionDeclaration(function)
            if !function.r#async
                && !function.generator
                && function.this_param.is_none()
                && no_parameters(&function.params) =>
        {
            let id = function.id.as_ref()?;
            let body = function.body.as_ref()?;
            let object = returned_object(&body.directives, &body.statements)?;
            Some((
                id.name.to_string(),
                id.span.start as usize,
                literal(object)?,
            ))
        }
        Statement::VariableDeclaration(declaration)
            if !declaration.declare
                && declaration.kind == oxc_ast::ast::VariableDeclarationKind::Const
                && declaration.declarations.len() == 1 =>
        {
            let declarator = declaration.declarations.first()?;
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let Some(Expression::ArrowFunctionExpression(arrow)) = &declarator.init else {
                return None;
            };
            if arrow.r#async || !no_parameters(&arrow.params) {
                return None;
            }
            let body = &arrow.body;
            let object = if arrow.expression {
                if !body.directives.is_empty() {
                    return None;
                }
                let [Statement::ExpressionStatement(statement)] = body.statements.as_slice() else {
                    return None;
                };
                object_expression(&statement.expression)?
            } else {
                returned_object(&body.directives, &body.statements)?
            };
            Some((
                id.name.to_string(),
                id.span.start as usize,
                literal(object)?,
            ))
        }
        _ => None,
    }
}

/// `true` when a parameter list is empty.
fn no_parameters(params: &FormalParameters<'_>) -> bool {
    params.rest.is_none() && params.items.is_empty()
}

/// The object literal of a body that is exactly `return { ... };`.
fn returned_object<'b, 'a>(
    directives: &[oxc_ast::ast::Directive<'a>],
    statements: &'b [Statement<'a>],
) -> Option<&'b oxc_ast::ast::ObjectExpression<'a>> {
    if !directives.is_empty() {
        return None;
    }
    let [Statement::ReturnStatement(statement)] = statements else {
        return None;
    };
    object_expression(statement.argument.as_ref()?)
}

/// The object literal an expression is, through parentheses only.
fn object_expression<'b, 'a>(
    expression: &'b Expression<'a>,
) -> Option<&'b oxc_ast::ast::ObjectExpression<'a>> {
    match expression {
        Expression::ObjectExpression(object) => Some(object),
        Expression::ParenthesizedExpression(inner) => object_expression(&inner.expression),
        _ => None,
    }
}

/// `true` when the file can reach a name without spelling it: `eval`, a
/// `with` statement, or a `\u` escape.
pub(super) fn file_is_opaque(code: &str) -> bool {
    identifier_occurrences(code, "eval").next().is_some()
        || identifier_occurrences(code, "with")
            .any(|at| code[at + "with".len()..].trim_start().starts_with('('))
        || code.contains("\\u")
}

/// The name and name offset of one top-level identity declaration.
fn identity_helper_declaration(stmt: &Statement<'_>) -> Option<(String, usize)> {
    match stmt {
        Statement::FunctionDeclaration(function)
            if !function.r#async && !function.generator && function.this_param.is_none() =>
        {
            let id = function.id.as_ref()?;
            let parameter = sole_plain_parameter(&function.params)?;
            let body = function.body.as_ref()?;
            returns_only(&body.directives, &body.statements, parameter)
                .then(|| (id.name.to_string(), id.span.start as usize))
        }
        Statement::VariableDeclaration(declaration)
            if !declaration.declare
                && declaration.kind == oxc_ast::ast::VariableDeclarationKind::Const
                && declaration.declarations.len() == 1 =>
        {
            let declarator = declaration.declarations.first()?;
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let Some(Expression::ArrowFunctionExpression(arrow)) = &declarator.init else {
                return None;
            };
            if arrow.r#async {
                return None;
            }
            let parameter = sole_plain_parameter(&arrow.params)?;
            let body = &arrow.body;
            let identity = if arrow.expression {
                body.directives.is_empty()
                    && matches!(
                        body.statements.as_slice(),
                        [Statement::ExpressionStatement(statement)]
                            if matches!(&statement.expression,
                                Expression::Identifier(value) if value.name == parameter)
                    )
            } else {
                returns_only(&body.directives, &body.statements, parameter)
            };
            identity.then(|| (id.name.to_string(), id.span.start as usize))
        }
        _ => None,
    }
}

/// The name of the only parameter when it is a plain identifier.
fn sole_plain_parameter<'a>(params: &FormalParameters<'a>) -> Option<&'a str> {
    if params.rest.is_some() {
        return None;
    }
    let [parameter] = params.items.as_slice() else {
        return None;
    };
    if !parameter.decorators.is_empty()
        || parameter.initializer.is_some()
        || parameter.accessibility.is_some()
        || parameter.readonly
        || parameter.r#override
    {
        return None;
    }
    match &parameter.pattern {
        BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

/// `true` when a body is exactly `return <parameter>;`.
fn returns_only(
    directives: &[oxc_ast::ast::Directive<'_>],
    statements: &[Statement<'_>],
    parameter: &str,
) -> bool {
    directives.is_empty()
        && matches!(
            statements,
            [Statement::ReturnStatement(statement)]
                if matches!(&statement.argument,
                    Some(Expression::Identifier(value)) if value.name == parameter)
        )
}

/// Byte offsets of `identifier` as a whole word, member names included.
pub(super) fn word_occurrences<'a>(
    code: &'a str,
    identifier: &'a str,
) -> impl Iterator<Item = usize> + 'a {
    let word = |ch: Option<char>| {
        ch.is_some_and(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
    };
    code.match_indices(identifier).filter_map(move |(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + identifier.len()..].chars().next();
        (!word(before) && !word(after)).then_some(at)
    })
}

/// `true` when the occurrence at `at` is a direct call `name(`: not a
/// member, a private name, a declaration (`function name(`) or a generator
/// method (`*name(`).
fn is_direct_call(code: &str, at: usize, name: &str) -> bool {
    let before = code[..at].trim_end();
    let declares = before.strip_suffix("function").is_some_and(|rest| {
        !rest.ends_with(|ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
    });
    !before.ends_with(['.', '#', '*']) && !declares && code[at + name.len()..].starts_with('(')
}

/// Byte offsets of `identifier` as a whole word, not a member name.
pub(super) fn identifier_occurrences<'a>(
    code: &'a str,
    identifier: &'a str,
) -> impl Iterator<Item = usize> + 'a {
    code.match_indices(identifier).filter_map(move |(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + identifier.len()..].chars().next();
        let word = |ch: Option<char>| {
            ch.is_some_and(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
        };
        let member =
            code[..at].trim_end().ends_with('.') && !code[..at].trim_end().ends_with("...");
        (!word(before) && !word(after) && !member).then_some(at)
    })
}

/// `true` when `rest` starts with an assignment operator (`=`, `+=`, `??=`),
/// not a comparison or arrow.
fn assigns_next(rest: &str) -> bool {
    let rest = rest.trim_start();
    let operator_end = rest
        .find(|ch: char| {
            !matches!(
                ch,
                '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '?' | '<' | '>'
            )
        })
        .unwrap_or(rest.len());
    let after = &rest[operator_end..];
    after.starts_with('=')
        && !after[1..].starts_with(['=', '>'])
        && !matches!(&rest[..operator_end], "<" | ">" | "!")
}

/// `true` when `ns.Class` (as written) is assigned anywhere in `code`.
fn member_assigned(code: &str, path: &str) -> bool {
    code.match_indices(path)
        .any(|(at, _)| assigns_next(&code[at + path.len()..]))
}

/// Names declared with `class Name` or `function Name`.
fn declared_names(code: &str) -> Vec<String> {
    ["class", "function"]
        .into_iter()
        .flat_map(|keyword| {
            identifier_occurrences(code, keyword).filter_map(move |at| {
                let rest = code[at + keyword.len()..].trim_start();
                let end = rest
                    .find(|ch: char| {
                        !(ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
                    })
                    .unwrap_or(rest.len());
                (end > 0).then(|| rest[..end].to_string())
            })
        })
        .collect()
}

/// `source` with the ASCII bytes of `ranges` replaced by spaces, byte
/// offsets unchanged.
pub(super) fn blank_ranges(source: &str, ranges: &[std::ops::Range<usize>]) -> String {
    let mut bytes = source.as_bytes().to_vec();
    for range in ranges {
        for byte in bytes.get_mut(range.clone()).into_iter().flatten() {
            if byte.is_ascii() && *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    // Only ASCII bytes were replaced, so the result is still valid UTF-8.
    String::from_utf8(bytes).unwrap_or_default()
}

/// Identifiers written as an assignment target anywhere in `text`, each
/// named once.
pub(super) fn assigned_identifier_names(text: &str) -> Vec<String> {
    // A set answers membership; `Vec::contains` rescans every earlier name per
    // write, which is quadratic on a minified file with thousands of writes.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut names: Vec<String> = Vec::new();
    for (name, _) in identifier_writes(text) {
        if seen.insert(name.clone()) {
            names.push(name);
        }
    }
    names
}

/// Names `text` writes at least twice: a declaration initializer counts as
/// one write, so a second one is a reassignment, update or loop target.
pub(super) fn rewritten_identifier_names(text: &str) -> Vec<String> {
    let writes = strict_identifier_writes(text);
    // One counting pass; the earlier per-name rescan of every write was
    // quadratic in the number of writes. Order stays first-write order.
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (name, _) in &writes {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut names: Vec<String> = Vec::new();
    for (name, _) in &writes {
        if counts[name.as_str()] > 1 && seen.insert(name.as_str()) {
            names.push(name.clone());
        }
    }
    names
}

/// `true` when `before` (text ending in `.`) is a global-object receiver
/// (`globalThis.`, `this.`, `window.`, `global.`, `self.`): a write through it
/// can rebind a sloppy-mode `var` of the same name, so the strict scan reads
/// it like a bare identifier (fail-closed).
fn global_object_member(before: &str) -> bool {
    let receiver = before[..before.len() - 1].trim_end();
    ["globalThis", "this", "window", "global", "self"]
        .iter()
        .any(|name| {
            receiver.strip_suffix(name).is_some_and(|head| {
                !head.ends_with(|ch: char| {
                    crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.'
                })
            })
        })
}

/// `text` with U+FEFF (JavaScript whitespace that Rust does not trim) blanked
/// to three spaces, so byte offsets are unchanged.
fn blank_byte_order_marks(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\u{feff}') {
        std::borrow::Cow::Owned(text.replace('\u{feff}', "   "))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// Every function declaration or expression name `text` introduces, with its
/// byte offset (`function name`, `function* name`). A declaration nested in a
/// block re-binds a sloppy-mode `var` of the same name (Annex B.3.3), so
/// callers treat it as a write to that name.
pub(crate) fn function_declaration_names(text: &str) -> Vec<(String, usize)> {
    let text = blank_byte_order_marks(text);
    let text = text.as_ref();
    let mut names = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("function") {
        let start = from + found;
        from = start + "function".len();
        let boundary_before = text[..start].chars().next_back().is_none_or(|ch| {
            !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.')
        });
        if !boundary_before {
            continue;
        }
        let rest = text[from..].trim_start_matches(|ch: char| ch.is_whitespace() || ch == '*');
        let name_start = text.len() - rest.len();
        let length = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
            .unwrap_or(rest.len());
        if length > 0 && name_start > from {
            names.push((rest[..length].to_string(), name_start));
        }
    }
    names
}

/// `true` when `text` may write `identifier`; see [`identifier_writes`].
pub(crate) fn identifier_written_in(text: &str, identifier: &str) -> bool {
    identifier_writes(text)
        .iter()
        .any(|(name, _)| name == identifier)
}

/// `true` when the strict scan ([`strict_identifier_writes`]) may write
/// `identifier`.
///
/// A file is asked once for each class, base class and method it declares, so
/// the names it writes are kept for the last few texts this thread asked about
/// (#11613).
pub(crate) fn identifier_written_strictly(text: &str, identifier: &str) -> bool {
    if text.len() < WRITTEN_NAMES_MEMO_MIN_BYTES {
        return strict_identifier_writes(text)
            .iter()
            .any(|(name, _)| name == identifier);
    }
    WRITTEN_NAMES_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        let entry = match memo.iter().position(|(known, _)| **known == *text) {
            Some(at) => memo.remove(at),
            None => {
                let names = strict_identifier_writes(text)
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect();
                if memo.len() >= WRITTEN_NAMES_MEMO_TEXTS {
                    memo.remove(0);
                }
                (Box::from(text), names)
            }
        };
        let written = entry.1.contains(identifier);
        memo.push(entry);
        written
    })
}

/// Below this size a scan is as cheap as finding the text in the memo.
const WRITTEN_NAMES_MEMO_MIN_BYTES: usize = 256;
/// One file is asked about as written and with its comments or strings blanked.
const WRITTEN_NAMES_MEMO_TEXTS: usize = 4;

type WrittenNames = (Box<str>, std::collections::HashSet<String>);

thread_local! {
    /// The strictly written names of recent texts, least recently asked first.
    static WRITTEN_NAMES_MEMO: std::cell::RefCell<Vec<WrittenNames>> =
        const { std::cell::RefCell::new(Vec::new()) };
    #[cfg(test)]
    static WRITE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test witness: whole-text write scans this thread ran since the last call.
#[cfg(test)]
pub(crate) fn take_write_scans() -> usize {
    WRITE_SCANS.with(|scans| scans.replace(0))
}

/// Every identifier `text` may write, with its byte offset: an assignment
/// target (`name =`, `name +=`, `name ??=`, not `==` or `=>`), `++`/`--`, a
/// `for (name of ...)` target, and any identifier inside a bracketed group
/// that is itself assigned or looped over (`[name] = ...`, `({ name } = ...)`,
/// `for ([name] of ...)`). Member targets (`this.name =`) are not writes.
/// Identifiers are Unicode-aware. Comments and strings are not skipped: a
/// false entry only withholds a relation.
pub(crate) fn identifier_writes(text: &str) -> Vec<(String, usize)> {
    scan_writes(text, false)
}

/// [`identifier_writes`] plus the spellings only a binding that must stay
/// provably unwritten needs (the `var`/`let` runner and CommonJS export
/// gates): grouped and TypeScript-wrapped targets (`(name) = x`, `name! = x`,
/// `(name as T) = x`) and global-object members (`globalThis.name = x`,
/// `this.name = x`).
pub(crate) fn strict_identifier_writes(text: &str) -> Vec<(String, usize)> {
    scan_writes(text, true)
}

fn scan_writes(text: &str, strict: bool) -> Vec<(String, usize)> {
    #[cfg(test)]
    WRITE_SCANS.with(|scans| scans.set(scans.get() + 1));
    let text = blank_byte_order_marks(text);
    let text = text.as_ref();
    let destructured = destructuring_ranges(text);
    let mut writes = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if !(ch == '_' || ch == '$' || ch.is_alphabetic()) {
            index += ch.len_utf8();
            continue;
        }
        let start = index;
        while let Some(ch) = text[index..].chars().next() {
            if !(ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch)) {
                break;
            }
            index += ch.len_utf8();
        }
        let before = text[..start].trim_end();
        let global = strict && before.ends_with('.') && global_object_member(before);
        if before.ends_with('.') && !before.ends_with("...") && !global {
            continue;
        }
        let rest = text[index..].trim_start();
        let operator_end = rest
            .find(|ch: char| {
                !matches!(
                    ch,
                    '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '?' | '<' | '>'
                )
            })
            .unwrap_or(rest.len());
        let after_operator = &rest[operator_end..];
        let assigns = after_operator.starts_with('=')
            && !after_operator[1..].starts_with(['=', '>'])
            && !matches!(&rest[..operator_end], "<" | ">" | "!");
        let steps = rest.starts_with("++")
            || rest.starts_with("--")
            || before.ends_with("++")
            || before.ends_with("--");
        let loop_target = ["let", "const", "var"]
            .iter()
            .fold(before, |prefix, keyword| {
                prefix.strip_suffix(keyword).unwrap_or(prefix).trim_end()
            })
            .strip_suffix('(')
            .is_some_and(|prefix| {
                let prefix = prefix.trim_end();
                prefix.ends_with("for") || prefix.ends_with("await")
            });
        let in_target = destructured.iter().any(|range| range.contains(&start));
        let wrapped = strict && wrapped_write(before, rest);
        if assigns || steps || loop_target || in_target || wrapped {
            writes.push((text[start..index].to_string(), start));
        }
    }
    writes
}

/// Byte ranges of `[...]` and `{...}` groups directly followed by an
/// assignment `=` or a `for` head's `of`/`in`: destructuring targets.
fn destructuring_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    for (close, &byte) in bytes.iter().enumerate() {
        let open_byte = match byte {
            b']' => b'[',
            b'}' => b'{',
            _ => continue,
        };
        let rest = text[close + 1..].trim_start();
        let assigned = rest.starts_with('=') && !rest[1..].starts_with(['=', '>']);
        // `for ([name] of ...)` / `for ({ name } in ...)` write their targets.
        let loop_bound = ["of", "in"].iter().any(|keyword| {
            rest.strip_prefix(keyword).is_some_and(|tail| {
                tail.starts_with(|c: char| c.is_whitespace() || "([{'\"`".contains(c))
            })
        });
        if !assigned && !loop_bound {
            continue;
        }
        let mut depth = 0usize;
        for open in (0..close).rev() {
            if bytes[open] == byte {
                depth += 1;
            } else if bytes[open] == open_byte {
                if depth == 0 {
                    ranges.push(open..close);
                    break;
                }
                depth -= 1;
            }
        }
    }
    ranges
}

/// Parameter names of the registration callback in a statement's call
/// (`describe.each(...)('x', (row) => ...)`, `it('x', ({ fixture }) => ...)`,
/// `it('x', { timeout }, (t) => ...)`). An untitled conditional suite's
/// callback is the first argument, so its parameters are read there too.
fn statement_callback_parameter_names(stmt: &Statement<'_>) -> Vec<String> {
    let Some(call) = statement_call(stmt) else {
        return Vec::new();
    };
    call.arguments
        .get(registration_callback_index(call))
        .map(argument_parameter_names)
        .unwrap_or_default()
}

/// The span of a call statement's first argument when it is a string literal.
/// The `'../src/cart'` of an import or re-export declaration.
fn module_specifier_span(stmt: &Statement<'_>) -> Option<oxc_span::Span> {
    match stmt {
        Statement::ImportDeclaration(import) => Some(import.source.span),
        Statement::ExportNamedDeclaration(export) => {
            export.source.as_ref().map(|source| source.span)
        }
        Statement::ExportAllDeclaration(export) => Some(export.source.span),
        _ => None,
    }
}

fn name_literal_span(stmt: &Statement<'_>) -> Option<std::ops::Range<usize>> {
    let call = statement_call(stmt)?;
    match call.arguments.first()? {
        oxc_ast::ast::Argument::StringLiteral(literal) => {
            Some(literal.span.start as usize..literal.span.end as usize)
        }
        _ => None,
    }
}

/// Names a callback argument binds as parameters; empty for anything else.
/// Every name a test body declares at any block depth: `var`/`let`/`const`
/// bindings (destructuring included), function and class declarations, and
/// `catch` parameters. Nested function bodies are not entered. The text
/// guard only sees a declaration that starts its line, so a destructured or
/// inline declaration would otherwise leave an assertion binding credited
/// while shadowed (#4638 review). Over-collecting only withholds credit.
pub(crate) fn collect_block_declared_names(statements: &[Statement<'_>], out: &mut Vec<String>) {
    for statement in statements {
        collect_statement_declared_names(statement, out);
    }
}

fn collect_statement_declared_names(statement: &Statement<'_>, out: &mut Vec<String>) {
    match statement {
        // `declare` forms are erased before the test runs: no runtime binding.
        Statement::VariableDeclaration(declaration) if declaration.declare => {}
        Statement::FunctionDeclaration(function) if function.declare => {}
        Statement::ClassDeclaration(class) if class.declare => {}
        Statement::ImportDeclaration(import) if import.import_kind != ImportOrExportKind::Type => {
            for specifier in import.specifiers.iter().flatten() {
                match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(specifier)
                        if specifier.import_kind != ImportOrExportKind::Type =>
                    {
                        out.push(specifier.local.name.to_string())
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                        out.push(specifier.local.name.to_string())
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                        out.push(specifier.local.name.to_string())
                    }
                    _ => {}
                }
            }
        }
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                if let Some(identifier) = &function.id {
                    out.push(identifier.name.to_string());
                }
            }
            oxc_ast::ast::ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                if let Some(identifier) = &class.id {
                    out.push(identifier.name.to_string());
                }
            }
            _ => {}
        },
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration))
                if declaration.declare => {}
            Some(oxc_ast::ast::Declaration::FunctionDeclaration(function)) if function.declare => {}
            Some(oxc_ast::ast::Declaration::ClassDeclaration(class)) if class.declare => {}
            Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration)) => {
                out.extend(declaration_binding_names(declaration));
            }
            Some(oxc_ast::ast::Declaration::FunctionDeclaration(function)) => {
                if let Some(identifier) = &function.id {
                    out.push(identifier.name.to_string());
                }
            }
            Some(oxc_ast::ast::Declaration::ClassDeclaration(class)) => {
                if let Some(identifier) = &class.id {
                    out.push(identifier.name.to_string());
                }
            }
            _ => {}
        },
        Statement::VariableDeclaration(declaration) => {
            out.extend(declaration_binding_names(declaration));
        }
        Statement::FunctionDeclaration(function) => {
            if let Some(identifier) = &function.id {
                out.push(identifier.name.to_string());
            }
        }
        Statement::ClassDeclaration(class) => {
            if let Some(identifier) = &class.id {
                out.push(identifier.name.to_string());
            }
        }
        Statement::BlockStatement(block) => collect_block_declared_names(&block.body, out),
        Statement::IfStatement(if_stmt) => {
            collect_statement_declared_names(&if_stmt.consequent, out);
            if let Some(alternate) = &if_stmt.alternate {
                collect_statement_declared_names(alternate, out);
            }
        }
        Statement::ForStatement(for_stmt) => {
            if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                &for_stmt.init
            {
                out.extend(declaration_binding_names(declaration));
            }
            collect_statement_declared_names(&for_stmt.body, out);
        }
        Statement::ForOfStatement(for_of) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = &for_of.left {
                out.extend(declaration_binding_names(declaration));
            }
            collect_statement_declared_names(&for_of.body, out);
        }
        Statement::ForInStatement(for_in) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = &for_in.left {
                out.extend(declaration_binding_names(declaration));
            }
            collect_statement_declared_names(&for_in.body, out);
        }
        Statement::WhileStatement(while_stmt) => {
            collect_statement_declared_names(&while_stmt.body, out);
        }
        Statement::DoWhileStatement(do_while) => {
            collect_statement_declared_names(&do_while.body, out);
        }
        Statement::LabeledStatement(labeled) => {
            collect_statement_declared_names(&labeled.body, out);
        }
        Statement::TryStatement(try_stmt) => {
            collect_block_declared_names(&try_stmt.block.body, out);
            if let Some(handler) = &try_stmt.handler {
                if let Some(param) = &handler.param {
                    out.extend(
                        param
                            .pattern
                            .get_binding_identifiers()
                            .iter()
                            .map(|identifier| identifier.name.to_string()),
                    );
                }
                collect_block_declared_names(&handler.body.body, out);
            }
            if let Some(finalizer) = &try_stmt.finalizer {
                collect_block_declared_names(&finalizer.body, out);
            }
        }
        Statement::SwitchStatement(switch) => {
            for case in &switch.cases {
                collect_block_declared_names(&case.consequent, out);
            }
        }
        _ => {}
    }
}

/// Whether a test callback's first parameter is an object pattern that binds
/// `expect` under its own name (`({ expect }) => ...`).
/// `call_text` with the registration callback's own parameter list blanked
/// (same length, spaces): the runner-context destructuring
/// (`test("x", ({ expect }) => ...)`, RIPR-SPEC-0243 rule 3) must not read
/// as a body-local shadow of `expect` in the whole-body scan. Offsets are
/// taken from the AST spans, so a parse-derived slice always aligns.
fn call_text_without_callback_params(
    call_text: &str,
    call: &oxc_ast::ast::CallExpression<'_>,
    callback: &oxc_ast::ast::Argument<'_>,
) -> String {
    let params_span = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => arrow.params.span,
        oxc_ast::ast::Argument::FunctionExpression(function) => function.params.span,
        _ => return call_text.to_string(),
    };
    let base = call.span.start as usize;
    let start = (params_span.start as usize)
        .saturating_sub(base)
        .min(call_text.len());
    let end = (params_span.end as usize)
        .saturating_sub(base)
        .max(start)
        .min(call_text.len());
    let mut blanked = String::with_capacity(call_text.len());
    blanked.push_str(call_text.get(..start).unwrap_or_default());
    blanked.extend(std::iter::repeat_n(' ', end - start));
    blanked.push_str(call_text.get(end..).unwrap_or_default());
    blanked
}

fn first_parameter_destructures_expect(argument: &oxc_ast::ast::Argument<'_>) -> bool {
    let params = match argument {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return false,
    };
    let Some(first) = params.items.first() else {
        return false;
    };
    let oxc_ast::ast::BindingPattern::ObjectPattern(object) = &first.pattern else {
        return false;
    };
    object.properties.iter().any(|property| {
        property.key.static_name().as_deref() == Some("expect")
            && matches!(
                &property.value,
                oxc_ast::ast::BindingPattern::BindingIdentifier(ident)
                    if ident.name.as_str() == "expect"
            )
    })
}

/// Names declared in `statements` that are visible to a later sibling
/// statement: every declaration at this level, plus the `var` and function
/// declarations nested blocks hoist out. Block-scoped `let`/`const`/`class`
/// and catch/loop bindings stay inside their block.
pub(super) fn collect_registration_scope_names(
    statements: &[Statement<'_>],
    out: &mut Vec<String>,
    block_functions_are_lexical: bool,
) {
    for statement in statements {
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
            other => other.as_declaration(),
        };
        match declaration {
            Some(oxc_ast::ast::Declaration::TSImportEqualsDeclaration(declaration))
                if declaration.import_kind == ImportOrExportKind::Value =>
            {
                out.push(declaration.id.name.to_string());
            }
            Some(oxc_ast::ast::Declaration::TSEnumDeclaration(declaration))
                if !declaration.declare =>
            {
                out.push(declaration.id.name.to_string());
            }
            Some(oxc_ast::ast::Declaration::TSModuleDeclaration(declaration))
                if !declaration.declare =>
            {
                if let oxc_ast::ast::TSModuleDeclarationName::Identifier(id) = &declaration.id {
                    out.push(id.name.to_string());
                }
            }
            _ => {}
        }
        match statement {
            Statement::BlockStatement(_)
            | Statement::IfStatement(_)
            | Statement::ForStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::ForInStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
            | Statement::LabeledStatement(_)
            | Statement::TryStatement(_)
            | Statement::SwitchStatement(_) => {
                collect_hoisted_names(statement, out, block_functions_are_lexical)
            }
            _ => collect_statement_declared_names(statement, out),
        }
    }
}

// #22866: these walks run during extraction, outside the conditional-credit
// probe. Read the counters on the parse worker that visits the statements.
#[cfg(test)]
thread_local! {
    pub(super) static RUNNER_SEARCH_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static HOOK_REGION_IFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static HOIST_STATEMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn collect_hoisted_names(
    statement: &Statement<'_>,
    out: &mut Vec<String>,
    block_functions_are_lexical: bool,
) {
    #[cfg(test)]
    HOIST_STATEMENTS.set(HOIST_STATEMENTS.get() + 1);
    let var_names = |declaration: &oxc_ast::ast::VariableDeclaration<'_>, out: &mut Vec<String>| {
        if declaration.kind == oxc_ast::ast::VariableDeclarationKind::Var && !declaration.declare {
            out.extend(declaration_binding_names(declaration));
        }
    };
    let each = |statements: &[Statement<'_>], out: &mut Vec<String>| {
        for statement in statements {
            collect_hoisted_names(statement, out, block_functions_are_lexical);
        }
    };
    match statement {
        Statement::VariableDeclaration(declaration) => var_names(declaration, out),
        // Sloppy-mode Annex B hoisting can expose a block function's name.
        // Modules and strict scripts keep that binding inside the block.
        Statement::FunctionDeclaration(function)
            if !function.declare && !block_functions_are_lexical =>
        {
            if let Some(identifier) = &function.id {
                out.push(identifier.name.to_string());
            }
        }
        Statement::BlockStatement(block) => each(&block.body, out),
        Statement::IfStatement(if_stmt) => {
            collect_hoisted_names(&if_stmt.consequent, out, block_functions_are_lexical);
            if let Some(alternate) = &if_stmt.alternate {
                collect_hoisted_names(alternate, out, block_functions_are_lexical);
            }
        }
        Statement::ForStatement(for_stmt) => {
            if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                &for_stmt.init
            {
                var_names(declaration, out);
            }
            collect_hoisted_names(&for_stmt.body, out, block_functions_are_lexical);
        }
        Statement::ForOfStatement(for_of) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = &for_of.left {
                var_names(declaration, out);
            }
            collect_hoisted_names(&for_of.body, out, block_functions_are_lexical);
        }
        Statement::ForInStatement(for_in) => {
            if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = &for_in.left {
                var_names(declaration, out);
            }
            collect_hoisted_names(&for_in.body, out, block_functions_are_lexical);
        }
        Statement::WhileStatement(while_stmt) => {
            collect_hoisted_names(&while_stmt.body, out, block_functions_are_lexical)
        }
        Statement::DoWhileStatement(do_while) => {
            collect_hoisted_names(&do_while.body, out, block_functions_are_lexical)
        }
        Statement::LabeledStatement(labeled) => {
            collect_hoisted_names(&labeled.body, out, block_functions_are_lexical)
        }
        Statement::TryStatement(try_stmt) => {
            each(&try_stmt.block.body, out);
            if let Some(handler) = &try_stmt.handler {
                each(&handler.body.body, out);
            }
            if let Some(finalizer) = &try_stmt.finalizer {
                each(&finalizer.body, out);
            }
        }
        Statement::SwitchStatement(switch) => {
            for case in &switch.cases {
                each(&case.consequent, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn argument_parameter_names(argument: &oxc_ast::ast::Argument<'_>) -> Vec<String> {
    let params = match argument {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return Vec::new(),
    };
    let function_name = match argument {
        oxc_ast::ast::Argument::FunctionExpression(function) => function.id.as_ref(),
        _ => None,
    };
    params
        .items
        .iter()
        .flat_map(|param| param.pattern.get_binding_identifiers())
        .chain(
            params
                .rest
                .iter()
                .flat_map(|rest| rest.rest.argument.get_binding_identifiers()),
        )
        .chain(function_name)
        .map(|identifier| identifier.name.to_string())
        .collect()
}

/// The name and body of an active `describe` / `context` / `suite` statement.
/// A title that is not a string literal (`describe(Div.name, fn)`, a template
/// literal) is named by its bounded, single-line source text so the body is
/// still walked (#4548). A renamed registration alias of a describe root
/// (`const { describe: d } = runner`, #10987) is decided by the same
/// admission authority as the skip gates.
pub(crate) fn describe_body_from_statement<'a>(
    stmt: &'a Statement<'a>,
    source: &SourceText<'_>,
    registration: Option<&RegistrationScope>,
) -> Option<(String, &'a oxc_allocator::Vec<'a, Statement<'a>>)> {
    let call = statement_call(stmt)?;
    if !call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
        && !call_callee_is_active_each_declaration(call, TestDeclarationRoot::Describe)
        && !renamed_registration_is_known(call, registration, TestDeclarationRoot::Describe)
    {
        return None;
    }
    if describe_spelling_registers_a_test(call, registration) {
        return None;
    }
    let name = title_argument(call.arguments.first()?, source, call.span.start as usize)?;
    let body = function_body_statements_from_argument(
        call.arguments.get(declaration_callback_index(call))?,
    )?;
    Some((name, body))
}

/// The `describe.skipIf(cond)` / `describe.runIf(cond)` factory call a
/// registration call is made through, when its root is an active `describe`.
fn conditional_describe_factory<'s, 'a>(
    call: &'s oxc_ast::ast::CallExpression<'a>,
) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Expression::CallExpression(factory) = &call.callee else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &factory.callee else {
        return None;
    };
    (matches!(member.property.name.as_str(), "skipIf" | "runIf")
        && expression_is_active_declaration(&member.object, TestDeclarationRoot::Describe))
    .then_some(&**factory)
}

/// The `test.skipIf(cond)` / `it.runIf(cond)` factory call a test is
/// registered through (#22919). A literal condition is not a runtime guard:
/// the test always or never runs, and neither is indexed.
fn conditional_test_factory<'s, 'a>(
    call: &'s oxc_ast::ast::CallExpression<'a>,
) -> Option<&'s oxc_ast::ast::CallExpression<'a>> {
    let Expression::CallExpression(factory) = &call.callee else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &factory.callee else {
        return None;
    };
    let [condition] = factory.arguments.as_slice() else {
        return None;
    };
    (matches!(member.property.name.as_str(), "skipIf" | "runIf")
        && !matches!(
            condition,
            oxc_ast::ast::Argument::BooleanLiteral(_) | oxc_ast::ast::Argument::SpreadElement(_)
        )
        && expression_is_active_declaration(&member.object, TestDeclarationRoot::Test)
        && declaration_options_are_active(call))
    .then_some(&**factory)
}

/// Whether the registration call is the untitled callback-only conditional
/// suite: `describe.skipIf(cond)(() => { ... })` / `describe.runIf(...)` with
/// its callback in the title position (#10982).
fn untitled_conditional_describe(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    conditional_describe_factory(call).is_some()
        && matches!(
            call.arguments.first(),
            Some(
                oxc_ast::ast::Argument::ArrowFunctionExpression(_)
                    | oxc_ast::ast::Argument::FunctionExpression(_)
            )
        )
}

/// The callback argument of a registration statement, shared by the body,
/// parameter and strict-mode readers so all three see the same callback: an
/// untitled conditional suite carries its callback in the title position.
fn registration_callback_index(call: &oxc_ast::ast::CallExpression<'_>) -> usize {
    if untitled_conditional_describe(call) {
        0
    } else {
        declaration_callback_index(call)
    }
}

/// `describe.skipIf(cond)('name', () => { ... })` and the `runIf` twin: the
/// suite name, its body and the factory call's source as the guard. The
/// condition is a runtime value static analysis does not evaluate, so the
/// suite's tests are indexed for reach but earn no assertion credit. The
/// untitled callback-only form (`describe.runIf(cond)(() => { ... })`)
/// holds its callback in the title position: the suite is named like any
/// non-literal title and the body is the first argument.
fn conditional_describe_body<'a>(
    stmt: &'a Statement<'a>,
    source: &SourceText<'_>,
) -> Option<(String, &'a oxc_allocator::Vec<'a, Statement<'a>>, String)> {
    let call = statement_call(stmt)?;
    let factory = conditional_describe_factory(call)?;
    if !declaration_options_are_active(call) {
        return None;
    }
    let name = title_argument(call.arguments.first()?, source, call.span.start as usize)?;
    let body = function_body_statements_from_argument(
        call.arguments.get(registration_callback_index(call))?,
    )?;
    let guard = snippet_for_span(
        source.text(),
        factory.span.start as usize,
        factory.span.end as usize,
    );
    Some((name, body, guard))
}

/// A top-level `function name() { ... }` a registration can name as its
/// callback: `(name, declaration)`.
pub(crate) type DeclaredFunction<'s, 'a> = (&'s str, &'s oxc_ast::ast::Function<'a>);

/// The declared function of `stmt` when it has a name, a body, no parameters
/// and is not a generator: the only shape whose body is exactly what the
/// runner executes when `test(title, name)` calls it.
fn declared_callback_function<'s, 'a>(stmt: &'s Statement<'a>) -> Option<DeclaredFunction<'s, 'a>> {
    let Statement::FunctionDeclaration(function) = stmt else {
        return None;
    };
    let name = function.id.as_ref()?.name.as_str();
    (function.body.is_some()
        && !function.generator
        && function.params.items.is_empty()
        && function.params.rest.is_none())
    .then_some((name, &**function))
}

/// The function a plain `test(title, name)` registration runs, when `name`
/// is declared once, with no parameters, and the file uses it nowhere else
/// than as the callback of a titled `test` / `it` call. Any other mention (a
/// reassignment, a parameter or variable of the same name, a call, an export,
/// a second declaration) leaves the reference unresolved.
fn referenced_callback_function<'s, 'a>(
    call: &oxc_ast::ast::CallExpression<'_>,
    functions: &[DeclaredFunction<'s, 'a>],
    source: &SourceText<'_>,
) -> Option<&'s oxc_ast::ast::Function<'a>> {
    if call_callee_is_active_each_declaration(call, TestDeclarationRoot::Test)
        || call_callee_is_active_for_declaration(call, TestDeclarationRoot::Test)
    {
        return None;
    }
    let oxc_ast::ast::Argument::Identifier(identifier) =
        call.arguments.get(declaration_callback_index(call))?
    else {
        return None;
    };
    let name = identifier.name.as_str();
    let (_, function) = functions.iter().find(|(declared, _)| *declared == name)?;
    function_used_only_as_test_callback(source, name).then_some(*function)
}

fn function_used_only_as_test_callback(source: &str, name: &str) -> bool {
    // A unicode-escaped identifier (`\u0063hecks = ...`) spells a mention the
    // word scan below cannot see, so any escape leaves the reference
    // unresolved.
    if source.contains("\\u") {
        return false;
    }
    let word = |ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch);
    let mut declarations = 0;
    for at in word_occurrences(source, name) {
        let before = source[..at].trim_end();
        if before
            .strip_suffix("function")
            .is_some_and(|rest| !rest.ends_with(word))
        {
            declarations += 1;
            continue;
        }
        let callback_position = source[at + name.len()..]
            .trim_start()
            .starts_with([')', ',']);
        if !callback_position || !follows_test_title(before) {
            return false;
        }
    }
    declarations == 1
}

/// Whether `before` ends with `test('title',` / `it("title",` (optionally
/// `.only`, `.concurrent`, `.sequential`), the position of a registration
/// callback. A title with an escape or a template substitution is not read.
fn follows_test_title(before: &str) -> bool {
    let word = |ch: char| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch);
    let trailing_word = |text: &str| -> (usize, bool) {
        let start = text
            .char_indices()
            .rev()
            .find(|(_, ch)| !word(*ch))
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        (start, start > 0 && text[..start].ends_with('.'))
    };
    let Some(rest) = before.strip_suffix(',').map(str::trim_end) else {
        return false;
    };
    let Some(quote) = rest
        .chars()
        .next_back()
        .filter(|ch| matches!(ch, '"' | '\'' | '`'))
    else {
        return false;
    };
    let title = &rest[..rest.len() - 1];
    let Some(open) = title.rfind(quote) else {
        return false;
    };
    if title[open..].contains('\\') || (quote == '`' && title[open..].contains("${")) {
        return false;
    }
    let Some(head) = title[..open]
        .trim_end()
        .strip_suffix('(')
        .map(str::trim_end)
    else {
        return false;
    };
    let (start, member) = trailing_word(head);
    let mut root = &head[start..];
    let mut head = &head[..start];
    if member {
        if !matches!(root, "only" | "concurrent" | "sequential") {
            return false;
        }
        head = &head[..head.len() - 1];
        let (start, member) = trailing_word(head);
        if member {
            return false;
        }
        root = &head[start..];
    }
    matches!(root, "test" | "it")
}

mod erased_signature;

pub(crate) fn test_from_statement<'s, 'a>(
    stmt: &Statement<'_>,
    file: &Path,
    source: &SourceText<'_>,
    describe_stack: &[String],
    bindings: &TypeScriptAssertionBindings,
    functions: &[DeclaredFunction<'s, 'a>],
    registration: Option<&RegistrationScope>,
) -> Option<TypeScriptTest> {
    let call = statement_call(stmt)?;
    let referenced = referenced_callback_function(call, functions, source);
    let (name, mut assertions) = test_name_and_assertions_from_registration(
        call,
        referenced,
        source,
        bindings,
        registration,
    )?;
    let mut test = TypeScriptTest {
        name: qualified_test_name(describe_stack, &name),
        local_name: name,
        describe_names: describe_stack.to_vec(),
        file: file.to_path_buf(),
        line: source.line_for_offset(call.span.start as usize),
        // The referenced function's text joins the call's, so the relation
        // gates see the owner call the runner actually executes.
        body_text: match referenced {
            Some(function) => format!(
                "{}\n{}",
                &source[call.span.start as usize..call.span.end as usize],
                &source[function.span.start as usize..function.span.end as usize]
            ),
            None => source[call.span.start as usize..call.span.end as usize].to_string(),
        },
        reach_body_text: unused_function_reach_body(
            call,
            referenced,
            source,
            source_type_for(file),
            bindings,
            &mut assertions,
        ),
        assertions,
        // Populated by `extract_tests` (the only public extractor) once
        // per file before the test is returned to the caller.
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        imports_in_file: Default::default(),
        masked_file_text: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        expression_helpers_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        screen_query_unsafe_in_file: false,
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        harmless_spies_in_file: Default::default(),
        require_rebound_in_file: false,
        testing_module_receivers: Vec::new(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        // Replaced by `collect_tests_from_statements`, which has the file's
        // admission context; fail-closed until then.
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        factory_call_line: None,
        runner_setup_hook_bodies: Vec::new(),
        setup_hook_bodies: Vec::new(),
        conditional_registration: None,
        file_body_text: None,
    };
    if referenced.is_none()
        && let Some(registration) = registration
    {
        test.testing_module_receivers =
            body_testing_module_receivers(call, &registration.module_setups, &test.body_text);
    }
    if source_type_for(file).is_typescript() {
        erased_signature::filter(&mut test, call, referenced);
    }
    Some(test)
}

/// NestJS testing-module receivers a test callback declares itself (#18085
/// body form), read from the registration's only inline callback. A name
/// the body writes more than once (a later reassignment, a nested
/// redeclaration) may hold another object at the call, so it is dropped.
fn body_testing_module_receivers(
    call: &oxc_ast::ast::CallExpression<'_>,
    setups: &ModuleSetups,
    body_text: &str,
) -> Vec<(String, String)> {
    let mut callbacks = call.arguments.iter().filter_map(|argument| {
        function_body_statements_from_argument(argument).map(|statements| (argument, statements))
    });
    let (Some((callback, statements)), None) = (callbacks.next(), callbacks.next()) else {
        return Vec::new();
    };
    let receivers = super::nest_testing_module::body_receivers(callback, statements, setups);
    if receivers.is_empty() {
        return Vec::new();
    }
    // A write anywhere but the declaration itself (`service = other`) may
    // leave another object in the name. A typed declaration
    // (`const service: AppService = ...`) records no write of its own.
    let writes = strict_identifier_writes(body_text);
    let call_start = call.span.start as usize;
    receivers
        .into_iter()
        .filter(|(name, _, declared_at)| {
            writes
                .iter()
                .all(|(write, at)| write != name || call_start + at == *declared_at)
        })
        .map(|(name, class, _)| (name, class))
        .collect()
}

/// The shared masker preserves characters, but not byte widths of masked
/// Unicode literals. Expand only its spaces back to the original byte widths
/// before comparing identifier offsets with parser spans.
pub(super) fn byte_preserving_code_mask(source: &str) -> Option<String> {
    let masked = super::classifier::ts_mask_literals_and_comments(source);
    preserve_mask_byte_width(source, &masked)
}

pub(super) fn byte_preserving_code_mask_for_source_type(
    source: &str,
    source_type: SourceType,
) -> Option<String> {
    let masked =
        super::classifier::ts_mask_literals_and_comments_for_source_type(source, source_type);
    preserve_mask_byte_width(source, &masked)
}

/// [`byte_preserving_code_mask`] over the division-only mask.
pub(super) fn byte_preserving_division_mask(source: &str) -> Option<String> {
    let masked = super::classifier::ts_mask_literals_and_comments_division_only(source);
    preserve_mask_byte_width(source, &masked)
}

fn preserve_mask_byte_width(source: &str, masked: &str) -> Option<String> {
    if source.chars().count() != masked.chars().count() {
        return None;
    }
    let mut code = String::with_capacity(source.len());
    for (original, masked) in source.chars().zip(masked.chars()) {
        if original == masked {
            code.push(original);
        } else if masked == ' ' {
            code.extend(std::iter::repeat_n(' ', original.len_utf8()));
        } else {
            return None;
        }
    }
    Some(code)
}

/// A reach-only view; the original test source remains the evidence surface.
/// Creating a function value does not execute its body. Refuse only plain
/// const-bound function values with no reference outside their declaration
/// and inline functions received by known synchronous value matchers.
fn unused_function_reach_body(
    call: &oxc_ast::ast::CallExpression<'_>,
    referenced: Option<&oxc_ast::ast::Function<'_>>,
    source: &SourceText<'_>,
    source_type: SourceType,
    bindings: &TypeScriptAssertionBindings,
    assertions: &mut Vec<TypeScriptAssertion>,
) -> Option<String> {
    let call_text = &source[call.span.start as usize..call.span.end as usize];
    let (start, body, statements) = if let Some(function) = referenced {
        (
            function.span.start as usize,
            &source[function.span.start as usize..function.span.end as usize],
            function.body.as_ref()?.statements.as_slice(),
        )
    } else if deno_test_callee(&call.callee) {
        // A Deno registration's callback may sit in an options object or be
        // the only argument; read the same callback the assertions come from.
        (
            call.span.start as usize,
            call_text,
            deno_test_site(call, source)?
                .callback
                .body_statements()?
                .as_slice(),
        )
    } else {
        (
            call.span.start as usize,
            call_text,
            function_body_statements_from_argument(
                call.arguments.get(declaration_callback_index(call))?,
            )?
            .as_slice(),
        )
    };
    let code = byte_preserving_code_mask_for_source_type(body, source_type)?;
    if file_is_opaque(&code) {
        return None;
    }
    let mut ranges = Vec::new();
    collect_unused_function_ranges(statements, &code, start, &mut ranges);
    bindings.mask_unused_callbacks(assertions, start..start + body.len(), &mut ranges);
    if ranges.is_empty() {
        return None;
    }
    let mut bytes = body.as_bytes().to_vec();
    for range in ranges {
        // AST spans end on UTF-8 boundaries. Replacing every byte (including
        // multibyte identifiers) preserves offsets and cannot leave a false
        // Unicode owner reference behind in a dead function body.
        for byte in bytes.get_mut(range).into_iter().flatten() {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    let filtered = String::from_utf8(bytes).ok()?;
    Some(if referenced.is_some() {
        format!("{call_text}\n{filtered}")
    } else {
        filtered
    })
}

fn collect_unused_function_declaration(
    declaration: &oxc_ast::ast::VariableDeclaration<'_>,
    code: &str,
    offset: usize,
    ranges: &mut Vec<std::ops::Range<usize>>,
) {
    if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const || declaration.declare {
        return;
    }
    for declarator in &declaration.declarations {
        let BindingPattern::BindingIdentifier(id) = &declarator.id else {
            continue;
        };
        let Some(initializer) = &declarator.init else {
            continue;
        };
        if !matches!(
            initializer.get_inner_expression(),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        ) {
            continue;
        }
        let declaration_range =
            (declarator.span.start as usize - offset)..(declarator.span.end as usize - offset);
        if identifier_occurrences(code, id.name.as_str()).any(|at| !declaration_range.contains(&at))
        {
            continue;
        }
        let span = initializer.span();
        ranges.push((span.start as usize - offset)..(span.end as usize - offset));
    }
}

fn collect_unused_function_ranges(
    statements: &[Statement<'_>],
    code: &str,
    offset: usize,
    ranges: &mut Vec<std::ops::Range<usize>>,
) {
    for statement in statements {
        match statement {
            Statement::VariableDeclaration(declaration) => {
                collect_unused_function_declaration(declaration, code, offset, ranges);
            }
            Statement::ForStatement(loop_) => {
                if let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                    &loop_.init
                {
                    collect_unused_function_declaration(declaration, code, offset, ranges);
                }
                collect_unused_function_ranges(
                    std::slice::from_ref(&loop_.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::ForOfStatement(loop_) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&loop_.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::ForInStatement(loop_) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&loop_.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::WhileStatement(loop_) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&loop_.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::DoWhileStatement(loop_) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&loop_.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::LabeledStatement(label) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&label.body),
                    code,
                    offset,
                    ranges,
                );
            }
            Statement::SwitchStatement(switch) => {
                for case in &switch.cases {
                    collect_unused_function_ranges(&case.consequent, code, offset, ranges);
                }
            }
            Statement::BlockStatement(block) => {
                collect_unused_function_ranges(&block.body, code, offset, ranges);
            }
            Statement::IfStatement(branch) => {
                collect_unused_function_ranges(
                    std::slice::from_ref(&branch.consequent),
                    code,
                    offset,
                    ranges,
                );
                if let Some(alternate) = &branch.alternate {
                    collect_unused_function_ranges(
                        std::slice::from_ref(alternate),
                        code,
                        offset,
                        ranges,
                    );
                }
            }
            Statement::TryStatement(attempt) => {
                collect_unused_function_ranges(&attempt.block.body, code, offset, ranges);
                if let Some(handler) = &attempt.handler {
                    collect_unused_function_ranges(&handler.body.body, code, offset, ranges);
                }
                if let Some(finalizer) = &attempt.finalizer {
                    collect_unused_function_ranges(&finalizer.body, code, offset, ranges);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) fn test_name_and_assertions_from_call(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
) -> Option<(String, Vec<TypeScriptAssertion>)> {
    test_name_and_assertions_from_registration(call, None, source, bindings, None)
}

/// Whether `call` registers through a local the imports layer renamed to an
/// active `root` member (`const { test: t } = runner`, `import { test as t
/// }`, #10987). The token gate reads only the callee's spelling; the alias
/// is the same registration target, so the admission context decides it,
/// with the same runner-source and shadowing gates as the skip gates
/// (`registration_is_known_in`). An alias of any other module's member
/// (`{ test: t } = require('node:assert')`, `{ deepEqual: eq }`) resolves to
/// no runner registration, and a local rebinding of the name shadows it.
/// Whether a call spelled like a suite (`suite(...)`, `describe(...)`) is
/// bound to the default export of a runner whose default is its `test`
/// function, such as a tape, ava or node:test default bound as `suite`
/// (#16436). Such a call runs as a test, so it is read as one and not as a
/// suite body. It may be bare or go through an active modifier
/// (`suite.only`), like the `test` spelling. A suite-spelled call whose root
/// resolves to a suite, or a renamed named member (`import { test as
/// describe }`, still disclosed as a kind mismatch), is unaffected.
fn describe_spelling_registers_a_test(
    call: &oxc_ast::ast::CallExpression<'_>,
    registration: Option<&RegistrationScope>,
) -> bool {
    let Some(resolved) = registration else {
        return false;
    };
    call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
        && callee_root_name(&call.callee)
            .is_some_and(|local| resolved.context.binds_default_test_runner(local))
        && resolved
            .context
            .registration_is_known_in(call, false, &resolved.names)
}

/// A callee `NAME.test` or `NAME.it` with a plain identifier root and no
/// modifier: the `node:test` member spelling (#20187).
fn node_test_member_callee(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    matches!(
        call.callee.get_inner_expression(),
        Expression::StaticMemberExpression(member)
            if matches!(member.property.name.as_str(), "test" | "it")
                && matches!(member.object.get_inner_expression(), Expression::Identifier(_))
    )
}

fn renamed_registration_is_known(
    call: &oxc_ast::ast::CallExpression<'_>,
    registration: Option<&RegistrationScope>,
    root: TestDeclarationRoot,
) -> bool {
    let Some(resolved) = registration else {
        return false;
    };
    if matches!(root, TestDeclarationRoot::Test) && resolved.context.tap_test_member(call).is_some()
    {
        return declaration_options_are_active_with_undefined(call, resolved.unshadowed_undefined)
            && resolved
                .context
                .registration_is_known_in(call, false, &resolved.names);
    }
    // #20187: `runner.test(...)` / `runner.it(...)` on `node:test`'s default
    // export (`const runner = require('node:test')`) registers a test like
    // `runner(...)`. Admission accepts that shape only for a `node:test`
    // default binding, and the call owes the same skip/todo options fence.
    if matches!(root, TestDeclarationRoot::Test) && node_test_member_callee(call) {
        return declaration_options_are_active_with_undefined(call, resolved.unshadowed_undefined)
            && resolved
                .context
                .registration_is_known_in(call, false, &resolved.names);
    }
    // The renamed local is the root of the callee chain (`t(...)`,
    // `t.only(...)`); any other member read off a namespace stays unindexed
    // as before.
    let Some(local) = callee_root_name(&call.callee) else {
        return false;
    };
    if root.matches_identifier(local) {
        return false;
    }
    // The literal spellings refuse inactive modifiers (`t.skip`, `t.todo`)
    // before a callback can donate assertions, and an aliased `.each` would
    // lose the empty-table and table-row fences those spellings get. An alias
    // therefore registers only bare or through an active modifier; every
    // other member shape stays unindexed exactly as before (#11057 review).
    if !alias_callee_chain_is_active(&call.callee) {
        return false;
    }
    // Only an alias of a member the direct spelling accepts enters the
    // admission decision; namespace objects and other members do not.
    resolved
        .context
        .binds_renamed_registration_root(local, |member| root.matches_identifier(member))
        // The token gate reads the options object inside
        // `call_callee_is_active_declaration`, then the statement-level fence
        // re-reads it against a shadowed `undefined`; a renamed spelling owes
        // the same combined skip/todo fence.
        && declaration_options_are_active_with_undefined(call, resolved.unshadowed_undefined)
        && resolved.context.registration_is_known_in(
            call,
            matches!(root, TestDeclarationRoot::Describe),
            &resolved.names,
        )
}

/// #20187: AVA's `test.serial(title, fn)` registers a test that runs like
/// `test(title, fn)`, only not concurrently. It is read only when the root is
/// a local the file binds to AVA's default export (`import test from 'ava'`),
/// since no other runner has a `serial` member, and only through the same
/// admission authority and skip/todo options fence as the bare spelling.
/// `test.serial.skip` and every other chain keep their existing reading.
fn ava_serial_registration_is_known(
    call: &oxc_ast::ast::CallExpression<'_>,
    registration: Option<&RegistrationScope>,
    bindings: &TypeScriptAssertionBindings,
) -> bool {
    let Some(resolved) = registration else {
        return false;
    };
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return false;
    };
    let Expression::Identifier(root) = member.object.get_inner_expression() else {
        return false;
    };
    member.property.name == "serial"
        && bindings.registration_is_ava(Some(root.name.as_str()))
        && declaration_options_are_active_with_undefined(call, resolved.unshadowed_undefined)
        && resolved
            .context
            .registration_is_known_in(call, false, &resolved.names)
}

/// Whether an alias's callee chain spells an active registration: the bare
/// alias (`t(...)`) or active modifiers over it (`t.only(...)`). An inactive
/// modifier (`t.skip`, `t.todo`, `.fails`) and an `.each` / `.skipIf` factory
/// are refused: the literal spellings decide those through the inactive-
/// modifier, empty-table and table-row fences, and an alias must not read as
/// a registration they would refuse.
fn alias_callee_chain_is_active(callee: &Expression<'_>) -> bool {
    match callee.get_inner_expression() {
        Expression::Identifier(_) => true,
        Expression::StaticMemberExpression(member) => {
            is_active_declaration_modifier(member.property.name.as_str())
                && alias_callee_chain_is_active(&member.object)
        }
        _ => false,
    }
}

/// `referenced` is the same-file function a `test(title, name)` registration
/// runs; its body stands in for the inline callback.
///
/// `registration` carries the statement list's admission context and visible
/// bindings (#10017), so a renamed registration alias (`const { test: t } =
/// runner`, #10987) is decided by the same authority as the skip gates.
fn test_name_and_assertions_from_registration(
    call: &oxc_ast::ast::CallExpression<'_>,
    referenced: Option<&oxc_ast::ast::Function<'_>>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
    registration: Option<&RegistrationScope>,
) -> Option<(String, Vec<TypeScriptAssertion>)> {
    // Deno's `Deno.test(...)` registers through the global namespace and has
    // its own argument shapes; the callback is read from a local arena copy.
    let deno_arena;
    let deno = if deno_test_callee(&call.callee) {
        deno_arena = oxc_allocator::Allocator::default();
        Some(deno_test_registration(call, source, &deno_arena)?)
    } else {
        None
    };
    let resolved_vitest_for = registration.is_some_and(|scope| {
        scope.bound_vitest.as_deref().is_some_and(|bindings| {
            bound_vitest_for(call, &scope.context, bindings).is_some_and(|factory| {
                !for_table_is_empty(factory)
                    && declaration_options_are_active_with_undefined(
                        call,
                        scope.unshadowed_undefined,
                    )
                    && scope
                        .context
                        .registration_is_known_in(call, false, &scope.names)
            })
        })
    });
    let vitest_for = deno.is_none()
        && (call_callee_is_active_for_declaration(call, TestDeclarationRoot::Test)
            || resolved_vitest_for);
    if deno.is_none()
        && !call_callee_is_active_declaration(call, TestDeclarationRoot::Test)
        && !call_callee_is_active_each_declaration(call, TestDeclarationRoot::Test)
        && !vitest_for
        && conditional_test_factory(call).is_none()
        && !renamed_registration_is_known(call, registration, TestDeclarationRoot::Test)
        && !ava_serial_registration_is_known(call, registration, bindings)
    {
        return None;
    }
    // #10760: `.for` is read only through a resolved Vitest `test` / `it`
    // import; any other `.for` chain stays a disclosed partial extraction.
    if vitest_for
        && !callee_root_name(&call.callee).is_some_and(|root| {
            registration.is_some_and(|registration| registration.context.root_is_vitest_test(root))
        })
    {
        return None;
    }

    let ava_macro = bindings.registration_is_ava(callee_root_name(&call.callee));
    let (name, callback) = match &deno {
        Some(deno) => (deno.name.clone(), &deno.callback),
        None => (
            title_argument(call.arguments.first()?, source, call.span.start as usize)?,
            call.arguments.get(callback_index(call, ava_macro))?,
        ),
    };
    // `node:test` / AVA-style contexts end a running test as skipped or todo
    // when the body calls `t.skip()` / `t.todo()` (RIPR-SPEC-0243 rule 17):
    // the run passes however the later assertions would have gone, so the
    // test registers no discriminator. A call the syntax tree shows keeps the
    // test indexed without credit (#21749, `runtime_skip`), so that no repair
    // offers an assertion the test already makes. This textual check
    // withdraws the test for a callback that reader does not see
    // (`Deno.test({ fn(t) { .. } })`).
    if !call
        .arguments
        .iter()
        .any(|argument| super::runtime_skip::skip_calls(argument).context)
        && let Some(context) = test_callback_receiver_name(callback)
        && body_calls_context_skip(
            source
                .get(call.span.start as usize..call.span.end as usize)
                .unwrap_or_default(),
            &context,
        )
    {
        return None;
    }
    // A first parameter named like an imported assertion binding
    // (`const assert = require('node:assert')` + `it('x', function (assert)
    // {...})`) is ambiguous: mocha passes `done` there, AVA / tape an
    // execution context. Neither the import nor the receiver is credited
    // (#4638 review, fail-closed).
    let receiver =
        test_callback_receiver_name(callback).filter(|receiver| !bindings.binds_local(receiver));
    let tap_registration = registration.is_some_and(|scope| {
        scope.context.binds_tap_test(callee_root_name(&call.callee))
            || scope.context.tap_test_member(call).is_some()
    });
    if tap_registration
        && (!registration.is_some_and(|scope| scope.tap_arguments.admits(call))
            || !super::tap::callback_has_assertion_authority(callback, receiver.as_deref(), source))
    {
        return Some((name, Vec::new()));
    }
    // A test callback parameter or a test-body declaration named like an
    // imported assertion binding shadows it (#4638 review; the #4102 guard).
    let parameters = argument_parameter_names(callback);
    let call_text = source
        .get(call.span.start as usize..call.span.end as usize)
        .unwrap_or_default();
    let function_text = referenced
        .and_then(|function| source.get(function.span.start as usize..function.span.end as usize))
        .unwrap_or_default();
    let call_text = &format!("{call_text}\n{function_text}");
    let callback_statements = referenced
        .and_then(|function| function.body.as_ref())
        .map(|body| &body.statements)
        .or_else(|| function_body_statements_from_argument(callback));
    let body_declarations = callback_statements
        .map(|statements| {
            let mut names = Vec::new();
            collect_block_declared_names(statements, &mut names);
            names
        })
        .unwrap_or_default();
    // The registration callee resolves at the call site, so the runner is
    // decided before the callback's own declarations shadow anything.
    let bindings = bindings
        .for_registration(callee_root_name(&call.callee), callback)
        .without_shadowed(|name| {
            parameters.iter().any(|parameter| parameter == name)
                || body_declarations.iter().any(|declared| declared == name)
                || super::related_tests::local_identifier_declared_in_test_body(call_text, name)
        });
    let bindings = if tap_registration {
        bindings.for_tap_registration()
    } else {
        bindings
    };

    if vitest_for {
        return vitest_for_assertions(
            call,
            callback,
            call_text,
            source,
            &bindings,
            resolved_vitest_for,
        )
        .map(|assertions| (name, assertions));
    }
    // RIPR-SPEC-0243 rule 3: Vitest's `test("x", ({ expect }) => ...)`
    // destructures the runner `expect` from the test context, unless the body
    // re-declares it. The callback's own parameter list is blanked before the
    // whole-body shadow scan, so the sanctioned context destructuring never
    // reads as a body-local shadow of `expect`; a re-declaration inside the
    // body still blocks the exemption.
    let bindings = if first_parameter_destructures_expect(callback)
        && !body_declarations
            .iter()
            .any(|declared| declared == "expect")
        && !super::related_tests::local_identifier_declared_in_test_body(
            &call_text_without_callback_params(call_text, call, callback),
            "expect",
        ) {
        bindings.with_context_expect()
    } else {
        bindings
    };
    let bindings = &bindings;
    // #11196: a registration that is the whole body of a `for (const t of
    // <object-row table>)` loop reads as one case per row.
    if call_callee_is_active_declaration(call, TestDeclarationRoot::Test)
        && let Some(row_loop) = registration.and_then(|registration| registration.row_loop.as_ref())
        && let Some(assertions) = row_loop_assertions(callback, row_loop, source, bindings)
    {
        return Some((name, assertions));
    }
    // An inline literal `test.each` table reads as one concrete case per
    // row; any other table keeps the row-parameter assertions.
    if call_callee_is_active_each_declaration(call, TestDeclarationRoot::Test)
        && let Some(assertions) = table_row_assertions(call, callback, source, bindings)
    {
        return Some((name, assertions));
    }
    if let Argument::ArrowFunctionExpression(arrow) = callback
        && let Some(assertions) =
            collect_test_arrow_expression_assertions(arrow, source, receiver.as_deref(), bindings)
    {
        return Some((name, assertions));
    }
    let assertions = callback_statements
        .map(|statements| {
            collect_assertions_in_statements_with_bindings(
                statements,
                source,
                receiver.as_deref(),
                bindings,
                referenced.is_none()
                    && matches!(
                        callback,
                        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) if arrow.expression
                    ),
            )
        })
        .unwrap_or_default();
    Some((name, assertions))
}

/// The assertions of a resolved Vitest `test.for(rows)(title, fn)` (#10760),
/// or `None` to leave the registration unindexed and disclosed.
///
/// Vitest passes the row whole as the callback's first argument and the
/// running `TestContext` as its second ([`for_test_context`]). A named
/// context with one direct synchronous equality matcher can supply its own
/// `expect` binding. Other context uses, including `ctx.skip()`, leave the
/// registration unindexed. A context destructured as
/// exactly `{ expect }` supplies the runner `expect` unless the body
/// re-declares it. The first-parameter context rules of `test("x", (t) =>
/// ...)` never apply here: the first parameter is the row.
fn vitest_for_assertions(
    call: &oxc_ast::ast::CallExpression<'_>,
    callback: &Argument<'_>,
    call_text: &str,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
    resolved_vitest_for: bool,
) -> Option<Vec<TypeScriptAssertion>> {
    let bindings = match super::table_rows::for_test_context(callback)? {
        super::table_rows::ForTestContext::Absent => bindings.clone(),
        super::table_rows::ForTestContext::Named(context) => {
            match super::vitest_context::reference_count(callback, &context) {
                0 => bindings.clone(),
                1 if resolved_vitest_for
                    && super::vitest_context::sole_matcher(callback, &context) =>
                {
                    bindings.clone().with_vitest_for_context(context)
                }
                _ => return None,
            }
        }
        super::table_rows::ForTestContext::DestructuredExpect => {
            if super::table_rows::callback_writes_row(callback, |name| name == "expect")
                || super::related_tests::local_identifier_declared_in_test_body(
                    &call_text_without_callback_params(call_text, call, callback),
                    "expect",
                )
            {
                return None;
            }
            bindings.clone().with_context_expect()
        }
    };
    super::table_rows::for_table_row_assertions(call, callback, source, &bindings)
}

/// The identifier a registration callee starts from: `test` for `test`,
/// `test.only` or `test.each(...)`; `None` for any other shape.
fn callee_root_name<'a>(callee: &'a Expression<'_>) -> Option<&'a str> {
    match callee {
        Expression::Identifier(identifier) => Some(identifier.name.as_str()),
        Expression::StaticMemberExpression(member) => callee_root_name(&member.object),
        Expression::CallExpression(call) => callee_root_name(&call.callee),
        _ => None,
    }
}

/// Whether `text` calls `<context>.skip(` or `<context>.todo(` (a whole
/// identifier before the dot, optional whitespace before the paren) on the
/// test's own context. Comments and string literals are masked first, and a
/// call inside a nested callback that rebinds the same name (a subtest
/// `t.test("sub", (t) => { t.skip(); })`) belongs to that subtest, not here.
fn body_calls_context_skip(text: &str, context: &str) -> bool {
    let masked = mask_comments_and_strings_text(text);
    let shadowed = nested_rebinding_bodies(&masked, context);
    ["skip", "todo"].into_iter().any(|method| {
        let needle = format!("{context}.{method}");
        masked.match_indices(&needle).any(|(at, _)| {
            let before_ok = masked
                .get(..at)
                .and_then(|head| head.chars().next_back())
                .is_none_or(|ch| {
                    !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.')
                });
            let after = masked.get(at + needle.len()..).unwrap_or_default();
            before_ok
                && after.trim_start().starts_with('(')
                && !shadowed.iter().any(|range| range.contains(&at))
        })
    })
}

/// Replace comments and string / template literal contents with spaces,
/// keeping byte offsets and newlines.
pub(super) fn mask_comments_and_strings_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    if bytes[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                }
                for k in [i, i + 1] {
                    if k < out.len() {
                        out[k] = b' ';
                    }
                }
                i += 2;
            }
            quote @ (b'"' | b'\'' | b'`') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        out[i] = b' ';
                        i += 1;
                    }
                    if bytes[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Byte ranges of function bodies, other than the test's own callback, whose
/// parameter list rebinds `context`.
fn nested_rebinding_bodies(masked: &str, context: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = masked.as_bytes();
    let is_ident = |b: u8| (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$';
    let mut ranges = Vec::new();
    let mut first = true;
    for (at, _) in masked.match_indices(context) {
        if at > 0 && is_ident(bytes[at - 1])
            || bytes.get(at + context.len()).is_some_and(|b| is_ident(*b))
        {
            continue;
        }
        let mut end = at + context.len();
        while bytes.get(end).is_some_and(|b| b.is_ascii_whitespace()) {
            end += 1;
        }
        let mut head = at;
        while head > 0 && bytes[head - 1].is_ascii_whitespace() {
            head -= 1;
        }
        // A bare single parameter may follow `async` (`async t => {...}`).
        if masked[..head].ends_with("async")
            && !masked[..head - 5]
                .chars()
                .next_back()
                .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
        {
            head -= 5;
            while head > 0 && bytes[head - 1].is_ascii_whitespace() {
                head -= 1;
            }
        }
        let prev = if head > 0 { bytes[head - 1] } else { 0 };
        let body_from = if masked[end..].starts_with("=>") && (prev == b'(' || prev == b',') {
            // `t => { ... }` (bare single parameter)
            end + 2
        } else if prev == b'(' || prev == b',' {
            // Walk back to the list's `(` and forward to its `)`.
            let mut depth = 0i32;
            let mut open = None;
            for k in (0..at).rev() {
                match bytes[k] {
                    b')' => depth += 1,
                    b'(' if depth == 0 => {
                        open = Some(k);
                        break;
                    }
                    b'(' => depth -= 1,
                    _ => {}
                }
            }
            let Some(open) = open else { continue };
            let word_end = masked[..open].trim_end().len();
            let word_start = masked[..word_end]
                // A non-ASCII char continues the word (a combining mark in an
                // identifier is not alphanumeric), so the char found here is
                // ASCII and one byte wide (#14089).
                .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()))
                .map_or(0, |k| k + 1);
            if matches!(
                &masked[word_start..word_end],
                "if" | "while" | "for" | "switch" | "with"
            ) {
                continue;
            }
            let mut depth = 0i32;
            let mut close = None;
            for (k, b) in bytes.iter().enumerate().skip(open) {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { continue };
            let rest = masked[close + 1..].trim_start();
            let skipped = masked.len() - rest.len();
            if rest.starts_with("=>") {
                skipped + 2
            } else if rest.starts_with('{') {
                skipped
            } else {
                continue;
            }
        } else {
            continue;
        };
        if first {
            // The test's own callback parameter.
            first = false;
            continue;
        }
        let Some(open) = masked[body_from..].find('{').map(|k| body_from + k) else {
            continue;
        };
        let mut depth = 0i32;
        for (k, b) in bytes.iter().enumerate().skip(open) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        ranges.push(open..k);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    ranges
}

/// Extract the name bound to the test callback's first parameter.
///
/// AVA / node:test / tape pass an execution context (conventionally `t`) as the
/// first argument of the test callback, and assertions are made on it
/// (`t.is(...)`, `t.deepEqual(...)`). Jest/Vitest callbacks take no such
/// receiver, so this returns `None` for a zero-parameter callback and the AVA
/// assertion matcher is never attempted (fail-closed: no receiver, no AVA
/// assertions credited).
fn test_callback_receiver_name(arg: &oxc_ast::ast::Argument<'_>) -> Option<String> {
    let params = match arg {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        oxc_ast::ast::Argument::FunctionExpression(func) => &func.params,
        _ => return None,
    };
    let first = params.items.first()?;
    super::owners::binding_identifier_name(&first.pattern).map(|name| name.to_string())
}

/// A `Deno.test` registration: its title and its callback.
struct DenoTest<'a> {
    name: String,
    callback: oxc_ast::ast::Argument<'a>,
}

/// Whether `callee` is `Deno.test` or `Deno.test.only`.
fn deno_test_callee(callee: &Expression<'_>) -> bool {
    let Expression::StaticMemberExpression(member) = callee else {
        return false;
    };
    let is_deno_test = |member: &oxc_ast::ast::StaticMemberExpression<'_>| {
        member.property.name == "test"
            && matches!(&member.object, Expression::Identifier(object) if object.name == "Deno")
    };
    is_deno_test(member)
        || (member.property.name == "only"
            && matches!(
                &member.object,
                Expression::StaticMemberExpression(inner) if is_deno_test(inner)
            ))
}

/// Whether a Deno options object leaves the test running: `ignore` must be
/// literal `false` when present, and a spread or computed key may carry it.
fn deno_options_are_active(options: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    options.properties.iter().all(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return false;
        };
        if property.computed {
            return false;
        }
        let key = match &property.key {
            PropertyKey::StaticIdentifier(ident) => ident.name.as_str(),
            PropertyKey::StringLiteral(literal) => literal.value.as_str(),
            _ => return false,
        };
        key != "ignore"
            || (property.kind == oxc_ast::ast::PropertyKind::Init
                && !property.method
                && matches!(&property.value, Expression::BooleanLiteral(l) if !l.value))
    })
}

/// Where a `Deno.test` registration keeps its callback: a positional
/// argument, or the `fn` value of its options object. Only a function value
/// is a callback.
enum DenoCallback<'c, 'a> {
    Argument(&'c oxc_ast::ast::Argument<'a>),
    Property(&'c Expression<'a>),
}

impl<'c, 'a> DenoCallback<'c, 'a> {
    fn argument(argument: &'c oxc_ast::ast::Argument<'a>) -> Option<Self> {
        matches!(
            argument,
            oxc_ast::ast::Argument::ArrowFunctionExpression(_)
                | oxc_ast::ast::Argument::FunctionExpression(_)
        )
        .then_some(Self::Argument(argument))
    }

    fn property(expression: &'c Expression<'a>) -> Option<Self> {
        matches!(
            expression.get_inner_expression(),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        )
        .then_some(Self::Property(expression))
    }

    /// The callback's body statements.
    fn body_statements(&self) -> Option<&'c oxc_allocator::Vec<'a, Statement<'a>>> {
        match self {
            Self::Argument(argument) => match argument {
                oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => {
                    Some(&arrow.body.statements)
                }
                oxc_ast::ast::Argument::FunctionExpression(function) => {
                    function.body.as_ref().map(|body| &body.statements)
                }
                _ => None,
            },
            Self::Property(expression) => match expression.get_inner_expression() {
                Expression::ArrowFunctionExpression(arrow) => Some(&arrow.body.statements),
                Expression::FunctionExpression(function) => {
                    function.body.as_ref().map(|body| &body.statements)
                }
                _ => None,
            },
        }
    }

    /// The callback as an argument in `arena`, for the registration readers
    /// that take the callback argument.
    fn clone_into<'b>(
        &self,
        arena: &'b oxc_allocator::Allocator,
    ) -> Option<oxc_ast::ast::Argument<'b>> {
        use oxc_allocator::CloneIn;
        match self {
            Self::Argument(oxc_ast::ast::Argument::ArrowFunctionExpression(arrow)) => Some(
                oxc_ast::ast::Argument::ArrowFunctionExpression(arrow.clone_in(arena)),
            ),
            Self::Argument(oxc_ast::ast::Argument::FunctionExpression(function)) => Some(
                oxc_ast::ast::Argument::FunctionExpression(function.clone_in(arena)),
            ),
            Self::Argument(_) => None,
            Self::Property(expression) => match expression.get_inner_expression() {
                Expression::ArrowFunctionExpression(arrow) => Some(
                    oxc_ast::ast::Argument::ArrowFunctionExpression(arrow.clone_in(arena)),
                ),
                Expression::FunctionExpression(function) => Some(
                    oxc_ast::ast::Argument::FunctionExpression(function.clone_in(arena)),
                ),
                _ => None,
            },
        }
    }
}

/// A `Deno.test` registration's title and where its callback is.
struct DenoTestSite<'c, 'a> {
    name: String,
    callback: DenoCallback<'c, 'a>,
}

/// The four Deno registration shapes: `Deno.test("name", fn)` (optionally
/// `("name", options, fn)`), `Deno.test({ name, fn })`, `Deno.test(options,
/// fn)` and `Deno.test(function named() {})`. A test the options ignore,
/// or whose title or callback cannot be read, registers nothing. The one
/// shape reader for both the assertion and the reach readers.
fn deno_test_site<'c, 'a>(
    call: &'c oxc_ast::ast::CallExpression<'a>,
    source: &SourceText<'_>,
) -> Option<DenoTestSite<'c, 'a>> {
    let start = call.span.start as usize;
    match call.arguments.first()? {
        oxc_ast::ast::Argument::ObjectExpression(options) => {
            if !deno_options_are_active(options) {
                return None;
            }
            let mut name = None;
            let mut callback = None;
            for property in &options.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    continue;
                };
                match property.key.static_name().as_deref() {
                    Some("name") => {
                        name = Some(match &property.value {
                            Expression::StringLiteral(literal) => literal.value.to_string(),
                            Expression::TemplateLiteral(template)
                                if template.single_quasi().is_some() =>
                            {
                                template.single_quasi()?.to_string()
                            }
                            _ => computed_title(source.line_for_offset(start)),
                        });
                    }
                    Some("fn") => callback = DenoCallback::property(&property.value),
                    _ => {}
                }
            }
            let callback = callback.or_else(|| DenoCallback::argument(call.arguments.get(1)?))?;
            Some(DenoTestSite {
                name: name.unwrap_or_else(|| computed_title(source.line_for_offset(start))),
                callback,
            })
        }
        first @ oxc_ast::ast::Argument::FunctionExpression(function) => {
            let name = function.id.as_ref()?.name.to_string();
            Some(DenoTestSite {
                name,
                callback: DenoCallback::argument(first)?,
            })
        }
        title @ (oxc_ast::ast::Argument::StringLiteral(_)
        | oxc_ast::ast::Argument::TemplateLiteral(_)) => {
            let name = title_argument(title, source, start)?;
            let mut index = 1;
            if let Some(oxc_ast::ast::Argument::ObjectExpression(options)) = call.arguments.get(1) {
                if !deno_options_are_active(options) {
                    return None;
                }
                index = 2;
            }
            Some(DenoTestSite {
                name,
                callback: DenoCallback::argument(call.arguments.get(index)?)?,
            })
        }
        _ => None,
    }
}

/// A [`deno_test_site`] with its callback cloned into `arena`.
fn deno_test_registration<'b>(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
    arena: &'b oxc_allocator::Allocator,
) -> Option<DenoTest<'b>> {
    let site = deno_test_site(call, source)?;
    Some(DenoTest {
        name: site.name,
        callback: site.callback.clone_into(arena)?,
    })
}

fn call_callee_is_active_declaration(
    call: &oxc_ast::ast::CallExpression<'_>,
    root: TestDeclarationRoot,
) -> bool {
    expression_is_active_declaration(&call.callee, root) && declaration_options_are_active(call)
}

/// Whether a registration's options object leaves it running. `node:test`
/// and Vitest accept `{ skip, todo }`; Vitest `{ fails }` and Node
/// `{ expectFailure }` invert the verdict. These options register what `.skip` /
/// `.todo` / `.fails` register: no running discriminator. The options object
/// sits before the callback (`it(name, opts, fn)`), in legacy Vitest after
/// it (`it(name, fn, opts)`), and `node:test` also accepts it in place of
/// the name (`test(opts, fn)`); all three positions are checked.
///
/// Fail-closed (#4638 / #5433): a `skip` / `todo` / `fails` / `expectFailure` key
/// whose value is a spread, computed key, method/accessor, literal `true`, or a
/// string reason makes the registration inactive — handled like `.skip`. A
/// dynamic `skip` / `todo` expression keeps the registration indexed under a
/// condition (#21705) instead of dropping it as `no_static_path`.
fn declaration_options_are_active(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    declaration_options_are_active_with_undefined(call, true)
}

fn declaration_options_are_active_with_undefined(
    call: &oxc_ast::ast::CallExpression<'_>,
    unshadowed_undefined: bool,
) -> bool {
    call.arguments.iter().take(3).all(|argument| {
        match argument
            .as_expression()
            .map(Expression::get_inner_expression)
        {
            Some(Expression::ObjectExpression(options)) => {
                options.properties.iter().all(|property| {
                    declaration_option_property_is_active(property, unshadowed_undefined, true)
                })
            }
            _ => true,
        }
    })
}

/// Whether a `{ skip, todo, fails, expectFailure }` property leaves an options
/// object "running". Registration callers pass `registration_options: true`
/// so dynamic `skip`/`todo` values stay indexed (#21705). Assertion options
/// (#21841) pass `false` and keep fail-closed admission.
pub(super) fn declaration_option_property_is_active(
    property: &ObjectPropertyKind<'_>,
    unshadowed_undefined: bool,
    registration_options: bool,
) -> bool {
    let ObjectPropertyKind::ObjectProperty(property) = property else {
        // `{ ...opts }` may carry `skip: true`.
        return false;
    };
    if property.computed {
        return false;
    }
    let key = match &property.key {
        PropertyKey::StaticIdentifier(ident) => ident.name.as_str(),
        PropertyKey::StringLiteral(literal) => literal.value.as_str(),
        _ => return false,
    };
    // `{ __proto__: { skip: true } }` inherits the option.
    if key == "__proto__" {
        return false;
    }
    if !matches!(key, "skip" | "todo" | "fails" | "expectFailure") {
        return true;
    }
    if property.method || property.kind != oxc_ast::ast::PropertyKind::Init {
        return false;
    }
    match key {
        "skip" | "todo" => match &property.value {
            Expression::BooleanLiteral(literal) => !literal.value,
            Expression::StringLiteral(_) => false,
            Expression::Identifier(ident) if ident.name == "undefined" => {
                unshadowed_undefined && !property.shorthand
            }
            Expression::Identifier(_) => registration_options && !property.shorthand,
            _ => registration_options,
        },
        _ => match &property.value {
            Expression::BooleanLiteral(literal) => !literal.value,
            Expression::Identifier(ident) => {
                unshadowed_undefined && !property.shorthand && ident.name == "undefined"
            }
            _ => false,
        },
    }
}

/// A `node:test` / Vitest options object whose `skip` / `todo` value is not
/// provably on registers the test for reach and withholds assertion credit
/// (#21705).
pub(super) fn registration_option_skip_condition(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
    unshadowed_undefined: bool,
) -> Option<String> {
    for argument in call.arguments.iter().take(3) {
        let Expression::ObjectExpression(options) = argument
            .as_expression()
            .map(Expression::get_inner_expression)?
        else {
            continue;
        };
        for property in &options.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            if property.computed {
                continue;
            }
            if !matches!(
                property.key.static_name().as_deref(),
                Some("skip") | Some("todo")
            ) {
                continue;
            }
            match &property.value {
                Expression::BooleanLiteral(literal) if !literal.value => continue,
                Expression::Identifier(ident)
                    if !property.shorthand && ident.name == "undefined" && unshadowed_undefined =>
                {
                    continue;
                }
                Expression::BooleanLiteral(_) | Expression::StringLiteral(_) => return None,
                _ => {}
            }
            return Some(snippet_for_span(
                source.text(),
                property.span.start as usize,
                property.span.end as usize,
            ));
        }
    }
    None
}

fn call_callee_is_active_each_declaration(
    call: &oxc_ast::ast::CallExpression<'_>,
    root: TestDeclarationRoot,
) -> bool {
    each_declaration_callee(call, root).is_some_and(|each_call| {
        !each_table_is_empty(each_call) && declaration_options_are_active(call)
    })
}

/// A Vitest `test.for(rows)(title, fn)` whose table is not known empty and
/// whose options leave it running (#10760).
fn call_callee_is_active_for_declaration(
    call: &oxc_ast::ast::CallExpression<'_>,
    root: TestDeclarationRoot,
) -> bool {
    for_declaration_callee(call, root).is_some_and(|for_call| {
        !for_table_is_empty(for_call) && declaration_options_are_active(call)
    })
}

fn registration_object_is_active(
    expression: &Expression<'_>,
    root: TestDeclarationRoot,
    admission: Option<&super::admission::TypeScriptAdmissionContext>,
    bindings: Option<&DeclarationBindings>,
) -> bool {
    if let Some(admission) = admission
        && let Expression::Identifier(ident) = expression.get_inner_expression()
        // An import under its own name (`test`) is not an alias: the plain
        // reading below keeps naming it when the file reassigns `test.for`.
        && !root.matches_identifier(ident.name.as_str())
        && admission.binds_renamed_registration_root(ident.name.as_str(), |member| {
            root.matches_identifier(member)
        })
    {
        let shadowed =
            bindings.is_some_and(|bindings| !bindings.active_file_binding(expression, root));
        return !shadowed;
    }
    expression_is_active_declaration(expression, root)
}

fn each_declaration_callee<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    root: TestDeclarationRoot,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    each_declaration_callee_with_admission(call, root, None, None)
}

fn each_declaration_callee_with_admission<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    root: TestDeclarationRoot,
    admission: Option<&super::admission::TypeScriptAdmissionContext>,
    bindings: Option<&DeclarationBindings>,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    let Expression::CallExpression(each_call) = &call.callee else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &each_call.callee else {
        return None;
    };
    (member.property.name.as_str() == "each"
        && registration_object_is_active(&member.object, root, admission, bindings))
    .then_some(each_call)
}

fn for_declaration_callee<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    root: TestDeclarationRoot,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    for_declaration_callee_with_admission(call, root, None, None)
}

fn for_declaration_callee_with_admission<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    root: TestDeclarationRoot,
    admission: Option<&super::admission::TypeScriptAdmissionContext>,
    bindings: Option<&DeclarationBindings>,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    for_factory_with_root(call, |receiver| {
        registration_object_is_active(receiver, root, admission, bindings)
    })
}

fn bound_vitest_for<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    context: &TypeScriptAdmissionContext,
    bindings: &DeclarationBindings,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    for_factory_with_root(call, |receiver| {
        matches!(receiver, Expression::Identifier(name)
            if context.root_is_vitest_test(name.name.as_str()))
            && bindings.active_file_binding(receiver, TestDeclarationRoot::Test)
    })
}

fn for_factory_with_root<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    accepts: impl FnOnce(&Expression<'a>) -> bool,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
    let Expression::CallExpression(for_call) = &call.callee else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &for_call.callee else {
        return None;
    };
    (!call.optional
        && !for_call.optional
        && !member.optional
        && member.property.name.as_str() == "for"
        && accepts(&member.object))
    .then_some(for_call)
}

/// Zero rows register zero callbacks, unlike a single empty row (`[[]]`).
/// Extra arguments may invoke tagged-table formatting; only the ordinary
/// one-argument literal table is decided here. Other tables keep their
/// existing unresolved-row behavior.
fn each_table_is_empty(each_call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    parameterized_table_is_empty(each_call)
}

fn for_table_is_empty(for_call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    parameterized_table_is_empty(for_call)
}

fn parameterized_table_is_empty(table_call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let [table] = table_call.arguments.as_slice() else {
        return false;
    };
    table.as_expression().is_some_and(|table| {
        matches!(runtime_expression(table), Expression::ArrayExpression(array)
            if array.elements.is_empty())
    })
}

fn expression_is_active_declaration(
    expression: &Expression<'_>,
    root: TestDeclarationRoot,
) -> bool {
    match expression {
        Expression::Identifier(ident) => root.matches_identifier(ident.name.as_str()),
        Expression::StaticMemberExpression(member) => {
            is_active_declaration_modifier(member.property.name.as_str())
                && expression_is_active_declaration(&member.object, root)
                || is_playwright_describe_member(member, root)
        }
        _ => false,
    }
}

/// Playwright Test registers a suite as `test.describe(...)`, with the
/// `serial` / `parallel` / `only` modifiers (`test.describe.serial(...)`).
/// Jest, Vitest and mocha have no `test.describe`, so the spelling is not a
/// suite there. `.skip` / `.fixme` stay inactive like every other skip.
fn is_playwright_describe_member(
    member: &oxc_ast::ast::StaticMemberExpression<'_>,
    root: TestDeclarationRoot,
) -> bool {
    if !matches!(root, TestDeclarationRoot::Describe) {
        return false;
    }
    match (member.property.name.as_str(), &member.object) {
        ("describe", Expression::Identifier(object)) => {
            TestDeclarationRoot::Test.matches_identifier(object.name.as_str())
        }
        ("serial" | "parallel", Expression::StaticMemberExpression(object)) => {
            is_playwright_describe_member(object, root)
        }
        _ => false,
    }
}

/// A `describe`-root call the runner skips: a `.skip` / `.fixme`
/// modifier on the root (alone or after active modifiers), or an options
/// object that turns the suite off.
fn callee_is_skipped_describe(
    call: &oxc_ast::ast::CallExpression<'_>,
    bindings: &super::declaration_bindings::DeclarationBindings,
) -> bool {
    // Only a literal `skip: true` turns the suite off; a
    // dynamic value, a spread or any other key (`fails`) leaves it active.
    let literally_off = |call: &oxc_ast::ast::CallExpression<'_>| {
        call.arguments.iter().take(3).any(|argument| {
            let oxc_ast::ast::Argument::ObjectExpression(options) = argument else {
                return false;
            };
            // A later spread or computed key may override `skip`, so the
            // literal counts only when nothing after it can.
            let mut off = false;
            for property in &options.properties {
                let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property else {
                    off = false;
                    continue;
                };
                if property.computed {
                    off = false;
                } else if property.key.static_name().as_deref() == Some("skip") {
                    off = matches!(
                        &property.value,
                        Expression::BooleanLiteral(literal) if literal.value
                    );
                }
            }
            off
        })
    };
    bindings.skipped_describe(&call.callee)
        || (bindings.active(&call.callee, TestDeclarationRoot::Describe) && literally_off(call))
}

fn is_active_declaration_modifier(name: &str) -> bool {
    matches!(name, "only" | "concurrent" | "sequential")
}

/// The title of a `describe`/`test`/`it` registration. A string literal or a
/// template without substitutions keeps its text. Any other expression (a
/// template with substitutions, a concatenation, an identifier) is a
/// computed title: it is named by a stable placeholder and the line of the
/// registration, so the name is deterministic and never guessed from the
/// runtime value. A spread argument is not a title.
fn title_argument(
    arg: &oxc_ast::ast::Argument<'_>,
    source: &SourceText<'_>,
    registration_start: usize,
) -> Option<String> {
    match arg {
        oxc_ast::ast::Argument::StringLiteral(literal) => Some(literal.value.to_string()),
        oxc_ast::ast::Argument::SpreadElement(_) => None,
        oxc_ast::ast::Argument::TemplateLiteral(template) if template.single_quasi().is_some() => {
            template.single_quasi().map(|quasi| quasi.to_string())
        }
        _ => Some(computed_title(source.line_for_offset(registration_start))),
    }
}

/// Placeholder name of a registration whose title is computed at runtime.
fn computed_title(line: usize) -> String {
    format!("<computed title, line {line}>")
}

/// The body of a loop that registers tests once per iteration, with the
/// names its header binds: `for (const t of tests) { ... }`,
/// `for (const key in table) { ... }`, `for (let i = 0; i < 3; i++) { ... }`
/// and `tests.forEach((t) => { ... })`. A loop is walked only when it is
/// known to run at least once: its iterable is a non-empty array or object
/// literal, `Object.entries`/`keys`/`values` of one, or a `const` in scope
/// bound to one; a counted `for` needs literal bounds. Tests registered by
/// a loop that may run zero times would be credited without existing, so
/// every other loop is left unwalked (and stays disclosed as partial), as is
/// a `for...of`/`for...in` whose target is not a declaration.
fn loop_body_from_statement<'a>(
    stmt: &'a Statement<'a>,
    scope: &TestScope,
) -> Option<(Vec<String>, &'a [Statement<'a>])> {
    let (bindings, body) = match stmt {
        Statement::ForOfStatement(for_of) => {
            let pattern = match &for_of.left {
                oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
                    match declaration.declarations.as_slice() {
                        [declarator] => Some(&declarator.id),
                        _ => None,
                    }
                }
                _ => None,
            };
            if scope.header_throws(&for_of.right, pattern)
                || (!iterates_nonempty(&for_of.right, scope)
                    && !scope.iterates_table_rows(&for_of.right, pattern))
            {
                return None;
            }
            (for_left_bindings(&for_of.left)?, &for_of.body)
        }
        Statement::ForInStatement(for_in) => {
            if !enumerates_nonempty(&for_in.right, scope) {
                return None;
            }
            (for_left_bindings(&for_in.left)?, &for_in.body)
        }
        Statement::ForStatement(for_stmt) => {
            let Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) =
                &for_stmt.init
            else {
                return None;
            };
            if !counted_loop_runs(declaration, for_stmt.test.as_ref()) {
                return None;
            }
            (declaration_binding_names(declaration), &for_stmt.body)
        }
        Statement::ExpressionStatement(expr_stmt) => {
            let Expression::CallExpression(call) = &expr_stmt.expression else {
                return None;
            };
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return None;
            };
            if member.property.name.as_str() != "forEach"
                || scope.header_throws(
                    &member.object,
                    call.arguments.first().and_then(first_callback_parameter),
                )
                || !(iterates_nonempty(&member.object, scope)
                    || scope.iterates_table_rows(
                        &member.object,
                        call.arguments.first().and_then(first_callback_parameter),
                    ))
            {
                return None;
            }
            let callback = call.arguments.first()?;
            // A generator's body runs only when the generator is stepped,
            // and `forEach` discards it (review of #19085).
            if let oxc_ast::ast::Argument::FunctionExpression(function) = callback
                && function.generator
            {
                return None;
            }
            let body = function_body_statements_from_argument(callback)?;
            let bindings = argument_parameter_names(callback);
            if binds_registration_api(&bindings) {
                return None;
            }
            return Some((bindings, body.as_slice()));
        }
        _ => return None,
    };
    if binds_registration_api(&bindings) {
        return None;
    }
    let body = match body {
        Statement::BlockStatement(block) => block.body.as_slice(),
        single => std::slice::from_ref(single),
    };
    Some((bindings, body))
}

/// `[]` or `{}` written directly as the iterable: the loop never runs, so no
/// registration exists to index.
fn is_empty_literal(expression: &Expression<'_>) -> bool {
    match runtime_expression(expression) {
        Expression::ArrayExpression(array) => array.elements.is_empty(),
        Expression::ObjectExpression(object) => object.properties.is_empty(),
        _ => false,
    }
}

/// A `for...of`, `for...in` or `.forEach` over data that
/// [`loop_body_from_statement`] cannot prove non-empty (a call result, a
/// parameter, a file listing). Returns the loop head as the registration guard,
/// the loop bindings and the body. `None` for any other statement, and for a
/// loop whose bindings would shadow a registration API.
fn unprovable_loop_body<'a>(
    stmt: &'a Statement<'a>,
    source: &SourceText<'_>,
) -> Option<(String, Vec<String>, &'a [Statement<'a>])> {
    let head = |start: u32, end: u32| snippet_for_span(source.text(), start as usize, end as usize);
    let (guard, bindings, body) = match stmt {
        Statement::ForOfStatement(for_of) if is_empty_literal(&for_of.right) => return None,
        Statement::ForInStatement(for_in) if is_empty_literal(&for_in.right) => return None,
        Statement::ForOfStatement(for_of) => (
            format!(
                "for (... of {})",
                head(for_of.right.span().start, for_of.right.span().end)
            ),
            for_left_bindings(&for_of.left)?,
            &for_of.body,
        ),
        Statement::ForInStatement(for_in) => (
            format!(
                "for (... in {})",
                head(for_in.right.span().start, for_in.right.span().end)
            ),
            for_left_bindings(&for_in.left)?,
            &for_in.body,
        ),
        Statement::ExpressionStatement(expr_stmt) => {
            let Expression::CallExpression(call) = &expr_stmt.expression else {
                return None;
            };
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return None;
            };
            if member.property.name.as_str() != "forEach" || is_empty_literal(&member.object) {
                return None;
            }
            let callback = call.arguments.first()?;
            let body = function_body_statements_from_argument(callback)?;
            let bindings = argument_parameter_names(callback);
            if binds_registration_api(&bindings) {
                return None;
            }
            let guard = format!(
                "{}.forEach(...)",
                head(member.object.span().start, member.object.span().end)
            );
            return Some((guard, bindings, body.as_slice()));
        }
        _ => return None,
    };
    if binds_registration_api(&bindings) {
        return None;
    }
    let body = match body {
        Statement::BlockStatement(block) => block.body.as_slice(),
        single => std::slice::from_ref(single),
    };
    Some((guard, bindings, body))
}

/// A loop variable or callback parameter named `test`, `it` or `describe`
/// shadows the runner API inside the body, so a `test(...)` there is not a
/// registration; such a loop is not walked.
fn binds_registration_api(bindings: &[String]) -> bool {
    bindings.iter().any(|name| {
        TestDeclarationRoot::Test.matches_identifier(name)
            || TestDeclarationRoot::Describe.matches_identifier(name)
    })
}

fn for_left_bindings(left: &oxc_ast::ast::ForStatementLeft<'_>) -> Option<Vec<String>> {
    match left {
        oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
            Some(declaration_binding_names(declaration))
        }
        _ => None,
    }
}

fn declaration_binding_names(declaration: &oxc_ast::ast::VariableDeclaration<'_>) -> Vec<String> {
    declaration
        .declarations
        .iter()
        .flat_map(|declarator| declarator.id.get_binding_identifiers())
        .map(|identifier| identifier.name.to_string())
        .collect()
}

/// A literal a declared name is bound to, when it has at least one element or
/// property that is not a spread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IterableLiteral {
    Array,
    Object,
}

/// `const` or `let`: one binding per block, which throws when it is read
/// before its declaration has run. Whether a `let` is ever assigned again is
/// [`TableUses::container_is_stable`]'s to say: it counts every write.
fn declares_block_name(kind: oxc_ast::ast::VariableDeclarationKind) -> bool {
    use oxc_ast::ast::VariableDeclarationKind;
    matches!(
        kind,
        VariableDeclarationKind::Const | VariableDeclarationKind::Let
    )
}

/// Record `name = <non-empty array or object literal>` declarations whose
/// keyword `accepts` takes.
fn collect_literal_iterables(
    stmt: &Statement<'_>,
    accepts: impl Fn(oxc_ast::ast::VariableDeclarationKind) -> bool,
    out: &mut Vec<(String, IterableLiteral)>,
) {
    let Statement::VariableDeclaration(declaration) = stmt else {
        return;
    };
    if !accepts(declaration.kind) {
        return;
    }
    for declarator in &declaration.declarations {
        if let (BindingPattern::BindingIdentifier(identifier), Some(init)) =
            (&declarator.id, &declarator.init)
            && let Some(kind) = nonempty_literal(init)
        {
            out.push((identifier.name.to_string(), kind));
        }
    }
}

/// The literal tables one scope binds, by name.
type TableScope = Vec<(String, Vec<TableValue>)>;

/// Record `name = <array or object literal>` declarations with the literal's
/// shape (#18939).
fn collect_literal_tables(stmt: &Statement<'_>, out: &mut Vec<(String, Vec<TableValue>)>) {
    let Statement::VariableDeclaration(declaration) = stmt else {
        return;
    };
    if !declares_block_name(declaration.kind)
        && declaration.kind != oxc_ast::ast::VariableDeclarationKind::Var
    {
        return;
    }
    for declarator in &declaration.declarations {
        if let (BindingPattern::BindingIdentifier(identifier), Some(init)) =
            (&declarator.id, &declarator.init)
        {
            let value = table_value(init);
            if matches!(value, TableValue::Array(_) | TableValue::Object(_)) {
                out.push((identifier.name.to_string(), vec![value]));
            }
        }
    }
}

impl TestScope {
    /// The values `name` takes, when its innermost binding is literal table
    /// data the file leaves as written: one value for a declared literal, one
    /// per iteration for a loop binding. Every value listed does occur: a
    /// loop whose body can end it early binds nothing here
    /// ([`may_leave_loop`]), and a statement after a possible `continue` is
    /// guarded before it is reached. Inside a branch decided from the rows, a binding with several
    /// values is withheld: which of them reach the branch is not tracked.
    fn table_values(&self, name: &str) -> Option<&[TableValue]> {
        let depth = self
            .levels
            .iter()
            .rposition(|level| level.iter().any(|(bound, _, _)| bound == name))?;
        let bindings = self
            .levels
            .get(depth)?
            .iter()
            .filter(|(bound, _, _)| bound == name);
        if bindings.count() != 1 {
            return None;
        }
        let values = self
            .tables
            .get(depth)?
            .iter()
            .find(|(bound, _)| bound == name)
            .map(|(_, values)| values.as_slice())?;
        if !self.table_uses.contents_are_stable(name)
            || (self.row_branches > 0 && values.len() != 1)
        {
            return None;
        }
        // An object's own `includes` or `toString` can change it.
        if self.table_uses.methods_called(name)
            && values
                .iter()
                .any(|value| matches!(value, TableValue::Object(_)))
        {
            return None;
        }
        Some(values)
    }

    /// What each iteration of a `for...of` or `.forEach` over `iterable`
    /// binds, when `iterable` is a literal, a name [`Self::table_values`]
    /// knows, or `Object.entries`/`keys`/`values` of either.
    fn iteration_values(&self, iterable: &Expression<'_>) -> Option<Vec<TableValue>> {
        let (source, enumeration) = iteration_source(iterable)?;
        if enumeration.is_some() && !self.table_uses.object_is_global() {
            return None;
        }
        let literal;
        let values = match source {
            Expression::Identifier(identifier) => self.table_values(identifier.name.as_str())?,
            Expression::ArrayExpression(_) | Expression::ObjectExpression(_) => {
                literal = [table_value(source)];
                literal.as_slice()
            }
            _ => return None,
        };
        let mut items = Vec::new();
        for value in values {
            items.extend(iterated(value, enumeration)?);
        }
        Some(items)
    }

    /// Review of #19085: a loop over a name with several values (one per
    /// row of an enclosing loop) runs only on the rows whose value has items.
    /// Inside it, each name that enclosing loop binds keeps only those rows'
    /// values, so `if (run)` reads the `run` of a row that also has inner
    /// rows; a name with several values bound anywhere else is withheld,
    /// since which of its rows reach here is not tracked. Returns the tables
    /// to restore once the body is walked; `None` when every row runs.
    fn narrow_to_rows_that_run(&mut self, stmt: &Statement<'_>) -> Option<Vec<TableScope>> {
        let iterable = match stmt {
            Statement::ForOfStatement(for_of) => &for_of.right,
            Statement::ExpressionStatement(statement) => {
                let Expression::CallExpression(call) = &statement.expression else {
                    return None;
                };
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return None;
                };
                if member.property.name.as_str() != "forEach" {
                    return None;
                }
                &member.object
            }
            _ => return None,
        };
        let (source, enumeration) = iteration_source(iterable)?;
        let Expression::Identifier(identifier) = source else {
            return None;
        };
        let name = identifier.name.as_str();
        let values = self.table_values(name)?;
        let runs: Vec<bool> = values
            .iter()
            .map(|value| iterated(value, enumeration).is_some_and(|items| !items.is_empty()))
            .collect();
        if runs.iter().all(|runs| *runs) {
            return None;
        }
        let depth = self
            .levels
            .iter()
            .rposition(|level| level.iter().any(|(bound, _, _)| bound == name))?;
        let outer = self.tables.clone();
        for (level, tables) in self.tables.iter_mut().enumerate() {
            if level == depth {
                tables.retain(|(_, values)| values.len() == runs.len());
                for (_, values) in tables.iter_mut() {
                    *values = values
                        .iter()
                        .zip(&runs)
                        .filter(|(_, runs)| **runs)
                        .map(|(value, _)| value.clone())
                        .collect();
                }
            } else {
                tables.retain(|(_, values)| values.len() <= 1);
            }
        }
        Some(outer)
    }

    /// The rows are known and the header `pattern` cannot take one of them
    /// apart: the loop throws while the file is collected, whatever else
    /// says it runs (review of #19085).
    fn header_throws(
        &self,
        iterable: &Expression<'_>,
        pattern: Option<&BindingPattern<'_>>,
    ) -> bool {
        pattern.is_some_and(|pattern| {
            self.iteration_values(iterable)
                .is_some_and(|items| pattern_throws(pattern, &items))
        })
    }

    /// A loop over literal table rows that has at least one row, each of
    /// which the header `pattern` can take apart.
    fn iterates_table_rows(
        &self,
        iterable: &Expression<'_>,
        pattern: Option<&BindingPattern<'_>>,
    ) -> bool {
        self.iteration_values(iterable).is_some_and(|items| {
            !items.is_empty() && pattern.is_none_or(|pattern| pattern_fits(pattern, &items))
        })
    }

    /// The table values the header of loop `stmt` binds its names to; empty
    /// when the iterable is not literal table data.
    fn loop_tables(&self, stmt: &Statement<'_>) -> Vec<(String, Vec<TableValue>)> {
        let mut bound = Vec::new();
        match stmt {
            // A loop that can end before its last row binds no known rows.
            Statement::ForOfStatement(for_of)
                if !for_of.r#await && !may_leave_loop(&for_of.body) =>
            {
                // A `var` binding is one variable shared by every pass, so a
                // deferred callback (a `describe` body) reads the last row's
                // value, not its own (review of #19085).
                if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) =
                    &for_of.left
                    && declaration.kind != oxc_ast::ast::VariableDeclarationKind::Var
                    && let [declarator] = declaration.declarations.as_slice()
                    && let Some(items) = self.iteration_values(&for_of.right)
                    // A header that throws on a row binds nothing.
                    && pattern_fits(&declarator.id, &items)
                {
                    bind_pattern(&declarator.id, &items, &mut bound);
                }
            }
            Statement::ExpressionStatement(statement) => {
                if let Expression::CallExpression(call) = &statement.expression
                    && let Expression::StaticMemberExpression(member) = &call.callee
                    && member.property.name.as_str() == "forEach"
                    && let Some(parameter) =
                        call.arguments.first().and_then(first_callback_parameter)
                    && let Some(items) = self.iteration_values(&member.object)
                    && pattern_fits(parameter, &items)
                {
                    bind_pattern(parameter, &items, &mut bound);
                }
            }
            _ => {}
        }
        // A name bound to nothing known stays unknown.
        bound.retain(|(_, values)| values.iter().any(|value| *value != TableValue::Unknown));
        bound
    }

    /// Whether some row makes the `if` condition `test` truthy and whether
    /// some row makes it falsy, when `test` is `name` or `!name` and every
    /// value of `name` is known.
    fn row_condition(&self, test: &Expression<'_>) -> Option<Truthiness> {
        let (name, negated) = condition_name(test)?;
        let rows = truthiness(self.table_values(name)?)?;
        Some(if negated { rows.negated() } else { rows })
    }
}

/// The object a `for...of`/`.forEach` iterates (`x`, or the `x` of
/// `Object.entries(x)`/`keys`/`values`) and which enumeration, if any.
fn iteration_source<'b, 'a>(
    iterable: &'b Expression<'a>,
) -> Option<(&'b Expression<'a>, Option<Enumeration>)> {
    Some(match runtime_expression(iterable) {
        Expression::CallExpression(call) => {
            let (enumeration, argument) = object_enumeration(call)?;
            (runtime_expression(argument), Some(enumeration))
        }
        other => (other, None),
    })
}

/// The pattern of a callback's first parameter, when it has no default and
/// the callback declares at most the row and its index. A third parameter
/// or a rest names the array being iterated, and an inline literal has no
/// other name the use scan could follow (review of #19085).
fn first_callback_parameter<'b, 'a>(
    argument: &'b oxc_ast::ast::Argument<'a>,
) -> Option<&'b BindingPattern<'a>> {
    let params = match argument {
        oxc_ast::ast::Argument::ArrowFunctionExpression(function) => &function.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return None,
    };
    if params.items.len() > 2 || params.rest.is_some() {
        return None;
    }
    let first = params.items.first()?;
    first.initializer.is_none().then_some(&first.pattern)
}

/// Strip parentheses and TypeScript-only wrappers (`as`, `satisfies`, `!`,
/// `<T>x`), which do not change the runtime value.
pub(super) fn runtime_expression<'a, 'b>(expression: &'b Expression<'a>) -> &'b Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => runtime_expression(&inner.expression),
        Expression::TSAsExpression(inner) => runtime_expression(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => runtime_expression(&inner.expression),
        Expression::TSNonNullExpression(inner) => runtime_expression(&inner.expression),
        Expression::TSTypeAssertion(inner) => runtime_expression(&inner.expression),
        other => other,
    }
}

fn nonempty_literal(expression: &Expression<'_>) -> Option<IterableLiteral> {
    match runtime_expression(expression) {
        Expression::ArrayExpression(array)
            if array.elements.iter().any(|element| {
                !matches!(
                    element,
                    oxc_ast::ast::ArrayExpressionElement::SpreadElement(_)
                )
            }) =>
        {
            Some(IterableLiteral::Array)
        }
        Expression::ObjectExpression(object)
            if object.properties.iter().any(|property| {
                // `{ __proto__: x }` sets the prototype and adds no key.
                matches!(
                    property,
                    oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property)
                        if property.shorthand
                            || property.key.static_name().as_deref() != Some("__proto__")
                )
            }) =>
        {
            Some(IterableLiteral::Object)
        }
        _ => None,
    }
}

/// The literal `expression` is known to evaluate to: a literal itself, or an
/// identifier whose innermost binding in scope is a single declaration
/// of one (a hook write, a parameter, a loop variable or any
/// second binding of the name at that level makes it unknown).
fn known_literal(expression: &Expression<'_>, scope: &TestScope) -> Option<IterableLiteral> {
    let expression = runtime_expression(expression);
    if let Some(kind) = nonempty_literal(expression) {
        return Some(kind);
    }
    let Expression::Identifier(identifier) = expression else {
        return None;
    };
    let name = identifier.name.as_str();
    let depth = scope
        .levels
        .iter()
        .rposition(|level| level.iter().any(|(bound, _, _)| bound == name))?;
    let writes = scope
        .levels
        .get(depth)?
        .iter()
        .filter(|(bound, _, _)| bound == name);
    if writes.count() != 1 {
        return None;
    }
    // #18939: `rows.length = 0`, `rows.splice(0)` or `delete table.key`
    // before the loop can leave the literal empty.
    if !scope.table_uses.container_is_stable(name) {
        return None;
    }
    scope
        .iterables
        .get(depth)?
        .iter()
        .find(|(bound, _)| bound == name)
        .map(|(_, kind)| *kind)
        // An object's own `includes` can empty it (review of #19085).
        .filter(|kind| *kind != IterableLiteral::Object || !scope.table_uses.methods_called(name))
}

/// `for...of` / `.forEach` over a value known to yield at least one item: a
/// non-empty array, or `Object.entries`/`keys`/`values` of a non-empty
/// object or array.
fn iterates_nonempty(expression: &Expression<'_>, scope: &TestScope) -> bool {
    if known_literal(expression, scope) == Some(IterableLiteral::Array) {
        return true;
    }
    let Expression::CallExpression(call) = runtime_expression(expression) else {
        return false;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return false;
    };
    let is_object_enumeration = matches!(&member.object, Expression::Identifier(object) if object.name == "Object")
        && matches!(member.property.name.as_str(), "entries" | "keys" | "values");
    // #18939: a file-level `Object` binding or import is not the built-in.
    is_object_enumeration
        && scope.table_uses.object_is_global()
        && call.arguments.len() == 1
        && call
            .arguments
            .first()
            .and_then(|argument| argument.as_expression())
            .is_some_and(|argument| known_literal(argument, scope).is_some())
}

/// `for...in` over a value known to have at least one enumerable key.
fn enumerates_nonempty(expression: &Expression<'_>, scope: &TestScope) -> bool {
    known_literal(expression, scope).is_some()
}

/// `for (let i = <a>; i < <b> | i <= <b>; ...)` with numeric literal bounds
/// that admit the first iteration.
fn counted_loop_runs(
    declaration: &oxc_ast::ast::VariableDeclaration<'_>,
    test: Option<&Expression<'_>>,
) -> bool {
    let [declarator] = declaration.declarations.as_slice() else {
        return false;
    };
    let (BindingPattern::BindingIdentifier(counter), Some(init)) =
        (&declarator.id, &declarator.init)
    else {
        return false;
    };
    let Expression::NumericLiteral(start) = runtime_expression(init) else {
        return false;
    };
    let Some(Expression::BinaryExpression(comparison)) = test.map(runtime_expression) else {
        return false;
    };
    let (Expression::Identifier(left), Expression::NumericLiteral(bound)) = (
        runtime_expression(&comparison.left),
        runtime_expression(&comparison.right),
    ) else {
        return false;
    };
    if left.name != counter.name {
        return false;
    }
    match comparison.operator {
        oxc_ast::ast::BinaryOperator::LessThan => start.value < bound.value,
        oxc_ast::ast::BinaryOperator::LessEqualThan => start.value <= bound.value,
        _ => false,
    }
}

fn argument_has_use_strict(argument: &oxc_ast::ast::Argument<'_>) -> bool {
    match argument {
        oxc_ast::ast::Argument::ArrowFunctionExpression(function) => {
            function.has_use_strict_directive()
        }
        oxc_ast::ast::Argument::FunctionExpression(function) => function.has_use_strict_directive(),
        _ => false,
    }
}

fn statement_callback_is_strict(statement: &Statement<'_>) -> bool {
    let Some(call) = statement_call(statement) else {
        return false;
    };
    let index = if call_callee_is_active_declaration(call, TestDeclarationRoot::Describe)
        || call_callee_is_active_each_declaration(call, TestDeclarationRoot::Describe)
        || conditional_describe_factory(call).is_some()
    {
        registration_callback_index(call)
    } else {
        // The other supported callback traversal is Array#forEach.
        0
    };
    call.arguments
        .get(index)
        .is_some_and(argument_has_use_strict)
}

pub(crate) fn function_body_statements_from_argument<'a>(
    arg: &'a oxc_ast::ast::Argument<'a>,
) -> Option<&'a oxc_allocator::Vec<'a, Statement<'a>>> {
    match arg {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => Some(&arrow.body.statements),
        oxc_ast::ast::Argument::FunctionExpression(func) => {
            func.body.as_ref().map(|body| &body.statements)
        }
        _ => None,
    }
}

pub(crate) fn qualified_test_name(describe_stack: &[String], name: &str) -> String {
    if describe_stack.is_empty() {
        return name.to_string();
    }
    let mut parts = describe_stack.to_vec();
    parts.push(name.to_string());
    parts.join(" ")
}

/// The disclosed shape of a registration whose `test` / `it` comes from a
/// module ripr does not read as a test runner (#21703).
pub(super) const UNMODELLED_RUNNER_IMPORT_SHAPE: &str =
    "test/it imported from a module ripr does not read as a test runner";

/// Detect test registrations that the syntax-first extractor silently drops
/// from a recognized test file that parses cleanly.
///
/// Real producer for the `typescript_test_extraction_partial` named limitation
/// (classification-neutral additive disclosure): the test index still contains
/// exactly what `extract_tests` extracted; this function only reports that the
/// index is PARTIAL, so consumers know a confident `no_static_path` can be a
/// false negative for owners whose only tests use unsupported shapes.
///
/// Detected shapes (bounded preview slice — extracting these shapes is a
/// separate backlog item; this lane only discloses them):
///
/// - `` test.each`table`('name', fn) `` / `` it.each`table`('name', fn) `` —
///   tagged-template `.each` (the tagged template sits in callee position, so
///   the extractor's identifier/member callee check never recognizes it).
/// - `test.for(rows)(title, fn)` / `it.for(rows)(title, fn)` — Vitest's
///   parameterized `.for` chain (the inner `.for` table call and the outer
///   title/callback call are not indexed by the syntax-first extractor).
/// - `it(...)` / `test(...)` calls nested inside a body the extractor does not
///   walk: an `if`/`while`/`try` block, a helper function, or a callback other
///   than `describe(...)` (or `context(...)` / `suite(...)`) and `.forEach(...)`,
///   or a loop not known to run at least once. `for`, `for...of` and
///   `for...in` bodies and `.forEach` callbacks over a known non-empty value
///   are walked (with computed titles named by placeholder), so their
///   registrations are extracted.
///   Such a call reports `template-literal title` when its title is a
///   template literal.
///
/// Returns `None` for a fully extracted file (the negative control contract):
/// every test-shaped call at a position the extractor visits carries a string
/// literal title and therefore already appears in `extracted`.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "unit-test surface for files without suite factories; the analysis path calls detect_partial_test_extraction_expanded"
    )
)]
pub(crate) fn detect_partial_test_extraction(
    file: &Path,
    source: &str,
    extracted: &[TypeScriptTest],
) -> Option<TypeScriptTestExtractionGap> {
    detect_partial_test_extraction_expanded(file, source, extracted, None)
}

/// [`detect_partial_test_extraction`] for tests extracted with suite-factory
/// expansion (RIPR-SPEC-0243 rule 13). Their `body_text` is cut from the
/// expanded source, so the walk runs there: a covered factory's own
/// registrations are skipped (the appended copies stand for them), a copy
/// the extractor still dropped is disclosed, and its sample line is the
/// call's.
pub(crate) fn detect_partial_test_extraction_expanded(
    file: &Path,
    source: &str,
    extracted: &[TypeScriptTest],
    expansion: Option<&super::suite_factory::SuiteFactoryExpansion>,
) -> Option<TypeScriptTestExtractionGap> {
    try_detect_partial_test_extraction_expanded(file, source, extracted, expansion)
        .ok()
        .flatten()
}

/// [`detect_partial_test_extraction_expanded`] that tells a parse-worker
/// failure from "nothing dropped": only `Ok` is a function of the bytes, so
/// only `Ok` may be persisted.
pub(crate) fn try_detect_partial_test_extraction_expanded(
    file: &Path,
    source: &str,
    extracted: &[TypeScriptTest],
    expansion: Option<&super::suite_factory::SuiteFactoryExpansion>,
) -> Result<Option<TypeScriptTestExtractionGap>, String> {
    let source = expansion.map_or(source, |expansion| expansion.source.as_str());
    let covered = expansion.map(|expansion| expansion.covered.clone());
    let call_lines = expansion.map(|expansion| expansion.call_lines.clone());
    // Span starts are pure string search. Compute them before the worker:
    // the parse closure is `'static` and cannot borrow `extracted`.
    let extracted_starts =
        extracted_span_starts(source, extracted, covered.as_deref().unwrap_or_default());
    let expanded = expansion.is_some();
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            // Parse-error disclosure owns this case; do not double-report.
            return None;
        }
        let imports = extract_imports_from_statements(&ret.program.body);
        let admission = TypeScriptAdmissionContext::of_program(&ret.program, &imports, file);
        let bindings =
            super::declaration_bindings::DeclarationBindings::of_program(&ret.program, &admission);
        let source = SourceText::new(source);
        let mut extracted_starts = extracted_starts;
        if !expanded {
            extracted_starts.extend(local_registration::credited_registration_starts(
                &ret.program,
                &source,
                &imports,
            ));
        }
        let mut finder = UnextractedTestFinder {
            bindings,
            source: &source,
            extracted_starts: &extracted_starts,
            covered: covered.as_deref().unwrap_or_default(),
            admission,
            shadowed: Vec::new(),
            undefined_bound: 0,
            evaluated_only: false,
            named_skip: false,
            gap: None,
        };
        finder.visit_statements(&ret.program.body);
        finder.gap.map(
            |(sample_line, shape, snippet)| TypeScriptTestExtractionGap {
                file: file.to_path_buf(),
                sample_line: call_lines
                    .as_deref()
                    .and_then(|lines| super::suite_factory::call_line_in(lines, sample_line))
                    .unwrap_or(sample_line),
                shape,
                snippet,
            },
        )
    })
}

/// Recover the byte-offset span start for every extracted test from its
/// recorded `body_text` (the exact source slice of the call), so the
/// finder can tell extracted registrations apart from dropped ones without
/// threading span state through the public extractor signature. Extraction
/// visits registrations in source order, so a forward watermark disambiguates
/// identical bodies on the same line.
fn extracted_span_starts(
    source: &str,
    extracted: &[TypeScriptTest],
    covered: &[std::ops::Range<usize>],
) -> std::collections::HashSet<usize> {
    let mut watermark = 0usize;
    // A set, not a Vec: the finder asks about every statement-position call, so
    // a linear `contains` made this disclosure quadratic in the test count.
    let mut starts = std::collections::HashSet::with_capacity(extracted.len());
    for test in extracted {
        // A covered factory's own registration is never what a test was
        // extracted from, but an expanded copy can read identically to it
        // (only the suite title is a parameter): search past it.
        let found = loop {
            let Some(pos) = source
                .get(watermark..)
                .and_then(|rest| rest.find(test.body_text.as_str()))
            else {
                break None;
            };
            let start = watermark + pos;
            match covered.iter().find(|range| range.contains(&start)) {
                Some(range) => watermark = range.end,
                None => break Some(start),
            }
        };
        if let Some(start) = found {
            starts.insert(start);
            // The next extracted test starts strictly after this one.
            watermark = start + 1;
        }
    }
    starts
}

/// Whether an argument can be the function a runner is given: anything but a
/// literal, an options object or `undefined`.
fn argument_may_be_function(argument: &Argument<'_>) -> bool {
    match argument
        .as_expression()
        .map(Expression::get_inner_expression)
    {
        Some(Expression::Identifier(identifier)) => identifier.name != "undefined",
        Some(
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::ArrayExpression(_)
            | Expression::ObjectExpression(_),
        ) => false,
        _ => true,
    }
}

/// Bounded AST walk that flags the first test-shaped registration the
/// extractor did not index. Intentionally a separate, shallower walk than the
/// extractor: it only needs enough recursion to reach realistic dropped shapes
/// (statement containers, call arguments, function bodies). Array-element and
/// object-property subtrees are out of scope for this disclosure slice.
struct UnextractedTestFinder<'a> {
    bindings: super::declaration_bindings::DeclarationBindings,
    source: &'a SourceText<'a>,
    extracted_starts: &'a std::collections::HashSet<usize>,
    /// Suite-factory declarations whose registrations the appended
    /// expansions already stand for.
    covered: &'a [std::ops::Range<usize>],
    admission: TypeScriptAdmissionContext,
    /// Parameter names of the enclosing functions. A call through one is the
    /// parameter's value, not a runner registration (`async function run({
    /// test }) { await test(); }`).
    shadowed: Vec<String>,
    /// How many enclosing scopes bind `undefined`. The extractor withholds a
    /// skip/todo/fails/expectFailure option whose value is that binding; the
    /// finder must use the same fence or those withheld registrations look
    /// like dropped active tests (#6631).
    undefined_bound: usize,
    /// Stored function values stay dormant throughout an invoked argument body.
    evaluated_only: bool,
    /// Inside a suite whose callee names a skipped suite, in a file that hands
    /// the runner around so the skip is not established. A runner found by scope
    /// alone raises nothing here (#20184).
    named_skip: bool,
    gap: Option<(usize, &'static str, String)>,
}

impl UnextractedTestFinder<'_> {
    fn callee_is_parameter(&self, callee: &Expression<'_>) -> bool {
        callee_root_name(callee).is_some_and(|name| self.shadowed.iter().any(|s| s == name))
    }

    fn with_parameters(
        &mut self,
        params: &oxc_ast::ast::FormalParameters<'_>,
        visit: impl FnOnce(&mut Self),
    ) {
        let depth = self.shadowed.len();
        let rest = params
            .rest
            .iter()
            .flat_map(|rest| rest.rest.argument.get_binding_identifiers());
        self.shadowed.extend(
            params
                .items
                .iter()
                .flat_map(|param| param.pattern.get_binding_identifiers())
                .chain(rest)
                .map(|identifier| identifier.name.to_string()),
        );
        let binds_undefined = self
            .shadowed
            .get(depth..)
            .is_some_and(|names| names.iter().any(|name| name == "undefined"));
        if binds_undefined {
            self.undefined_bound = self.undefined_bound.saturating_add(1);
        }
        visit(self);
        if binds_undefined {
            self.undefined_bound = self.undefined_bound.saturating_sub(1);
        }
        self.shadowed.truncate(depth);
    }

    fn visit_statements(&mut self, statements: &[Statement<'_>]) {
        self.with_statement_bindings(statements, |finder| {
            for stmt in statements {
                if finder.gap.is_some() {
                    break;
                }
                finder.visit_statement(stmt);
                if finder.evaluated_only
                    && matches!(
                        stmt,
                        Statement::ReturnStatement(_) | Statement::ThrowStatement(_)
                    )
                {
                    break;
                }
            }
        });
    }

    fn with_statement_bindings(
        &mut self,
        statements: &[Statement<'_>],
        visit: impl FnOnce(&mut Self),
    ) {
        // A declaration in this block can rebind a parameter's name to
        // something else (`const test = runner`). Fail closed: the name no
        // longer counts as a parameter inside this block.
        let mut rebound = Vec::new();
        collect_registration_scope_names(
            statements,
            &mut rebound,
            self.admission.block_functions_are_lexical,
        );
        self.with_rebound_names(&rebound, visit);
    }

    fn with_rebound_names(&mut self, rebound: &[String], visit: impl FnOnce(&mut Self)) {
        let outer = (!rebound.is_empty()).then(|| {
            let outer = self.shadowed.clone();
            self.shadowed.retain(|name| !rebound.contains(name));
            outer
        });
        let binds_undefined = rebound.iter().any(|name| name == "undefined");
        if binds_undefined {
            self.undefined_bound = self.undefined_bound.saturating_add(1);
        }
        visit(self);
        if binds_undefined {
            self.undefined_bound = self.undefined_bound.saturating_sub(1);
        }
        if let Some(outer) = outer {
            self.shadowed = outer;
        }
    }

    fn unshadowed_undefined(&self) -> bool {
        self.undefined_bound == 0
    }

    /// A bare generic `test<T>(...)`/`it<T>(...)` whose name a relative import
    /// binds (`import { test } from '..'`) and whose first argument is a
    /// function, not a title: superstruct's `test/typings/*.ts` type checks
    /// call a local no-op `test<T>((x) => ...)` helper that no runner collects
    /// (#18335). It is not a registration the extractor dropped, so it must
    /// not mark the whole run partial. A runner import, a global `test`, a
    /// re-export-only spelling, a member callee (`test.each`), a titled call,
    /// a call without type arguments and a name a parameter rebinds all keep
    /// the disclosure. The type arguments are what separate a type-level check
    /// from a relative module that re-exports a title-optional runner:
    /// node:test's title-less `test(fn)` takes none, and an AVA call spelled
    /// `test<[]>(fn)` is rare enough to accept as the residual, so that shape
    /// stays disclosed without reading the other module, which the per-file
    /// fact cache forbids.
    fn title_less_call_of_local_helper(&self, call: &oxc_ast::ast::CallExpression<'_>) -> bool {
        let Expression::Identifier(callee) = &call.callee else {
            return false;
        };
        if call.type_arguments.is_none() {
            return false;
        }
        let title_less = matches!(
            call.arguments.first(),
            Some(Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_))
        );
        title_less
            && !self.callee_is_parameter(&call.callee)
            && self
                .admission
                .name_bound_only_by_relative_import(callee.name.as_str())
    }

    fn record_gap(&mut self, call: &oxc_ast::ast::CallExpression<'_>, shape: &'static str) {
        let (start, end) = (call.span.start as usize, call.span.end as usize);
        self.gap = Some((
            self.source.line_for_offset(start),
            shape,
            snippet_for_span(self.source, start, end),
        ));
    }

    /// An active registration through a runner this file binds, whose body is
    /// written inline or forwarded (`vIt(label, body)`, `vIt(...args)`). A
    /// title alone (a todo) or a literal in the body's place registers nothing
    /// that runs.
    fn runner_binding_registers(&self, call: &oxc_ast::ast::CallExpression<'_>) -> bool {
        !self.named_skip
            && self.bindings.binds_test_runner(&call.callee)
            && (matches!(call.arguments.first(), Some(Argument::SpreadElement(_)))
                || call.arguments.iter().skip(1).any(argument_may_be_function))
            && declaration_options_are_active_with_undefined(call, self.unshadowed_undefined())
    }

    /// The test runner itself as a value: by name, as one side of a choice
    /// (`flag ? vIt : vIt.skip`), or inside an object or array literal
    /// (`{ it: vIt }`).
    fn value_carries_test_runner(&self, value: &Expression<'_>) -> bool {
        match value.get_inner_expression() {
            Expression::ObjectExpression(object) => object.properties.iter().any(|property| {
                matches!(property, ObjectPropertyKind::ObjectProperty(property)
                    if self.value_carries_test_runner(&property.value))
            }),
            Expression::ArrayExpression(array) => array.elements.iter().any(|element| {
                element
                    .as_expression()
                    .is_some_and(|value| self.value_carries_test_runner(value))
            }),
            Expression::ConditionalExpression(choice) => {
                self.value_carries_test_runner(&choice.consequent)
                    || self.value_carries_test_runner(&choice.alternate)
            }
            Expression::LogicalExpression(choice) => {
                self.value_carries_test_runner(&choice.left)
                    || self.value_carries_test_runner(&choice.right)
            }
            value => self.bindings.names_test_runner(value),
        }
    }

    fn call_is_active_declaration(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        root: TestDeclarationRoot,
    ) -> bool {
        expression_is_active_declaration(&call.callee, root)
            && declaration_options_are_active_with_undefined(call, self.unshadowed_undefined())
    }

    fn relative_callback_suite(&self, call: &oxc_ast::ast::CallExpression<'_>) -> bool {
        use oxc_ast::ast::BindingPattern;

        let Expression::Identifier(callee) = &call.callee else {
            return false;
        };
        let [Argument::StringLiteral(_), callback] = call.arguments.as_slice() else {
            return false;
        };
        let (params, body) = match callback {
            Argument::ArrowFunctionExpression(arrow) => (&arrow.params, &arrow.body),
            Argument::FunctionExpression(function) => {
                let Some(body) = &function.body else {
                    return false;
                };
                (&function.params, body)
            }
            _ => return false,
        };
        self.admission.name_bound_only_by_relative_import(callee.name.as_str())
            && params.items.iter().any(|param| {
                let is_runner = |name: &str| matches!(name, "it" | "test");
                let calls_parameter = |name: &str| {
                    body.statements.iter().filter_map(statement_call).any(|test| {
                        matches!(&test.callee, Expression::Identifier(callee) if callee.name == name)
                            && matches!(test.arguments.first(), Some(Argument::StringLiteral(_)))
                            && matches!(test.arguments.get(1), Some(Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)))
                    })
                };
                match &param.pattern {
                    BindingPattern::BindingIdentifier(id) => {
                        is_runner(id.name.as_str()) && calls_parameter(id.name.as_str())
                    }
                    BindingPattern::ObjectPattern(pattern) => pattern.properties.iter().any(|property| {
                        !property.computed
                            && property.key.static_name().is_some_and(|key| is_runner(&key))
                            && super::owners::binding_identifier_name(&property.value)
                                .is_some_and(calls_parameter)
                    }),
                    _ => false,
                }
            })
    }

    fn call_is_active_each_declaration(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        root: TestDeclarationRoot,
    ) -> bool {
        each_declaration_callee_with_admission(
            call,
            root,
            Some(&self.admission),
            Some(&self.bindings),
        )
        .is_some_and(|each_call| {
            !each_table_is_empty(each_call)
                && declaration_options_are_active_with_undefined(call, self.unshadowed_undefined())
        })
    }

    fn call_is_active_for_declaration(
        &self,
        call: &oxc_ast::ast::CallExpression<'_>,
        root: TestDeclarationRoot,
    ) -> bool {
        self.for_factory(call, root).is_some_and(|for_call| {
            !for_table_is_empty(for_call)
                && declaration_options_are_active_with_undefined(call, self.unshadowed_undefined())
        })
    }

    fn for_factory<'a, 'b>(
        &self,
        call: &'b oxc_ast::ast::CallExpression<'a>,
        root: TestDeclarationRoot,
    ) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
        for_declaration_callee_with_admission(
            call,
            root,
            Some(&self.admission),
            Some(&self.bindings),
        )
        .or_else(|| {
            if root == TestDeclarationRoot::Test {
                bound_vitest_for(call, &self.admission, &self.bindings)
            } else {
                None
            }
        })
    }

    fn visit_statement(&mut self, stmt: &Statement<'_>) {
        let span = stmt.span();
        let span = span.start as usize..span.end as usize;
        if self.covered.contains(&span) {
            return;
        }
        match stmt {
            Statement::BlockStatement(block) => self.visit_statements(&block.body),
            Statement::ExpressionStatement(expr_stmt) => {
                self.visit_expression(&expr_stmt.expression, true);
            }
            Statement::ReturnStatement(return_stmt) => {
                if let Some(argument) = &return_stmt.argument {
                    self.visit_expression(argument, false);
                }
            }
            Statement::ThrowStatement(throw_stmt) => {
                self.visit_expression(&throw_stmt.argument, false);
            }
            Statement::IfStatement(if_stmt) => {
                self.visit_statement(&if_stmt.consequent);
                if let Some(alternate) = &if_stmt.alternate {
                    self.visit_statement(alternate);
                }
            }
            Statement::DoWhileStatement(do_while) => self.visit_statement(&do_while.body),
            Statement::WhileStatement(while_stmt) => self.visit_statement(&while_stmt.body),
            Statement::ForStatement(for_stmt) => {
                let rebound = match &for_stmt.init {
                    Some(oxc_ast::ast::ForStatementInit::VariableDeclaration(declaration)) => {
                        declaration_binding_names(declaration)
                    }
                    _ => Vec::new(),
                };
                self.with_rebound_names(&rebound, |finder| finder.visit_statement(&for_stmt.body));
            }
            Statement::ForInStatement(for_in) => {
                self.visit_loop_binding_body(&for_in.left, &for_in.body);
            }
            Statement::ForOfStatement(for_of) => {
                self.visit_loop_binding_body(&for_of.left, &for_of.body);
            }
            Statement::LabeledStatement(labeled) => self.visit_statement(&labeled.body),
            Statement::SwitchStatement(switch_stmt) => {
                let mut rebound = Vec::new();
                for case in &switch_stmt.cases {
                    collect_registration_scope_names(
                        &case.consequent,
                        &mut rebound,
                        self.admission.block_functions_are_lexical,
                    );
                }
                self.with_rebound_names(&rebound, |finder| {
                    for case in &switch_stmt.cases {
                        finder.visit_statements(&case.consequent);
                        if finder.gap.is_some() {
                            break;
                        }
                    }
                });
            }
            Statement::TryStatement(try_stmt) => {
                self.visit_statements(&try_stmt.block.body);
                if self.gap.is_none()
                    && !super::oracle::try_catch_is_unreachable(try_stmt)
                    && let Some(handler) = &try_stmt.handler
                {
                    let rebound: Vec<String> = handler
                        .param
                        .iter()
                        .flat_map(|param| param.pattern.get_binding_identifiers())
                        .map(|id| id.name.to_string())
                        .collect();
                    self.with_rebound_names(&rebound, |finder| {
                        finder.visit_statements(&handler.body.body);
                    });
                }
                if self.gap.is_none()
                    && let Some(finalizer) = &try_stmt.finalizer
                {
                    self.visit_statements(&finalizer.body);
                }
            }
            Statement::WithStatement(with_stmt) => self.visit_statement(&with_stmt.body),
            Statement::VariableDeclaration(decl) => self.visit_variable_declaration(decl),
            Statement::FunctionDeclaration(func) => {
                if !self.evaluated_only {
                    self.visit_function(func);
                }
            }
            Statement::ClassDeclaration(class) => self.visit_class(class),
            Statement::ExportDefaultDeclaration(export_default) => {
                match &export_default.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                        self.visit_function(func);
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        self.visit_class(class);
                    }
                    _ => {}
                }
            }
            Statement::ExportNamedDeclaration(export_named) => {
                match export_named.declaration.as_ref() {
                    Some(Declaration::FunctionDeclaration(func)) => self.visit_function(func),
                    Some(Declaration::ClassDeclaration(class)) => self.visit_class(class),
                    Some(Declaration::VariableDeclaration(decl)) => {
                        self.visit_variable_declaration(decl);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn visit_variable_declaration(&mut self, decl: &oxc_ast::ast::VariableDeclaration<'_>) {
        for init in decl
            .declarations
            .iter()
            .filter_map(|decl| decl.init.as_ref())
        {
            self.visit_expression(init, false);
            if self.gap.is_some() {
                return;
            }
        }
    }

    fn visit_loop_binding_body(
        &mut self,
        left: &oxc_ast::ast::ForStatementLeft<'_>,
        body: &Statement<'_>,
    ) {
        let rebound = match left {
            oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
                declaration_binding_names(declaration)
            }
            _ => Vec::new(),
        };
        self.with_rebound_names(&rebound, |finder| finder.visit_statement(body));
    }

    fn visit_function(&mut self, func: &Function<'_>) {
        if let Some(body) = &func.body {
            self.with_parameters(&func.params, |finder| {
                finder.visit_statements(&body.statements);
            });
        }
    }

    fn visit_class(&mut self, class: &Class<'_>) {
        for element in &class.body.body {
            match element {
                ClassElement::StaticBlock(block) => self.visit_statements(&block.body),
                ClassElement::MethodDefinition(method) => self.visit_function(&method.value),
                _ => {}
            }
            if self.gap.is_some() {
                return;
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression<'_>, statement_position: bool) {
        if self.evaluated_only {
            self.visit_empty_table_evaluated_expression(expr);
        } else {
            self.visit_expression_inner(expr, statement_position);
        }
    }

    fn visit_expression_inner(&mut self, expr: &Expression<'_>, statement_position: bool) {
        match expr {
            Expression::CallExpression(call) => self.visit_call(call, statement_position),
            Expression::NewExpression(new_expr) => self.visit_arguments(&new_expr.arguments),
            Expression::TaggedTemplateExpression(tagged) => {
                self.visit_tagged_template(tagged, statement_position);
            }
            Expression::ArrowFunctionExpression(arrow) => {
                self.with_parameters(&arrow.params, |finder| {
                    finder.visit_statements(&arrow.body.statements);
                });
            }
            Expression::FunctionExpression(func) => self.visit_function(func),
            Expression::ClassExpression(class) => self.visit_class(class),
            Expression::AwaitExpression(await_expr) => {
                // A trusted import can disagree with the supported local
                // spelling (`test as describe`, or the reverse). These
                // aliases are unindexed, including assertion-only callbacks
                // with no nested test-shaped call for `visit_call` to find.
                if statement_position
                    && let Expression::CallExpression(call) = &await_expr.argument
                    && !self.callee_is_parameter(&call.callee)
                    && ((self.call_is_active_declaration(call, TestDeclarationRoot::Test)
                        || self.call_is_active_each_declaration(call, TestDeclarationRoot::Test)
                        || self.call_is_active_for_declaration(call, TestDeclarationRoot::Test))
                        && self
                            .admission
                            .registration_is_known(call, true, std::iter::empty())
                        || (self.call_is_active_declaration(call, TestDeclarationRoot::Describe)
                            || self.call_is_active_each_declaration(
                                call,
                                TestDeclarationRoot::Describe,
                            ))
                            && self.admission.registration_is_known(
                                call,
                                false,
                                std::iter::empty(),
                            )
                            // A default runner bound under a suite spelling
                            // is indexed as a test (#16436 review).
                            && !(self.call_is_active_declaration(call, TestDeclarationRoot::Describe)
                                && callee_root_name(&call.callee).is_some_and(|local| {
                                    self.admission.binds_default_test_runner(local)
                                })))
                {
                    self.gap = Some((
                        self.source.line_for_offset(call.span.start as usize),
                        "runner registration kind mismatch",
                        snippet_for_span(
                            self.source,
                            call.span.start as usize,
                            call.span.end as usize,
                        ),
                    ));
                    return;
                }
                self.visit_expression(&await_expr.argument, statement_position);
            }
            Expression::UnaryExpression(unary) => {
                self.visit_expression(&unary.argument, false);
            }
            // `UpdateExpression.argument` is an assignment target and
            // `ChainExpression.expression` is a `ChainElement`; neither can
            // contain a statement-position test registration, so both are
            // intentionally not recursed into.
            Expression::YieldExpression(yield_expr) => {
                if let Some(argument) = &yield_expr.argument {
                    self.visit_expression(argument, false);
                }
            }
            Expression::BinaryExpression(binary) => {
                self.visit_expression(&binary.left, false);
                self.visit_expression(&binary.right, false);
            }
            Expression::LogicalExpression(logical) => {
                self.visit_expression(&logical.left, false);
                self.visit_expression(&logical.right, false);
            }
            Expression::ConditionalExpression(conditional) => {
                self.visit_expression(&conditional.consequent, false);
                self.visit_expression(&conditional.alternate, false);
            }
            Expression::AssignmentExpression(assignment) => {
                self.visit_expression(&assignment.right, false);
            }
            Expression::SequenceExpression(sequence) => {
                for item in &sequence.expressions {
                    self.visit_expression(item, false);
                }
            }
            Expression::ParenthesizedExpression(parenthesized) => {
                self.visit_expression(&parenthesized.expression, false);
            }
            Expression::StaticMemberExpression(member) => {
                self.visit_expression(&member.object, false);
            }
            Expression::ComputedMemberExpression(member) => {
                self.visit_expression(&member.object, false);
                self.visit_expression(&member.expression, false);
            }
            Expression::PrivateFieldExpression(member) => {
                self.visit_expression(&member.object, false);
            }
            Expression::ImportExpression(import) => {
                self.visit_expression(&import.source, false);
                if let Some(options) = &import.options {
                    self.visit_expression(options, false);
                }
            }
            Expression::TemplateLiteral(template) => {
                for item in &template.expressions {
                    self.visit_expression(item, false);
                }
            }
            _ => {}
        }
    }

    /// A `test(...)` / `it(...)` call — including `.each(...)` and modifier
    /// chains — that the extractor did not index. Only checked at statement
    /// position: nested calls (assertions, helpers) are never registrations.
    fn visit_call(&mut self, call: &oxc_ast::ast::CallExpression<'_>, statement_position: bool) {
        self.visit_call_with_arguments(call, statement_position, false);
    }

    fn visit_call_with_arguments(
        &mut self,
        call: &oxc_ast::ast::CallExpression<'_>,
        statement_position: bool,
        evaluated_arguments: bool,
    ) {
        // A known-empty table's callback cannot register descendants. Keep
        // scanning evaluated title/options expressions, but do not report
        // inline callbacks as dropped active registrations.
        if [TestDeclarationRoot::Test, TestDeclarationRoot::Describe]
            .into_iter()
            .any(|root| {
                each_declaration_callee_with_admission(
                    call,
                    root,
                    Some(&self.admission),
                    Some(&self.bindings),
                )
                .is_some_and(each_table_is_empty)
                    || self.for_factory(call, root).is_some_and(for_table_is_empty)
            })
        {
            for argument in &call.arguments {
                if let Some(expression) = argument.as_expression() {
                    self.visit_empty_table_evaluated_expression(expression);
                } else {
                    self.visit_argument(argument);
                }
                if self.gap.is_some() {
                    return;
                }
            }
            return;
        }
        // A skipped suite (`describe.skip(...)`, `describe('x', { skip: true },
        // ...)`) registers nothing and its callback never runs, so a
        // registration inside it is not one the extractor dropped.
        if callee_is_skipped_describe(call, &self.bindings) {
            // The callback is dormant, but titles/options are evaluated before
            // the runner receives them. Retain registrations in invoked values.
            for argument in &call.arguments {
                if let Some(expression) = argument.as_expression() {
                    self.visit_empty_table_evaluated_expression(expression);
                } else {
                    self.visit_argument(argument);
                }
                if self.gap.is_some() {
                    break;
                }
            }
            return;
        }
        // A wrapper that hands the runner itself to its callback parameter
        // (`fn(vIt)`) registers whatever the callback passes it. A wrapper the
        // expansion read is covered, so one reached here was refused (#20184).
        if self.gap.is_none() && self.callee_is_parameter(&call.callee) {
            for value in call.arguments.iter().filter_map(Argument::as_expression) {
                if !self.named_skip && self.value_carries_test_runner(value) {
                    self.record_gap(call, "test runner passed to a callback");
                    return;
                }
                // `fn({ it: (label, body) => vIt(label, body) })`: the shared
                // argument walk leaves object literals out.
                if let Expression::ObjectExpression(object) = value.get_inner_expression() {
                    for property in &object.properties {
                        if let ObjectPropertyKind::ObjectProperty(property) = property {
                            self.visit_expression(&property.value, false);
                        }
                        if self.gap.is_some() {
                            return;
                        }
                    }
                }
            }
        }
        // A registration through a runner this file binds is one wherever its
        // value goes (`return vIt(label, body)`); a global that only has a
        // runner's name is trusted in statement position alone, below.
        if !statement_position
            && self.gap.is_none()
            && self.runner_binding_registers(call)
            && !self.extracted_starts.contains(&(call.span.start as usize))
            && !self.title_less_call_of_local_helper(call)
        {
            self.record_gap(call, "test/it call in loop/callback/nested body");
            return;
        }
        if !self.named_skip && self.bindings.names_skipped_suite(&call.callee) {
            self.named_skip = true;
            self.visit_call_with_arguments(call, statement_position, evaluated_arguments);
            self.named_skip = false;
            return;
        }
        if statement_position && self.gap.is_none() && !self.callee_is_parameter(&call.callee) {
            if !evaluated_arguments && self.relative_callback_suite(call) {
                self.gap = Some((
                    self.source.line_for_offset(call.span.start as usize),
                    "possible test registration through a cross-file suite callback",
                    snippet_for_span(
                        self.source,
                        call.span.start as usize,
                        call.span.end as usize,
                    ),
                ));
                return;
            }
            // Tagged-template `.each`: `` test.each`table`('name', fn) `` — the
            // tagged template sits in CALLEE position, so the call's callee is
            // not an identifier/member the extractor recognizes at all; the
            // registration is dropped regardless of the title shape.
            if let Expression::TaggedTemplateExpression(tagged) = &call.callee
                && !self.extracted_starts.contains(&(call.span.start as usize))
                && tagged_template_tag_is_test_each(&tagged.tag)
            {
                self.gap = Some((
                    self.source.line_for_offset(call.span.start as usize),
                    "tagged-template .each",
                    snippet_for_span(
                        self.source,
                        call.span.start as usize,
                        call.span.end as usize,
                    ),
                ));
                return;
            }
            // An adapter may call an imported runner under a local name (for
            // example Pathe's vIt). The nested call is still missing from the
            // test index. Preserve the callback-parameter, skip and option
            // fences, and use the lexical runner binding for the alias.
            let runner_alias = self.runner_binding_registers(call);
            if !self.extracted_starts.contains(&(call.span.start as usize))
                && !self.title_less_call_of_local_helper(call)
                && (runner_alias
                    || self.call_is_active_declaration(call, TestDeclarationRoot::Test)
                    || self.call_is_active_each_declaration(call, TestDeclarationRoot::Test)
                    || self.call_is_active_for_declaration(call, TestDeclarationRoot::Test))
            {
                let shape = if self.call_is_active_for_declaration(call, TestDeclarationRoot::Test)
                {
                    "test.for registration"
                } else if !runner_alias
                    && callee_root_name(&call.callee)
                        .is_some_and(|root| self.admission.name_bound_by_unmodelled_package(root))
                {
                    UNMODELLED_RUNNER_IMPORT_SHAPE
                } else {
                    match call.arguments.first() {
                        Some(Argument::TemplateLiteral(_)) => "template-literal title",
                        _ => "test/it call in loop/callback/nested body",
                    }
                };
                self.gap = Some((
                    self.source.line_for_offset(call.span.start as usize),
                    shape,
                    snippet_for_span(
                        self.source,
                        call.span.start as usize,
                        call.span.end as usize,
                    ),
                ));
                return;
            }
        }
        if evaluated_arguments {
            self.visit_evaluated_arguments(&call.arguments);
        } else {
            self.visit_arguments(&call.arguments);
        }
    }

    fn visit_evaluated_arguments(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments {
            if self.gap.is_some() {
                return;
            }
            if let Argument::SpreadElement(spread) = argument {
                self.visit_empty_table_evaluated_expression(&spread.argument);
            } else if let Some(value) = argument.as_expression() {
                self.visit_empty_table_evaluated_expression(value);
            }
        }
    }

    /// Empty-table arguments still evaluate calls and comma operands;
    /// only an invoked non-generator function value executes its body.
    fn visit_empty_table_evaluated_expression(&mut self, expression: &Expression<'_>) {
        match runtime_expression(expression) {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {}
            Expression::SequenceExpression(sequence) => {
                for item in &sequence.expressions {
                    self.visit_empty_table_evaluated_expression(item);
                    if self.gap.is_some() {
                        return;
                    }
                }
            }
            Expression::CallExpression(call) => {
                self.visit_empty_table_evaluated_expression(&call.callee);
                if self.gap.is_some() {
                    return;
                }
                self.visit_call_with_arguments(call, true, true);
                if self.gap.is_none() {
                    self.visit_empty_table_invoked_value(&call.callee, false);
                }
            }
            Expression::NewExpression(call) => {
                self.visit_empty_table_evaluated_expression(&call.callee);
                self.visit_evaluated_arguments(&call.arguments);
                if self.gap.is_none() {
                    self.visit_empty_table_invoked_value(&call.callee, true);
                }
            }
            Expression::AssignmentExpression(assignment) => {
                self.visit_empty_table_evaluated_expression(&assignment.right)
            }
            Expression::ImportExpression(import) => {
                self.visit_empty_table_evaluated_expression(&import.source);
                if let Some(options) = &import.options {
                    self.visit_empty_table_evaluated_expression(options);
                }
            }
            Expression::TaggedTemplateExpression(tagged) => {
                self.visit_empty_table_evaluated_expression(&tagged.tag);
                for value in &tagged.quasi.expressions {
                    self.visit_empty_table_evaluated_expression(value);
                }
                if self.gap.is_none() {
                    self.visit_empty_table_invoked_value(&tagged.tag, false);
                }
            }
            Expression::YieldExpression(yielded) => {
                if let Some(value) = &yielded.argument {
                    self.visit_empty_table_evaluated_expression(value);
                }
            }
            Expression::PrivateFieldExpression(member) => {
                self.visit_empty_table_evaluated_expression(&member.object)
            }
            Expression::StaticMemberExpression(member) => {
                self.visit_empty_table_evaluated_expression(&member.object)
            }
            Expression::ComputedMemberExpression(member) => {
                self.visit_empty_table_evaluated_expression(&member.object);
                self.visit_empty_table_evaluated_expression(&member.expression);
            }
            Expression::UnaryExpression(unary) => {
                self.visit_empty_table_evaluated_expression(&unary.argument)
            }
            Expression::AwaitExpression(awaited) => {
                self.visit_empty_table_evaluated_expression(&awaited.argument)
            }
            Expression::TemplateLiteral(template) => {
                for value in &template.expressions {
                    self.visit_empty_table_evaluated_expression(value);
                }
            }
            Expression::ConditionalExpression(conditional) => {
                self.visit_empty_table_evaluated_expression(&conditional.test);
                self.visit_empty_table_evaluated_expression(&conditional.consequent);
                self.visit_empty_table_evaluated_expression(&conditional.alternate);
            }
            Expression::LogicalExpression(logical) => {
                self.visit_empty_table_evaluated_expression(&logical.left);
                self.visit_empty_table_evaluated_expression(&logical.right);
            }
            Expression::BinaryExpression(binary) => {
                self.visit_empty_table_evaluated_expression(&binary.left);
                self.visit_empty_table_evaluated_expression(&binary.right);
            }
            expression => self.visit_expression_inner(expression, false),
        }
    }

    /// Inline calls and tags execute ordinary function bodies. Constructors
    /// additionally exclude arrows and async functions, which cannot be `new`ed.
    fn visit_empty_table_invoked_value(&mut self, expression: &Expression<'_>, constructor: bool) {
        match runtime_expression(expression) {
            Expression::ArrowFunctionExpression(arrow) if !constructor => {
                self.with_parameters(&arrow.params, |finder| {
                    finder.visit_empty_table_invoked_statements(&arrow.body.statements);
                });
            }
            Expression::FunctionExpression(function)
                if !function.generator && (!constructor || !function.r#async) =>
            {
                if let Some(body) = &function.body {
                    self.with_parameters(&function.params, |finder| {
                        finder.visit_empty_table_invoked_statements(&body.statements);
                    });
                }
            }
            _ => {}
        }
    }

    /// Propagate evaluation through the shared statement and scope walker.
    fn visit_empty_table_invoked_statements(&mut self, statements: &[Statement<'_>]) {
        let outer_mode = self.evaluated_only;
        self.evaluated_only = true;
        self.visit_statements(statements);
        self.evaluated_only = outer_mode;
    }

    fn visit_arguments(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments {
            if self.gap.is_some() {
                return;
            }
            self.visit_argument(argument);
        }
    }

    /// Recurse into a call argument. `Argument` inherits every `Expression`
    /// variant but is a distinct type with no borrowed conversion, so dispatch
    /// the container shapes the walker recurses into explicitly.
    fn visit_argument(&mut self, argument: &Argument<'_>) {
        match argument {
            Argument::SpreadElement(spread) => self.visit_expression(&spread.argument, false),
            Argument::CallExpression(call) => self.visit_call(call, false),
            Argument::NewExpression(new_expr) => self.visit_arguments(&new_expr.arguments),
            Argument::TaggedTemplateExpression(tagged) => {
                self.visit_tagged_template(tagged, false);
            }
            Argument::ArrowFunctionExpression(arrow) => {
                self.with_parameters(&arrow.params, |finder| {
                    finder.visit_statements(&arrow.body.statements);
                });
            }
            Argument::FunctionExpression(func) => self.visit_function(func),
            Argument::ClassExpression(class) => self.visit_class(class),
            Argument::AwaitExpression(await_expr) => {
                self.visit_expression(&await_expr.argument, false);
            }
            Argument::ParenthesizedExpression(parenthesized) => {
                self.visit_expression(&parenthesized.expression, false);
            }
            Argument::SequenceExpression(sequence) => {
                for item in &sequence.expressions {
                    self.visit_expression(item, false);
                }
            }
            Argument::ConditionalExpression(conditional) => {
                self.visit_expression(&conditional.consequent, false);
                self.visit_expression(&conditional.alternate, false);
            }
            Argument::LogicalExpression(logical) => {
                self.visit_expression(&logical.left, false);
                self.visit_expression(&logical.right, false);
            }
            Argument::BinaryExpression(binary) => {
                self.visit_expression(&binary.left, false);
                self.visit_expression(&binary.right, false);
            }
            Argument::StaticMemberExpression(member) => {
                self.visit_expression(&member.object, false);
            }
            Argument::ComputedMemberExpression(member) => {
                self.visit_expression(&member.object, false);
                self.visit_expression(&member.expression, false);
            }
            Argument::PrivateFieldExpression(member) => {
                self.visit_expression(&member.object, false);
            }
            Argument::TemplateLiteral(template) => {
                for item in &template.expressions {
                    self.visit_expression(item, false);
                }
            }
            _ => {}
        }
    }

    fn visit_tagged_template(
        &mut self,
        tagged: &oxc_ast::ast::TaggedTemplateExpression<'_>,
        statement_position: bool,
    ) {
        if statement_position && self.gap.is_none() && tagged_template_tag_is_test_each(&tagged.tag)
        {
            self.gap = Some((
                self.source.line_for_offset(tagged.span.start as usize),
                "tagged-template .each",
                snippet_for_span(
                    self.source,
                    tagged.span.start as usize,
                    tagged.span.end as usize,
                ),
            ));
            return;
        }
        self.visit_expression(&tagged.tag, false);
        for quasi_expr in &tagged.quasi.expressions {
            self.visit_expression(quasi_expr, false);
        }
    }
}

#[cfg(test)]
#[path = "tests_extract_finder_tests.rs"]
mod finder_tests;

/// Whether a tagged template's tag is the `test.each` / `it.each` tagged-template
/// form (`` test.each`table` ``), as opposed to the call form
/// `test.each([...])(...)` handled by `call_callee_is_active_each_declaration`.
fn tagged_template_tag_is_test_each(tag: &Expression<'_>) -> bool {
    let Expression::StaticMemberExpression(member) = tag else {
        return false;
    };
    member.property.name.as_str() == "each"
        && expression_is_active_declaration(&member.object, TestDeclarationRoot::Test)
}

/// Single-line, length-bounded source snippet for limitation details.
pub(crate) fn snippet_for_span(source: &str, start: usize, end: usize) -> String {
    // Normalize before clipping: raw indentation can consume the display
    // budget while hiding the rest of a short multiline registration.
    // Only one character beyond the bound is needed to detect real overflow.
    let collapsed: String = source
        .get(start..end)
        .unwrap_or_default()
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .take(81)
        .collect();
    if collapsed.chars().count() > 80 {
        format!("{}...", collapsed.chars().take(77).collect::<String>())
    } else {
        collapsed
    }
}
/// Detect a conditional or loop branch that holds an extracted assertion
/// under a condition static analysis cannot evaluate (#8714), e.g.
/// `if (featureFlag) { expect(cart()).toBe(5); }`. Constant-literal
/// conditions are decidable: `if (true)` always runs (benign), and a
/// constant-falsy branch never runs (its assertions are withheld at
/// collection, so nothing credited sits inside it). Only an honestly
/// unevaluated condition with a collected assertion inside produces a gap.
/// Classification-neutral, additive disclosure only — the branch recursion is
/// deliberate; the gap carries the caveat so a credited oracle is known to
/// possibly never execute.
///
/// The deep-analysis path gets this gap from
/// `extract_tests_and_conditional_credit_gap` (one parse per file); this
/// standalone entry point stays as the tested contract and shares the same
/// walker and silence conditions.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "tested standalone contract; production consumes the gap from extract_tests_and_conditional_credit_gap"
    )
)]
pub(crate) fn detect_conditional_assertion_credit(
    file: &Path,
    source: &str,
    extracted: &[TypeScriptTest],
) -> Option<TypeScriptConditionalCreditGap> {
    let assertion_lines = extracted
        .iter()
        .flat_map(|test| test.assertions.iter().map(|assertion| assertion.line))
        .collect::<Vec<_>>();
    if assertion_lines.is_empty() {
        return None;
    }
    let Ok(gap) = parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() {
            // Parse-error disclosure owns this case; do not double-report.
            return None;
        }
        let source = SourceText::new(source);
        let mut sample = CreditSites::default();
        find_conditional_assertion_credit(&ret.program.body, &source, &source, &mut sample);
        sample.into_gap(file)
    }) else {
        return None;
    };
    gap
}

/// Work [`find_conditional_assertion_credit`] does on one file
/// ([`CreditSites::walk_cost`]): linear unless a level re-walks its tail.
#[cfg(test)]
pub(crate) fn conditional_credit_walk_cost(file: &Path, source: &str) -> Result<usize, String> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        let text = SourceText::new(source);
        let mut sample = CreditSites::default();
        find_conditional_assertion_credit(&ret.program.body, &text, source, &mut sample);
        sample.walk_cost
    })
}

/// Whether the branch body actually collects an assertion. Probed with the
/// real collector (`statements_collect_assertion_probe`) instead of a
/// first/last-line range (#8714 review): a line-range check credits
/// `if (flag) {} expect(...)` when the empty branch and the assertion share
/// one line, while the probe reads the branch body's real content.
/// A braceless `if (a) if (b) …` link: the inner `if` is the whole
/// consequent and no `else` arm exists. Probing it re-walks the tail at
/// every level (#20756); recursion into the inner `if` already finds any
/// credited assertion deeper in the chain.
fn braceless_if_chain_consequent(
    consequent: &Statement<'_>,
    alternate: &Option<Statement<'_>>,
) -> bool {
    matches!(consequent, Statement::IfStatement(_)) && alternate.is_none()
}

/// One `else if (x) {}` link before the next arm. The immediate consequent
/// is empty, so the probe need only run when a later arm might hold an
/// assertion on this same condition line.
fn else_if_chain_link(alternate: &Statement<'_>) -> bool {
    let Statement::IfStatement(inner) = alternate else {
        return false;
    };
    let Statement::BlockStatement(block) = &inner.consequent else {
        return false;
    };
    block.body.is_empty() && inner.alternate.is_some()
}

fn branch_statements_hold_assertion(
    statements: &[Statement<'_>],
    source: &SourceText<'_>,
    sample: &mut CreditSites<'_>,
) -> bool {
    match statements {
        [single] => sample.holds_assertion_cached(single, source),
        [] => false,
        _ => sample.collector_probe(statements, source),
    }
}

/// Every unevaluated-condition branch the walker finds in one test file, in
/// source order, with the registration calls enclosing each (RIPR-SPEC-0243
/// rule 11): which test a conditional assertion belongs to decides whether a
/// finding that never consulted that test is affected by it.
#[derive(Default)]
struct CreditSites<'b> {
    sites: Vec<TypeScriptCreditSite>,
    /// Start lines of the call expressions the walker is currently inside.
    calls: Vec<usize>,
    /// The file's assertion-library bindings, so a branch holding a
    /// `node:assert` or chai assertion is seen (#17987). `None` probes with
    /// the runner-global bindings only.
    bindings: Option<&'b TypeScriptAssertionBindings>,
    covered: &'b [std::ops::Range<usize>],
    /// Memoizes [`branch_statements_hold_assertion`] per statement span so a
    /// deep chain of braceless `if`s or `else if`s is not re-walked at every
    /// level (#20756).
    holds_probe_cache: std::collections::HashMap<u32, bool>,
    /// Work done so far: one per uncached probe step, plus the source bytes of
    /// every whole-subtree walk ([`CreditSites::count_walk`]).
    #[cfg(test)]
    walk_cost: usize,
}

impl CreditSites<'_> {
    fn record(&mut self, line: usize, condition: String) {
        self.record_site(line, condition, false);
    }

    /// `withheld` marks a site whose assertions the collector did not credit
    /// (an environment condition or an empty loop, `environment_gate`).
    fn record_site(&mut self, line: usize, condition: String, withheld: bool) {
        self.sites.push(TypeScriptCreditSite {
            line,
            condition,
            enclosing_call_lines: self.calls.clone(),
            withheld,
        });
    }

    /// The file's gap: the first site as the displayed sample, all sites for
    /// attribution. `None` when the file has no unevaluated branch.
    fn into_gap(self, file: &Path) -> Option<TypeScriptConditionalCreditGap> {
        let first = self.sites.first()?;
        Some(TypeScriptConditionalCreditGap {
            file: file.to_path_buf(),
            sample_line: first.line,
            condition: first.condition.clone(),
            sites: self.sites,
        })
    }

    /// Memoized assertion presence for one statement subtree. `IfStatement`
    /// nodes compose from their children so a deep `if` / `else if` chain is
    /// visited once per link (#20756) while matching the collector probe.
    fn holds_assertion_cached(&mut self, stmt: &Statement<'_>, source: &SourceText<'_>) -> bool {
        let key = stmt.span().start;
        if let Some(&held) = self.holds_probe_cache.get(&key) {
            return held;
        }
        #[cfg(test)]
        {
            self.walk_cost += 1;
        }
        let held = match stmt {
            Statement::IfStatement(if_stmt) => match constant_condition_value(&if_stmt.test) {
                Some(false) => if_stmt
                    .alternate
                    .as_ref()
                    .map(|alternate| self.holds_assertion_cached(alternate, source))
                    .unwrap_or(false),
                Some(true) => self.holds_assertion_cached(&if_stmt.consequent, source),
                None => {
                    self.holds_assertion_cached(&if_stmt.consequent, source)
                        || if_stmt
                            .alternate
                            .as_ref()
                            .map(|alternate| self.holds_assertion_cached(alternate, source))
                            .unwrap_or(false)
                }
            },
            Statement::BlockStatement(block) => match block.body.as_slice() {
                [] => false,
                [single] => self.holds_assertion_cached(single, source),
                many => self.collector_probe(many, source),
            },
            _ => self.collector_probe(std::slice::from_ref(stmt), source),
        };
        self.holds_probe_cache.insert(key, held);
        held
    }

    /// The real collector probe over `statements`, which walks all of them.
    fn collector_probe(&mut self, statements: &[Statement<'_>], source: &SourceText<'_>) -> bool {
        self.count_walk(statements);
        match self.bindings {
            Some(bindings) => {
                super::oracle::statements_collect_assertion_probe_with(statements, source, bindings)
            }
            None => super::oracle::statements_collect_assertion_probe(statements, source),
        }
    }

    /// Counts a walk over the whole subtree of each statement, so a test can
    /// see one repeated at every level of a chain without timing it (#20756).
    #[cfg(test)]
    fn count_walk(&mut self, statements: &[Statement<'_>]) {
        for stmt in statements {
            self.walk_cost += stmt.span().size() as usize;
        }
    }

    #[cfg(not(test))]
    fn count_walk(&mut self, _statements: &[Statement<'_>]) {}
}

/// Chain links whose bodies cannot guard following statements; skip the
/// quadratic tail probes on them while still walking their conditions (#20756).
fn if_chain_link_skips_environment_guards(
    test: &Expression<'_>,
    consequent: &Statement<'_>,
    alternate: &Option<Statement<'_>>,
) -> bool {
    constant_condition_value(test).is_none()
        && (braceless_if_chain_consequent(consequent, alternate)
            || alternate.as_ref().is_some_and(else_if_chain_link))
}

/// Recursive statement walk mirroring the collection walker: blocks,
/// `if`/`else`, loops, labels, `switch`, `try`/`catch`/`finally` and `with`.
/// Records the first branch (in source order) whose condition is not a
/// constant literal and whose body the collector would credit an assertion
/// from (`branch_statements_hold_assertion`, a structural probe — not a
/// check against the extracted assertion lines; constant-condition branch
/// selection mirrors the collector's withholding, review on #8714).
fn find_conditional_assertion_credit(
    statements: &[Statement<'_>],
    source: &SourceText<'_>,
    raw: &str,
    sample: &mut CreditSites<'_>,
) {
    // Statements after an unconditional exit are dead; the collector withholds
    // their assertions, so no live conditional credit can sit there.
    let live_len = if statements.len() <= 1 {
        // A one-statement slice is common when recursing into a braceless
        // `if` chain; `position` would call `statement_completes_abruptly` on
        // the whole nested tail at every level (#20756).
        statements.len()
    } else {
        sample.count_walk(statements);
        statements
            .iter()
            .position(super::oracle::statement_completes_abruptly)
            .map_or(statements.len(), |index| index + 1)
    };
    let statements = &statements[..live_len];
    for (index, stmt) in statements.iter().enumerate() {
        let span = stmt.span();
        if sample
            .covered
            .contains(&(span.start as usize..span.end as usize))
        {
            continue;
        }
        // An early `return` followed by an assertion (#17987): the assertion
        // runs only when the guard does not fire. An environment guard, at
        // any statement depth inside `stmt` (#18640), withholds what follows;
        // a guard on the test's own data keeps the credit and is disclosed
        // like a branch.
        // Probe the tail only for a statement that can guard it: probing it
        // for every statement walked each following statement once per
        // earlier one, quadratic in a file of many tests (#19963).
        let tail = &statements[index + 1..];
        // An exit can only guard a following statement. In a braceless
        // chain the recursive slices hold one statement, so even a constant
        // link must not search the nested tail again (#22866). The branch
        // itself is still inspected below.
        let skip_env_guards = tail.is_empty()
            || matches!(
                stmt,
                Statement::IfStatement(if_stmt)
                    if if_chain_link_skips_environment_guards(
                        &if_stmt.test,
                        &if_stmt.consequent,
                        &if_stmt.alternate,
                    )
            );
        if !skip_env_guards {
            sample.count_walk(std::slice::from_ref(stmt));
        }
        if !skip_env_guards
            && let Some(exit) = super::environment_gate::environment_exit(stmt, raw)
            && branch_statements_hold_assertion(tail, source, sample)
        {
            // Conditions inside `stmt` are still walked; the tail is empty,
            // so this exit is not recorded twice from there.
            find_conditional_assertion_credit(std::slice::from_ref(stmt), source, raw, sample);
            let line = source.line_for_offset(exit.start as usize);
            if !sample
                .sites
                .iter()
                .any(|site| site.withheld && site.line == line)
            {
                sample.record_site(
                    line,
                    snippet_for_span(
                        raw,
                        exit.condition.span().start as usize,
                        exit.condition.span().end as usize,
                    ),
                    true,
                );
            }
            break;
        }
        if !skip_env_guards
            && let Some(test) = super::environment_gate::early_return_guard(stmt)
            && constant_condition_value(test).is_none()
            && branch_statements_hold_assertion(tail, source, sample)
        {
            sample.record_site(
                source.line_for_offset(stmt.span().start as usize),
                snippet_for_span(raw, test.span().start as usize, test.span().end as usize),
                false,
            );
        }
        match stmt {
            Statement::BlockStatement(block) => {
                find_conditional_assertion_credit(&block.body, source, raw, sample)
            }
            Statement::IfStatement(if_stmt) => {
                match constant_condition_value(&if_stmt.test) {
                    // A constant-falsy condition never runs its consequent and
                    // the collector withholds it, so only the alternate can
                    // hold a live nested condition (review on #8714).
                    Some(false) => {
                        if let Some(alternate) = &if_stmt.alternate {
                            find_conditional_assertion_credit(
                                std::slice::from_ref(alternate),
                                source,
                                raw,
                                sample,
                            );
                        }
                    }
                    // A constant-truthy condition runs its consequent; the
                    // alternate is the dead branch.
                    Some(true) => find_conditional_assertion_credit(
                        std::slice::from_ref(&if_stmt.consequent),
                        source,
                        raw,
                        sample,
                    ),
                    None => {
                        let consequent_holds = branch_statements_hold_assertion(
                            std::slice::from_ref(&if_stmt.consequent),
                            source,
                            sample,
                        );
                        let alternate_holds = if_stmt.alternate.as_ref().is_some_and(|alternate| {
                            branch_statements_hold_assertion(
                                std::slice::from_ref(alternate),
                                source,
                                sample,
                            )
                        });
                        if consequent_holds || alternate_holds {
                            let condition = snippet_for_span(
                                raw,
                                if_stmt.test.span().start as usize,
                                if_stmt.test.span().end as usize,
                            );
                            // #17987: an environment condition with a
                            // one-armed assertion was withheld, not credited.
                            let withheld =
                                super::environment_gate::if_reads_environment(if_stmt, raw)
                                    && !super::environment_gate::environment_if_keeps_credit(
                                        if_stmt,
                                        |arm| {
                                            branch_statements_hold_assertion(
                                                std::slice::from_ref(arm),
                                                source,
                                                sample,
                                            )
                                        },
                                    );
                            sample.record_site(
                                source.line_for_offset(if_stmt.span().start as usize),
                                condition,
                                withheld,
                            );
                            continue;
                        }
                        find_conditional_assertion_credit(
                            std::slice::from_ref(&if_stmt.consequent),
                            source,
                            raw,
                            sample,
                        );
                        if let Some(alternate) = &if_stmt.alternate {
                            find_conditional_assertion_credit(
                                std::slice::from_ref(alternate),
                                source,
                                raw,
                                sample,
                            );
                        }
                    }
                }
            }
            Statement::WhileStatement(while_stmt) => {
                // `while (false)` never runs: the collector withholds the
                // body, so the walker must not discover nested conditions
                // inside it either (review on #8714).
                // `while (false)` never runs: the collector withholds the
                // body, so the walker must not discover nested conditions
                // inside it either (review on #8714).
                if constant_condition_value(&while_stmt.test) == Some(false) {
                    continue;
                }
                if constant_condition_value(&while_stmt.test).is_none()
                    && branch_statements_hold_assertion(
                        std::slice::from_ref(&while_stmt.body),
                        source,
                        sample,
                    )
                {
                    let condition = snippet_for_span(
                        raw,
                        while_stmt.test.span().start as usize,
                        while_stmt.test.span().end as usize,
                    );
                    sample.record(
                        source.line_for_offset(while_stmt.span().start as usize),
                        condition,
                    );
                    continue;
                }
                find_conditional_assertion_credit(
                    std::slice::from_ref(&while_stmt.body),
                    source,
                    raw,
                    sample,
                );
            }
            // A do-while body runs at least once whatever the test evaluates
            // to, so it never earns this disclosure.
            Statement::DoWhileStatement(do_while) => find_conditional_assertion_credit(
                std::slice::from_ref(&do_while.body),
                source,
                raw,
                sample,
            ),
            Statement::ForStatement(for_stmt) => {
                // `for (;false;)` never runs: the collector withholds the
                // body, so the walker must not discover nested conditions
                // inside it either (review on #8714).
                if for_stmt.test.as_ref().and_then(constant_condition_value) == Some(false) {
                    continue;
                }
                // `for (;;)` has no test: the body always runs (benign). Only
                // a present, non-constant test is unevaluated.
                let unevaluated = for_stmt
                    .test
                    .as_ref()
                    .is_some_and(|test| constant_condition_value(test).is_none());
                if unevaluated
                    && branch_statements_hold_assertion(
                        std::slice::from_ref(&for_stmt.body),
                        source,
                        sample,
                    )
                {
                    let condition = for_stmt
                        .test
                        .as_ref()
                        .map(|test| {
                            snippet_for_span(
                                raw,
                                test.span().start as usize,
                                test.span().end as usize,
                            )
                        })
                        .unwrap_or_default();
                    sample.record(
                        source.line_for_offset(for_stmt.span().start as usize),
                        condition,
                    );
                    continue;
                }
                find_conditional_assertion_credit(
                    std::slice::from_ref(&for_stmt.body),
                    source,
                    raw,
                    sample,
                );
            }
            Statement::ForInStatement(for_stmt) => find_conditional_assertion_credit(
                std::slice::from_ref(&for_stmt.body),
                source,
                raw,
                sample,
            ),
            // #17987: a loop over an empty array literal never runs; the
            // collector withholds its body.
            Statement::ForOfStatement(for_stmt)
                if super::environment_gate::is_empty_array_literal(&for_stmt.right) =>
            {
                if branch_statements_hold_assertion(
                    std::slice::from_ref(&for_stmt.body),
                    source,
                    sample,
                ) {
                    sample.record_site(
                        source.line_for_offset(for_stmt.span().start as usize),
                        super::environment_gate::EMPTY_LOOP.to_string(),
                        true,
                    );
                }
            }
            Statement::ForOfStatement(for_stmt) => find_conditional_assertion_credit(
                std::slice::from_ref(&for_stmt.body),
                source,
                raw,
                sample,
            ),
            Statement::LabeledStatement(labeled) => find_conditional_assertion_credit(
                std::slice::from_ref(&labeled.body),
                source,
                raw,
                sample,
            ),
            // #17987: an environment `switch` without an assertion in every
            // arm (and a `default`) was withheld by the collector.
            Statement::SwitchStatement(switch)
                if super::environment_gate::switch_reads_environment(switch, raw)
                    && !super::environment_gate::environment_switch_keeps_credit(
                        switch,
                        |arm| {
                            branch_statements_hold_assertion(
                                std::slice::from_ref(arm),
                                source,
                                sample,
                            )
                        },
                    ) =>
            {
                if switch
                    .cases
                    .iter()
                    .any(|case| branch_statements_hold_assertion(&case.consequent, source, sample))
                {
                    sample.record_site(
                        source.line_for_offset(switch.span().start as usize),
                        snippet_for_span(
                            raw,
                            switch.discriminant.span().start as usize,
                            switch.discriminant.span().end as usize,
                        ),
                        true,
                    );
                }
            }
            Statement::SwitchStatement(switch) => {
                for case in &switch.cases {
                    find_conditional_assertion_credit(&case.consequent, source, raw, sample);
                }
            }
            Statement::TryStatement(try_stmt) => {
                find_conditional_assertion_credit(&try_stmt.block.body, source, raw, sample);
                if let Some(handler) = &try_stmt.handler {
                    find_conditional_assertion_credit(&handler.body.body, source, raw, sample);
                }
                if let Some(finalizer) = &try_stmt.finalizer {
                    find_conditional_assertion_credit(&finalizer.body, source, raw, sample);
                }
            }
            Statement::WithStatement(with) => find_conditional_assertion_credit(
                std::slice::from_ref(&with.body),
                source,
                raw,
                sample,
            ),
            Statement::FunctionDeclaration(func) => {
                if let Some(body) = &func.body {
                    find_conditional_assertion_credit(&body.statements, source, raw, sample);
                }
            }
            Statement::VariableDeclaration(var) => {
                for declarator in &var.declarations {
                    if let Some(init) = &declarator.init {
                        find_conditional_assertion_credit_in_expression(init, source, raw, sample);
                    }
                }
            }
            Statement::ReturnStatement(ret) => {
                if let Some(argument) = &ret.argument {
                    find_conditional_assertion_credit_in_expression(argument, source, raw, sample);
                }
            }
            Statement::ExpressionStatement(expr_stmt) => {
                find_conditional_assertion_credit_in_expression(
                    &expr_stmt.expression,
                    source,
                    raw,
                    sample,
                );
            }
            _ => {}
        }
    }
}

/// Statement-carrying expression containers, so a branch inside a test
/// callback (the realistic shape: `test(..., () => { if (flag) ... })`) or a
/// hook/helper body is reached from the program-level walk. Non-container
/// expressions (identifiers, literals, member chains) hold no statements and
/// are ignored.
fn find_conditional_assertion_credit_in_expression(
    expression: &Expression<'_>,
    source: &SourceText<'_>,
    raw: &str,
    sample: &mut CreditSites<'_>,
) {
    match expression {
        Expression::ArrowFunctionExpression(arrow) => {
            find_conditional_assertion_credit(&arrow.body.statements, source, raw, sample);
        }
        Expression::FunctionExpression(func) => {
            if let Some(body) = &func.body {
                find_conditional_assertion_credit(&body.statements, source, raw, sample);
            }
        }
        Expression::CallExpression(call) => {
            // The call's start line is what a registered test reports as its
            // own line, so a site records which registrations enclose it.
            sample
                .calls
                .push(source.line_for_offset(call.span.start as usize));
            for argument in &call.arguments {
                if let Some(expr) = argument.as_expression() {
                    find_conditional_assertion_credit_in_expression(expr, source, raw, sample);
                }
            }
            sample.calls.pop();
        }
        Expression::NewExpression(call) => {
            for argument in &call.arguments {
                if let Some(expr) = argument.as_expression() {
                    find_conditional_assertion_credit_in_expression(expr, source, raw, sample);
                }
            }
        }
        Expression::AwaitExpression(awaited) => {
            find_conditional_assertion_credit_in_expression(&awaited.argument, source, raw, sample);
        }
        Expression::SequenceExpression(sequence) => {
            for expr in &sequence.expressions {
                find_conditional_assertion_credit_in_expression(expr, source, raw, sample);
            }
        }
        Expression::LogicalExpression(logical) => {
            find_conditional_assertion_credit_in_expression(&logical.left, source, raw, sample);
            find_conditional_assertion_credit_in_expression(&logical.right, source, raw, sample);
        }
        Expression::ConditionalExpression(conditional) => {
            find_conditional_assertion_credit_in_expression(
                &conditional.consequent,
                source,
                raw,
                sample,
            );
            find_conditional_assertion_credit_in_expression(
                &conditional.alternate,
                source,
                raw,
                sample,
            );
        }
        Expression::AssignmentExpression(assign) => {
            find_conditional_assertion_credit_in_expression(&assign.right, source, raw, sample);
        }
        Expression::ParenthesizedExpression(paren) => {
            find_conditional_assertion_credit_in_expression(&paren.expression, source, raw, sample);
        }
        Expression::ChainExpression(chain) => {
            if let oxc_ast::ast::ChainElement::CallExpression(call) = &chain.expression {
                for argument in &call.arguments {
                    if let Some(expr) = argument.as_expression() {
                        find_conditional_assertion_credit_in_expression(expr, source, raw, sample);
                    }
                }
            }
        }
        Expression::TSAsExpression(cast) => {
            find_conditional_assertion_credit_in_expression(&cast.expression, source, raw, sample);
        }
        Expression::TSSatisfiesExpression(cast) => {
            find_conditional_assertion_credit_in_expression(&cast.expression, source, raw, sample);
        }
        Expression::TSTypeAssertion(cast) => {
            find_conditional_assertion_credit_in_expression(&cast.expression, source, raw, sample);
        }
        Expression::TSNonNullExpression(cast) => {
            find_conditional_assertion_credit_in_expression(&cast.expression, source, raw, sample);
        }
        Expression::ArrayExpression(array) => {
            for element in &array.elements {
                if let Some(expr) = element.as_expression() {
                    find_conditional_assertion_credit_in_expression(expr, source, raw, sample);
                }
            }
        }
        Expression::ObjectExpression(object) => {
            for property in &object.properties {
                if let ObjectPropertyKind::ObjectProperty(prop) = property {
                    find_conditional_assertion_credit_in_expression(
                        &prop.value,
                        source,
                        raw,
                        sample,
                    );
                }
            }
        }
        Expression::UnaryExpression(unary) => {
            find_conditional_assertion_credit_in_expression(&unary.argument, source, raw, sample);
        }
        Expression::YieldExpression(yield_expr) => {
            if let Some(argument) = &yield_expr.argument {
                find_conditional_assertion_credit_in_expression(argument, source, raw, sample);
            }
        }
        _ => {}
    }
}

/// Marker in [`member_replacement_names`]: the file does something to member
/// definitions the scan cannot attribute to a name, so every name is replaced.
pub(crate) const MEMBER_REPLACEMENT_ANY: &str = "*";

/// Prefix in [`member_replacement_names`] of a name that the file assigns
/// (`cart.total = 3`) and replaces in no other way (#23432). An assignment
/// replaces a method, and leaves a getter in place.
pub(crate) const MEMBER_ONLY_ASSIGNED: &str = "=";

/// Names a test file may replace, for the factory-built getter relation
/// (#10402). A closed, fail-closed rule over the raw text (whitespace before
/// `(` is tolerated; comments, strings and templates are not skipped, which
/// can only withhold a relation):
///
/// - the file mentions `defineProperty`, `defineProperties`, `setPrototypeOf`,
///   `replaceProperty` or `__proto__` anywhere: every name is replaced
///   ([`MEMBER_REPLACEMENT_ANY`]);
/// - each `spyOn` must be a call whose second argument is a plain string
///   literal, which is recorded (every identifier of the arguments is recorded
///   too); any other `spyOn` (an alias, a variable or computed key, an
///   unparsed call) replaces every name;
/// - each `mocked` must be a call of a plain identifier path, which is
///   recorded; anything else replaces every name;
/// - `mock`, `doMock` and `stubGlobal` calls record every identifier of their
///   arguments, and one that is not a call replaces every name;
/// - a mention of one of these words in a comment, or in a string that is
///   prose, replaces nothing (#23437);
/// - every `.name =` target is recorded, and an index assignment
///   (`target[key] = ...`) replaces every name;
/// - an argument list longer than the scan bound replaces every name.
pub(crate) fn member_replacement_names(source: &str) -> Vec<String> {
    let scanned = member_replacement_names_scan(source);
    let mut names = Vec::new();
    let prototype = super::prototype_write_guard::prototype_writes(source);
    // A literal key names the one member replaced (#18840 review).
    names.extend(prototype.named);
    // `Object.assign(service, { m })` replaces `m` on an object the test
    // holds; a source that names no member may replace any method (#19707).
    let assigned = super::instance_assign_guard::instance_assign_writes(source);
    names.extend(assigned.named);
    // `Object.defineProperty(Cart, 'm', ..)` and `Reflect.set(Cart, 'm', ..)`
    // replace a static method, in a hook as well (#22263). The entry keeps
    // the target, `Cart.m`: `loaded_module_prototype_writes` reads it.
    names.extend(super::instance_assign_guard::literal_key_writes(source));
    if prototype.dynamic || assigned.dynamic {
        names.push(MEMBER_REPLACEMENT_PROTOTYPE.to_string());
    }
    // Getter and object-method guards read the other marker (#21703).
    if ubq_replaces_an_unnamed_member(source) {
        names.push(MEMBER_REPLACEMENT_PROTOTYPE.to_string());
        names.push(MEMBER_REPLACEMENT_ANY.to_string());
    }
    // A name another reader found is more than assigned.
    let assigned_only = |entry: &String| {
        entry
            .strip_prefix(MEMBER_ONLY_ASSIGNED)
            .is_none_or(|name| !names.iter().any(|other| other == name))
    };
    let scanned: Vec<String> = scanned.into_iter().filter(assigned_only).collect();
    names.extend(scanned);
    names.sort();
    names.dedup();
    names
}

/// Marker in [`member_replacement_names`] (#18227): the file writes members
/// through a prototype-shaped target in a form that names no member (see
/// `prototype_write_guard`), or `Object.assign`s a source that names no
/// member onto an object it holds (`instance_assign_guard`, #19707), so any
/// class method may be replaced. A write with a string-literal key records
/// that member's name instead.
/// Unlike [`MEMBER_REPLACEMENT_ANY`] it refuses a class-method relation.
pub(crate) const MEMBER_REPLACEMENT_PROTOTYPE: &str = "*prototype";

fn member_replacement_names_scan(source: &str) -> Vec<String> {
    const ANY_MENTION: [&str; 5] = [
        "defineProperty",
        "defineProperties",
        "setPrototypeOf",
        "replaceProperty",
        "__proto__",
    ];
    // Other stubbing libraries (sinon, testdouble, proxyquire, rewire).
    const TOOL_MENTION: [&str; 5] = [
        "replaceGetter",
        "replaceSetter",
        "proxyquire",
        "rewire",
        "createStubInstance",
    ];
    // Calls whose arguments are scanned for names; a bare mention is ignored.
    const CALL_ONLY: [&str; 4] = ["stub", "replace", "mockImplementation", "mockReturnValue"];
    const MAX_ARGUMENT_BYTES: usize = 8192;
    let mut names = std::collections::BTreeSet::new();
    let mut assigned = std::collections::BTreeSet::new();
    if ANY_MENTION
        .iter()
        .chain(TOOL_MENTION.iter())
        .any(|word| source.contains(word))
    {
        return vec![MEMBER_REPLACEMENT_ANY.to_string()];
    }
    let refuse_all = || vec![MEMBER_REPLACEMENT_ANY.to_string()];
    let mut add_tokens = |text: &str| {
        for token in text.split(|ch: char| !is_javascript_identifier_char(ch)) {
            if !token.is_empty() {
                names.insert(token.to_string());
            }
        }
    };
    let local_mock = declares_local_mock_binding(source);
    for word in [
        "spyOn",
        "mocked",
        "mock",
        "doMock",
        "stubGlobal",
        "stub",
        "replace",
        "mockImplementation",
        "mockReturnValue",
    ] {
        for (idx, _) in source.match_indices(word) {
            let before = source[..idx].chars().next_back();
            let after = source[idx + word.len()..].chars().next();
            if before.is_some_and(is_javascript_identifier_char)
                || after.is_some_and(is_javascript_identifier_char)
            {
                continue;
            }
            let rest = &source[idx + word.len()..];
            // `import { spyOn } from "ubqtest"` calls nothing, and neither does
            // `import { mock } from "node:test"`: each use is read by itself.
            // A `mock` of another module may be a helper that replaces a member.
            if (word == "spyOn" && is_plain_import_specifier(rest))
                || (word == "mock" && is_imported_from_node_test(rest))
            {
                continue;
            }
            if word == "mock" && mock_mention_replaces_nothing(source, idx, rest, local_mock) {
                continue;
            }
            // testdouble's `td.replace('../module')` swaps a whole module.
            if word == "replace"
                && (source[..idx].ends_with("td.") || source[..idx].ends_with("testdouble."))
            {
                return refuse_all();
            }
            let Some(args) = rest.trim_start().strip_prefix('(') else {
                if CALL_ONLY.contains(&word)
                    || super::prose_mention::is_prose(source, idx..idx + word.len())
                {
                    continue;
                }
                return refuse_all();
            };
            let Some(end) = super::classifier::balanced_close_offset(args) else {
                return refuse_all();
            };
            if end > MAX_ARGUMENT_BYTES {
                return refuse_all();
            }
            let args = &args[..end];
            match word {
                "spyOn" => {
                    let Some(member) = second_argument_literal(args) else {
                        return refuse_all();
                    };
                    add_tokens(member);
                }
                "mocked" => {
                    let path = args.trim();
                    if path.is_empty()
                        || !path
                            .chars()
                            .all(|ch| is_javascript_identifier_char(ch) || ch == '.')
                    {
                        return refuse_all();
                    }
                }
                _ => {}
            }
            add_tokens(args);
        }
    }
    for (idx, _) in source.match_indices('.') {
        let rest = &source[idx + 1..];
        let len: usize = rest
            .chars()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        if len == 0 {
            continue;
        }
        if assignment_follows(&rest[len..]) {
            // A write to a prototype is a replacement for every reader.
            if source[..idx].ends_with("prototype") {
                add_tokens(&rest[..len]);
            } else {
                assigned.insert(&rest[..len]);
            }
        }
    }
    for (idx, _) in source.match_indices(']') {
        if !assignment_follows(&source[idx + 1..]) {
            continue;
        }
        // `const [a] = x` destructures; `target[key] = x` assigns a member.
        let mut depth = 0usize;
        let mut open = None;
        for (at, ch) in source[..=idx].char_indices().rev() {
            match ch {
                ']' => depth += 1,
                '[' => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        // An empty bracket pair can be an array type (`const b: string[] =`),
        // but cannot be an indexed assignment target in valid TypeScript.
        if open.is_some_and(|at| source[at + 1..idx].trim().is_empty()) {
            continue;
        }
        let indexes_a_value = open
            .and_then(|at| source[..at].chars().next_back())
            .is_none_or(|ch| is_javascript_identifier_char(ch) || ch == ')' || ch == ']');
        if indexes_a_value {
            return refuse_all();
        }
    }
    for name in assigned {
        if names.insert(name.to_string()) {
            names.insert(format!("{MEMBER_ONLY_ASSIGNED}{name}"));
        }
    }
    names.into_iter().collect()
}

/// Whether the text after a name shows it as an unrenamed specifier of an
/// `import { .. } from` list.
fn is_plain_import_specifier(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.starts_with([',', '}'])
        && rest.split_once('}').is_some_and(|(list, after)| {
            !list.contains(['(', ')', '{', ';', '=', ':']) && after.trim_start().starts_with("from")
        })
}

fn is_imported_from_node_test(rest: &str) -> bool {
    is_plain_import_specifier(rest)
        && rest.split_once('}').is_some_and(|(_, after)| {
            let module = after.trim_start().trim_start_matches("from").trim_start();
            module.starts_with("'node:test'") || module.starts_with("\"node:test\"")
        })
}

/// Whether a file that names `ubqtest` uses ubq's `spyOn` or `stub` in a form
/// that does not say which member it replaces (#21703): under another name
/// (`spyOn as watch`), as a value, with type arguments, or with a key that is
/// no string literal.
pub(super) fn ubq_replaces_an_unnamed_member(source: &str) -> bool {
    source.contains("ubqtest")
        && ["spyOn", "stub"].into_iter().any(|word| {
            source.match_indices(word).any(|(idx, _)| {
                let rest = &source[idx + word.len()..];
                if source[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
                    || rest.starts_with(is_javascript_identifier_char)
                    || is_plain_import_specifier(rest)
                {
                    return false;
                }
                !rest.trim_start().strip_prefix('(').is_some_and(|args| {
                    super::classifier::balanced_close_offset(args)
                        .is_some_and(|end| second_argument_literal(&args[..end]).is_some())
                })
            })
        })
}

/// Jest/Vitest mock-function state a test reads (`fn.mock.calls[0]`): a
/// read of the record, never a replacement.
const MOCK_STATE_READS: [&str; 5] = ["calls", "results", "instances", "contexts", "lastCall"];

/// Whether the file binds a local named `mock` itself (`const mock =
/// td.object()`, `let mock`, `var mock`) and imports nothing named `mock`, so
/// a bare `mock` mention is that local value, not a mocking API (node:test's
/// or bun:test's imported `mock.method(...)`). Fail closed, keeping every
/// mention scanned, when any `import` statement (read to its `from` or `;`,
/// so a multi-line specifier list counts) mentions the word, when the file
/// uses `require(` (a destructuring can bind it), when the bare name is
/// followed by a member access (`mock.method`, `mock\n  .method`), and when
/// the file writes members through `.prototype`, `Object.assign` or
/// `Reflect.`, which could install the local onto the owner.
fn declares_local_mock_binding(source: &str) -> bool {
    let declares = [
        "const mock ",
        "let mock ",
        "var mock ",
        "const mock=",
        "let mock=",
        "var mock=",
    ]
    .iter()
    .any(|declaration| source.contains(declaration));
    if !declares
        || source.contains("require(")
        || source.contains(".prototype")
        || source.contains("Object.assign")
        || source.contains("Reflect.")
    {
        return false;
    }
    let mentions_word = |text: &str| {
        text.match_indices("mock").any(|(at, _)| {
            text[..at]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_javascript_identifier_char(ch))
                && text[at + 4..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_javascript_identifier_char(ch))
        })
    };
    let imports_mock = source.match_indices("import").any(|(at, _)| {
        let statement = &source[at..];
        let end = [statement.find("from"), statement.find(';')]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(statement.len());
        mentions_word(&statement[..end])
    });
    let bare_member = source.match_indices("mock").any(|(at, _)| {
        let before = source[..at].chars().next_back();
        let after = &source[at + 4..];
        before.is_none_or(|ch| !is_javascript_identifier_char(ch) && ch != '.')
            && !after.starts_with(is_javascript_identifier_char)
            && after.trim_start().starts_with('.')
    });
    !imports_mock && !bare_member
}

/// Whether `rest`, the text after `mock`, calls node:test's fake timers
/// (`t.mock.timers.tick(100)`, #23465). They stand in for the clock functions
/// (`Date`, `setTimeout`) and for no member of a tested class.
fn drives_the_fake_clock(rest: &str) -> bool {
    rest.strip_prefix(".timers.").is_some_and(|call| {
        ["enable", "tick", "runAll", "setTime", "reset"]
            .iter()
            .any(|name| {
                call.strip_prefix(name)
                    .is_some_and(|arguments| arguments.starts_with('('))
            })
    })
}

/// Whether the `mock` mention at `idx` (with `rest` after it) cannot replace
/// a member: a call of the fake clock ([`drives_the_fake_clock`]), a
/// mock-function state read (`fn.mock.calls`), or a non-call, non-member
/// mention of the file's own local `mock` binding
/// ([`declares_local_mock_binding`]). A call (`mock(...)`) is scanned as
/// before either way.
fn mock_mention_replaces_nothing(source: &str, idx: usize, rest: &str, local_mock: bool) -> bool {
    if drives_the_fake_clock(rest) {
        return true;
    }
    let member = source[..idx].ends_with('.');
    if member {
        return rest.strip_prefix('.').is_some_and(|after| {
            MOCK_STATE_READS.iter().any(|state| {
                after.strip_prefix(state).is_some_and(|tail| {
                    tail.chars()
                        .next()
                        .is_none_or(|ch| !is_javascript_identifier_char(ch))
                })
            })
        });
    }
    local_mock && !rest.trim_start().starts_with(['(', '.'])
}

/// `true` when `after` (the text following a target) starts a plain or
/// compound assignment rather than a comparison or an arrow.
fn assignment_follows(after: &str) -> bool {
    let after = after.trim_start();
    let compound = [
        "+=", "-=", "*=", "/=", "%=", "**=", "||=", "&&=", "??=", "<<=", ">>=", "&=", "|=", "^=",
    ];
    (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        || compound.iter().any(|op| after.starts_with(op))
}

/// The content of the second top-level argument of `args` when it is a plain
/// string literal (no template interpolation), else `None`.
pub(crate) fn second_argument_literal(args: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut starts = vec![0usize];
    for (offset, ch) in args.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => starts.push(offset + 1),
            _ => {}
        }
    }
    let start = *starts.get(1)?;
    let end = starts.get(2).map_or(args.len(), |next| next - 1);
    let argument = args.get(start..end)?.trim();
    let quote = argument
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\'' | '`'))?;
    let inner = argument.strip_prefix(quote)?.strip_suffix(quote)?;
    let interpolated = quote == '`' && inner.contains("${");
    (!inner.contains(quote) && !inner.contains('\\') && !interpolated).then_some(inner)
}
