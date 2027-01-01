use super::PythonFramework;
use super::admission::PythonAssertionAdmission;
use super::approx_band::{
    PythonBandReading, PythonBandSource, parse_expression, python_band_reading,
};
use super::assertion_selection::{
    PythonAssertionFocus, is_result_pin_shape, select_relevant_assertion,
};
use super::callee_patch::callee_only_patch;
use super::caplog_text::{PythonLogEvidence, substitute_caplog_aliases};
use super::cli_subcommand::CliSubcommand;
use super::collection_config::{COLLECT_IGNORE, IGNORE_HOOK, UNEVALUATED_CONFTEST};
use super::conditional_defs::ConditionalDefinition;
use super::effect_alignment::ChangedEffect;
use super::fixtures::{inert_tool_fixture, literal_owner_instance_fixture};
use super::forwarding_decorator::is_forwarding_decorator;
use super::literal_patch::{literal_patch_calls, without_calls};
use super::related_tests::{
    CallScope, HelperOwnerCallCandidate, MAX_CROSS_MODULE_CALLERS, MAX_HELPER_CALLER_DEPTH,
    MAX_HELPER_CALLERS, PythonRelatedCandidate, PythonRelationKind, body_calls_owner,
    body_exercises_dunder_protocol, dunder_method_class, dunder_owner_index,
    enclosing_function_shadows_bare_name, helper_owner_is_unique_top_level_function,
    import_source_module_matches_owner, is_python_identifier_char,
    line_prefix_looks_like_comment_or_string, module_function_callers_with_dunder_entries,
    module_helper_dunder_test_gate, related_test_relation, test_imports_owner_module,
    test_may_reach_owner_class, test_references_owner_class,
};
use super::sink_alignment::CreditedAssertion;
use super::source_utils::{SourceText, signature_colon_end};
use super::template_registration::is_template_registration_decorator;
use super::unrelated_patch::{StoreReach, unrelated_literal_patch};
use super::{
    PythonImport, PythonOracleShape, PythonOwner, PythonTest, expr_full_name,
    split_python_assignment,
};
use crate::domain::{OracleStrength, OwnerKind, PYTHON_PYTEST_COLLECTION_LIMIT, StaticLimitKind};
use rustpython_parser::ast::{self, Expr};

mod module_import_use;
pub(super) use module_import_use::{is_module_import_use_limit, module_import_use_limit};

pub(super) const IMPORTED_NAME_LIMIT_EVIDENCE: &str =
    "static_limit missing_import_graph: changed line uses an imported name";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PythonStaticLimit {
    pub(super) kind: StaticLimitKind,
    pub(super) evidence: String,
    pub(super) missing: String,
}

/// Collection controls share the activation limit kind with decorators. Keep
/// their own diagnosis so the detailed report can recommend checking discovery.
/// The conftest ignore controls (`COLLECT_IGNORE`, `IGNORE_HOOK`,
/// `UNEVALUATED_CONFTEST`) keep their own wording at the call site and never reach this function.
fn collection_control_missing(
    test: &str,
    control: &str,
    verify_detail: Option<&str>,
) -> Option<String> {
    control
        .strip_prefix("pytest.collection(")?
        .strip_suffix(')')?;
    let (cause, next) = PYTHON_PYTEST_COLLECTION_LIMIT;
    let next = verify_detail.unwrap_or(next);
    let detail = format!("The collection control `{control}` applies to `{test}`. {next}");
    Some(format!("{cause} {detail}"))
}

/// The static limit for a changed line without its old text. Callers that
/// have the finding's assertion focus use [`static_limit_for_focused_change`]
/// so a changed dict key is localized the same way the rows are.
#[cfg(test)]
pub(super) fn static_limit_for_change(
    line_text: &str,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let focus = PythonAssertionFocus::for_change(
        super::probe_shape::classify_probe_shape(line_text).0,
        line_text,
        None,
    );
    static_limit_for_focused_change(
        line_text,
        None,
        None,
        &focus,
        owner,
        PythonBandSource::default(),
        related_candidates,
    )
}

/// A test that rebinds the owner's module object (`route.response = fake`,
/// `importlib.reload`, `setattr`, `__setattr__`, `delattr`) reads a different
/// object than the owner mutates. Withholding credit alone leaves a weak
/// finding whose repair card asserts on the stale import, so the finding is
/// withheld as a runtime-substitution limit like `patch` (#10289).
///
/// `credited` is the test the finding's observation credit comes from. A
/// credit from a test that does not rebind the object is an independent live
/// read, so a sibling's rebinding does not take it away (#10354); with no
/// credit, or credit from a rebinding test, the limit holds (fail closed).
pub(super) fn module_object_rebind_limit(
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    credited: Option<&CreditedAssertion>,
) -> Option<PythonStaticLimit> {
    let ChangedEffect::ModuleField { object, attr } =
        ChangedEffect::of(line_text, old_line_text, owner, false)?
    else {
        return None;
    };
    let rebinds = |test: &PythonTest| test.constant_rebinding.assigns_attribute(&object);
    // Only a credit that reads the changed field through the object's own
    // import is a live read: a return or other assertion that merely names
    // the owner does not discriminate the write (#10354).
    let live_credit = credited.is_some_and(|credited| {
        related_candidates.iter().any(|candidate| {
            let test = candidate.test;
            test.name == credited.test_name
                && test.file == credited.test_file
                && !rebinds(test)
                && test.imports.iter().any(|import| {
                    import.imported == object
                        && import_source_module_matches_owner(import, owner, &test.file)
                        && credited.text.contains(&format!("{}.{attr}", import.alias))
                })
        })
    });
    if live_credit {
        return None;
    }
    related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            let test = candidate.test;
            // Only a test that imports the object can read a stale one.
            rebinds(test)
                && test.imports.iter().any(|import| {
                    import.imported == object
                        && import_source_module_matches_owner(import, owner, &test.file)
                })
        })
        .then(|| PythonStaticLimit {
            kind: StaticLimitKind::MockedModule,
            evidence: format!(
                "static_limit mocked_module: related test rebinds the module namespace that holds `{object}`"
            ),
            missing: format!(
                "Static limit `mocked_module`: a related Python test reloads the module or replaces its names (`{object}`) by assignment, `setattr`, `__setattr__` or `delattr`; the preview adapter does not resolve which object an imported name reads afterwards."
            ),
        })
}

/// Whether `decorator` hands the owner back and the tests of the owner can be
/// seen (#21932). A function that a table also hands out (`run("price", 3)`)
/// may be tested in a way no related test shows, and so may a Celery task
/// (`price.delay(3)`, #18099), so its limit stays unless a related test calls
/// it and has a strong oracle for the change.
///
/// A line that is one string of a list handed to a call, such as a field name
/// in Django's `update_fields=[...]`, keeps the limit too: whether the string
/// matters is decided inside that call, and no assertion spells it.
fn runs_as_written(
    decorator: &str,
    line: &str,
    owner: &PythonOwner,
    focus: &PythonAssertionFocus,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    owner.returned_by_decorators.iter().any(|returning| {
        returning.name == decorator
            && (!returning.stores
                || !is_lone_string_item(line)
                    && related_candidates.iter().any(|candidate| {
                        candidate.relation.uses_oracle()
                            && selected_assertion_is_strong(candidate.test, focus)
                    }))
    })
}

/// Whether a line holds one string item of a list or a call and nothing else
/// (`'user_count',`).
pub(super) fn is_lone_string_item(line: &str) -> bool {
    let item = line.trim();
    let Some(item) = item.strip_suffix(',') else {
        return false;
    };
    ['"', '\''].into_iter().any(|quote| {
        item.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .is_some_and(|text| !text.contains(quote))
    })
}

/// `focus` is the one the finding's rows are selected with (#5572): only the
/// assertion a row selects can suppress a test-side limit, so a strong
/// sibling-field or other-family assertion never hides one.
pub(super) fn static_limit_for_focused_change(
    line_text: &str,
    old_line_text: Option<&str>,
    log_evidence: Option<&PythonLogEvidence>,
    focus: &PythonAssertionFocus,
    owner: &PythonOwner,
    source: PythonBandSource<'_>,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let owner_source = source.text;
    let trimmed = line_text.trim();
    if contains_dynamic_dispatch(trimmed) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DynamicDispatch,
            evidence: "static_limit dynamic_dispatch: changed line uses dynamic call dispatch"
                .to_string(),
            missing: "Static limit `dynamic_dispatch`: the Python preview adapter saw a dynamic call shape such as `getattr(...)` or `registry[key](...)`; syntax alone cannot resolve the called behavior.".to_string(),
        });
    }
    if contains_dynamic_import(trimmed) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: "static_limit missing_import_graph: changed line uses dynamic import syntax"
                .to_string(),
            missing: "Static limit `missing_import_graph`: the changed line uses dynamic import syntax such as `importlib.import_module(...)` or `__import__(...)`; the Python preview adapter does not build an import graph or resolve imported implementation semantics.".to_string(),
        });
    }
    if contains_metaprogramming(trimmed) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::Metaprogramming,
            evidence: "static_limit metaprogramming: changed line uses metaprogramming syntax"
                .to_string(),
            missing: "Static limit `metaprogramming`: the Python preview adapter saw metaprogramming syntax and does not infer runtime-created behavior.".to_string(),
        });
    }
    if let Some(decorator) = owner.dynamic_route_decorators.first() {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DecoratorIndirection,
            evidence: format!(
                "static_limit decorator_indirection: dynamic_route_registration `{decorator}`"
            ),
            missing: format!(
                "Static limit `dynamic_route_registration`: owner `{}` uses dynamic route registration `{decorator}`; syntax-first preview evidence cannot safely match client calls to a concrete route path.",
                owner.qualified_name
            ),
        });
    }
    // A group subcommand's registration decorator builds a command that runs
    // the body; it stops being an indirection once a test is shown to invoke
    // the group with its name (`cli_subcommand.rs`, #9226).
    let reached_subcommand_decorator = owner
        .cli_subcommand
        .as_ref()
        .filter(|_| {
            related_candidates
                .iter()
                .any(|candidate| candidate.relation == PythonRelationKind::CliRunnerInvoke)
        })
        .map(CliSubcommand::decorator);
    // A plain builtin `@property` stops being an indirection only once a
    // related test's row-selected strong assertion compares a direct read of
    // it with a literal (`property_read.rs`, #15490); a bare truthiness read,
    // any other shape or any doubt about the builtin keeps the limit.
    let read_property = owner.decorators.iter().any(|name| name == "property")
        && super::property_read::property_read_credit(
            owner,
            owner_source,
            line_text,
            focus,
            related_candidates,
        )
        .is_some();
    if let Some(decorator) = owner.decorators.iter().find(|decorator| {
        !is_transparent_owner_decorator_for_owner(decorator, owner)
            && !is_forwarding_decorator(decorator, owner, owner_source)
            && !runs_as_written(decorator, trimmed, owner, focus, related_candidates)
            && !is_template_registration_decorator(decorator, owner, owner_source)
            && reached_subcommand_decorator.as_ref() != Some(*decorator)
            && (!read_property || decorator.as_str() != "property")
    }) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DecoratorIndirection,
            evidence: format!("static_limit decorator_indirection: `{decorator}`"),
            missing: {
                let limit = format!(
                    "Static limit `decorator_indirection`: owner `{}` is decorated with `{decorator}`; syntax-first preview evidence does not resolve decorator-modified call behavior.",
                    owner.qualified_name
                );
                // A validator or request guard is not tested by calling the
                // undecorated function; the cause selects its own next step
                // on every surface (#18099).
                if decorator.as_str() == "property" && !read_property {
                    if let Some(receiver) = super::property_read::unresolved_property_receiver_label(
                        owner,
                        related_candidates,
                    ) {
                        format!(
                            "{limit} ripr cannot tell which class `{receiver}` is. {}",
                            crate::domain::PYTHON_PROPERTY_LIMIT.0
                        )
                    } else {
                        match super::decorator_guidance::decorator_guidance(decorator, owner) {
                            Some((cause, _)) => format!("{limit} {cause}"),
                            None => limit,
                        }
                    }
                } else {
                    match super::decorator_guidance::decorator_guidance(decorator, owner) {
                        Some((cause, _)) => format!("{limit} {cause}"),
                        None => limit,
                    }
                }
            },
        });
    }
    // A route decorator edit changes where the handler is registered, which
    // only a client call to a route observes; a test that calls the function
    // directly never sees it (#9756).
    if is_route_decorator_edit(trimmed)
        && !related_candidates.iter().any(|candidate| {
            matches!(
                candidate.relation,
                PythonRelationKind::ApiClientRouteCall
                    | PythonRelationKind::ApiClientRouteUnidentifiedApp
                    | PythonRelationKind::DjangoViewRequest
            )
        })
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DecoratorIndirection,
            evidence: "static_limit decorator_indirection: route registration edit".to_string(),
            missing: format!(
                "Static limit `decorator_indirection`: the changed line edits the route registration of `{}`; no related test calls the route through an API client, so a direct call to the handler cannot observe the edit.",
                owner.qualified_name
            ),
        });
    }
    // A request client whose application the adapter cannot tie to the owner's
    // route registration reaches the route without evidence that the owner's
    // application serves it: the test may discriminate the change or may
    // exercise another application, so neither a gap nor a credit is claimed
    // (#10110).
    if !related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle())
        && let Some(candidate) = related_candidates.iter().find(|candidate| {
            candidate.relation == PythonRelationKind::ApiClientRouteUnidentifiedApp
        })
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: format!(
                "static_limit missing_import_graph: the request client in `{}` is not tied to the application `{}` is registered on",
                candidate.test.qualified_name, owner.qualified_name
            ),
            missing: format!(
                "Static limit `missing_import_graph`: related test `{}` calls the route of `{}` through a request client whose application the Python preview adapter does not resolve (a fixture it cannot read, a factory-built app, an app defined in the test or a router included elsewhere); it does not build an import graph through them. Build the client over the application the route is registered on, or inspect which application the test exercises.",
                candidate.test.qualified_name, owner.qualified_name
            ),
        });
    }
    // A Django test client request runs the view (#22527), but what the
    // response shows of the change is not read, so neither a gap nor a credit
    // is claimed.
    if !related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle())
        && let Some(candidate) = related_candidates
            .iter()
            .find(|candidate| candidate.relation == PythonRelationKind::DjangoViewRequest)
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: format!(
                "static_limit missing_import_graph: `{}` requests the URL of `{}`, and the response is not compared with the change",
                candidate.test.qualified_name, owner.qualified_name
            ),
            missing: format!(
                "Static limit `missing_import_graph`: related test `{}` requests a URL that leads to `{}` through Django's test client; the Python preview adapter does not read what the response shows of the changed line. Check that a request in this test reaches the changed line and that an assertion on the response, or on what the view stored, would fail if the line were wrong.",
                candidate.test.qualified_name, owner.qualified_name
            ),
        });
    }
    // An independent active relation can still supply its own oracle. The
    // shared matcher withholds assertions and boundary inputs from controlled
    // tests, so those tests cannot lend credit to a weaker active relation.
    // A test that provably never runs (`never_runs`) is no evidence either
    // way, so it does not raise the limit: with no other relation the
    // finding is a gap, like an `#[ignore]`d Rust test.
    // #17646: neither does a controlled test whose own relation, read as if
    // it ran, lends no oracle, while an active test also reaches the owner.
    // Running, it would be one more uncertain link beside that one, so
    // whether it runs cannot change the reading. With no active link the
    // reading would rest on the controlled tests alone, so they keep it.
    let active_link = related_candidates
        .iter()
        .any(|candidate| super::test_activation::activation_control(candidate.test).is_none());
    if !related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle())
        && let Some((test, decorator)) = related_candidates.iter().find_map(|candidate| {
            if super::test_activation::never_runs(candidate.test).is_some() {
                return None;
            }
            let decorator = super::test_activation::activation_control(candidate.test)?;
            (!active_link
                || super::related_tests::related_test_relation(candidate.test, owner)
                    .is_some_and(PythonRelationKind::uses_oracle))
            .then_some((candidate.test, decorator))
        })
    {
        if decorator == super::test_activation::UNRESOLVED_CASE_ID {
            return Some(PythonStaticLimit {
                kind: StaticLimitKind::UnsupportedSyntax,
                evidence: format!(
                    "static_limit unsupported_syntax: a pytest.param ID in the module of `{}` is not established at collection",
                    test.qualified_name
                ),
                missing: [
                    crate::domain::PYTHON_CASE_ID_LIMIT.0,
                    crate::domain::PYTHON_CASE_ID_LIMIT.1,
                ]
                .join(" "),
            });
        }
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::TestActivationUnresolved,
            evidence: format!(
                "static_limit test_activation_unresolved: test activation for `{}` is controlled by `{decorator}`",
                test.qualified_name
            ),
            missing: if decorator == UNEVALUATED_CONFTEST {
                format!(
                    "Static limit `test_activation_unresolved`: a `conftest.py` above related test `{}` sets `collect_ignore`, `collect_ignore_glob` or a collection hook in a form the Python preview adapter does not evaluate, so static evidence does not establish that pytest collects the test. Inspect that conftest, or give the ignore list as plain string literals.",
                    test.qualified_name
                )
            } else if decorator == super::collection_item_filter::CONTROL {
                format!(
                    "Static limit `decorator_indirection`: a discovered `conftest.py` filters session items in `pytest_collection_modifyitems` and may deselect related test `{}`. Check the collected items for the intended pytest invocation.",
                    test.qualified_name
                )
            } else if decorator == IGNORE_HOOK {
                format!(
                    "Static limit `test_activation_unresolved`: the `pytest_ignore_collect` hook in a `conftest.py` above related test `{}` may skip its file, so static evidence does not establish that pytest collects the test. Check what the hook returns for that file, or add a test in a file the hook does not select.",
                    test.qualified_name
                )
            } else if decorator == COLLECT_IGNORE {
                format!(
                    "Static limit `test_activation_unresolved`: a `conftest.py` `collect_ignore` / `collect_ignore_glob` entry (possibly behind a conditional) may exclude related test `{}`, so static evidence does not establish that pytest collects it. Add an independent collected test or inspect the conftest.",
                    test.qualified_name
                )
            } else if let Some(guard) =
                super::body_guard::body_guard(test).filter(|guard| guard.control == decorator)
            {
                format!(
                    "Static limit `test_activation_unresolved`: every assertion of related test `{}` is behind `if {}:` (line {}), {}. Nothing in the test sets that condition, so static evidence does not establish that an assertion runs. Add an independent test without the guard, or inspect when the condition holds.",
                    test.qualified_name,
                    guard.condition,
                    guard.line,
                    if guard.control == super::body_guard::GUARDED_EXIT {
                        "which can leave the test early"
                    } else {
                        "which may not hold"
                    }
                )
            } else {
                let verify_detail =
                    super::test_activation::activation_control_verify_detail(test, decorator);
                collection_control_missing(&test.qualified_name, decorator, verify_detail)
                    .unwrap_or_else(|| {
                    format!(
                        "Static limit `test_activation_unresolved`: related test `{}` uses `{decorator}`; static evidence does not establish that its body runs and an assertion failure fails verification. Add an independent active test or inspect the activation condition.",
                        test.qualified_name
                    )
                })
            },
        });
    }
    // A mocked test keeps the limit unless its substitutions are literal
    // zero-argument stand-ins the edit cannot hide behind (`literal_patch`).
    let mut substituted_calls: Vec<String> = Vec::new();
    let mut mocked = false;
    let mut stored = None;
    // Read from the owner's file once, for every test and store (#21166).
    let store_reach = std::cell::OnceCell::new();
    let store_reach =
        || store_reach.get_or_init(|| StoreReach::of(owner, owner_source, source.old_text));
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter(|candidate| {
            test_has_mocked_module(candidate.test)
                || candidate.test.constant_rebinding.fixture_substitution
                || !candidate
                    .test
                    .constant_rebinding
                    .around_stores
                    .indirect
                    .is_empty()
        })
    {
        // The readings below cover the test's own body. A fixture that
        // substitutes is not in it, so the test keeps the limit (#20841).
        let rebinding = &candidate.test.constant_rebinding;
        let around = &rebinding.around_stores;
        if rebinding.fixture_substitution {
            if !store_reach().clears(candidate.test) {
                mocked = true;
                stored = stored.or(around.plain.first());
                continue;
            }
        } else if let Some(store) = around
            .indirect
            .iter()
            .find(|(_, store)| store_reach().may_meet(store, candidate.test))
        {
            mocked = true;
            stored = stored.or(Some(store));
            continue;
        }
        if (rebinding.fixture_substitution || !around.indirect.is_empty())
            && !test_has_mocked_module(candidate.test)
        {
            continue;
        }
        match literal_patch_calls(
            candidate.test,
            owner,
            owner_source,
            old_line_text,
            line_text,
        ) {
            Some(calls) => substituted_calls.extend(calls),
            // A literal stand-in for a callee the edit neither names nor
            // feeds leaves the exact assertion reading the edit (#13632).
            None if callee_only_patch(
                candidate.test,
                owner,
                owner_source,
                old_line_text,
                line_text,
            ) => {}
            // A patch of a name the owner cannot reach substitutes
            // nothing the test pins for this owner (#9098).
            None if unrelated_literal_patch(
                candidate.test,
                owner,
                owner_source,
                source.old_text,
            ) => {}
            None => mocked = true,
        }
    }
    if mocked {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MockedModule,
            evidence: "static_limit mocked_module: related test uses patch/mock/monkeypatch module syntax"
                .to_string(),
            missing: match stored {
                Some((file, store)) => format!(
                    "Static limit `mocked_module`: `{}` replaces `{}` around a related Python test; the preview adapter does not establish that the changed code never reaches it.",
                    store.site(file),
                    store.target
                ),
                None => "Static limit `mocked_module`: a related Python test uses patch/mock/monkeypatch module syntax; the preview adapter does not resolve runtime substitution semantics.".to_string(),
            },
        });
    }
    if related_candidates_have_property_based_test_limit(related_candidates, focus) {
        return Some(property_based_test_limit());
    }
    if related_candidates_have_unresolved_pytest_fixture_limit(owner, related_candidates) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnresolvedPytestFixture,
            evidence:
                "static_limit unresolved_pytest_fixture: related test uses fixture-sourced values"
                    .to_string(),
            missing: "Static limit `unresolved_pytest_fixture`: a related pytest test uses a fixture, and static analysis cannot tell whether it supplies an input that exercises the change or the value the test expects.".to_string(),
        });
    }
    if trimmed.chars().any(|ch| ch.is_ascii_digit())
        && matches!(
            python_band_reading(
                old_line_text,
                trimmed,
                owner,
                source,
                related_candidates,
                focus
            ),
            PythonBandReading::Unread
        )
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "static_limit unsupported_syntax: related test compares through an `approx` tolerance band"
                .to_string(),
            missing: "Static limit `unsupported_syntax`: a related Python test compares the result with `approx(...)` (an explicit `rel=`/`abs=` band, or pytest's default `rel=1e-6`, `abs=1e-12`); the preview adapter does not evaluate the tolerance band here, so it cannot tell whether a numeric edit stays inside it. Verify with a runtime test or tighten the tolerance.".to_string(),
        });
    }
    // #15250: for a logging-only edit the selection keeps a result-pin shape
    // only when the assertion's text names `caplog`. If its gate (the strongest
    // conjuncts) does not, the pin is what would grade it (`f(5) is False and
    // "x" not in caplog.text`, or `caplog` only in a failure message), and that
    // pin passes on both versions: abstain instead of crediting it.
    if log_evidence.is_none()
        && focus.withholds_result_pins()
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .any(|candidate| {
                select_relevant_assertion(&candidate.test.assertions, Some(focus))
                    .assertion()
                    .is_some_and(|assertion| {
                        is_result_pin_shape(assertion.oracle_shape)
                            && !assertion.gate_text.contains("caplog")
                    })
            })
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "static_limit unsupported_syntax: related test pins the owner's result beside a `caplog` read of the changed log call"
                .to_string(),
            missing: "Static limit `unsupported_syntax`: a related Python test asserts the owner's result in the same assertion that reads `caplog`; the result does not change when only a logging call changes, and the preview adapter does not evaluate the captured-log part of that assertion. Assert the logged text in its own `assert` statement.".to_string(),
        });
    }
    if log_evidence.is_none()
        && changed_logging_call_literal(trimmed).is_some_and(|literal| {
            related_candidates_have_log_membership_limit(related_candidates, focus, literal)
        })
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: "static_limit unsupported_syntax: related test reads the changed log message through `caplog` membership"
                .to_string(),
            missing: "Static limit `unsupported_syntax`: a related Python test checks `<text> in caplog.text` against the changed logging call; the preview adapter does not evaluate `%`-formatted message arguments or the `caplog` level filter, so it cannot tell whether the edit changes the logged text the test reads.".to_string(),
        });
    }
    if related_candidates_have_opaque_custom_assertion_limit(owner, related_candidates, focus) {
        if opaque_helpers_are_doctest_examples(related_candidates) {
            return Some(PythonStaticLimit {
                kind: StaticLimitKind::OpaqueCustomAssertionHelper,
                evidence: "static_limit opaque_custom_assertion_helper: related doctest example is not evaluated"
                    .to_string(),
                missing: "Static limit `opaque_custom_assertion_helper`: a related doctest example calls this code and compares its printed output; the Python preview adapter does not run that example, so it cannot tell whether the edit changes the output. Run the doctest to check.".to_string(),
            });
        }
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::OpaqueCustomAssertionHelper,
            evidence: "static_limit opaque_custom_assertion_helper: related test uses an opaque custom assertion helper"
                .to_string(),
            missing: "Static limit `opaque_custom_assertion_helper`: a related Python test uses a custom assertion helper such as `assert_*(...)`; the preview adapter cannot inspect the helper body or determine whether it already observes the changed discriminator.".to_string(),
        });
    }
    if line_uses_imported_symbol(&without_calls(trimmed, &substituted_calls), &owner.imports)
        && !super::exception_variant::imported_raised_class_swap(
            trimmed,
            old_line_text.map(str::trim),
            &owner.imports,
        )
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: IMPORTED_NAME_LIMIT_EVIDENCE.to_string(),
            missing: "Static limit `missing_import_graph`: the changed line uses an imported name. The Python preview adapter does not build an import graph or resolve imported implementation semantics.".to_string(),
        });
    }
    if let Some(limit) = super::range_activation::changed_range_limit(
        line_text,
        old_line_text,
        owner,
        owner_source,
        related_candidates,
        focus,
    ) {
        return Some(limit);
    }
    if contains_lambda_keyword(trimmed) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: LAMBDA_LIMIT_EVIDENCE.to_string(),
            missing: "Static limit `unsupported_syntax`: the changed line uses a Python syntax shape this preview adapter does not model precisely yet.".to_string(),
        });
    }
    None
}

/// The evidence of the lambda-syntax limit. A module-value credit (#9619) that
/// reads the edited lambda body lifts exactly this limit.
pub(super) const LAMBDA_LIMIT_EVIDENCE: &str =
    "static_limit unsupported_syntax: changed line uses lambda syntax";

/// A `lambda` expression: the keyword at an identifier boundary and followed
/// by a space, `:` or `(`. Text in a string is read as text only when the line
/// is a plain one-line string literal return (`return "lambda x"`): no braces
/// (an f-string expression or a dict could hold code), no triple quotes (the
/// line may close a string opened above) and no other quote state to track.
pub(super) fn contains_lambda_keyword(text: &str) -> bool {
    let plain_line =
        !text.contains(['{', '\\']) && !text.contains("\"\"\"") && !text.contains("'''");
    text.match_indices("lambda").any(|(idx, _)| {
        let before = text[..idx].chars().next_back();
        let after = text[idx + "lambda".len()..].chars().next();
        before.is_none_or(|ch| !is_python_identifier_char(ch))
            && after.is_some_and(|ch| ch == ' ' || ch == ':' || ch == '(')
            && !(plain_line && python_prefix_hides_code(line_prefix_before(text, idx)))
    })
}

/// Whether `limit` is the implicit-dunder `dynamic_dispatch` limit: the one
/// that states ripr "does not claim that no test reaches the owner". Its reach
/// stage must read `unknown`, never `no` (#15339).
pub(super) fn is_implicit_dunder_dispatch_limit(limit: &PythonStaticLimit) -> bool {
    matches!(limit.kind, StaticLimitKind::DynamicDispatch)
        && limit.evidence.contains(IMPLICIT_DUNDER_EVIDENCE_MARKER)
}

/// Shared by both producers in `implicit_dunder_dispatch_limit` so the
/// predicate above cannot drift from their evidence wording.
const IMPLICIT_DUNDER_EVIDENCE_MARKER: &str = "implicitly by";

/// A dunder method owner (`Cache.__setitem__`) with no related test, in a
/// workspace whose tests import the owner class or module. Python calls these
/// methods through syntax (`cache[key] = value`, `Cache(...)`) on instances the
/// adapter cannot always bind to the class — a unittest mixin's `self.Cache`
/// attribute or a test-local subclass — so "no static test path" is not a safe
/// claim. Returns `None` when a test relates, or when no test imports the
/// owner's class or module and none names the class (such a class keeps
/// `no_static_path`).
pub(super) fn implicit_dunder_dispatch_limit(
    owner: &PythonOwner,
    all_tests: &[PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    if !related_candidates.is_empty() {
        return None;
    }
    if let Some(class) = dunder_method_class(owner) {
        return all_tests
            .iter()
            .any(|test| test_may_reach_owner_class(test, owner, class))
            .then(|| PythonStaticLimit {
                kind: StaticLimitKind::DynamicDispatch,
                evidence: format!(
                    "static_limit dynamic_dispatch: dunder method `{}` is invoked {IMPLICIT_DUNDER_EVIDENCE_MARKER} Python syntax",
                    owner.qualified_name
                ),
                missing: format!(
                    "Static limit `dynamic_dispatch`: `{}` is a dunder method Python invokes through syntax on an instance of `{class}`; tests import `{class}`, its module or its package, or name `{class}`, but the preview adapter cannot bind the instance a test builds to the class, so it does not claim that no test reaches the owner.",
                    owner.qualified_name
                ),
            });
    }
    // A helper only a dunder of its own class calls through `self.` /
    // `cls.` (`Cache.getsizeof` via `__setitem__`, `LFUCache.__touch` via
    // `__getitem__`) may be reached by that dunder's syntax (#13776). The
    // reading needs both an import-provenanced reference to the owner's class
    // and, somewhere in the same test body, the protocol syntax of one of the
    // reaching dunders. The syntax is not tied to an instance of the owner's
    // class (a dict subscript counts too); that is accepted because the limit
    // only withdraws the confident `no_static_path` claim and grants no
    // relation or credit. A test that only builds the class, or names a
    // same-named class from another module, keeps `no_static_path`
    // (RIPR-SPEC-0201).
    if owner.class_facts.dunder_entries.is_empty()
        || owner.class_path.is_empty()
        || !matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    {
        return None;
    }
    let class = owner.class_path.as_str();
    // Name a reaching dunder whose protocol the test actually used.
    let entry = all_tests
        .iter()
        .filter(|test| test_references_owner_class(test, owner, class))
        .find_map(|test| {
            owner.class_facts.dunder_entries.iter().find(|entry| {
                body_exercises_dunder_protocol(&test.body_text, std::slice::from_ref(*entry))
            })
        })?;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: format!(
            "static_limit dynamic_dispatch: `{}` is called through `self.` from dunder method `{entry}`, which Python invokes {IMPLICIT_DUNDER_EVIDENCE_MARKER} syntax",
            owner.qualified_name
        ),
        missing: format!(
            "Static limit `dynamic_dispatch`: `{}` is reached from dunder method `{entry}` of `{class}` through a same-class call path, and Python invokes that dunder through syntax on an instance of `{class}`; a test references `{class}` through an import of its module and uses the protocol syntax of `{entry}` somewhere in its body (not necessarily on an instance of `{class}`), but the preview adapter cannot bind that syntax to the class, so it does not claim that no test reaches the owner.",
            owner.qualified_name
        ),
    })
}

/// A module-level function with no related test whose caller walk names a
/// dunder method that itself reads the implicit `dynamic_dispatch` limit
/// (#19921). Grants no reach or test credit.
pub(super) fn module_helper_dunder_caller_dispatch_limit(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    if !related_candidates.is_empty() || !helper_owner_is_unique_top_level_function(owner, owners) {
        return None;
    }
    let by_class = dunder_owner_index(owners);
    let mut dunders: Vec<(usize, &PythonOwner, &str)> =
        module_function_callers_with_dunder_entries(owner, owners, Some(&by_class), CallScope::Own)
            .into_iter()
            .filter_map(|(caller, _, via)| {
                dunder_method_class(caller).map(|class| (via.len(), caller, class))
            })
            .collect();
    dunders.sort_by_key(|(depth, caller, _)| (*depth, caller.qualified_name.as_str()));
    for (_, dunder, class) in dunders {
        // Importing the class is not enough: the test must assert through protocol
        // syntax that would run this dunder (same gate as `helper_owner_call`).
        if !all_tests
            .iter()
            .any(|test| module_helper_dunder_test_gate(test, dunder, owners))
        {
            continue;
        }
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DynamicDispatch,
            evidence: format!(
                "static_limit dynamic_dispatch: `{}` is called from dunder method `{}`, which is invoked {IMPLICIT_DUNDER_EVIDENCE_MARKER} Python syntax",
                owner.qualified_name, dunder.qualified_name
            ),
            missing: format!(
                "Static limit `dynamic_dispatch`: `{}` is reached from dunder method `{}` of `{class}`; Python invokes that dunder through syntax on an instance of `{class}`, and the preview adapter cannot bind a test instance to the class, so it does not claim that no test reaches the owner.",
                owner.qualified_name, dunder.qualified_name
            ),
        });
    }
    None
}

/// Shared by the producer below and [`is_generated_state_machine_limit`].
const GENERATED_MACHINE_EVIDENCE_MARKER: &str = "generated Hypothesis state-machine test";

/// Whether `limit` is the generated state-machine limit: it states ripr "does
/// not claim that no test reaches the owner", so its reach stage must read
/// `unknown`, never `no` (#10761).
pub(super) fn is_generated_state_machine_limit(limit: &PythonStaticLimit) -> bool {
    matches!(limit.kind, StaticLimitKind::PropertyBasedTest)
        && limit.evidence.contains(GENERATED_MACHINE_EVIDENCE_MARKER)
}

/// A method that a later statement of its class body always replaces (#21803).
/// The caller asks only for a finding an assertion would credit: that call ran
/// the later version.
pub(super) fn replaced_method_limit(owner: &PythonOwner) -> Option<PythonStaticLimit> {
    owner
        .class_facts
        .replaced_in_class
        .then(|| PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: a later statement of the class body replaces `{}`",
                owner.qualified_name
            ),
            missing: format!(
                "Static limit `unsupported_syntax`: a later statement of the class body binds the name of `{}` again, so a call by that name runs the later version. Check that a test runs the changed one.",
                owner.qualified_name
            ),
        })
}

/// A method that another branch of the class body also defines (#21803). A
/// related test reaches the name, not necessarily the changed definition.
pub(super) fn other_branch_method_limit(owner: &PythonOwner) -> Option<PythonStaticLimit> {
    owner
        .class_facts
        .other_branch_defines
        .then(|| PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: another branch of the class body also defines `{}`",
                owner.qualified_name
            ),
            missing: format!(
                "Static limit `unsupported_syntax`: another branch of the class body also defines `{}`, and the preview adapter does not decide which definition the tests run. Check that a test runs the changed one.",
                owner.qualified_name
            ),
        })
}

/// A method whose `def` the class body may skip, credited by an assertion that
/// a missing method or a fallback that raises would not fail (#21803): the
/// call sits in a `try`, the test asks `hasattr` first, or something outside
/// the class body may supply the name.
pub(super) fn skipped_method_limit(
    owner: &PythonOwner,
    credited: Option<&CreditedAssertion>,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let credited = credited.filter(|_| owner.class_facts.definition_may_be_skipped)?;
    if owner.class_facts.another_source_may_supply {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: the class body may skip `{}`, and a base class or an outside assignment may supply it",
                owner.qualified_name
            ),
            missing: format!(
                "Static limit `unsupported_syntax`: `{}` is defined in one branch of the class body, and when that branch does not run a base class, `__getattr__`, a class decorator or a later assignment may supply the method. Check that the test runs the changed one.",
                owner.qualified_name
            ),
        });
    }
    related_candidates
        .iter()
        .map(|candidate| candidate.test)
        .find(|test| test.name == credited.test_name && test.file == credited.test_file)
        .filter(|test| tolerates_a_failed_call(&test.body_text, &credited.text))
        .map(|test| PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: the class body may skip `{}`, and test `{}` may pass without it",
                owner.qualified_name, test.name
            ),
            missing: format!(
                "Static limit `unsupported_syntax`: `{}` is defined in one branch of the class body, and test `{}` may also pass when that branch does not run. Check that the test runs the changed method.",
                owner.qualified_name, test.name
            ),
        })
}

/// Whether the lines up to `assertion` can absorb an exception or skip the
/// call: a `try`, `suppress(...)` or `hasattr(...)`, or a `raises(...)` block
/// around the assertion.
fn tolerates_a_failed_call(body: &str, assertion: &str) -> bool {
    let first = assertion.lines().next().unwrap_or_default().trim();
    let lines: Vec<&str> = body.lines().collect();
    let end = lines
        .iter()
        .position(|line| !first.is_empty() && line.contains(first))
        .unwrap_or(lines.len());
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut enclosing = lines.get(end).map_or(usize::MAX, |line| indent(line));
    lines.iter().take(end).rev().any(|line| {
        let text = line.trim();
        if text.is_empty() {
            return false;
        }
        let opens = indent(line) < enclosing;
        enclosing = enclosing.min(indent(line));
        text.starts_with("try:")
            || text.contains("suppress(")
            || text.contains("hasattr(")
            || (opens && (text.contains("raises(") || text.contains("assertRaises")))
    })
}

/// An owner with no related test that a registered Hypothesis state machine's
/// class calls (`TestCounter = CounterMachine.TestCase`, #10761). pytest
/// collects that generated test and it runs the machine's rules, which ripr
/// does not analyze, so "no static test path" is not a safe claim. The limit
/// grants no relation, oracle or credit, and `None` when any test relates:
/// an owner with an ordinary related test keeps its reading.
pub(super) fn generated_state_machine_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    if !related_candidates.is_empty() {
        return None;
    }
    let reach = owner.generated_machine_reach.first()?;
    let file = reach.file.to_string_lossy().replace('\\', "/");
    let registration = format!("{} = {}.TestCase", reach.registration, reach.machine);
    Some(PythonStaticLimit {
        kind: StaticLimitKind::PropertyBasedTest,
        evidence: format!(
            "static_limit property_based_test: {GENERATED_MACHINE_EVIDENCE_MARKER} `{registration}` in `{file}` (machine `{}`) names `{}`",
            reach.machine, owner.qualified_name
        ),
        missing: format!(
            "Static limit `property_based_test`: `{file}` registers `{registration}`, a generated Hypothesis state-machine test; its machine class `{}` calls `{}`, and the rules it runs are not analyzed by the preview adapter, so it does not claim that no test reaches the owner.",
            reach.machine, owner.qualified_name
        ),
    })
}

pub(super) fn contains_dynamic_dispatch(text: &str) -> bool {
    contains_call_at_name_boundary(text, "getattr") || (text.contains('[') && text.contains("]("))
}

pub(super) fn contains_dynamic_import(text: &str) -> bool {
    contains_python_call_shape(text, "importlib.import_module")
        || contains_python_call_shape(text, "__import__")
}

pub(super) fn contains_python_call_shape(text: &str, callee: &str) -> bool {
    text.match_indices(callee).any(|(idx, _)| {
        python_callee_start_has_boundary(text, idx)
            && text[idx + callee.len()..].trim_start().starts_with('(')
            && !python_prefix_hides_code(line_prefix_before(text, idx))
    })
}

pub(super) fn python_callee_start_has_boundary(text: &str, idx: usize) -> bool {
    text[..idx]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_python_identifier_char(ch) && ch != '.')
}

pub(super) fn line_prefix_before(text: &str, idx: usize) -> &str {
    text[..idx]
        .rsplit_once('\n')
        .map_or(&text[..idx], |(_, line)| line)
}

/// Whether the end of `prefix` (the text of a line before a position) sits in
/// a comment or an open string. A tripled quote opens a string that only the
/// same tripled delimiter closes, so `'''it's'''` is one balanced literal and
/// code after it is visible (#9992); a triple string left open at the end of
/// the prefix hides what follows. The replacement field of an f-string is code
/// (#14754 review): `f"{parse('')}"` ends the prefix inside a field, so the
/// call there stays visible.
pub(super) fn python_prefix_hides_code(prefix: &str) -> bool {
    PrefixScan::default().hides(prefix)
}

/// One open string literal on the prefix scanner's stack.
#[derive(Clone)]
struct Literal {
    quote: u8,
    triple: bool,
    formatted: bool,
    /// The scanner is inside this f-string's replacement field: its text
    /// is code, not string text.
    in_field: bool,
    /// Open braces of that field (a dict or set literal nests).
    field_depth: usize,
    /// Byte offset of this literal's opening quote in the prefix, so a later
    /// same-quote in a field can reuse the opening pairing rule (#20753).
    open_at: usize,
}

/// What one step of the prefix scanner did.
enum PrefixStep {
    /// Read one construct and moved on.
    Advanced,
    /// A `#`, or a single-line f-string whose quote pairing cannot be
    /// followed: everything after this position on the line is hidden.
    HidesRest,
    /// The reading of this step depends on text past the end of the prefix (a
    /// quote that may yet be tripled, a brace that may yet be doubled, an
    /// f-string still open). Nothing was changed.
    LeansOnEnd,
}

/// The `python_prefix_hides_code` lexer, resumable over growing prefixes of
/// one line: `hides` answers for a prefix, and a later call with a longer
/// prefix of the same line continues from the last position whose reading no
/// longer prefix can change, instead of from the start of the line (#14195).
#[derive(Default)]
pub(super) struct PrefixScan {
    /// Byte offset in the line where the next step starts.
    index: usize,
    /// The open literals at `index`.
    stack: Vec<Literal>,
    /// The step at `index` hides everything after it on the line.
    hides_rest: bool,
}

impl PrefixScan {
    /// The answer for `prefix`. Every call takes a prefix of the same line,
    /// and no prefix is shorter than the one before it.
    pub(super) fn hides(&mut self, prefix: &str) -> bool {
        if self.hides_rest {
            return true;
        }
        // Steps that read the same under any longer prefix move the kept
        // position itself.
        while self.index < prefix.len() {
            match prefix_step(prefix, &mut self.index, &mut self.stack, true) {
                PrefixStep::Advanced => {}
                PrefixStep::HidesRest => {
                    self.hides_rest = true;
                    return true;
                }
                PrefixStep::LeansOnEnd => break,
            }
        }
        if self.index >= prefix.len() {
            return stack_hides(&self.stack);
        }
        // The last few characters of this prefix are read as the prefix ends
        // here, on a copy; the next call reads them again with more text.
        let (mut index, mut stack) = (self.index, self.stack.clone());
        while index < prefix.len() {
            if matches!(
                prefix_step(prefix, &mut index, &mut stack, false),
                PrefixStep::HidesRest
            ) {
                return true;
            }
        }
        stack_hides(&stack)
    }
}

/// The prefix ends in string text: an open literal, outside any of its fields.
fn stack_hides(stack: &[Literal]) -> bool {
    stack.last().is_some_and(|literal| !literal.in_field)
}

/// One step of the prefix lexer at `index`. With `settled_only`, a step whose
/// reading depends on text past the end of `prefix` is not taken.
fn prefix_step(
    prefix: &str,
    index: &mut usize,
    stack: &mut Vec<Literal>,
    settled_only: bool,
) -> PrefixStep {
    let bytes = prefix.as_bytes();
    let at = *index;
    let byte = bytes[at];
    // A later quote can make an already-entered single-line f-string's
    // pairing rule hide: the 3.12 same-quote nest (#9230), a closer that a
    // fresh opening-quote query would refuse (`f"{'{'}{x}"`, #14195), or the
    // f-string's own quote nested inside another string. `{x}` fields are
    // not quotes, so the issue's long f-string still pays this once, at its
    // closer (#20753).
    if (byte == b'\'' || byte == b'"') && stack_single_line_fstring_is_ambiguous(prefix, stack) {
        return PrefixStep::HidesRest;
    }
    let in_code = stack.last().is_none_or(|literal| literal.in_field);
    if in_code {
        if byte == b'#' {
            return PrefixStep::HidesRest;
        }
        if byte == b'\'' || byte == b'"' {
            if settled_only && at + 2 >= bytes.len() {
                return PrefixStep::LeansOnEnd;
            }
            let triple = bytes.get(at + 1) == Some(&byte) && bytes.get(at + 2) == Some(&byte);
            let formatted = ends_with_f_prefix(&prefix[..at]);
            // A single-line f-string whose quote pairing cannot be followed
            // (3.12 same-quote nesting in a field, a newline in a field)
            // hides what follows: a miss, never an invented call (#9230).
            // An incomplete prefix that is not yet ambiguous still enters
            // the literal: later `{x}` fields of `f"{x}{x}..."` are settled
            // one character at a time instead of re-scanning the opening
            // quote on every growing prefix (#20753).
            if !triple && formatted {
                let mut chars = prefix[at..].chars();
                let ambiguous =
                    single_line_fstring_is_ambiguous(std::iter::from_fn(|| chars.next()));
                if ambiguous {
                    return PrefixStep::HidesRest;
                }
            }
            stack.push(Literal {
                quote: byte,
                triple,
                formatted,
                in_field: false,
                field_depth: 0,
                open_at: at,
            });
            *index += if triple { 3 } else { 1 };
            return PrefixStep::Advanced;
        }
        if let Some(literal) = stack.last_mut()
            && literal.in_field
        {
            if byte == b'{' {
                literal.field_depth += 1;
            } else if byte == b'}' {
                literal.field_depth = literal.field_depth.saturating_sub(1);
                if literal.field_depth == 0 {
                    literal.in_field = false;
                }
            }
        }
        *index += 1;
        return PrefixStep::Advanced;
    }
    let Some((quote, triple, formatted)) = stack
        .last()
        .map(|literal| (literal.quote, literal.triple, literal.formatted))
    else {
        *index += 1;
        return PrefixStep::Advanced;
    };
    if byte == b'\\' {
        // The backslash and the char it escapes. Two bytes: the rest of a
        // multi-byte char is never a quote, a brace or a `#`.
        *index += 2;
        return PrefixStep::Advanced;
    }
    if triple {
        if byte == quote {
            if bytes.len() - at < 3 {
                if settled_only {
                    return PrefixStep::LeansOnEnd;
                }
            } else if bytes[at..at + 3].iter().all(|b| *b == quote) {
                stack.pop();
                *index += 3;
                return PrefixStep::Advanced;
            }
        }
    } else if byte == quote {
        stack.pop();
        *index += 1;
        return PrefixStep::Advanced;
    }
    if formatted && (byte == b'{' || byte == b'}') {
        let Some(next) = bytes.get(at + 1) else {
            if settled_only {
                return PrefixStep::LeansOnEnd;
            }
            if byte == b'{'
                && let Some(literal) = stack.last_mut()
            {
                literal.in_field = true;
                literal.field_depth = 1;
            }
            *index += 1;
            return PrefixStep::Advanced;
        };
        if *next == byte {
            // `{{` and `}}` are escaped braces, not a field.
            *index += 2;
            return PrefixStep::Advanced;
        }
        if byte == b'{'
            && let Some(literal) = stack.last_mut()
        {
            literal.in_field = true;
            literal.field_depth = 1;
        }
    }
    *index += 1;
    PrefixStep::Advanced
}

/// Whether the identifier run that ends `before` is an `f` string prefix
/// (`f`, `F`, `rf`, `fR`, ...): at most two characters, and not the tail of a
/// longer name such as `perf`. Stops at the third identifier character: the
/// answer is already `false`, and the caller pays this per quote.
fn ends_with_f_prefix(before: &str) -> bool {
    let mut run = before
        .chars()
        .rev()
        .take_while(|ch| is_python_identifier_char(*ch));
    let (last, first) = (run.next(), run.next());
    run.next().is_none()
        && matches!(
            (
                first.map(|ch| ch.to_ascii_lowercase()),
                last.map(|ch| ch.to_ascii_lowercase())
            ),
            (None, Some('f')) | (Some('r'), Some('f')) | (Some('f'), Some('r'))
        )
}

/// The opening pairing rule for any single-line f-string still on `stack`.
/// A later quote is hidden when a fresh query of this prefix would have
/// refused that f-string at its opening quote.
fn stack_single_line_fstring_is_ambiguous(prefix: &str, stack: &[Literal]) -> bool {
    stack.iter().any(|literal| {
        literal.formatted && !literal.triple && prefix_fstring_is_ambiguous(prefix, literal.open_at)
    })
}

/// The opening pairing rule for the single-line f-string that starts at
/// `open_at` in `prefix`. Used when a later step would hide the rest so a
/// resumed scan matches a fresh query of the same prefix.
fn prefix_fstring_is_ambiguous(prefix: &str, open_at: usize) -> bool {
    let Some(rest) = prefix.get(open_at..) else {
        return true;
    };
    let mut chars = rest.chars();
    single_line_fstring_is_ambiguous(std::iter::from_fn(|| chars.next()))
}

/// Whether the single-line f-string literal that starts at the first character
/// of `literal` (its opening quote) has a replacement field the quote pairing
/// cannot follow: its own quote nested inside a field (Python 3.12), or a
/// newline inside a field. Both are valid source where the text after the
/// nested quote or the line break is not necessarily code, so the caller hides
/// the rest of the text. `false` for a literal that closes cleanly, for one
/// whose field is still open when the text ends (the open-string rule already
/// hides it) and for a newline outside any field (not this rule's concern).
pub(super) fn single_line_fstring_is_ambiguous(literal: impl Iterator<Item = char>) -> bool {
    let mut literal = literal.peekable();
    let Some(quote) = literal.next() else {
        return false;
    };
    // Open replacement fields; `0` is literal text.
    let mut depth = 0usize;
    while let Some(ch) = literal.next() {
        if ch == '\\' {
            literal.next();
        } else if depth == 0 {
            if ch == quote {
                return false;
            }
            if ch == '{' {
                // `{{` is an escaped brace, not a field.
                if literal.peek() == Some(&'{') {
                    literal.next();
                } else {
                    depth = 1;
                }
            }
        } else if ch == quote || ch == '\n' {
            return true;
        } else if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
        }
    }
    false
}

pub(super) fn contains_metaprogramming(text: &str) -> bool {
    text.contains("__getattr__")
        || contains_class_creating_type_call(text)
        || contains_call_at_name_boundary(text, "setattr")
        || contains_metaclass_declaration(text)
}

/// A call of `name` (`type`) where the name starts at an identifier boundary
/// and `(` follows after optional spaces: `type(x)`, `type (x)` and
/// `builtins.type(x)`, not `content_type(x)`. Text in a string
/// still counts: a boundary is the only thing read, so an f-string expression
/// or a multi-line string can never hide a real call.
fn contains_call_at_name_boundary(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(idx, _)| {
        !text[..idx]
            .chars()
            .next_back()
            .is_some_and(is_python_identifier_char)
            && text[idx + name.len()..].trim_start().starts_with('(')
    })
}

/// A `type(...)` call that may create a class (#18824). Only the
/// one-argument form is ruled out: `type(x)` reads the class of `x`, as in
/// `f"... not {type(x).__name__}"` or `type(x) is int`, and creates nothing.
/// The limit stays for every other spelling: two or more arguments
/// (`type(name, bases, ns)`), a starred argument (`type(*args)`), no
/// argument, a call left open on the line, and a call of the result
/// (`type(x)(...)`, which constructs an object of a class the line does not
/// name).
fn contains_class_creating_type_call(text: &str) -> bool {
    text.match_indices("type").any(|(idx, name)| {
        if text[..idx]
            .chars()
            .next_back()
            .is_some_and(is_python_identifier_char)
        {
            return false;
        }
        let Some(arguments) = text[idx + name.len()..].trim_start().strip_prefix('(') else {
            return false;
        };
        !is_single_plain_argument_call(arguments)
    })
}

/// Whether `arguments` (the text after a call's opening paren) closes on
/// this line around exactly one positional, unstarred argument, and the call
/// result is not called again. Quotes and nested brackets are skipped; an
/// unclosed quote or bracket is not a closed call.
fn is_single_plain_argument_call(arguments: &str) -> bool {
    if arguments.trim_start().starts_with('*') {
        return false;
    }
    let mut depth = 0usize;
    let mut chars = arguments.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' | '\'' => {
                let mut closed = false;
                while let Some((_, inner)) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == ch {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return false;
                }
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' => {
                return !arguments[..idx].trim().is_empty()
                    && !arguments[idx + 1..].trim_start().starts_with('(');
            }
            ']' | '}' => return false,
            ',' if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

fn contains_metaclass_declaration(text: &str) -> bool {
    let trimmed = text.trim_start();
    if !trimmed.starts_with("class ") {
        return false;
    }
    contains_python_keyword_assignment_shape(text, "metaclass")
}

fn contains_python_keyword_assignment_shape(text: &str, keyword: &str) -> bool {
    text.match_indices(keyword).any(|(idx, _)| {
        python_callee_start_has_boundary(text, idx)
            && text[idx + keyword.len()..].trim_start().starts_with('=')
            && !python_prefix_hides_code(line_prefix_before(text, idx))
    })
}

pub(super) fn is_transparent_owner_decorator(decorator: &str) -> bool {
    decorator == "staticmethod"
        || decorator == "classmethod"
        || decorator == "async_def"
        || is_static_route_decorator(decorator)
        || is_static_cli_decorator(decorator)
}

pub(super) fn is_transparent_owner_decorator_for_owner(
    decorator: &str,
    owner: &PythonOwner,
) -> bool {
    is_transparent_owner_decorator(decorator)
        || is_static_cli_decorator_with_import_context(
            decorator,
            &owner.imports,
            &owner.cli_receiver_names,
        )
        || (owner.trusted_stdlib_click_alias
            && super::cli_runner::is_provenance_checked_click_alias_decorator(
                decorator,
                &owner.imports,
            ))
        || is_imported_functools_memoization_decorator(decorator, &owner.imports)
        || (is_imported_typing_marker_decorator(decorator, &owner.imports)
            && !owner
                .unplain_decorators
                .iter()
                .any(|name| name == decorator))
}

const TYPING_MODULES: [&str; 2] = ["typing", "typing_extensions"];

/// Typing markers return the decorated function unchanged (they only set an
/// attribute or do nothing), so test-to-owner call matching is unaffected.
/// `typing.overload`, `abc.abstractmethod`, `contextlib.contextmanager` and
/// `property` are deliberately excluded: they replace, block or re-shape the
/// call.
fn is_typing_marker_name(module: &str, name: &str) -> bool {
    match name {
        "final" | "override" => TYPING_MODULES.contains(&module),
        "no_type_check" => module == "typing",
        _ => false,
    }
}

fn import_binds_typing_module(import: &PythonImport) -> bool {
    TYPING_MODULES.contains(&import.imported.as_str()) && import.source_module.is_empty()
}

/// `@final` / `@override` / `@no_type_check` (and `typing.` / `typing_extensions.`
/// qualified spellings) only when the name resolves to the typing module. A
/// receiver or bare name rebound from another module, or bound by a competing
/// import, stays limited, mirroring the functools memoization rule.
fn is_imported_typing_marker_decorator(decorator: &str, imports: &[PythonImport]) -> bool {
    if let Some((receiver, method)) = decorator.rsplit_once('.') {
        let rebound = imports
            .iter()
            .any(|import| import.alias == receiver && !import_binds_typing_module(import));
        if rebound {
            return false;
        }
        if TYPING_MODULES.contains(&receiver) {
            return is_typing_marker_name(receiver, method);
        }
        return imports.iter().any(|import| {
            import_binds_typing_module(import)
                && import.alias == receiver
                && is_typing_marker_name(import.imported.as_str(), method)
        });
    }
    let from_typing = imports.iter().any(|import| {
        import.alias == decorator
            && is_typing_marker_name(import.source_module.as_str(), import.imported.as_str())
    });
    let competing_alias = imports.iter().any(|import| {
        import.alias == decorator
            && !is_typing_marker_name(import.source_module.as_str(), import.imported.as_str())
    });
    from_typing && !competing_alias
}

fn is_functools_memoization_name(name: &str) -> bool {
    matches!(name, "lru_cache" | "cache" | "cached_property")
}

fn import_binds_stdlib_functools_module(import: &PythonImport) -> bool {
    import.imported == "functools" && import.source_module.is_empty()
}

/// `import wrappers as functools` / `from helpers import functools` rebound
/// the name; a plain `import functools` did not.
fn receiver_is_rebound_from_non_stdlib_functools(imports: &[PythonImport], receiver: &str) -> bool {
    imports
        .iter()
        .any(|import| import.alias == receiver && !import_binds_stdlib_functools_module(import))
}

/// Bare `@lru_cache` / `@cache` / `@cached_property` only when the name is
/// bound from `functools` and not also bound from another module. A
/// same-named local decorator stays limited. `@functools.lru_cache` is the
/// stdlib qualified spelling unless `functools` is rebound (`import wrappers
/// as functools` or `from helpers import functools`). `import functools as
/// ft` then `@ft.lru_cache` is the same binding unless `ft` is also rebound.
/// Call arguments are already dropped by `expr_full_name`. Credit that
/// follows a decorated function into the helpers it calls needs the stricter
/// [`has_explicit_functools_memoization_provenance`].
pub(super) fn is_imported_functools_memoization_decorator(
    decorator: &str,
    imports: &[PythonImport],
) -> bool {
    if let Some((receiver, method)) = decorator.rsplit_once('.') {
        if !is_functools_memoization_name(method) {
            return false;
        }
        if receiver_is_rebound_from_non_stdlib_functools(imports, receiver) {
            return false;
        }
        if receiver == "functools" {
            return true;
        }
        return imports.iter().any(|import| {
            import_binds_stdlib_functools_module(import) && import.alias == receiver
        });
    }
    let from_functools = imports.iter().any(|import| {
        import.source_module == "functools"
            && is_functools_memoization_name(import.imported.as_str())
            && import.alias == decorator
    });
    let competing_alias = imports
        .iter()
        .any(|import| import.alias == decorator && import.source_module != "functools");
    from_functools && !competing_alias
}

/// [`is_imported_functools_memoization_decorator`] plus explicit import
/// provenance for a qualified spelling: an `import functools` (or `as`) must
/// bind the receiver, since a bare `functools` name with no import may be any
/// local object. Used where a memoization decorator grants helper reach
/// (#19076); the owner's own decorator limit keeps the lenient reading.
pub(super) fn has_explicit_functools_memoization_provenance(
    decorator: &str,
    imports: &[PythonImport],
) -> bool {
    if !is_imported_functools_memoization_decorator(decorator, imports) {
        return false;
    }
    match decorator.rsplit_once('.') {
        Some((receiver, _)) => imports
            .iter()
            .any(|import| import_binds_stdlib_functools_module(import) && import.alias == receiver),
        None => true,
    }
}

/// The canonical `functools` member a decorator spelling resolves to: the
/// attribute of a `functools` module receiver, or the imported member a bare
/// alias binds (`from functools import cache as lru_cache` is `cache`). A bare
/// alias bound to more than one member resolves to none. Callers keying on the
/// member must still require
/// `has_explicit_functools_memoization_provenance` for the provenance.
pub(super) fn functools_memoization_member<'a>(
    decorator: &'a str,
    imports: &'a [PythonImport],
) -> Option<&'a str> {
    if let Some((_, method)) = decorator.rsplit_once('.') {
        return Some(method);
    }
    let mut members = imports
        .iter()
        .filter(|import| import.alias == decorator && import.source_module == "functools")
        .map(|import| import.imported.as_str());
    let first = members.next()?;
    members.all(|member| member == first).then_some(first)
}

/// A deleted decorator line of a function owner (#18097). Removing a
/// decorator changes how every call reaches the owner (a permission check, a
/// retry, a cache), which syntax-first evidence does not resolve, so the
/// record abstains whatever decorators the owner keeps and whatever its
/// related tests assert. No exposure credit is read for it.
pub(super) fn removed_decorator_limit(
    removed_decorator: bool,
    line_text: &str,
    owner: &PythonOwner,
) -> Option<PythonStaticLimit> {
    if !removed_decorator {
        return None;
    }
    let name = line_text
        .trim()
        .strip_prefix('@')?
        .trim_start()
        .split(|ch: char| ch == '(' || ch == '#' || ch.is_whitespace())
        .next()?;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DecoratorIndirection,
        evidence: format!("static_limit decorator_indirection: removed `{name}`"),
        missing: format!(
            "Static limit `decorator_indirection`: the deleted line removed decorator `{name}` from `{}`; syntax-first preview evidence does not resolve how calls reach the owner without it.",
            owner.qualified_name
        ),
    })
}

/// A changed line that is itself a static route decorator (`@app.get("/a")`).
fn is_route_decorator_edit(trimmed: &str) -> bool {
    trimmed
        .strip_prefix('@')
        .and_then(|rest| rest.split('(').next())
        .is_some_and(is_static_route_decorator)
}

pub(super) fn is_static_route_decorator(decorator: &str) -> bool {
    let Some((receiver, method)) = decorator.rsplit_once('.') else {
        return false;
    };
    if !matches!(
        method,
        "get"
            | "post"
            | "put"
            | "patch"
            | "delete"
            | "options"
            | "head"
            | "route"
            | "api_route"
            | "websocket"
    ) {
        return false;
    }

    let Some(receiver_name) = receiver.rsplit('.').next() else {
        return false;
    };
    matches!(
        receiver_name,
        "app" | "api" | "router" | "routes" | "bp" | "blueprint"
    ) || receiver_name.ends_with("_app")
        || receiver_name.ends_with("_api")
        || receiver_name.ends_with("_router")
        || receiver_name.ends_with("_routes")
        || receiver_name.ends_with("_bp")
}

fn is_static_cli_decorator(decorator: &str) -> bool {
    matches!(
        decorator,
        "click.command"
            | "click.group"
            | "click.option"
            | "click.argument"
            | "typer.command"
            | "typer.callback"
    )
}

fn is_static_cli_decorator_with_import_context(
    decorator: &str,
    imports: &[PythonImport],
    cli_receiver_names: &[String],
) -> bool {
    if is_static_cli_decorator(decorator) {
        return true;
    }
    let Some((receiver, method)) = decorator.rsplit_once('.') else {
        return false;
    };
    if !matches!(method, "command" | "callback") || !imports.iter().any(has_typer_import) {
        return false;
    }
    let receiver_name = receiver.rsplit('.').next().unwrap_or(receiver);
    cli_receiver_names
        .iter()
        .any(|candidate| candidate == receiver_name)
}

fn has_typer_import(import: &PythonImport) -> bool {
    import.imported == "typer" && import.alias == "typer"
}

pub(super) fn collect_static_cli_receiver_names(
    source: &SourceText<'_>,
    imports: &[PythonImport],
) -> Vec<String> {
    if !imports.iter().any(has_typer_import) {
        return Vec::new();
    }
    // One scan per file, not per owner: every owner of a Typer module asks.
    source.cli_receiver_names(scan_cli_receiver_names).to_vec()
}

fn scan_cli_receiver_names(source: &str) -> Vec<String> {
    let mut receivers: Vec<String> = source
        .lines()
        .filter_map(|line| {
            let text = line.trim();
            let (lhs, rhs) = split_python_assignment(text)?;
            if !is_simple_python_identifier(lhs) || !contains_python_call_shape(rhs, "typer.Typer")
            {
                return None;
            }
            Some(lhs.to_string())
        })
        .collect();
    receivers.sort();
    receivers.dedup();
    receivers
}

pub(super) fn is_simple_python_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

/// `patch.object` and `patch.multiple` substitute attributes the same way as
/// `patch` and `monkeypatch.setattr`, so they are the same runtime
/// substitution limit (#4565).
pub(super) fn test_has_mocked_module(test: &PythonTest) -> bool {
    text_has_mocked_module(&test.decorators, &test.body_text, &test.imports)
}

/// [`test_has_mocked_module`] over the decorator names, body text and imports
/// of any code that runs around a test (a fixture, a setup hook), so a
/// fixture is judged by the same substitution forms as a test body.
pub(super) fn text_has_mocked_module(
    decorators: &[String],
    body_text: &str,
    imports: &[PythonImport],
) -> bool {
    decorators.iter().any(|decorator| {
        ["patch", "patch.object", "patch.multiple"]
            .iter()
            .any(|form| decorator == form || decorator.ends_with(&format!(".{form}")))
    }) || [
        "patch(",
        "patch.object(",
        "patch.multiple(",
        "monkeypatch.setattr(",
        "monkeypatch.setitem(",
        "monkeypatch.delattr(",
    ]
    .iter()
    .any(|call| {
        if call.starts_with("patch") {
            body_calls_patch(body_text, call, imports)
        } else {
            body_calls_at_name_boundary(body_text, call)
        }
    })
}

/// Whether `body` contains `call` where the name starts at an identifier
/// boundary: `mock.patch(` and `patch.object(`, not `dispatch(` or
/// `dispatch.object(`.
fn body_calls_at_name_boundary(body: &str, call: &str) -> bool {
    body.match_indices(call).any(|(idx, _)| {
        !body[..idx]
            .chars()
            .next_back()
            .is_some_and(is_python_identifier_char)
    })
}

/// Receivers whose `.patch(...)` is an HTTP request, not `mock.patch`.
const HTTP_CLIENT_RECEIVERS: &[&str] = &[
    "client",
    "test_client",
    "api_client",
    "async_client",
    "session",
    "requests",
    "httpx",
];

/// `body_calls_at_name_boundary` for a `patch` form, except an HTTP client's
/// `client.patch("/x")` (RIPR-SPEC-0238 rule 8). The exemption is fail-closed:
/// it applies only to a plain `<http client>.patch(` receiver, and only when
/// neither the test body (which holds its signature) nor its imports mention
/// a mock at all, so a client that is itself a mock keeps the limit.
fn body_calls_patch(body: &str, call: &str, imports: &[PythonImport]) -> bool {
    let mentions_mock = body.to_ascii_lowercase().contains("mock")
        || imports.iter().any(|import| {
            let text = format!(
                "{} {} {}",
                import.imported, import.alias, import.source_module
            );
            text.to_ascii_lowercase().contains("mock")
        });
    body.match_indices(call).any(|(idx, _)| {
        let before = &body[..idx];
        if before
            .chars()
            .next_back()
            .is_some_and(is_python_identifier_char)
        {
            return false;
        }
        let http_request = before.ends_with('.') && !mentions_mock && http_client_receiver(before);
        !http_request
    })
}

/// Whether the text before `.patch(` ends in `<http client>.`, with the client
/// name starting at an identifier boundary (`self.client.` and `client.` both,
/// `other_client.` not).
fn http_client_receiver(before: &str) -> bool {
    let receiver = before.trim_end_matches('.');
    HTTP_CLIENT_RECEIVERS.iter().any(|name| {
        receiver.strip_suffix(name).is_some_and(|rest| {
            rest.chars()
                .next_back()
                .is_none_or(|ch| !is_python_identifier_char(ch))
        })
    })
}

fn property_based_test_limit() -> PythonStaticLimit {
    PythonStaticLimit {
        kind: StaticLimitKind::PropertyBasedTest,
        evidence: "static_limit property_based_test: related test uses generated inputs"
            .to_string(),
        missing: "Static limit `property_based_test`: a related Python test uses property-based generated inputs such as `@given(...)`; syntax-first preview evidence cannot prove whether the generated cases include the changed discriminator.".to_string(),
    }
}

/// The `property_based_test` limit for an activation gap read off Hypothesis
/// `@example` rows (#17847). The rows are the explicit cases only: the
/// generate phase feeds the same parameters strategy values, so "no observed
/// input reaches the changed line" is not established when an oracle-bearing
/// related test binds a generated input through its examples. A row that does
/// reach the line is still credited; only the negative reading abstains.
pub(super) fn example_rows_leave_generated_inputs_open(
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle() && has_example_rows(candidate.test))
        .then(property_based_test_limit)
}

fn related_candidates_have_property_based_test_limit(
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| property_inputs_limit(candidate.test, focus))
}

/// Whether `test`'s generated inputs earn it the `property_based_test` limit
/// for this change.
pub(super) fn property_inputs_limit(test: &PythonTest, focus: &PythonAssertionFocus) -> bool {
    test_uses_property_based_inputs(test) && property_inputs_hide_the_discriminator(test, focus)
}

/// Whether the assertion the rows select for this test is a strong oracle.
/// A strong sibling-field or other-family assertion the selector passes over
/// is not a known oracle for this change, so it never suppresses a
/// test-side limit (#5572).
fn selected_assertion_is_strong(test: &PythonTest, focus: &PythonAssertionFocus) -> bool {
    select_relevant_assertion(&test.assertions, Some(focus))
        .assertion()
        .is_some_and(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank())
}

/// Whether a property-based test's generated inputs leave static evidence
/// unable to tell if the changed discriminator is reached (#6601): it has an
/// assertion but the selected one is not strong, or a strong one whose inputs
/// come only from strategies the test body reads, with no literal `@example`
/// row. A test with no assertion has no oracle to read, so it reads
/// reach-only like any other test; `@example` rows bind owner inputs like
/// `parametrize` cases.
fn property_inputs_hide_the_discriminator(test: &PythonTest, focus: &PythonAssertionFocus) -> bool {
    if test.assertions.is_empty() {
        return false;
    }
    !selected_assertion_is_strong(test, focus)
        || (!has_example_rows(test)
            && test
                .generated_inputs
                .iter()
                .any(|input| body_uses_identifier(&test.body_text, input)))
}

/// Whether a readable Hypothesis `@example(...)` row binds a generated input.
/// The decorator alone is not enough: an `@example(*args)` row is not read,
/// so it binds nothing ripr can see. A `parametrize` mark binds other
/// parameters, never the generated ones.
fn has_example_rows(test: &PythonTest) -> bool {
    test.parametrize.as_ref().is_some_and(|cases| {
        cases
            .argnames()
            .iter()
            .any(|name| test.generated_inputs.contains(name))
    })
}

fn test_uses_property_based_inputs(test: &PythonTest) -> bool {
    test.decorators.iter().any(|decorator| {
        decorator == "given"
            || decorator.ends_with(".given")
            || decorator == "hypothesis.given"
            || decorator == "example"
            || decorator.ends_with(".example")
            // An aliased import (`from hypothesis import given as g`, #17846).
            || super::hypothesis::is_hypothesis_decorator(decorator, "given", &test.imports)
            || super::hypothesis::is_hypothesis_decorator(decorator, "example", &test.imports)
    })
}

fn related_candidates_have_unresolved_pytest_fixture_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    let mut has_unresolved_fixture_relation = false;
    let mut has_concrete_oracle_relation = false;

    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if test_has_unresolved_pytest_fixture_inputs(candidate.test, owner) {
            has_unresolved_fixture_relation = true;
        } else {
            has_concrete_oracle_relation = true;
        }
    }

    has_unresolved_fixture_relation && !has_concrete_oracle_relation
}

fn test_has_unresolved_pytest_fixture_inputs(test: &PythonTest, owner: &PythonOwner) -> bool {
    !unresolved_pytest_fixture_names(test, owner).is_empty()
}

/// The fixtures a pytest test that calls the owner takes and uses but ripr
/// does not read, in signature order. These are what block the exposure
/// answer, so the finding names them (#10979).
pub(super) fn unresolved_pytest_fixture_names<'t>(
    test: &'t PythonTest,
    owner: &PythonOwner,
) -> Vec<&'t str> {
    if test.framework != PythonFramework::Pytest || !body_calls_owner(&test.body_text, owner) {
        return Vec::new();
    }
    test.fixtures
        .iter()
        .map(String::as_str)
        // A direct parametrize argname is a value pytest supplies, not a
        // fixture, unless an unsettled `indirect=` may route it (#10685);
        // a parametrize mark does not resolve the test's other fixtures
        // (#9619).
        .filter(|fixture| !test.takes_parametrize_value(fixture))
        .filter(|fixture| !is_known_auxiliary_pytest_fixture(fixture))
        .filter(|fixture| !literal_owner_instance_fixture(test, owner, fixture))
        .filter(|fixture| !inert_tool_fixture(test, fixture))
        .filter(|fixture| body_uses_identifier(&test.body_text, fixture))
        .collect()
}

fn is_known_auxiliary_pytest_fixture(fixture: &str) -> bool {
    matches!(
        fixture,
        "capfd"
            | "capfdbinary"
            | "caplog"
            | "capsys"
            | "capsysbinary"
            | "client"
            | "monkeypatch"
            | "mocker"
            | "record_property"
            | "record_testsuite_property"
            | "recwarn"
            | "test_client"
            | "tmp_path"
            | "tmp_path_factory"
            | "tmpdir"
            | "tmpdir_factory"
    )
}

fn body_uses_identifier(body_text: &str, identifier: &str) -> bool {
    // The test's own signature declares its parameters; it does not use them.
    // A multi-line signature puts them on lines that do not start with `def`,
    // and a one-line body follows the colon on the `def` line (#10685).
    // The colon scan does not follow a triple-quoted string across lines, so
    // a signature holding one falls back to the old line rule rather than
    // risk starting the body past a real use.
    let body_start = test_def_offset(body_text)
        .and_then(|def| {
            signature_colon_end(body_text, def).filter(|&end| {
                let signature = &body_text[def..end];
                !signature.contains("\"\"\"") && !signature.contains("\'\'\'")
            })
        })
        .unwrap_or(0);
    let mut line_start = 0;
    for line in body_text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        // Inside the body, a decorator or `def` line belongs to a nested def.
        let nested_header = line_start >= body_start
            && (trimmed.starts_with('@')
                || trimmed.starts_with("def ")
                || trimmed.starts_with("async def "));
        if !nested_header
            && line.match_indices(identifier).any(|(idx, _)| {
                let body_idx = line_start + idx;
                body_idx >= body_start
                    && has_identifier_boundary(body_text, body_idx, identifier.len())
                    && !line_prefix_looks_like_comment_or_string(body_text, body_idx)
            })
        {
            return true;
        }
        line_start += line.len();
    }
    false
}

/// The offset of the test's own `def` keyword: the first line past its
/// decorators that starts with `def` or `async def`.
fn test_def_offset(body_text: &str) -> Option<usize> {
    let mut line_start = 0;
    for line in body_text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("def ") || trimmed.starts_with("async def ") {
            return Some(line_start + line.len() - trimmed.len());
        }
        line_start += line.len();
    }
    None
}

pub(super) fn has_identifier_boundary(body_text: &str, idx: usize, len: usize) -> bool {
    let before = body_text[..idx].chars().next_back();
    let after = body_text[idx + len..].chars().next();
    before.is_none_or(|ch| !is_python_identifier_char(ch))
        && after.is_none_or(|ch| !is_python_identifier_char(ch))
}

pub(super) fn approx_call_has_band(assertion: &str) -> bool {
    [false, true]
        .into_iter()
        .flat_map(|attribute| {
            super::no_behavior::call_arglists_with_offsets(assertion, "approx", attribute)
        })
        .any(|(_, arglist)| {
            super::no_behavior::split_top_level_args(arglist)
                .into_iter()
                .map(str::trim)
                .enumerate()
                .any(|(index, argument)| {
                    // A spread may supply the expected value and the band, so
                    // it counts in any position, the first included.
                    if argument.starts_with('*') {
                        return true;
                    }
                    // Only a positional first argument must be the expected
                    // value. A tolerance keyword can precede `expected=`.
                    if let Some((name, value)) = argument.split_once('=') {
                        matches!(name.trim(), "rel" | "abs")
                            && !value.starts_with('=')
                            && value.trim() != "None"
                    } else {
                        index > 0 && argument != "None"
                    }
                })
        })
}

/// The first string literal of a changed logging call (`log.warning("..")`).
fn changed_logging_call_literal(line: &str) -> Option<&str> {
    const LEVELS: [&str; 7] = [
        "debug",
        "info",
        "warning",
        "warn",
        "error",
        "critical",
        "exception",
    ];
    let call_start = line.find('(')?;
    let callee = &line[..call_start];
    let (_, level) = callee.rsplit_once('.')?;
    if !LEVELS.contains(&level) {
        return None;
    }
    let rest = &line[call_start + 1..];
    let quote_at = rest.find(['"', '\''])?;
    let quote = rest[quote_at..].chars().next()?;
    let body = &rest[quote_at + 1..];
    Some(&body[..body.find(quote)?])
}

/// Whether a related test's weak `<literal> in caplog.text` assertion names a word of the changed log message. A membership check
/// against a `%`-formatted message is a runtime comparison this adapter does
/// not evaluate, so the verdict abstains instead of reading a weak gap; an
/// assertion about unrelated text keeps its gap.
fn related_candidates_have_log_membership_limit(
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    changed_message: &str,
) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| word.chars().count() >= 3)
            .map(str::to_lowercase)
            .collect()
    };
    let changed = words(changed_message);
    related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            select_relevant_assertion(&candidate.test.assertions, Some(focus))
                .assertion()
                .is_some_and(|assertion| {
                    // A local alias of a captured-log read (`msgs = caplog.messages`)
                    // is read as the capture itself: whether it is a faithful
                    // snapshot is the evaluator's question, not a reason to
                    // report a gap (#10151).
                    let gate_text = substitute_caplog_aliases(candidate.test, &assertion.gate_text);
                    // The gate keeps only the strongest conjuncts, so a strong
                    // result pin beside a caplog read (`f(5) is False and "x" in
                    // caplog.text`) leaves the read in the full text only (#15250).
                    let mut literals = caplog_membership_literals(&gate_text);
                    if literals.is_empty() {
                        literals = caplog_membership_literals(&substitute_caplog_aliases(
                            candidate.test,
                            &assertion.text,
                        ));
                    }
                    // Only the checked literal (left of the membership operator)
                    // may overlap; `assert` and `caplog.text` are scaffolding.
                    literals
                        .iter()
                        .any(|checked| {
                            words(&checked.literal)
                                .iter()
                                .any(|word| changed.contains(word))
                        })
                        // Indexed and list forms over `caplog.messages` or
                        // `caplog.records` (`caplog.records[0].message == ...`,
                        // `caplog.messages == [...]`) are not evaluated: any
                        // shared word abstains.
                        || (gate_text.contains("caplog.messages")
                            || gate_text.contains("caplog.records"))
                            && words(&gate_text)
                                .iter()
                                .any(|word| changed.contains(word))
                })
        })
}

/// How an assertion compares its literal with what the logging call emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaplogRead {
    /// `"<text>" in caplog.text`: a substring of the formatted record text.
    Text,
    /// `"<text>" in caplog.messages` or `any(r.message == "<text>" ...)`: one
    /// whole formatted message.
    MessageEquals,
    /// `any("<text>" in r.message for r in caplog.records)`: a substring of one
    /// formatted message.
    MessageContains,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CaplogMembership {
    pub(super) literal: String,
    pub(super) read: CaplogRead,
    /// `"<text>" not in ...` or `not any(...)`: the assertion holds while no
    /// captured text matches the literal.
    pub(super) negated: bool,
}

/// The string literals an assertion checks against the captured log records
/// (`caplog.text`, `caplog.messages`, or `any(...)` over `caplog.records`),
/// read from the parsed expression so spacing, parentheses, line breaks and
/// implicit literal concatenation do not change what is recognized.
pub(super) fn caplog_membership_literals(gate_text: &str) -> Vec<CaplogMembership> {
    caplog_literals(gate_text, false)
}

/// The literals that must all hold for the assertion to pass: a single
/// membership or an `and` chain of them. A literal under `or` is not one of
/// them (`assert A in caplog.text or B in caplog.text` still passes when A
/// alone disappears), so crediting an edit never reads through an `or`.
pub(super) fn caplog_required_literals(gate_text: &str) -> Vec<CaplogMembership> {
    caplog_literals(gate_text, true)
}

fn caplog_literals(gate_text: &str, conjunctive_only: bool) -> Vec<CaplogMembership> {
    let expression = gate_text.trim_start();
    let expression = expression.strip_prefix("assert").unwrap_or(expression);
    let mut literals = Vec::new();
    if let Some(value) = parse_expression(expression) {
        collect_caplog_membership_literals(&value, conjunctive_only, &mut literals);
    }
    literals
}

fn string_constant(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// `<name>.message` or `<name>.getMessage()` for the loop variable `name`.
fn is_record_message(expr: &Expr, name: &str) -> bool {
    let is_name = |value: &Expr| matches!(value, Expr::Name(n) if n.id.as_str() == name);
    match expr {
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "message" && is_name(&attribute.value)
        }
        Expr::Call(call) => {
            call.args.is_empty()
                && call.keywords.is_empty()
                && matches!(
                    call.func.as_ref(),
                    Expr::Attribute(attribute)
                        if attribute.attr.as_str() == "getMessage" && is_name(&attribute.value)
                )
        }
        _ => false,
    }
}

/// `[r.message for r in caplog.records]` (or `r.getMessage()`): the formatted
/// message of every captured record.
fn is_record_messages_list(expr: &Expr) -> bool {
    let Expr::ListComp(list) = expr else {
        return false;
    };
    let [comprehension] = list.generators.as_slice() else {
        return false;
    };
    let Expr::Name(target) = &comprehension.target else {
        return false;
    };
    !comprehension.is_async
        && comprehension.ifs.is_empty()
        && expr_full_name(&comprehension.iter).as_deref() == Some("caplog.records")
        && is_record_message(&list.elt, target.id.as_str())
}

/// `any("<text>" in r.message for r in caplog.records)` and the `==` forms.
fn caplog_records_any(call: &ast::ExprCall) -> Option<CaplogMembership> {
    if !matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "any")
        || call.args.len() != 1
        || !call.keywords.is_empty()
    {
        return None;
    }
    let Expr::GeneratorExp(generator) = &call.args[0] else {
        return None;
    };
    let [comprehension] = generator.generators.as_slice() else {
        return None;
    };
    if comprehension.is_async
        || !comprehension.ifs.is_empty()
        || expr_full_name(&comprehension.iter).as_deref() != Some("caplog.records")
    {
        return None;
    }
    let Expr::Name(target) = &comprehension.target else {
        return None;
    };
    let name = target.id.as_str();
    let Expr::Compare(compare) = generator.elt.as_ref() else {
        return None;
    };
    let [op] = compare.ops.as_slice() else {
        return None;
    };
    let [other] = compare.comparators.as_slice() else {
        return None;
    };
    match op {
        ast::CmpOp::In if is_record_message(other, name) => Some(CaplogMembership {
            literal: string_constant(&compare.left)?,
            read: CaplogRead::MessageContains,
            negated: false,
        }),
        ast::CmpOp::Eq if is_record_message(&compare.left, name) => Some(CaplogMembership {
            literal: string_constant(other)?,
            read: CaplogRead::MessageEquals,
            negated: false,
        }),
        ast::CmpOp::Eq if is_record_message(other, name) => Some(CaplogMembership {
            literal: string_constant(&compare.left)?,
            read: CaplogRead::MessageEquals,
            negated: false,
        }),
        _ => None,
    }
}

fn collect_caplog_membership_literals(
    expr: &Expr,
    conjunctive_only: bool,
    out: &mut Vec<CaplogMembership>,
) {
    match expr {
        Expr::BoolOp(bool_op) => {
            if conjunctive_only && bool_op.op != ast::BoolOp::And {
                return;
            }
            for value in &bool_op.values {
                collect_caplog_membership_literals(value, conjunctive_only, out);
            }
        }
        Expr::Call(call) => out.extend(caplog_records_any(call)),
        // `assert not any(...)`: the same read, asserted absent.
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
            if let Expr::Call(call) = unary.operand.as_ref() {
                out.extend(caplog_records_any(call).map(|membership| CaplogMembership {
                    negated: true,
                    ..membership
                }));
            }
        }
        Expr::Compare(compare)
            if compare.ops.len() == 1
                && matches!(compare.ops[0], ast::CmpOp::In | ast::CmpOp::NotIn) =>
        {
            let comparator = compare.comparators.first();
            let read = match comparator.and_then(expr_full_name).as_deref() {
                Some("caplog.text") => CaplogRead::Text,
                Some("caplog.messages") => CaplogRead::MessageEquals,
                _ if comparator.is_some_and(is_record_messages_list) => CaplogRead::MessageEquals,
                _ => return,
            };
            if let Some(literal) = string_constant(&compare.left) {
                out.push(CaplogMembership {
                    literal,
                    read,
                    negated: matches!(compare.ops[0], ast::CmpOp::NotIn),
                });
            }
        }
        _ => {}
    }
}

/// Whether every oracle-eligible related test that uses an unknown custom
/// helper is a doctest example kept as an opaque comparison (#13869, #17649),
/// so the limit can name the doctest instead of a custom helper.
fn opaque_helpers_are_doctest_examples(related_candidates: &[PythonRelatedCandidate<'_>]) -> bool {
    let mut opaque =
        related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .filter(|candidate| {
                candidate.test.assertions.iter().any(|assertion| {
                    assertion.oracle_shape == PythonOracleShape::UnknownCustomHelper
                })
            })
            .peekable();
    opaque.peek().is_some()
        && opaque.all(|candidate| {
            candidate.test.assertions.iter().all(|assertion| {
                assertion.oracle_shape != PythonOracleShape::UnknownCustomHelper
                    || assertion
                        .text
                        .trim_start()
                        .starts_with(super::doctest_tests::OPAQUE_DOCTEST_HELPER)
            })
        })
}

fn related_candidates_have_opaque_custom_assertion_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let mut has_opaque_helper = false;
    let mut has_known_strong_oracle = false;

    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if candidate
            .test
            .assertions
            .iter()
            .any(|assertion| assertion.oracle_shape == PythonOracleShape::UnknownCustomHelper)
            // No assertion was read, but the admission scan found assertion-like
            // code it cannot resolve and the owner is called inside a `lambda`
            // handed to another call (`logged(lambda: must_equal(f(3), 9))`):
            // the callback may well assert, so a gap that asks for an assertion
            // is not honest. A bare call with no assertion keeps its gap.
            || (candidate.test.assertions.is_empty()
                && candidate.test.assertion_admission == PythonAssertionAdmission::Unresolved
                && owner_called_inside_lambda(&candidate.test.body_text, owner))
        {
            has_opaque_helper = true;
        }
        if selected_assertion_is_strong(candidate.test, focus) {
            has_known_strong_oracle = true;
        }
    }

    has_opaque_helper && !has_known_strong_oracle
}

/// Whether a line of the test body calls the owner inside a `lambda` body.
/// Same-line only: a lambda body spanning lines is not read. A `key=lambda`
/// sort key is inert, a lambda after an odd number of quotes sits in a string,
/// and the body ends at the first `;`.
fn owner_called_inside_lambda(body_text: &str, owner: &PythonOwner) -> bool {
    body_text.lines().any(|line| {
        line.match_indices("lambda").any(|(index, _)| {
            let before = &line[..index];
            let rest = &line[index + "lambda".len()..];
            let quotes = before.chars().filter(|ch| matches!(ch, '"' | '\'')).count();
            before
                .chars()
                .next_back()
                .is_none_or(|ch| !is_python_identifier_char(ch))
                && rest
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_python_identifier_char(ch))
                && quotes % 2 == 0
                && !before.trim_end().ends_with("key=")
                && rest.split_once(':').is_some_and(|(_, body)| {
                    body_calls_owner(body.split(';').next().unwrap_or(body), owner)
                })
        })
    })
}

/// #9226: the edit changes only the value of integer literals. Every other
/// token is identical, so no callee, keyword, operator or operand moved and the
/// imported symbol the line calls is the same before and after. The line is
/// `classify` lifts the import abstention for it only when a strong exact
/// oracle observes the owner (it then reads `weakly_exposed`); otherwise the
/// limit stands.
pub(super) fn integer_literal_swap(old: &str, new: &str) -> bool {
    use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
    let indent = |text: &str| text.len() - text.trim_start().len();
    // Re-indenting moves the statement under or out of a block, which changes
    // which inputs reach it.
    if old.get(..indent(old)) != new.get(..indent(new)) {
        return false;
    }
    let (old, new) = (old.trim(), new.trim());
    let tokens = |text: &str| -> Option<Vec<Tok>> {
        lex(text, Mode::Module)
            .map(|result| result.ok().map(|(token, _)| token))
            .collect()
    };
    let (Some(old), Some(new)) = (tokens(old), tokens(new)) else {
        return false;
    };
    old.len() == new.len()
        && old != new
        && old
            .iter()
            .zip(&new)
            .all(|(a, b)| a == b || matches!((a, b), (Tok::Int { .. }, Tok::Int { .. })))
}

pub(super) fn line_uses_imported_symbol(text: &str, imports: &[PythonImport]) -> bool {
    imports.iter().any(|import| {
        !is_known_mock_constructor_import(import)
            && !line_uses_known_static_cli_symbol(text, import)
            && !calls_only_a_pure_standard_function(text, import)
            && (names_imported_alias(text, &import.alias, '(')
                || names_imported_alias(text, &import.alias, '.'))
    })
}

/// Whether `text` uses `alias` as a whole name followed by `next`. A substring
/// match read `pos.x` as a use of `os` (RIPR-SPEC-0238 rule 8 requires tokens).
/// Only an identifier character or a dot before the alias rules it out, so
/// `x.os.getcwd()` (an attribute of another object) is not the import either;
/// a string or comment prefix is not consulted, since f-string fields are code.
fn names_imported_alias(text: &str, alias: &str, next: char) -> bool {
    let needle = format!("{alias}{next}");
    text.match_indices(&needle)
        .any(|(idx, _)| python_callee_start_has_boundary(text, idx))
}

pub(super) fn is_known_mock_constructor_import(import: &PythonImport) -> bool {
    matches!(import.imported.as_str(), "Mock" | "MagicMock")
        || matches!(import.alias.as_str(), "Mock" | "MagicMock")
}

/// `from keyword import iskeyword` and `from typing import cast` bind
/// standard-library functions whose result depends only on their arguments
/// (#21212 cause 11). A changed line that calls one, and uses the name in no
/// other way, needs no import graph: the arguments are read on the line itself,
/// like any other call. Environment readers (`os`, `sys`, `platform`) and
/// project imports keep the limit.
fn calls_only_a_pure_standard_function(text: &str, import: &PythonImport) -> bool {
    let pure = match import.source_module.as_str() {
        "keyword" => matches!(import.imported.as_str(), "iskeyword" | "issoftkeyword"),
        "typing" | "typing_extensions" => import.imported == "cast",
        _ => false,
    };
    pure && !names_imported_alias(text, &import.alias, '.')
}

fn line_uses_known_static_cli_symbol(text: &str, import: &PythonImport) -> bool {
    let alias = import.alias.as_str();
    match import.imported.as_str() {
        "click" if alias == "click" => contains_python_call_shape(text, "click.echo"),
        "typer" if alias == "typer" => contains_python_call_shape(text, "typer.echo"),
        "sys" if alias == "sys" => {
            contains_python_call_shape(text, "sys.exit")
                || contains_python_call_shape(text, "sys.stdout.write")
                || contains_python_call_shape(text, "sys.stderr.write")
                || prints_to_standard_stream(text)
        }
        _ => false,
    }
}

/// `print(..., file=sys.stderr)` names a standard stream, not an imported
/// implementation: a test reads it back through `capsys` without resolving `sys`.
///
/// The whole changed line must be that one `print` call, with `sys.stderr` or
/// `sys.stdout` as its `file=` argument and no other use of `sys` anywhere on
/// the line (`print(sys.argv[0], file=sys.stderr)` still reads an unresolved
/// attribute, and a conditional or second call may print elsewhere).
fn prints_to_standard_stream(text: &str) -> bool {
    // Offset of the parsed text inside `parse_expression`'s wrapper source.
    const WRAPPER_PREFIX: usize = "_ = (\n".len();
    let trimmed = text.trim();
    let Some(Expr::Call(call)) = parse_expression(trimmed) else {
        return false;
    };
    if !matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "print") {
        return false;
    }
    let file_keywords: Vec<_> = call
        .keywords
        .iter()
        .filter(|keyword| {
            keyword
                .arg
                .as_ref()
                .is_some_and(|arg| arg.as_str() == "file")
        })
        .collect();
    let [file_keyword] = file_keywords.as_slice() else {
        return false;
    };
    if !matches!(
        expr_full_name(&file_keyword.value).as_deref(),
        Some("sys.stderr" | "sys.stdout")
    ) {
        return false;
    }
    let start = usize::try_from(u32::from(file_keyword.range.start())).ok();
    let end = usize::try_from(u32::from(file_keyword.range.end())).ok();
    let (Some(start), Some(end)) = (start, end) else {
        return false;
    };
    let (Some(start), Some(end)) = (
        start.checked_sub(WRAPPER_PREFIX),
        end.checked_sub(WRAPPER_PREFIX),
    ) else {
        return false;
    };
    let (Some(before), Some(after)) = (trimmed.get(..start), trimmed.get(end..)) else {
        return false;
    };
    !contains_identifier(before, "sys") && !contains_identifier(after, "sys")
}

fn contains_identifier(text: &str, identifier: &str) -> bool {
    text.match_indices(identifier)
        .any(|(index, _)| has_identifier_boundary(text, index, identifier.len()))
}

/// Reach into a changed helper that enters its module only from another
/// module (#12955). Every related test reaches `owner` through a function of
/// another module that imports and calls it (`cross_module_caller_call`), or
/// no test relates at all while more functions of other modules call it than
/// the relation follows. The adapter does not evaluate values across that
/// module boundary, so the edit is read as unresolved: never graded as a gap,
/// and never `no_static_path`.
///
/// `cross_module_over_cap` is [`cross_module_callers_exceed_cap`] for the
/// owner, computed by the caller only when no test relates to it.
pub(super) fn cross_module_reach_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    helper_callers: &[HelperOwnerCallCandidate<'_>],
    cross_module_over_cap: bool,
) -> Option<PythonStaticLimit> {
    if related_candidates.is_empty() {
        return cross_module_over_cap.then(|| PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: format!(
                "static_limit missing_import_graph: more than {MAX_CROSS_MODULE_CALLERS} functions of other modules call `{}`",
                owner.name
            ),
            missing: format!(
                "Static limit `missing_import_graph`: more than {MAX_CROSS_MODULE_CALLERS} functions of other modules import and call `{}`; the Python preview adapter does not follow that many cross-module callers, so it does not read this edit as having no test path.",
                owner.name
            ),
        });
    }
    // Helpers are only gathered when no test relates to the owner directly,
    // so equal lengths mean every related candidate is a helper candidate. A
    // same-file value-helper row (#15350) can sit beside them; it reaches the
    // owner from its own file, so the unequal lengths keep the limit off.
    if helper_callers.is_empty()
        || related_candidates.len() != helper_callers.len()
        || !helper_callers.iter().all(|helper| helper.cross_module)
    {
        return None;
    }
    let shown = named_callers(helper_callers)?;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::MissingImportGraph,
        evidence: format!(
            "static_limit missing_import_graph: related tests reach `{}` only through callers in other modules ({shown})",
            owner.name
        ),
        missing: format!(
            "Static limit `missing_import_graph`: related tests reach `{}` only through functions of other modules that import it ({shown}); the Python preview adapter does not evaluate values across the module boundary, so it does not grade this edit as a gap.",
            owner.name
        ),
    })
}

/// A related test reaches `owner` only by calling one of its callers, none
/// calls it, and ripr does not evaluate what that caller does with the result
/// (#21313). On real pull requests such lines were mostly caught by the
/// project's tests, so the edit is not graded as a gap: the finding names the
/// caller and says ripr cannot tell, in the words the other languages use.
///
/// A test beside it that relates by name only says nothing about the reach.
/// Tests that never run, or that all replace the owner with a stand-in, keep
/// their own findings. A set reached only from other modules is
/// [`cross_module_reach_limit`].
pub(super) fn reached_through_caller_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    helper_callers: &[HelperOwnerCallCandidate<'_>],
) -> Option<PythonStaticLimit> {
    let shown = named_callers(helper_callers)?;
    // A route handler or another module's caller alone keeps its own finding.
    let some_caller_test_runs = related_candidates.iter().any(|candidate| {
        candidate.relation == PythonRelationKind::HelperOwnerCall
            && super::test_activation::never_runs(candidate.test).is_none()
    });
    if !some_caller_test_runs {
        return None;
    }
    let running = helper_callers
        .iter()
        .find(|helper| super::test_activation::never_runs(helper.candidate.test).is_none())?;
    if super::callee_patch::owner_patched_by_every_test(owner, related_candidates) {
        return None;
    }
    Some(PythonStaticLimit {
        kind: StaticLimitKind::PythonTransitiveReachUnresolved,
        evidence: format!(
            "static_limit python_transitive_reach_unresolved: related tests reach `{}` only through its callers ({shown})",
            owner.name
        ),
        missing: format!(
            "Static limit `python_transitive_reach_unresolved`: No test calls `{}` directly, but `{}` uses `{}`, whose code leads to it. ripr cannot tell whether that test would notice this change. Check its assertions, or call `{}` directly in a test with an exact-value assertion.",
            owner.name,
            running
                .candidate
                .test
                .file
                .display()
                .to_string()
                .replace('\\', "/"),
            running.caller,
            owner.name
        ),
    })
}

/// [`reached_through_caller_limit`] for a function that no test relates to and
/// that other code of a test file uses: a helper of a base class, `setUp`
/// (#23080).
pub(super) fn reached_in_test_file_limit(owner: &PythonOwner) -> Option<PythonStaticLimit> {
    let reach = owner.test_file_reach.as_ref()?;
    let file = reach.file.display().to_string().replace('\\', "/");
    Some(PythonStaticLimit {
        kind: StaticLimitKind::PythonTransitiveReachUnresolved,
        evidence: format!(
            "static_limit python_transitive_reach_unresolved: `{file}` reaches `{}` only through `{}`",
            owner.name, reach.through
        ),
        missing: format!(
            "Static limit `python_transitive_reach_unresolved`: No test calls `{}` directly, but `{file}` uses `{}`, whose code leads to it. ripr cannot tell whether that test would notice this change. Check its assertions, or call `{}` directly in a test with an exact-value assertion.",
            owner.name, reach.through, owner.name
        ),
    })
}

/// The callers the related tests call, at most three by name; `None` when
/// there is none.
fn named_callers(helper_callers: &[HelperOwnerCallCandidate<'_>]) -> Option<String> {
    let mut callers: Vec<&str> = helper_callers
        .iter()
        .map(|helper| helper.caller.as_str())
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let shown = callers
        .iter()
        .take(3)
        .map(|caller| format!("`{caller}`"))
        .collect::<Vec<_>>()
        .join(", ");
    match callers.len().saturating_sub(3) {
        _ if callers.is_empty() => None,
        0 => Some(shown),
        more => Some(format!("{shown} and {more} more")),
    }
}

/// Whether `limit` is the caller-walk `python_transitive_reach_unresolved`
/// limit from [`caller_chain_cut_limit`]: a caller ripr did not follow may
/// lead a test to the owner, so its reach stage must read `unknown`, never
/// `no` (#19639). That function is the only producer of this kind as a
/// `PythonStaticLimit`; the same-class RIPR-SPEC-0201 route sets the kind on
/// the finding after classification and is not read here.
pub(super) fn is_caller_chain_cut_limit(limit: &PythonStaticLimit) -> bool {
    matches!(limit.kind, StaticLimitKind::PythonTransitiveReachUnresolved)
}

/// A helper no test reaches that a same-file function calls through a
/// decorator the adapter cannot read as running its function (#19076). Such a
/// decorator may call, replace or swallow the call, so a test of that caller
/// neither reaches nor misses the helper: the edit is unresolved, never
/// `no_static_path`. The walk climbs same-file bare-name callers (followable or
/// opaque) within the helper-caller depth, through opaque callers too
/// (#19678); a path that crosses an opaque edge names the limit at the first
/// caller on it, the decorated one or any caller above it, that some test
/// relates to. It never grants
/// reach, so an opaque decorator keeps its row empty and its verdict capped.
pub(super) fn opaque_decorated_caller_limit(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &[super::PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    if !related_candidates.is_empty()
        || owner.is_module_owner()
        || owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || owner.qualified_name != owner.name
    {
        return None;
    }
    // Each frontier entry carries the first opaque-decorated caller its path
    // crossed, if any (#19678): the walk continues upstream through that
    // caller, so `test -> entry -> opaque_worker -> leaf` names the limit too.
    let mut frontier: Vec<(&str, Option<&PythonOwner>)> = vec![(owner.name.as_str(), None)];
    let mut seen: Vec<&PythonOwner> = Vec::new();
    for _ in 0..MAX_HELPER_CALLER_DEPTH {
        let mut next: Vec<(&str, Option<&PythonOwner>)> = Vec::new();
        for caller in owners {
            if caller.is_module_owner()
                || caller.file != owner.file
                || caller.owner_kind != Some(OwnerKind::Function)
                || !caller.class_path.is_empty()
                || std::ptr::eq(caller, owner)
                || seen.iter().any(|known| std::ptr::eq(*known, caller))
            {
                continue;
            }
            // A followable edge keeps the path's crossing; an opaque edge
            // makes this caller the crossing unless the path already had one.
            // When several frontier entries match, any crossing wins over
            // none (#19780 review): the limit only abstains, so a crossed
            // path is never dropped for a clean one, and the first crossing
            // in frontier (file) order is kept.
            let mut matched = false;
            let mut crossed: Option<&PythonOwner> = None;
            for (name, earlier) in &frontier {
                let calls = caller.module_callees.iter().any(|callee| callee == name);
                let calls_opaquely = caller.opaque_callees.iter().any(|callee| callee == name);
                // The shadow check looks through every owner, so it runs only
                // for a caller that names the function (#11738).
                if !(calls || calls_opaquely)
                    || enclosing_function_shadows_bare_name(caller, name, owners)
                {
                    continue;
                }
                if calls {
                    matched = true;
                    crossed = crossed.or(*earlier);
                }
                if calls_opaquely {
                    matched = true;
                    crossed = crossed.or(Some(earlier.unwrap_or(caller)));
                }
            }
            if !matched {
                continue;
            }
            seen.push(caller);
            if let Some(decorated) = crossed
                && all_tests.iter().any(|test| {
                    related_test_relation(test, caller)
                        .is_some_and(|relation| relation.uses_oracle())
                })
            {
                return decorator_indirection_limit(owner, caller, decorated);
            }
            next.push((caller.name.as_str(), crossed));
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    None
}

/// The `decorator_indirection` limit for a test of `caller`, whose path to
/// `owner` crosses the opaque-decorated `decorated` (the caller itself, or a
/// function between them, #19678).
fn decorator_indirection_limit(
    owner: &PythonOwner,
    caller: &PythonOwner,
    decorated: &PythonOwner,
) -> Option<PythonStaticLimit> {
    let decorator = decorated.opaque_decorator.as_deref()?;
    if std::ptr::eq(caller, decorated) {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DecoratorIndirection,
            evidence: format!(
                "static_limit decorator_indirection: `{}` reaches `{}` through decorator `{decorator}`",
                caller.name, owner.name
            ),
            missing: format!(
                "Static limit `decorator_indirection`: `{}` reaches `{}` (directly or through same-file helpers) but is decorated with `{decorator}`, which the preview adapter cannot read as running the function unchanged; a test of `{}` may or may not reach this edit, so static evidence does not grade it as having no test path.",
                caller.name, owner.name, caller.name
            ),
        });
    }
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DecoratorIndirection,
        evidence: format!(
            "static_limit decorator_indirection: `{}` reaches `{}` through `{}`, decorated with `{decorator}`",
            caller.name, owner.name, decorated.name
        ),
        missing: format!(
            "Static limit `decorator_indirection`: `{}` reaches `{}` through `{}`, which is decorated with `{decorator}`; the preview adapter cannot read that decorator as running the function unchanged, so a test of `{}` may or may not reach this edit, and static evidence does not grade it as having no test path.",
            caller.name, owner.name, decorated.name, caller.name
        ),
    })
}

/// A changed helper whose caller walk stopped at a bound with a caller left
/// unfollowed, while no test relates to the helper or to any caller the walk
/// did follow (#18927). A test may call the unfollowed caller, so the edit is
/// read as unresolved: never `no_static_path`, and never credited with reach.
///
/// `chain_cut` is [`helper_caller_chain_cut`] for the owner, computed by the
/// caller only when no test relates to it. `method_caller` is
/// `unfollowed_method_caller` for the owner, read only when `chain_cut` holds.
///
/// [`helper_caller_chain_cut`]: super::related_tests::helper_caller_chain_cut
pub(super) fn caller_chain_cut_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    chain_cut: bool,
    method_caller: Option<&str>,
) -> Option<PythonStaticLimit> {
    if !related_candidates.is_empty() || !chain_cut {
        return None;
    }
    // #19633: a method is on a path to the owner through a typed receiver's
    // attribute. The parse shows that path and ripr does not walk a method's
    // callers, so this is no bound and names the method.
    if let Some(method) = method_caller {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::PythonTransitiveReachUnresolved,
            evidence: format!(
                "static_limit python_transitive_reach_unresolved: a path to `{}` through an attribute of a typed receiver runs through the method `{method}`, and ripr does not follow the callers of a method",
                owner.name
            ),
            missing: format!(
                "Static limit `python_transitive_reach_unresolved`: ripr related no test to `{}` or to any caller it followed, but a path to it through an attribute of a typed receiver runs through the method `{method}`, and ripr does not follow the callers of a method; a test may reach it through `{method}`, so ripr does not read this edit as having no test path.",
                owner.name
            ),
        });
    }
    Some(PythonStaticLimit {
        kind: StaticLimitKind::PythonTransitiveReachUnresolved,
        evidence: format!(
            "static_limit python_transitive_reach_unresolved: the callers of `{}` go further than ripr follows ({MAX_HELPER_CALLER_DEPTH} calls deep, {MAX_HELPER_CALLERS} callers)",
            owner.name
        ),
        missing: format!(
            "Static limit `python_transitive_reach_unresolved`: ripr related no test to `{}` or to any caller it followed, but its chain of callers goes further than ripr follows ({MAX_HELPER_CALLER_DEPTH} calls deep, {MAX_HELPER_CALLERS} callers); a test may reach it through a caller past that bound, so ripr does not read this edit as having no test path.",
            owner.name
        ),
    })
}

/// An owner no test relates to, while a test file uses something whose code
/// leads to it (#21456, `caller_reach.rs`). Which calls run is not followed, so
/// the edit is read as unresolved, and no relation, oracle or credit follows.
pub(super) fn caller_reach_limit(
    owner: &PythonOwner,
    reach: &super::caller_reach::CallerReach,
) -> PythonStaticLimit {
    let test = super::source_utils::normalized_path(&reach.test_file);
    // #23809: which method such a lookup runs is not known.
    let lookup = if reach.by_lookup {
        format!(
            " The way there runs through a `getattr(self, name)` call with a name worked out at run time, so ripr cannot tell either whether that call ever runs `{}`.",
            owner.qualified_name
        )
    } else {
        String::new()
    };
    // #21884: a class is named in one place and a method of it is called by
    // name in another, on an object nothing ties to the class.
    if let Some(apart) = &reach.apart {
        let (class, method, called_in) = (&apart.class, &apart.method, &apart.called_in);
        // The method is the owner, or its code leads there.
        let through = if owner.qualified_name == format!("{class}.{method}") {
            String::new()
        } else {
            format!(" the code of `{class}.{method}` leads to it, and")
        };
        return PythonStaticLimit {
            kind: StaticLimitKind::PythonTransitiveReachUnresolved,
            evidence: format!(
                "static_limit python_transitive_reach_unresolved: `{test}` uses `{}`, whose code leads to class `{class}`, and `{called_in}` calls a method named `{method}`",
                reach.caller
            ),
            missing: format!(
                "Static limit `python_transitive_reach_unresolved`: No test calls `{}` directly, but{through} `{test}` uses `{}`, whose code leads to class `{class}`, and `{called_in}` calls a method named `{method}` on some object. ripr cannot tell whether that object is an instance of `{class}`, or whether that test would notice this change.{lookup}",
                owner.qualified_name, reach.caller
            ),
        };
    }
    PythonStaticLimit {
        kind: StaticLimitKind::PythonTransitiveReachUnresolved,
        evidence: format!(
            "static_limit python_transitive_reach_unresolved: `{test}` uses `{}`, whose code leads to `{}`",
            reach.caller, owner.qualified_name
        ),
        missing: format!(
            "Static limit `python_transitive_reach_unresolved`: No test calls `{}` directly, but `{test}` uses `{}`, whose code leads to it. ripr cannot tell whether that test would notice this change.{lookup}",
            owner.qualified_name, reach.caller
        ),
    }
}

/// A definition a module-level `if` or `try` binds, where ripr cannot show it
/// is the one that runs (#20409). No test evidence is graded against it.
pub(super) fn conditional_definition_limit(owner: &PythonOwner) -> Option<PythonStaticLimit> {
    let reason = match &owner.conditional {
        ConditionalDefinition::Unestablished { name } => format!(
            "which definition of `{name}` runs is not established (another binding, a runtime condition or a rebind can replace it)"
        ),
        ConditionalDefinition::MayBeMissing { name } => format!(
            "`{name}` is defined only when its module-level `if` or `try` runs that far, and no test that would credit the edit is shown to fail when `{name}` is missing"
        ),
        _ => return None,
    };
    Some(PythonStaticLimit {
        kind: StaticLimitKind::UnsupportedSyntax,
        evidence: format!("static_limit unsupported_syntax: {reason}"),
        missing: format!(
            "Static limit `unsupported_syntax`: the changed line is in `{}`, and {reason}, so ripr does not grade a test against this edit.",
            owner.qualified_name
        ),
    })
}

/// Heuristic-only relations that cannot honestly grade a gap (#9421, #9423).
///
/// - A dunder method owner whose related tests all relate only through
///   `dunder_protocol`: the test builds an instance of the owner class and
///   Python runs the dunder through operator or `with` syntax, but syntax alone
///   cannot bind the protocol use to that instance, so the oracle is unread.
/// - A module-level statement (`<module>` owner: a constant, a decorator
///   argument, a conditional definition) related only by name proximity while a
///   test imports the module: importing runs the top-level statements, which
///   this adapter does not model, so a filename-stem link must not read as a gap.
///
/// Both abstain (`static_unknown`) instead of reporting `weakly_exposed`. The
/// guard needs related tests and no oracle-eligible relation, so a direct call
/// keeps its ordinary verdict.
pub(super) fn heuristic_only_relation_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonStaticLimit> {
    if related_candidates.is_empty()
        || related_candidates
            .iter()
            .any(|candidate| candidate.relation.uses_oracle())
    {
        return None;
    }
    if related_candidates
        .iter()
        .any(|candidate| candidate.relation == PythonRelationKind::UnreadCallArguments)
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: arguments to `{}` are not established before the call",
                owner.name
            ),
            missing: [
                crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.0,
                crate::domain::PYTHON_CALL_ARGUMENT_LIMIT.1,
            ]
            .join(" "),
        });
    }
    // A test that may not run (`skipif`, `xfail`) says nothing about how the
    // tests that do run reach the dunder (#21980).
    let mut running = related_candidates
        .iter()
        .filter(|candidate| super::test_activation::activation_control(candidate.test).is_none())
        .peekable();
    if let Some(class) = dunder_method_class(owner)
        && running.peek().is_some()
        && running.all(|candidate| candidate.relation == PythonRelationKind::DunderProtocol)
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::DynamicDispatch,
            evidence: format!(
                "static_limit dynamic_dispatch: dunder method `{}` is invoked implicitly by Python syntax on a constructed instance",
                owner.qualified_name
            ),
            missing: format!(
                "Static limit `dynamic_dispatch`: `{}` is a dunder method Python invokes through operator or `with` syntax; related tests build `{class}` instances, but the preview adapter does not bind the syntax to the instance or evaluate the assertion against the dunder's result, so it does not grade this edit as a gap.",
                owner.qualified_name
            ),
        });
    }
    // A test that reaches a function reading the changed table (#16975) is
    // reach evidence, so the name-proximity abstention does not apply.
    if owner.qualified_name == "<module>"
        && !related_candidates
            .iter()
            .any(|candidate| candidate.relation == PythonRelationKind::HelperOwnerCall)
        && related_candidates
            .iter()
            .any(|candidate| test_imports_owner_module(candidate.test, owner))
    {
        return Some(PythonStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: "static_limit missing_import_graph: module-level statement run at import time"
                .to_string(),
            missing: "Static limit `missing_import_graph`: the changed line is a module-level statement (a constant, decorator argument or conditional definition) that runs when a test imports the module; related tests are linked only by a name heuristic and the preview adapter does not follow top-level values into their use sites, so it does not grade this edit as a gap.".to_string(),
        });
    }
    None
}

/// An equality dunder (`__eq__`, `__ne__`) whose operator entries bind to the
/// owner but whose related tests credit no assertion (#9421).
///
/// An equality method's behavior turns on the operand's type as much as its
/// value: an `isinstance` guard, a `NotImplemented` fallback or an attribute
/// read on a foreign operand fails (or answers) by raising or by type, which a
/// weak `==` / `!=` read cannot tell from the edit. Grading that as a gap
/// would be a wrong actionable signal when the test does catch the edit
/// (`assert Money(1) != 1` against a removed type guard), so an uncredited
/// equality owner abstains. A credited assertion keeps its ordinary verdict.
pub(super) fn unpinned_equality_dunder_limit(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    credited: bool,
) -> Option<PythonStaticLimit> {
    if credited
        || !matches!(owner.name.as_str(), "__eq__" | "__ne__")
        || !related_candidates
            .iter()
            .any(|candidate| candidate.relation == PythonRelationKind::ProtocolEntryCall)
    {
        return None;
    }
    let class = dunder_method_class(owner)?;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: format!(
            "static_limit dynamic_dispatch: equality dunder `{}` is invoked through an operator and no assertion pins its result",
            owner.qualified_name
        ),
        missing: format!(
            "Static limit `dynamic_dispatch`: `{}` is an equality dunder Python invokes through `==` / `!=` on `{class}` instances; related tests compare instances, but a weak equality read does not establish whether an operand-type guard or fallback path is exercised, so it does not grade this edit as a gap.",
            owner.qualified_name
        ),
    })
}

#[cfg(test)]
pub(super) mod tests;
