//! Same-file test-side assertion helpers.
//!
//! Rust suites often move the call and the assertion into a helper and keep
//! each test to a list of cases:
//!
//! ```text
//! fn check(input: u32, expected: bool) { assert_eq!(gate(input), expected); }
//!
//! #[test]
//! fn boundary() { check(10, false); check(11, true); }
//! ```
//!
//! Without this pass the test body has no owner call and no assertion, so a
//! changed `gate` reads as reached only by name and never discriminated
//! (`reachable_unrevealed`), although mutating `gate` fails the test.
//!
//! This pass is the one authority that credits such helpers. It runs after
//! every role authority, so the helper's role is final, and it widens a
//! test's facts in one bounded direction:
//!
//! - the helper is a non-test function in the test's own file, its name is
//!   defined exactly once there, and it is a direct item of the same inline
//!   module as the test (or both sit at the file's top level). Eligible
//!   helpers are an evidence-role (`CfgTestModule`) function, or a
//!   top-level `Production` function in a crate-root integration-test
//!   target (`tests/<name>.rs` or `tests/<name>/main.rs` relative to the
//!   nearest owning manifest, including `crates/*/tests/…` and a package
//!   nested under `tests/` such as `tests/harness/tests/…`, #7125). A
//!   nested package (nearest manifest is not the workspace root) is
//!   credited only when Cargo's metadata inventory lists that autotest
//!   as a libtest-enabled workspace test target, so `[workspace] exclude`
//!   and `harness = false` cannot become test evidence. A declared
//!   `[[test]]` with `test = false` or unmet `required-features` is
//!   still a Cargo target, but `cargo test` skips it, so this producer
//!   refuses it when `ManifestInventory` establishes that skip from
//!   cargo metadata's `test` flag and default-feature
//!   `required-features` comparison (including
//!   `path = "tests/../tests/gate.rs"` spellings cargo normalizes).
//!   Unavailable metadata is not a skip, so ordinary autodiscovered
//!   `tests/<name>.rs` keep #7125 path-shape credit. This producer does
//!   not reclassify that
//!   `Production` helper; it copies the helper's calls and
//!   parser-backed `assert_eq!` oracles onto the calling test. A
//!   `Production` helper whose body has only `assert!`, `.contains()`,
//!   or other non-`assert_eq!` oracles is not credited, so a
//!   `tests/*.rs` helper cannot rewrite a named public-API limitation
//!   witness or a harness `.contains()` oracle. The one exception is
//!   reach-only credit (#19010, [`reach_only_credit`]): the receiver-method
//!   calls (`req.matches(v)`) inside the checked operands of a plain
//!   `assert!` / `assert_ne!` are lent together with that assertion
//!   capped to a weak relational check; the helper's free calls and every
//!   other oracle stay refused. A `Production`
//!   function in a production file, including a `src/tests/` module
//!   directory (#6979), a nested `tests/support/` file Cargo does not
//!   run, or a helper in `benches/` or `examples/` (including
//!   `examples/tests/`), is not credited. An undeclared `tests/*.rs`
//!   file that `autotests = false` leaves unbuilt is dropped before this
//!   producer (#6965); root-package autotest roots stay path-shape.
//!   Nested-package membership uses the existing Cargo metadata
//!   authority and fails closed when the probe is unavailable. A
//!   module item cannot coexist with a same-named `use` import and wins
//!   over a glob, so the call resolves to
//!   it. A helper in a sibling or parent module (`use super::*`), or nested
//!   in another fn's body, is not credited, and neither is any helper for a
//!   test whose body holds a `use` item or any `cfg`/`cfg_attr` attribute;
//! - the parsed test body calls it as a single-segment free function
//!   (`check(..)`, not `self.check(..)`, `path::check(..)`, or the text
//!   `check(` in a string or comment), outside any closure, `async`
//!   block or nested `fn` it may never run, and the test binds no name equal
//!   to it anywhere (parameter, `let`, `for`, `if let`, closure or match
//!   binding, or any named item such as `const`, `static`, nested `fn` or
//!   tuple `struct`);
//! - the helper has no `cfg`/`cfg_attr` attribute other than on a whole
//!   statement of its body (a disabled helper can stand beside a
//!   macro-defined real one; #17761: a gated statement's own calls and
//!   assertions are not credited, its ungated statements still are), it is not `async`
//!   and holds no closure or `async` block (an assertion there may never
//!   run), no `use` item in its body, no nested `fn` other than an inert one
//!   (#20607, [`nested_fns_are_inert`]), binds no name it also calls (a `let`
//!   closure over the owner's name), and does not share a line with the
//!   test;
//! - one hop: the helper's calls and parser-backed assertions are added
//!   with the helper's own line numbers (`assert_eq!` only when the helper
//!   is a `Production` integration-target item); the assertions of helpers
//!   the helper calls are not followed.
//!
//! - closure callback (#9981): a helper that eagerly invokes a closure
//!   parameter (`let got = f(); assert_eq!(got, want);`) is credited when the
//!   test passes, at that exact parameter position, a closure literal whose
//!   body makes a call that runs when the closure is invoked. The parameter
//!   must be an immutable plain identifier (no `mut` binding, no `&mut`
//!   borrow) bound nowhere else in the helper, and the
//!   invocation a direct statement of the helper's body block (`f();`, a
//!   tail `f()`, or `let PAT = f();`), reached unconditionally and in order
//!   (the test's helper call under the same rule): not under
//!   `if`/`match`/a loop, not after a `return`, `?`, `break`, `continue` or
//!   loop or unrecognized macro, not in a nested closure, macro argument or
//!   method chain. Only
//!   assertions that start after the invoking statement ends, compared by
//!   source position (a same-line assertion is identified by its parser macro
//!   site, never by text search) so two statements on one line are ordered,
//!   are copied.
//!   The parameter's own call is not added to the test. A helper that
//!   invokes two or more closure parameters earns no credit. Boxed or
//!   by-reference closures are not credited by this rule. A plain helper (one
//!   that invokes no parameter, so it never runs a closure or only forwards
//!   it) lends nothing to a test that passes any call-making closure literal
//!   to it, at any position (#9997): its assertions cannot be shown to
//!   observe what the closure called.
//!
//! - forwarded closure callback (#9981 forwarding residual): the one
//!   exception is a plain helper that hands exactly one closure parameter, as
//!   a bare argument of an eagerly reached statement call, to a same-file
//!   function of the same module whose own plain body eagerly invokes it
//!   (one hop, [`forwarded_callback_params`] + [`invoked_callback_params`]).
//!   The helper's assertions after the forwarding statement and the target's
//!   assertions after its invocation are credited. When the receiving call
//!   is anything else (tracing's `with_default(subscriber, fun)`), nothing is
//!   credited; if the helper still asserts after forwarding, a transient
//!   [`ForwardedCallbackLimit`] is recorded so the classifier can name that
//!   limit instead of reading the test as having no assertion.
//!
//! - opaque parameter calls (#9478): a helper that calls a parameter outside
//!   that eager grammar (inside a loop or an assertion, as bitflags'
//!   `case(value, &rows, TestFlags::contains)` does) is credited for a test
//!   that hands it no call-making closure (a function value, a plain value)
//!   when every name the helper both binds and calls is a plain parameter
//!   bound nowhere else (`mut` admitted, [`opaque_callable_param_names`]).
//!   Such a call runs whatever the test passed, and this pass names none of
//!   it: the parameter calls are not added to the test, and an assertion is
//!   copied only when it calls a function the helper names and every name
//!   the helper binds that it reads is an immutable, uncalled parameter of a
//!   type that cannot be written through, or a `for` binding over one
//!   ([`lendable_names`]). That is an allowlist: `assert_eq!(*expected,
//!   Flags::contains(&value, *input))` is copied; `let got = f(..)`,
//!   `s.push(f(..))` or any other store into a local keeps the assertion that
//!   reads it out. The function value itself stays unrelated; an owner
//!   reached only through it keeps its RIPR-SPEC-0240 reading.
//!
//! The credited calls sit outside the test's line span. Value resolution
//! reads only [`TestFact::body_calls`], because a helper call's arguments
//! name the helper's parameters, which the test's `let` bindings and case
//! rows do not bind. Relation and reach read every call.
//!
//! Anything else (cross-file helpers, ambiguous names, production callees,
//! the lexical fallback) contributes nothing, so a test only ever gains
//! evidence the helper body really contains.

use super::{FunctionFact, FunctionSourceRole, OracleFact, RustIndex, TestFact};
use crate::analysis::syntax::{
    ForwardedCallbackParam, InvokedCallbackParam, LendableNames, ModuleItemScopes,
    ModuleStaticsByFn, awaited_wherever_named, call_making_closure_positions,
    cfg_gated_statement_lines, closure_argument_positions, closure_argument_positions_many,
    forwarded_callback_params, invoked_callback_params, invoked_callback_params_many,
    lendable_names, macro_call_columns, module_item_scopes, module_statics_by_fn,
    opaque_callable_param_names, param_never_mentioned, parser_oracles_for_function,
    parser_oracles_for_functions_many, passes_call_making_closure, passes_call_making_closure_many,
};
use crate::analysis::workspace::{CargoHarnessVerdict, ManifestInventory};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(super) fn credit_same_file_assertion_helpers(index: &mut RustIndex) {
    // A run memo for at least this pass (#12947): a caller's run scope is
    // shared, and a caller without one (the review-stage workspace index)
    // still gets the prefetch below and drops its products when the pass
    // ends. Every product is pure in its key, so a scope changes no answer.
    let _pass_memo = crate::analysis::syntax::run_memo::enter();
    // Only files that hold a test can credit a helper, so only those are
    // parsed, and the parses run on the rayon pool: every indexed file was
    // parsed serially here before, which dominated warm diff-scoped checks.
    // A file is parsed only when one of its tests calls a candidate helper
    // that the parse-free conditions below already admit.
    let workspace_root = index
        .workspace_authority
        .as_ref()
        .map(|authority| authority.root.as_path());
    // One inventory for the whole pass: nested-package membership is
    // cargo metadata, and that probe must run at most once (#3634).
    let mut manifests = HelperGate::default();
    let mut names_by_file: BTreeMap<&PathBuf, BTreeMap<&str, Vec<&FunctionFact>>> = BTreeMap::new();
    let mut test_files: BTreeSet<&PathBuf> = BTreeSet::new();
    for test in index.tests().iter() {
        if test_files.contains(&test.file) {
            continue;
        }
        let Some(facts) = index.files().get(&test.file) else {
            continue;
        };
        let names = names_by_file.entry(&test.file).or_insert_with(|| {
            let mut names: BTreeMap<&str, Vec<&FunctionFact>> = BTreeMap::new();
            for function in facts.functions.iter() {
                names
                    .entry(function.name.as_str())
                    .or_default()
                    .push(function);
            }
            names
        });
        let candidate = test.calls.iter().any(|call| {
            matches!(
                names.get(call.name.as_str()).map(Vec::as_slice),
                Some([helper]) if is_assertion_helper(helper, workspace_root, &mut manifests)
                    && !test_shadows(test, &call.name)
                    && !spans_overlap(helper, test)
            )
        });
        if candidate {
            test_files.insert(&test.file);
        }
    }
    let files = index
        .files()
        .iter()
        .filter(|(file, facts)| !facts.used_lexical_fallback && test_files.contains(file))
        .collect::<Vec<_>>();
    // The parser producer stores each file's scopes in its facts, so a warm
    // index reads them from the file-fact cache; hand-built facts parse here.
    let parsed = files
        .par_iter()
        .filter_map(|(file, facts)| {
            let scopes = match &facts.item_scopes {
                Some(scopes) => Cow::Borrowed(scopes.as_ref()),
                None => Cow::Owned(module_item_scopes(&facts.source)?),
            };
            Some((*file, *facts, scopes))
        })
        .collect::<Vec<_>>();
    let mut helpers_by_file: BTreeMap<PathBuf, BTreeMap<String, Vec<&FunctionFact>>> =
        BTreeMap::new();
    let mut scopes_by_file: BTreeMap<PathBuf, Cow<'_, ModuleItemScopes>> = BTreeMap::new();
    for (file, facts, scopes) in parsed {
        scopes_by_file.insert(file.clone(), scopes);
        let names = helpers_by_file.entry(file.clone()).or_default();
        for function in facts.functions.iter() {
            names
                .entry(function.name.clone())
                .or_default()
                .push(function);
        }
    }

    let mut widened: BTreeMap<(PathBuf, usize, String), TestFact> = BTreeMap::new();
    let mut helper_oracles: BTreeMap<(PathBuf, usize, String), Option<Vec<OracleFact>>> =
        BTreeMap::new();
    let mut helper_callbacks: BTreeMap<
        (PathBuf, usize, String),
        Option<Vec<InvokedCallbackParam>>,
    > = BTreeMap::new();
    let mut helper_forwards: BTreeMap<
        (PathBuf, usize, String),
        Option<Vec<ForwardedCallbackParam>>,
    > = BTreeMap::new();
    // Per file, the statics each of its functions sees: one parse serves every
    // test that asks, and the run memo serves the run's later index builds.
    let mut module_statics: BTreeMap<PathBuf, Option<ModuleStaticsByFn>> = BTreeMap::new();
    let mut forwarded_limits: BTreeMap<(PathBuf, usize, String), ForwardedCallbackLimit> =
        BTreeMap::new();
    prefetch_helper_products(
        index,
        &helpers_by_file,
        &scopes_by_file,
        workspace_root,
        &mut manifests,
    );
    #[cfg(test)]
    let fold_parses_before = crate::analysis::syntax::nesting_parse_calls();
    for test in index.tests().iter() {
        let (Some(functions_by_name), Some(scopes)) = (
            helpers_by_file.get(&test.file),
            scopes_by_file.get(&test.file),
        ) else {
            continue;
        };
        let test_key = (test.start_line, test.name.clone());
        let Some(test_module) = admitted_test_module(scopes, &test_key) else {
            continue;
        };
        let mut credited: Option<TestFact> = None;
        let mut credited_helpers: Vec<&str> = Vec::new();
        let mut forwarded_limit: Option<ForwardedCallbackLimit> = None;
        for call in &test.calls {
            if credited_helpers.contains(&call.name.as_str()) {
                continue;
            }
            let Some((helper, helper_key)) = admitted_helper(
                functions_by_name,
                scopes,
                test,
                &test_key,
                test_module,
                &call.name,
                workspace_root,
                &mut manifests,
            ) else {
                continue;
            };
            // #9981: a helper that invokes a closure parameter is not
            // plain, but it is credited when this test passes a closure
            // literal at exactly such a parameter.
            let mut callback_names: Vec<String> = Vec::new();
            let mut first_callback_end = (0, 0);
            // #9981 forwarding: the closure runs inside this same-file
            // function, whose observing assertions are credited too; or the
            // receiving call is not one this pass can show runs it.
            let mut forward_target: Option<(&FunctionFact, InvokedCallbackParam)> = None;
            let mut unestablished_callee: Option<String> = None;
            let mut opaque_calls = false;
            if !helper_runs_plain_in(scopes, &helper_key, helper, test) {
                let invoked = helper_callbacks
                    .entry((test.file.clone(), helper.start_line, helper.name.clone()))
                    .or_insert_with(|| invoked_callback_params(&helper.body))
                    .as_deref()
                    .unwrap_or_default();
                // Exactly one invoked callback parameter: with two, an
                // assertion between or after the invocations cannot be tied
                // to the closure that holds the owner call.
                let positions = if invoked.len() != 1 {
                    None
                } else {
                    closure_argument_positions(&test.body, &call.name)
                };
                let reached = invoked
                    .iter()
                    .filter(|param| {
                        positions
                            .as_ref()
                            .is_some_and(|set| set.contains(&param.position))
                    })
                    .collect::<Vec<_>>();
                // Every invoked parameter is plain and singly bound, so all
                // may be both bound and called; only reached ones set the
                // earliest line.
                let names = invoked
                    .iter()
                    .map(|param| param.name.clone())
                    .collect::<Vec<_>>();
                if reached.is_empty() || !helper_body_is_plain(scopes, &helper_key, helper, &names)
                {
                    // #9478: the test hands this helper no call-making
                    // closure (a function value such as `T::contains`, a
                    // plain value), so each parameter call is opaque.
                    let Some(opaque) = opaque_parameter_calls(test, helper, scopes, &helper_key)
                    else {
                        continue;
                    };
                    callback_names = opaque;
                    opaque_calls = true;
                } else {
                    first_callback_end = reached
                        .iter()
                        .map(|param| (helper.start_line + param.end_line - 1, param.end_column))
                        .min()
                        .unwrap_or((usize::MAX, 0));
                    callback_names = names;
                }
            } else if passes_call_making_closure(&test.body, &call.name) {
                // #9997: a plain helper invokes no parameter, so a call-making
                // closure handed to it is never run or only forwarded, and its
                // assertions cannot observe what the closure called. The one
                // exception is the forwarded closure parameter (#9981):
                // credited when a same-file callee eagerly invokes it,
                // otherwise only named as a limitation below.
                //
                // Every call-making closure the test hands this helper sits at
                // one position, and one such call is reached. The forwarded
                // parameter at that position is the closure's; other
                // parameters the helper forwards bare (a span, a subscriber)
                // receive no call-making closure and are ordinary values.
                // #17761: the forwarding statement may be cfg-gated, so a
                // helper with any cfg attribute forwards nothing creditable.
                // #20539: an awaited `async` helper is admitted on the plain
                // reading alone, so it forwards nothing creditable either.
                if scopes.fns_with_cfg.contains(&helper_key)
                    || scopes.fns_with_deferred_code.contains(&helper_key)
                {
                    continue;
                }
                let Some(closure_position) = call_making_closure_positions(&test.body, &call.name)
                    .and_then(|positions| {
                        let mut positions = positions.into_iter();
                        match (positions.next(), positions.next()) {
                            (Some(position), None) => Some(position),
                            _ => None,
                        }
                    })
                else {
                    continue;
                };
                let forwarded = helper_forwards
                    .entry((test.file.clone(), helper.start_line, helper.name.clone()))
                    .or_insert_with(|| forwarded_callback_params(&helper.body))
                    .as_deref()
                    .unwrap_or_default();
                let Some(param) = forwarded
                    .iter()
                    .find(|param| param.position == closure_position)
                else {
                    continue;
                };
                let reached = closure_argument_positions(&test.body, &call.name)
                    .is_some_and(|positions| positions.contains(&param.position));
                if !reached {
                    continue;
                }
                first_callback_end = (helper.start_line + param.end_line - 1, param.end_column);
                callback_names = vec![param.name.clone()];
                let target = param.local_callee.as_deref().map(|callee| {
                    same_file_forward_target(
                        functions_by_name,
                        scopes,
                        &helper_key,
                        test_module,
                        test,
                        callee,
                        param.argument_position,
                        workspace_root,
                        &mut manifests,
                    )
                });
                match target {
                    Some(ForwardTarget::Invokes(target, invoked)) => {
                        forward_target = Some((target, invoked));
                    }
                    // The receiver never names its parameter, so it never
                    // runs the closure: as for a helper that never invokes
                    // it (#9997), nothing is credited and nothing is named.
                    Some(ForwardTarget::NeverRuns) => continue,
                    Some(ForwardTarget::Unestablished) | None => {
                        unestablished_callee = Some(param.callee.clone());
                    }
                }
            }
            // Parser-backed oracles only, as for ordinary tests: a
            // commented-out `assert_eq!` must not count.
            // One helper serves many tests, so its body is parsed once.
            let Some(assertions) = helper_oracles
                .entry((test.file.clone(), helper.start_line, helper.name.clone()))
                .or_insert_with(|| parser_oracles_for_function(&helper.body, helper.start_line))
                .clone()
            else {
                continue;
            };
            // The closure runs at the helper's first invocation (or when its
            // forwarding statement ends), so only an assertion at or after it
            // can observe what the closure did.
            let assertions = if callback_names.is_empty() {
                assertions
            } else if opaque_calls {
                // An allowlist, not a taint walk (#18633 review): a value a
                // parameter call produced can reach any local the helper
                // binds. An assertion is lent only when every name the helper
                // binds that it reads is an immutable, uncalled parameter (or
                // a `for` binding over one), and it calls a function the
                // helper names.
                let Some(names) = lendable_names(&helper.body, &callback_names) else {
                    continue;
                };
                let named: Vec<String> = helper
                    .calls
                    .iter()
                    .filter(|call| !callback_names.contains(&call.name))
                    .map(|call| call.name.clone())
                    .collect();
                let visible_statics = index.files().get(&test.file).and_then(|facts| {
                    module_statics
                        .entry(test.file.clone())
                        .or_insert_with(|| module_statics_by_fn(&facts.source))
                        .as_ref()?
                        .visible_to(helper.start_line, &helper.name)
                });
                assertions
                    .into_iter()
                    .filter(|assertion| {
                        let Some(statics) = visible_statics else {
                            return false;
                        };
                        reads_only_lendable(&assertion.text, &names)
                            && !reads_visible_module_static(&assertion.text, statics)
                            && calls_any(&assertion.text, &named)
                    })
                    .collect::<Vec<_>>()
            } else {
                assertions
                    .into_iter()
                    .filter(|assertion| starts_after(helper, assertion, first_callback_end))
                    .collect::<Vec<_>>()
            };
            // #19010: a `Production` helper whose assertions are not
            // `assert_eq!` lends nothing above; reach-only credit is the
            // narrow exception, decided before the assertions are consumed.
            let reach_only = (callback_names.is_empty()
                && forward_target.is_none()
                && !assertions.iter().any(is_assert_eq_oracle))
            .then(|| reach_only_credit(helper, &assertions))
            .flatten();
            let mut assertions = role_admitted_assertions(helper, assertions);
            let helper_gated = cfg_gated_lines(scopes, &helper_key, helper);
            assertions.retain(|assertion| {
                !on_gated_line(&helper_gated, assertion.line)
                    && !checks_nested_fn(helper, assertion)
            });
            let mut reach_only_calls: Option<Vec<super::CallFact>> = None;
            if assertions.is_empty()
                && let Some((mut capped, mut receiver_calls)) = reach_only
            {
                // A cfg-gated line lends nothing on this route either.
                capped.retain(|assertion| {
                    !on_gated_line(&helper_gated, assertion.line)
                        && !checks_nested_fn(helper, assertion)
                });
                receiver_calls.retain(|call| !on_gated_line(&helper_gated, call.line));
                if !capped.is_empty() && !receiver_calls.is_empty() {
                    assertions = capped;
                    reach_only_calls = Some(receiver_calls);
                }
            }
            if let Some(callee) = unestablished_callee {
                // #9981: the helper asserts after forwarding the closure, but
                // whether the receiving call runs it is not established. No
                // credit; the classifier names this limit instead of reading
                // the test as having no assertion.
                if !assertions.is_empty() && forwarded_limit.is_none() {
                    forwarded_limit = Some(ForwardedCallbackLimit {
                        helper: helper.name.clone(),
                        callee,
                    });
                }
                continue;
            }
            // The forwarded closure runs at the target's invocation, so the
            // target's own assertions after it observe it as well (one hop).
            let mut target_calls: Vec<super::CallFact> = Vec::new();
            if let Some((target, invoked)) = &forward_target {
                let Some(target_assertions) = helper_oracles
                    .entry((test.file.clone(), target.start_line, target.name.clone()))
                    .or_insert_with(|| parser_oracles_for_function(&target.body, target.start_line))
                    .clone()
                else {
                    continue;
                };
                let end = (target.start_line + invoked.end_line - 1, invoked.end_column);
                let observing = target_assertions
                    .into_iter()
                    .filter(|assertion| starts_after(target, assertion, end))
                    .collect::<Vec<_>>();
                let target_gated =
                    cfg_gated_lines(scopes, &(target.start_line, target.name.clone()), target);
                assertions.extend(
                    role_admitted_assertions(target, observing)
                        .into_iter()
                        .filter(|assertion| !on_gated_line(&target_gated, assertion.line)),
                );
                target_calls = target
                    .calls
                    .iter()
                    .filter(|call| !on_gated_line(&target_gated, call.line))
                    .filter(|call| call.name != invoked.name)
                    .cloned()
                    .collect();
            }
            if assertions.is_empty() {
                continue;
            }
            credited_helpers.push(&helper.name);
            // Idempotent credit (#8547): a helper fact already on the test
            // must not be appended again. The helper's calls sit on the
            // helper's lines, outside the test's span, so an exact fact
            // already present can only be this credit.
            let credited = credited.get_or_insert_with(|| test.clone());
            let lent_calls: Vec<super::CallFact> = match reach_only_calls {
                Some(receiver_calls) => receiver_calls,
                None => helper
                    .calls
                    .iter()
                    .filter(|call| !on_gated_line(&helper_gated, call.line))
                    .cloned()
                    .collect(),
            };
            for call in lent_calls.into_iter().chain(target_calls) {
                // The callback parameter's own call names no function, and a
                // nested `fn` is the helper's own (#20607).
                if callback_names.contains(&call.name) || names_nested_fn(helper, &call) {
                    continue;
                }
                if !credited.calls.contains(&call) {
                    credited.calls.push(call);
                }
            }
            for assertion in assertions {
                if !credited.assertions.contains(&assertion) {
                    credited.assertions.push(assertion);
                }
            }
        }
        if let Some(credited) = credited
            && !credited_helpers.is_empty()
        {
            widened.insert(
                (test.file.clone(), test.start_line, test.name.clone()),
                credited,
            );
        } else if let Some(limit) = forwarded_limit {
            // A test some helper did credit has an assertion; the limit
            // describes only a test left with none from this pass.
            forwarded_limits.insert(
                (test.file.clone(), test.start_line, test.name.clone()),
                limit,
            );
        }
    }
    #[cfg(test)]
    LAST_FOLD_PARSES.with(|parses| {
        parses
            .set(crate::analysis::syntax::nesting_parse_calls().saturating_sub(fold_parses_before));
    });
    // Rebuilt whole on every run of this pass (fresh and cached indexes).
    index.forwarded_callback_limits = forwarded_limits;
    if widened.is_empty() {
        return;
    }

    // One write per stored record reaches both the flat and per-file views.
    index.for_each_test_mut(|test| {
        if let Some(credited) =
            widened.get(&(test.file.clone(), test.start_line, test.name.clone()))
        {
            *test = credited.clone();
        }
    });
}

/// The module of a test this pass may credit at all: a `use` in the test
/// body may import a same-named function over the module's helper, and a cfg
/// attribute in the test may disable the call being credited.
fn admitted_test_module<'s>(
    scopes: &'s ModuleItemScopes,
    test_key: &(usize, String),
) -> Option<&'s Option<(usize, usize)>> {
    if scopes.fns_with_local_use.contains(test_key) || scopes.fns_with_cfg.contains(test_key) {
        return None;
    }
    scopes.item_fns.get(test_key)
}

/// The one same-file assertion helper `name` reaches from `test`, with its
/// scope key, when the parse-free gate admits it: an item of the test's own
/// module that the test calls directly, never shadows or binds, and whose
/// span stays clear of the test's. The serial fold and its prefetch both ask
/// this, so the prefetch warms products only for helper calls the fold
/// admits, and asks the gate only about helpers the fold asks about too.
#[allow(
    clippy::too_many_arguments,
    reason = "the direct-helper gate's resolution inputs, shared by the fold and its prefetch"
)]
fn admitted_helper<'facts>(
    functions_by_name: &BTreeMap<String, Vec<&'facts FunctionFact>>,
    scopes: &ModuleItemScopes,
    test: &TestFact,
    test_key: &(usize, String),
    test_module: &Option<(usize, usize)>,
    name: &str,
    workspace_root: Option<&Path>,
    manifests: &mut HelperGate,
) -> Option<(&'facts FunctionFact, (usize, String))> {
    let helper = unique_assertion_helper(functions_by_name, name, workspace_root, manifests)?;
    let helper_key = (helper.start_line, helper.name.clone());
    if scopes.item_fns.get(&helper_key) != Some(test_module)
        || !calls_directly(scopes, test_key, name)
        || test_shadows(test, name)
        || scopes
            .bound_names
            .get(test_key)
            .is_none_or(|bound| bound.contains(name))
        || spans_overlap(helper, test)
    {
        return None;
    }
    Some((helper, helper_key))
}

/// Warms the run memo with the pure syntax products the serial credit fold
/// asks for (#12947): each is a parse of a test or helper body, and the fold
/// asked for them one at a time on the analysis thread. The fold still owns
/// every decision and reads each product through its ordinary memoized call;
/// this only computes the scope's misses ahead of it on the rayon pool, so
/// the credit is the same with or without it.
///
/// It warms only what the fold reads on its common paths: the #9997 closure
/// check for each admitted plain helper call; for a helper that invokes a
/// parameter, its invoked parameters and, when exactly one, the test's
/// closure positions; and the parser oracles of each helper the fold can
/// then reach. Forwarding targets stay with the fold. The pass always holds a
/// scope; the check stays so a product is never computed with nowhere to
/// keep it. A pool worker would compute the batch serially, so it skips the
/// warm-up.
fn prefetch_helper_products(
    index: &RustIndex,
    helpers_by_file: &BTreeMap<PathBuf, BTreeMap<String, Vec<&FunctionFact>>>,
    scopes_by_file: &BTreeMap<PathBuf, Cow<'_, ModuleItemScopes>>,
    workspace_root: Option<&Path>,
    manifests: &mut HelperGate,
) {
    if !crate::analysis::syntax::run_memo::active() || rayon::current_thread_index().is_some() {
        return;
    }
    #[cfg(test)]
    if PREFETCH_DISABLED.with(std::cell::Cell::get) {
        return;
    }
    #[cfg(test)]
    PREFETCH_RUNS.with(|runs| runs.set(runs.get() + 1));
    // (test body, helper name) for admitted plain helpers, and for helpers
    // that invoke a parameter; each such helper's body once.
    let mut plain_calls: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut plain_helpers: BTreeSet<(&str, usize)> = BTreeSet::new();
    let mut callback_calls: BTreeSet<(&str, &str, &str, usize)> = BTreeSet::new();
    for test in index.tests().iter() {
        let (Some(functions_by_name), Some(scopes)) = (
            helpers_by_file.get(&test.file),
            scopes_by_file.get(&test.file),
        ) else {
            continue;
        };
        let test_key = (test.start_line, test.name.clone());
        let Some(test_module) = admitted_test_module(scopes, &test_key) else {
            continue;
        };
        for call in &test.calls {
            let Some((helper, helper_key)) = admitted_helper(
                functions_by_name,
                scopes,
                test,
                &test_key,
                test_module,
                &call.name,
                workspace_root,
                manifests,
            ) else {
                continue;
            };
            if helper_runs_plain_in(scopes, &helper_key, helper, test) {
                plain_calls.insert((test.body.as_str(), call.name.as_str()));
                plain_helpers.insert((helper.body.as_str(), helper.start_line));
            } else {
                callback_calls.insert((
                    test.body.as_str(),
                    call.name.as_str(),
                    helper.body.as_str(),
                    helper.start_line,
                ));
            }
        }
    }
    let plain_calls = plain_calls.into_iter().collect::<Vec<_>>();
    passes_call_making_closure_many(&plain_calls);
    let callback_helpers = callback_calls
        .iter()
        .map(|(_, _, body, _)| *body)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let invoked = callback_helpers
        .iter()
        .copied()
        .zip(invoked_callback_params_many(&callback_helpers))
        .collect::<BTreeMap<_, _>>();
    // The fold reads closure positions only for a helper with exactly one
    // invoked parameter, and that helper's oracles only after them.
    let mut positions_calls: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut oracle_helpers = plain_helpers;
    for (test_body, name, helper_body, start_line) in &callback_calls {
        if invoked
            .get(helper_body)
            .and_then(Option::as_deref)
            .is_some_and(|params| params.len() == 1)
        {
            positions_calls.insert((test_body, name));
            oracle_helpers.insert((helper_body, *start_line));
        }
    }
    closure_argument_positions_many(&positions_calls.into_iter().collect::<Vec<_>>());
    parser_oracles_for_functions_many(&oracle_helpers.into_iter().collect::<Vec<_>>());
}

#[cfg(test)]
thread_local! {
    /// Prefetch passes that warmed the memo on this thread.
    static PREFETCH_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Clean parses the serial fold itself made on this thread in the last
    /// pass, the prefetch excluded.
    static LAST_FOLD_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Set by [`with_fold_alone`]: the fold alone, the equivalence oracle.
    static PREFETCH_DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Clean parses the serial fold made on this thread in the last pass.
#[cfg(test)]
pub(crate) fn last_fold_parses() -> usize {
    LAST_FOLD_PARSES.with(std::cell::Cell::get)
}

/// `work` with the prefetch skipped on this thread, so a test can compare
/// the fold alone against the prefetched fold.
#[cfg(test)]
pub(crate) fn with_fold_alone<T>(work: impl FnOnce() -> T) -> T {
    let previous = PREFETCH_DISABLED.with(|disabled| disabled.replace(true));
    let result = work();
    PREFETCH_DISABLED.with(|disabled| disabled.set(previous));
    result
}

/// Helper-credit prefetch passes that ran on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_prefetch_runs() -> usize {
    PREFETCH_RUNS.with(|runs| runs.replace(0))
}

/// A test whose same-file helper asserts after forwarding the test's closure
/// to a call this pass cannot show runs it (#9981). Not oracle credit: the
/// classifier reads it only to replace a false "has no assertion" miss with
/// a named analyzer limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForwardedCallbackLimit {
    /// The helper the test calls.
    pub(crate) helper: String,
    /// The receiving callee as written in the helper (`with_default`).
    pub(crate) callee: String,
}

/// #7125 Production integration helpers are the check-helper cell: copy
/// `assert_eq!` only. `assert!` / `.contains()` in `tests/*.rs` must not
/// rewrite RIPR-SPEC-0114's last established edge or RIPR-SPEC-0155 harness
/// oracles. CfgTestModule keeps every parser-backed oracle (#6482 remaining
/// cells).
fn role_admitted_assertions(
    function: &FunctionFact,
    assertions: Vec<OracleFact>,
) -> Vec<OracleFact> {
    match function.source_role {
        FunctionSourceRole::Production => {
            assertions.into_iter().filter(is_assert_eq_oracle).collect()
        }
        _ => assertions,
    }
}

/// #19010: the reach-only credit of a `Production` integration-target helper
/// whose assertions are plain `assert!` forms, the idiom
/// `fn assert_match(req: &Req, v: u32) { assert!(req.matches(v)) }`.
///
/// Copying such an assertion whole stays refused ([`role_admitted_assertions`]):
/// a free-function owner call inside it would rewrite a named public-API
/// limitation witness. What a method-receiver call carries is different: the
/// relation stage types the receiver from the helper's own body, so the call
/// can relate the test only by entity identity, and the assertion line is the
/// only oracle that observes it. The credit is therefore:
///
/// - only the receiver-method calls (`recv.name(..)`, the name never a free
///   or path call on that line) that sit on the line of a plain `assert!`,
///   or `assert_ne!` of the helper and inside the operands it checks (its
///   condition or compared values, never a message argument), never the helper's other
///   calls (`assert!(gate(x))` lends nothing);
/// - those assertions, with any exact kind and strength capped to a weak
///   relational check, so a lent assertion never ranks above what the same
///   `assert!` reads as written in the test body (never `exposed` alone).
///
/// `None` when the helper is not an integration-target `Production` item, or
/// holds no such receiver call, so every earlier refusal is unchanged.
fn reach_only_credit(
    helper: &FunctionFact,
    assertions: &[OracleFact],
) -> Option<(Vec<OracleFact>, Vec<super::CallFact>)> {
    use crate::domain::{OracleKind, OracleStrength};
    if helper.source_role != FunctionSourceRole::Production {
        return None;
    }
    let plain: Vec<&OracleFact> = assertions
        .iter()
        .filter(|assertion| is_plain_assert_oracle(assertion))
        .collect();
    let calls: Vec<super::CallFact> = helper
        .calls
        .iter()
        .filter(|call| {
            only_receiver_call_mentions(&call.text, &call.name)
                && plain.iter().any(|assertion| {
                    let last = assertion.line + assertion.text.lines().count().saturating_sub(1);
                    (assertion.line..=last).contains(&call.line)
                        && plain_assert_checks_every_call(&assertion.text, &call.name)
                })
        })
        .cloned()
        .collect();
    if calls.is_empty() {
        return None;
    }
    let capped = plain
        .into_iter()
        .map(|assertion| {
            let mut capped = assertion.clone();
            if matches!(
                capped.kind,
                OracleKind::ExactValue
                    | OracleKind::ExactErrorVariant
                    | OracleKind::WholeObjectEquality
                    | OracleKind::Snapshot
            ) {
                capped.kind = OracleKind::RelationalCheck;
            }
            if matches!(
                capped.strength,
                OracleStrength::Strong | OracleStrength::Medium
            ) {
                capped.strength = OracleStrength::Weak;
            }
            capped
        })
        .collect();
    Some((capped, calls))
}

/// The masked operand text a plain `assert!` (its condition) or `assert_ne!`
/// (its two compared values) actually checks, without the message arguments.
/// `None` when the macro's argument list cannot be read, which lends nothing.
///
/// A lent call must sit here: `assert!(v > 0, "{}", req.matches(v))` only
/// formats the call into its message, and a statement sharing the assertion's
/// line is not observed by it either.
fn plain_assert_checked_operands(assertion_text: &str) -> Option<String> {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(assertion_text);
    let trimmed = masked.trim_start();
    let checked = if trimmed.starts_with("assert_ne!") {
        2usize
    } else if trimmed.starts_with("assert!") {
        1usize
    } else {
        return None;
    };
    let open = trimmed.find('!')? + 1;
    let rest = trimmed[open..].trim_start();
    let mut chars = rest.char_indices();
    let (_, opener) = chars.next()?;
    if !matches!(opener, '(' | '[' | '{') {
        return None;
    }
    let mut depth = 1usize;
    let mut operands = 0usize;
    for (at, ch) in chars {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return (operands + 1 >= checked).then(|| rest[1..at].to_string());
                }
            }
            ',' if depth == 1 => {
                operands += 1;
                if operands == checked {
                    return Some(rest[1..at].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the assertion's checked operands hold a method call `.name(` and
/// no such call sits anywhere else in the macro. Calls are told apart only by
/// name and line, so one `.name(` in the condition and another in the message
/// (`assert!(a.matches(v), "{}", b.matches(v))`, on one line or several)
/// lends nothing: the message call would ride on the checked one.
fn plain_assert_checks_every_call(assertion_text: &str, name: &str) -> bool {
    let Some(operands) = plain_assert_checked_operands(assertion_text) else {
        return false;
    };
    let checked = method_call_mentions(&operands, name);
    let masked = crate::analysis::language::mask_rust_comments_and_strings(assertion_text);
    checked > 0 && checked == method_call_mentions(&masked, name)
}

/// How many whole-word method calls `.name(` the masked text holds.
fn method_call_mentions(masked: &str, name: &str) -> usize {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            let before = masked[..*at].trim_end();
            let after = &masked[at + name.len()..];
            before.ends_with('.')
                && !after.chars().next().is_some_and(is_word)
                && after.trim_start().starts_with('(')
        })
        .count()
}

/// Whether every whole-word mention of `name` on `line` is a method call on
/// a plain identifier, `ident.name(` (at least one exists). A free call, path
/// call or bare mention anywhere on the line refuses, and so does a receiver
/// that is a field path (`a.b.name(`), a call result (`make().name(`) or an
/// index: the relation stage types only an identifier receiver.
fn only_receiver_call_mentions(line: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(line);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut mentions = 0usize;
    for (at, _) in masked.match_indices(name) {
        let before = &masked[..at];
        let after = &masked[at + name.len()..];
        if before.chars().next_back().is_some_and(is_word)
            || after.chars().next().is_some_and(is_word)
        {
            continue;
        }
        mentions += 1;
        let Some(receiver_end) = before
            .trim_end()
            .strip_suffix('.')
            .filter(|rest| !rest.ends_with('.'))
        else {
            return false;
        };
        let receiver_len = receiver_end
            .chars()
            .rev()
            .take_while(|ch| is_word(*ch))
            .map(char::len_utf8)
            .sum::<usize>();
        let receiver = &receiver_end[receiver_end.len() - receiver_len..];
        let head = &receiver_end[..receiver_end.len() - receiver_len];
        if receiver.is_empty()
            || receiver.starts_with(|ch: char| ch.is_ascii_digit())
            || head.trim_end().ends_with(['.', ':'])
            || !after.trim_start().starts_with('(')
        {
            return false;
        }
    }
    mentions > 0
}

/// A parser-backed `assert!` or `assert_ne!` macro oracle.
fn is_plain_assert_oracle(oracle: &OracleFact) -> bool {
    let text = oracle.text.trim_start();
    ["assert!", "assert_ne!"]
        .iter()
        .any(|name| text.starts_with(name))
}

/// What the same-file receiver of a forwarded closure does with it (#9981).
enum ForwardTarget<'facts> {
    /// Its plain body eagerly invokes the forwarded parameter.
    Invokes(&'facts FunctionFact, InvokedCallbackParam),
    /// Its body never names the parameter (`_`, or a name it never mentions),
    /// so the closure never runs.
    NeverRuns,
    /// Not resolved, or resolved but not shown to run it.
    Unestablished,
}

/// The same-file function a helper forwards its closure parameter to, with
/// the parameter it eagerly invokes, when that call can only reach it (#9981):
/// the callee name is defined once in the file, is an assertion-helper role
/// item of the test's own module, is neither the helper nor bound by the
/// helper, shares no line with the test, and its plain body eagerly invokes
/// exactly one parameter, the one at the forwarded argument position. One
/// hop: a callee that forwards again is not followed. A receiver that passes
/// every resolution check but never names the parameter at that position is
/// [`ForwardTarget::NeverRuns`].
#[allow(
    clippy::too_many_arguments,
    reason = "the same resolution inputs the direct-helper gate reads"
)]
fn same_file_forward_target<'facts>(
    functions_by_name: &BTreeMap<String, Vec<&'facts FunctionFact>>,
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
    test_module: &Option<(usize, usize)>,
    test: &TestFact,
    callee: &str,
    argument_position: usize,
    workspace_root: Option<&Path>,
    manifests: &mut HelperGate,
) -> ForwardTarget<'facts> {
    let Some(target) =
        unique_assertion_helper(functions_by_name, callee, workspace_root, manifests)
    else {
        return ForwardTarget::Unestablished;
    };
    let target_key = (target.start_line, target.name.clone());
    if target_key == *helper_key
        || target.name == test.name
        || scopes.item_fns.get(&target_key) != Some(test_module)
        || scopes
            .bound_names
            .get(helper_key)
            .is_none_or(|bound| bound.contains(callee))
        || spans_overlap(target, test)
    {
        return ForwardTarget::Unestablished;
    }
    if param_never_mentioned(&target.body, argument_position) == Some(true) {
        return ForwardTarget::NeverRuns;
    }
    let Some(invoked) = invoked_callback_params(&target.body) else {
        return ForwardTarget::Unestablished;
    };
    let [invoked] = invoked.as_slice() else {
        return ForwardTarget::Unestablished;
    };
    if invoked.position != argument_position
        || !helper_body_is_plain(
            scopes,
            &target_key,
            target,
            std::slice::from_ref(&invoked.name),
        )
    {
        return ForwardTarget::Unestablished;
    }
    ForwardTarget::Invokes(target, invoked.clone())
}

/// The pass's one manifest inventory plus the per-file answer for
/// production-role helpers.
#[derive(Default)]
struct HelperGate {
    manifests: ManifestInventory,
    production_files: BTreeMap<PathBuf, bool>,
}

/// The one same-file definition of `name`, when it is an evidence-only
/// helper. A second definition (a same-named test, production function or
/// helper in another module of the file) makes the call ambiguous.
fn unique_assertion_helper<'facts>(
    functions_by_name: &BTreeMap<String, Vec<&'facts FunctionFact>>,
    name: &str,
    workspace_root: Option<&Path>,
    manifests: &mut HelperGate,
) -> Option<&'facts FunctionFact> {
    match functions_by_name.get(name)?.as_slice() {
        [helper] if is_assertion_helper(helper, workspace_root, manifests) => Some(helper),
        _ => None,
    }
}

/// Parser-backed `assert_eq!` invocation, as RIPR-SPEC-0197 rule 7 names
/// the check-helper cell. Comments are already excluded by the parser
/// producer; a leading `assert_eq!` is the admitted shape.
fn is_assert_eq_oracle(oracle: &OracleFact) -> bool {
    oracle.text.trim_start().starts_with("assert_eq!")
}

/// Whether `helper` may lend its assertions to a same-file test.
///
/// `CfgTestModule` is the ordinary `#[cfg(test)]` helper. A `Production`
/// function in a crate-root integration-test target is the same
/// evidence-only shape for this producer (#7125): Cargo never treats
/// `tests/*.rs` as a production subject, but item role stays `Production`
/// because the helper is not inside a cfg-test module. Credit still
/// requires a parser-backed `assert_eq!` in the helper body. Executable
/// test roles and production files stay out, so a `src/` helper —
/// including `src/tests/` (#6979) — cannot become test evidence here.
fn is_assertion_helper(
    helper: &FunctionFact,
    workspace_root: Option<&Path>,
    gate: &mut HelperGate,
) -> bool {
    match helper.source_role {
        FunctionSourceRole::CfgTestModule => true,
        FunctionSourceRole::Production => {
            // The answer depends only on the helper's file (the workspace
            // root and inventory are fixed for the pass), and it walks the
            // filesystem for manifests, so decide it once per file.
            if let Some(&known) = gate.production_files.get(&helper.file) {
                return known;
            }
            let decided = is_crate_root_integration_test_file(
                &helper.file,
                workspace_root,
                &mut gate.manifests,
            );
            gate.production_files.insert(helper.file.clone(), decided);
            decided
        }
        _ => false,
    }
}

/// Cargo's default autotest roots are `tests/<name>.rs` and
/// `tests/<name>/main.rs` beside the owning package (including
/// `crates/demo/tests/…` and a member nested under `tests/`, such as
/// `tests/harness/tests/gate.rs`). Nested files such as
/// `tests/support/gate.rs` are not targets unless a root `mod`s them, and
/// this producer is same-file only, so they stay uncredited. `src/tests/`
/// is a module directory (#6979). `examples/tests/` and `benches/tests/`
/// are not package autotest roots. The shared `is_test_file` layout check
/// matches any `/tests/` component and is not reused here.
///
/// When a workspace root is known, the remaining path is taken from the
/// nearest `Cargo.toml` so a first repository `tests`/`src`/`examples`/
/// `benches` component cannot hide a nested member's genuine autotest
/// root. No manifest found (synthetic indexes) falls back to the
/// repository-relative first-`tests` shape. Finding a manifest whose
/// remaining path is not an autotest root stays refused: `tests/support/`
/// and `src/tests/` cannot become test evidence. Root-package
/// `tests/<name>.rs` stays path-shape; `autotests = false` leaving an
/// undeclared file unbuilt is owned by the analysis-pipeline drop
/// (#6965). A nested package (nearest manifest is not the workspace
/// root) additionally requires Cargo's metadata inventory to list the
/// path as a libtest-enabled workspace test target, so `[workspace]
/// exclude` and `harness = false` cannot become test evidence.
/// Root-package path-shape still refuses an established `HarnessDisabled`
/// target and an established metadata skip (`test = false` or unmet
/// `required-features`). Nested `NotDeclared` and `ManifestUnavailable`
/// fail closed (under-credit, never over-credit).
fn is_crate_root_integration_test_file(
    path: &Path,
    workspace_root: Option<&Path>,
    manifests: &mut ManifestInventory,
) -> bool {
    if let Some(root) = workspace_root
        && let Some((manifest_dir, relative)) = path_from_nearest_manifest(root, path)
    {
        if !is_package_autotest_root(&relative) {
            return false;
        }
        // Inventory-owned skip: cargo metadata's `test` flag and unmet
        // `required-features` under cargo defaults, including
        // `path = "tests/../tests/gate.rs"` spellings cargo normalizes.
        // Unavailable metadata is not a skip (#7125).
        if manifests.cargo_test_collection_skipped(root, path) {
            return false;
        }
        if manifest_dir == root {
            // Path-shape keeps #7125 credit when cargo metadata is
            // unavailable. An established `harness = false` target is not
            // libtest-collected, so its `#[test]` helper cannot become
            // evidence.
            return !matches!(
                manifests.verdict(root, path),
                CargoHarnessVerdict::HarnessDisabled
            );
        }
        return nested_package_autotest_is_workspace_member(root, path, manifests);
    }
    is_repository_relative_autotest_root(path)
}

/// Path components of `file` relative to the nearest `Cargo.toml` at or
/// above it, stopping at `workspace_root`. `None` when no manifest exists
/// in that walk, so callers can fall back to the repository-relative
/// layout check used by synthetic indexes.
fn path_from_nearest_manifest(
    workspace_root: &Path,
    file: &Path,
) -> Option<(PathBuf, Vec<String>)> {
    let full = if file.is_absolute() {
        file.to_path_buf()
    } else {
        workspace_root.join(file)
    };
    let mut dir = full.parent()?.to_path_buf();
    loop {
        if !dir.starts_with(workspace_root) {
            return None;
        }
        if crate::analysis::committed_source::is_file_at(&dir.join("Cargo.toml")) {
            let relative = path_components(full.strip_prefix(&dir).ok()?);
            return Some((dir, relative));
        }
        if dir == workspace_root {
            return None;
        }
        dir = dir.parent()?.to_path_buf();
    }
}

/// Nested-package autotest credit uses Cargo's own membership and
/// test-target inventory. Only `HarnessEnabled` means libtest collects
/// the file; `harness = false` keeps the target but never runs its
/// `#[test]` items, and `test = false` is not `HarnessEnabled`. Missing
/// or unprobeable inventory grants nothing.
fn nested_package_autotest_is_workspace_member(
    workspace_root: &Path,
    file: &Path,
    manifests: &mut ManifestInventory,
) -> bool {
    matches!(
        manifests.verdict(workspace_root, file),
        CargoHarnessVerdict::HarnessEnabled
    )
}

fn path_components(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .replace('\\', "/")
        .split('/')
        .filter(|component| !component.is_empty() && *component != ".")
        .map(str::to_string)
        .collect()
}

/// `tests/<name>.rs` or `tests/<name>/main.rs` relative to a package root.
fn is_package_autotest_root(components: &[String]) -> bool {
    match components {
        [tests, name] if tests == "tests" && name.ends_with(".rs") => true,
        [tests, _, main] if tests == "tests" && main == "main.rs" => true,
        _ => false,
    }
}

/// Fallback when no owning manifest is on disk: first `tests` component,
/// no earlier `src`/`examples`/`benches`, then `tests/<name>.rs` or
/// `tests/<name>/main.rs`. This still credits `crates/demo/tests/gate.rs`
/// in synthetic indexes and still refuses `src/tests/` and
/// `tests/harness/tests/gate.rs` (the nested member needs its manifest).
fn is_repository_relative_autotest_root(path: &Path) -> bool {
    let components = path_components(path);
    let Some(tests_at) = components.iter().position(|component| component == "tests") else {
        return false;
    };
    if components[..tests_at]
        .iter()
        .any(|component| matches!(component.as_str(), "src" | "examples" | "benches"))
    {
        return false;
    }
    is_package_autotest_root(&components[tests_at..])
}

/// A nested `fn` item or a binding with the helper's name means the call may
/// not reach the file-level helper. A pattern scope that ends before a call
/// of the name leaves that call to the helper.
fn test_shadows(test: &TestFact, name: &str) -> bool {
    test.nested_fn_names.iter().any(|nested| nested == name)
        || crate::analysis::extract::test_binds_every_call(test, name)
}

/// Whether the parsed test body calls `name` as a single-segment free
/// function: not a method, a path call, or text in a string or comment.
fn calls_directly(scopes: &ModuleItemScopes, test_key: &(usize, String), name: &str) -> bool {
    scopes
        .direct_calls
        .get(test_key)
        .is_some_and(|called| called.contains(name))
}

/// The absolute line spans of the statements a `cfg`/`cfg_attr` attribute
/// gates inside `helper` (#17761); empty when it has none. A gated statement
/// may not run, so its calls and assertions lend nothing to a test. Only
/// meaningful for a helper [`helper_body_is_plain`] admitted.
fn cfg_gated_lines(
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
    helper: &FunctionFact,
) -> Vec<(usize, usize)> {
    if !scopes.fns_with_cfg.contains(helper_key) {
        return Vec::new();
    }
    cfg_gated_statement_lines(&helper.body)
        .unwrap_or_default()
        .into_iter()
        .map(|(start, end)| (helper.start_line + start - 1, helper.start_line + end - 1))
        .collect()
}

/// Whether every `cfg`/`cfg_attr` attribute of a cfg-flagged `helper` sits
/// on a whole body statement (#17761). The stored body starts at the `fn`
/// keyword, so the helper's own outer attributes are read from its parsed
/// `attrs`; a helper gated itself (or with no gated statement explaining the
/// flag) stays refused.
fn cfg_is_statement_only(helper: &FunctionFact) -> bool {
    let own_cfg = helper.attrs.iter().any(|attribute| {
        let compact: String = attribute
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        compact.starts_with("#[cfg") || compact.starts_with("#![cfg")
    });
    !own_cfg && cfg_gated_statement_lines(&helper.body).is_some_and(|spans| !spans.is_empty())
}

fn on_gated_line(gated: &[(usize, usize)], line: usize) -> bool {
    gated
        .iter()
        .any(|(start, end)| (*start..=*end).contains(&line))
}

/// A helper whose assertion is the one that runs: no `cfg`/`cfg_attr`
/// attribute in it other than on a whole statement (#17761; a cfg-disabled
/// helper can stand beside a macro-defined real one, but a gated statement
/// only drops its own calls and assertions), not `async` and no closure or `async` block in
/// its body (their assertions may never run), no `use` item in its body, no
/// nested `fn` other than an inert one on the plain route (#20607), and no
/// name it binds (a `let` closure, a parameter) that it also calls,
/// since any of these can shadow the owner the credited call names.
///
/// `callbacks` names closure parameters the caller already proved are plain,
/// singly bound and invoked (#9981); only they may be both bound and called.
fn helper_body_is_plain(
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
    helper: &FunctionFact,
    callbacks: &[String],
) -> bool {
    // #17761: a gated statement is excused only on the plain route; with a
    // closure parameter the invoking or forwarding statement may be the
    // gated one, so the callback routes keep the whole-helper refusal.
    !scopes.fns_with_deferred_code.contains(helper_key)
        && helper_body_is_plain_when_run(scopes, helper_key, helper, callbacks)
}

/// [`helper_body_is_plain`] for the plain route of one `test`, which also
/// admits an `async fn` helper the test awaits wherever it names it
/// (#20539): the helper's future is polled to completion on the spot, so
/// its assertion runs as a plain helper's does. The callback routes keep
/// the refusal, since they order a closure invocation this reading does not.
fn helper_runs_plain_in(
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
    helper: &FunctionFact,
    test: &TestFact,
) -> bool {
    helper_body_is_plain_when_run(scopes, helper_key, helper, &[])
        && (!scopes.fns_with_deferred_code.contains(helper_key)
            || awaited_wherever_named(&test.body, &helper.body, &helper.name))
}

/// Every [`helper_body_is_plain`] condition except deferred code.
fn helper_body_is_plain_when_run(
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
    helper: &FunctionFact,
    callbacks: &[String],
) -> bool {
    (!scopes.fns_with_cfg.contains(helper_key)
        || (callbacks.is_empty() && cfg_is_statement_only(helper)))
        && !scopes.fns_with_local_use.contains(helper_key)
        && scopes.bound_names.get(helper_key).is_some_and(|bound| {
            // A nested `fn` is a bound name too; its calls are never lent.
            !helper.calls.iter().any(|call| {
                bound.contains(&call.name)
                    && !callbacks.contains(&call.name)
                    && !names_nested_fn(helper, call)
            })
        })
        // Last, because only this check parses the helper.
        && (helper.nested_fn_names.is_empty()
            || (callbacks.is_empty() && nested_fns_are_inert(helper)))
}

/// #9478: the helper's called parameters, when every name the helper both
/// binds and calls is a plain parameter and the test passes the helper no
/// call-making closure. Such a parameter call runs whatever function value or
/// non-calling closure the test handed over; this pass names none of them, so
/// the caller copies neither those calls nor the assertions that read them,
/// and lends the helper's other calls and assertions as for a plain helper.
/// A closure literal (or a binding of one) whose body makes a call is the
/// #9981 callback route's alone: its calls sit in the test body, and an
/// assertion after an invocation this pass cannot order could be credited to
/// them.
fn opaque_parameter_calls(
    test: &TestFact,
    helper: &FunctionFact,
    scopes: &ModuleItemScopes,
    helper_key: &(usize, String),
) -> Option<Vec<String>> {
    let bound = scopes.bound_names.get(helper_key)?;
    let mut called: Vec<String> = Vec::new();
    for call in helper.calls.iter() {
        if bound.contains(&call.name) && !called.contains(&call.name) {
            called.push(call.name.clone());
        }
    }
    if called.is_empty() || passes_call_making_closure(&test.body, &helper.name) {
        return None;
    }
    let params = opaque_callable_param_names(&helper.body)?;
    (called.iter().all(|name| params.contains(name))
        && helper_body_is_plain(scopes, helper_key, helper, &called))
    .then_some(called)
}

/// Whether `text`, with comments and strings masked, calls any of `names`:
/// the name as a whole identifier followed by `(`.
fn calls_any(text: &str, names: &[String]) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    identifier_spans(&masked).any(|(at, ident)| {
        names.iter().any(|name| name == ident)
            && masked[at + ident.len()..].trim_start().starts_with('(')
    })
}

/// Whether every identifier of `text` (comments and strings masked) that the
/// helper binds is one an assertion may read (#9478). Unbound identifiers are
/// paths, functions, constants, macro names and keywords.
fn reads_only_lendable(text: &str, names: &LendableNames) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    identifier_spans(&masked)
        .all(|(_, ident)| !names.bound.contains(ident) || names.readable.contains(ident))
}

/// Whether `text` names a module-visible `static` the helper did not bind
/// (#18658).
fn reads_visible_module_static(text: &str, statics: &BTreeSet<String>) -> bool {
    if statics.is_empty() {
        return false;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    identifier_spans(&masked).any(|(_, ident)| statics.contains(ident))
}

/// Whole identifiers of `text` with their byte offsets.
fn identifier_spans(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    for (at, ch) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (start, is_ident(ch)) {
            (None, true) => start = Some(at),
            (Some(from), false) => {
                let word = &text[from..at];
                if !word.starts_with(|first: char| first.is_ascii_digit()) {
                    spans.push((from, word));
                }
                start = None;
            }
            _ => {}
        }
    }
    spans.into_iter()
}

/// Whether `assertion` starts at or after `end`, the (line, byte column)
/// where the callback-invoking statement ends. A later line is after and an
/// earlier line is before; on the shared line the assertion's own text is
/// located in that line, and a text that cannot be located is not admitted.
fn starts_after(helper: &FunctionFact, assertion: &OracleFact, end: (usize, usize)) -> bool {
    if assertion.line != end.0 {
        return assertion.line > end.0;
    }
    // Same line: identify the assertion by its parser site, never by text
    // search (a comment or string can repeat the spelling). Exactly one macro
    // invocation on the line must carry the oracle's text.
    let spelling = assertion.text.trim().trim_end_matches(';').trim();
    let Some(sites) = macro_call_columns(&helper.body, assertion.line - helper.start_line + 1)
    else {
        return false;
    };
    let mut matching = sites.iter().filter(|(text, _)| text.trim() == spelling);
    match (matching.next(), matching.next()) {
        (Some((_, column)), None) => *column >= end.1,
        _ => false,
    }
}

/// Credited calls must sit outside the test's line span, which is what
/// [`TestFact::body_calls`] relies on; a helper sharing a line with the
/// test is not credited.
fn spans_overlap(helper: &FunctionFact, test: &TestFact) -> bool {
    helper.start_line <= test.end_line && test.start_line <= helper.end_line
}

mod assertion_macros;
mod nested_fn;
pub(super) use assertion_macros::credit_same_file_assertion_macros;
pub(crate) use assertion_macros::{
    expanded_assertion_view, imported_forwarding_calls, unread_bound_assertion_macro,
};
use nested_fn::{checks_nested_fn, names_nested_fn, nested_fns_are_inert};

#[cfg(test)]
mod tests;
