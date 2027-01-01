# Static Limits

Static limits explain what RIPR could not safely infer from syntax-first
evidence.

They are part of the evidence, not a separate verdict. A preview finding can
still point at a useful related test, assertion shape, or focused next action,
but the static limit must stay visible before anyone acts on that evidence.

## Where Static Limits Appear

Static limits can appear in:

- JSON findings as `static_limit_kind`;
- human and generated-CI summaries as static-limit text;
- VS Code diagnostics and hover/status text;
- agent packets and briefs when the selected finding carries the limit.

The stable `static_limit_kind` values are:

```text
dynamic_dispatch
metaprogramming
missing_import_graph
decorator_indirection
mocked_module
opaque_custom_assertion_helper
property_based_test
unresolved_pytest_fixture
unsupported_syntax
cross_language_oracle_visibility_unresolved
rust_transitive_reach_unresolved
rust_integration_public_api_path_unresolved
rust_trait_dispatch_unresolved
rust_macro_reach_unresolved
rust_macro_wrapped_test_call_unresolved
rust_macro_wrapped_assertion_unresolved
rust_value_propagation_unresolved
rust_field_match_selector_unresolved
rust_subprocess_binary_reach_unresolved
wrapper_error_binding_unresolved
python_transitive_reach_unresolved
rust_assertion_context_unresolved
rust_log_capture_unresolved
rust_receiver_state_unresolved
rust_panic_outcome_unresolved
rust_debug_assertion_profile_unresolved
rust_call_fact_budget
rust_framework_oracle_unresolved
rust_pinned_shape_unresolved
rust_implicit_call_unresolved
rust_indirect_owner_call_unresolved
rust_caller_loop_selector_unresolved
proof_harness_not_evaluated
rust_inherent_receiver_unestablished
typescript_workspace_discovery_truncated
typescript_workspace_read_limited
rust_future_never_polled
activation_boundary_input_unresolved
rust_gated_doctest_unread
rust_unowned_literal_reader_unresolved
test_activation_unresolved
rust_computed_arm_input
go_build_context_unresolved
go_module_graph_unresolved
go_interface_dispatch
go_function_value
go_cgo_boundary
go_assembly_or_linkname
go_concurrency_observer
go_dynamic_table_or_subtest
go_testmain_gate
go_excluded_by_context
go_transitive_helper_unresolved
go_custom_cmp_options
go_test_variant_ambiguous
go_test_runner_unavailable
```

When `static_limit_kind` is absent but stable static-limit text is present,
render the text as evidence. Do not parse that prose to invent a different
action.

## How To Read Each Kind

| Kind | Plain-language meaning | What to do with it |
| --- | --- | --- |
| `dynamic_dispatch` | The call target or behavior may be selected dynamically, such as computed member calls (`obj[name]` followed by invocation) or `getattr(obj, name)(...)`. | Treat the finding as advisory. Prefer a focused test that observes the concrete runtime target or result. |
| `metaprogramming` | The code shape may change behavior through a metaprogramming mechanism, such as proxies, metaclasses, generated attributes, or similar indirection. | Keep the limit visible. Do not assume the static owner or call path is the full runtime boundary. |
| `missing_import_graph` | The preview adapter did not resolve a full project import graph. | Check whether the related test and owner are the intended files before copying a packet or opening a test. |
| `decorator_indirection` | A Python decorator may change the callable boundary before the body runs. Simple route decorators such as `@api.post(...)` can still be route metadata when the changed body has a supported repair shape. `functools.lru_cache`, `functools.cache`, and `functools.cached_property` are not this limit when they bind from `functools`. | Treat owner/test evidence as syntax-first. Add a test around the decorated public behavior, not only the undecorated body. |
| `mocked_module` | A test replaces or mocks a module or symbol involved in the finding, such as `unittest.mock.patch(...)` or pytest `monkeypatch.setattr(...)`. | Read the mock as interaction evidence, not proof of the real dependency behavior. Keep repair routing blocked unless a separate non-mocked concrete oracle path exists. |
| `opaque_custom_assertion_helper` | A related Python test observes behavior through a custom assertion helper whose body is not inspected. | Keep the finding out of repair queues until a human or analyzer can confirm whether the helper already observes the changed discriminator. |
| `property_based_test` | A related Python test uses generated inputs, such as Hypothesis `@given(...)`, and syntax alone cannot prove which concrete examples run. | Do not assume the generated cases include the missing discriminator. Keep repair routing blocked unless that same related test also contains concrete strong oracle evidence. |
| `unresolved_pytest_fixture` | A related pytest test depends on fixture-sourced values that the preview adapter does not execute or resolve. | Do not assume the fixture supplies the missing discriminator or expected value. Keep repair routing blocked unless a separate concrete oracle path exists. |
| `unsupported_syntax` | The parser or preview adapter saw syntax outside the current preview contract. | Do not upgrade the finding into a stronger claim. Use the packet as a pointer for manual inspection. |
| `cross_language_oracle_visibility_unresolved` | The changed Rust seam is exposed across a language boundary, itself or as part of a library only another language can call, but RIPR cannot statically tell whether the external-language oracle discriminates the change. | Verify the external oracle directly. Do not convert the finding into a Rust repair packet from this label alone. |
| `rust_transitive_reach_unresolved` | A Rust test appears to call an entry point that may lead toward the changed owner through a transitive helper path RIPR does not fully trace. | Treat this as a named reach limitation on a `no_static_path` finding, or on a `weakly_exposed` one whose related tests only share the owner's file or a name token. Inspect the candidate path before adding or delegating repair work. |
| `rust_integration_public_api_path_unresolved` | An integration test appears to call crate public API, or a test helper that calls it, along a candidate path toward the changed owner. | Treat this as first-run evidence that RIPR saw the integration test but could not cross the public-API path. It is not a clean result or a reach claim. It also names a workspace facade crate whose root `pub use` of the owner's crate, normal dependency edge and manifest crate name are established and whose integration test names the facade and ties to the owner by a `facade::*` glob or by the owner's or its type's name (#9982); the re-export is not resolved, no item is matched beyond the owner's name, enclosing type or module in the `pub use`, and a private, nested, cfg-gated, macro or dev-only re-export never fires, and a method owner's `impl` must sit at the root of the type's own file. |
| `rust_trait_dispatch_unresolved` | The changed owner is a trait implementation method, or may run from one, that formatting, comparison, operators or generic calls can run without naming it, and a test uses the implementing type. RIPR does not trace trait dispatch. | Treat this as a named reach limitation on a repo seam that reads `opaque` instead of `ungripped` (#5492), and on a `ripr check` finding for an iterator or `Display` method whose type a test holds a value of (#21363), or for a method of another trait that code taking any value of the trait runs (#21495). It is not a reach claim: check by hand that a test runs the method and asserts on its result. |
| `rust_macro_reach_unresolved` | A Rust test appears to call an entry point whose path toward the changed owner stops at a same-repo macro invocation RIPR does not expand. | Inspect the macro path manually or improve macro-aware reach. Do not treat the macro mention as evidence that the test observes the change. |
| `rust_macro_wrapped_test_call_unresolved` | A Rust test directly invokes a same-repo macro whose definition mentions the changed owner, but RIPR does not expand that macro. | Treat this as first-run evidence that RIPR saw the test-body macro call but could not cross it. It is not a clean result, reach claim, or repair packet. |
| `rust_macro_wrapped_assertion_unresolved` | A Rust test reaches the changed owner, but the visible assertion-like custom macro is not classified as an oracle. | Treat this as first-run evidence that RIPR saw a candidate assertion macro but could not confirm its discriminator. It is not a clean result, oracle claim, or repair packet. |
| `rust_value_propagation_unresolved` | A changed Rust `let` binding uses a bounded `find`/`rfind` or `len_utf8` operation normalized through `map_or`, but syntax-first analysis cannot carry that value into a same-owner equality predicate. | Treat this as a named `static_unknown` analyzer limitation. Do not add a duplicate discriminator test or infer coverage, repair readiness, or a runtime result. |
| `rust_field_match_selector_unresolved` | A plain owner-parameter field selects a changed statement-free tail match. A directly calling test has a strong oracle, but the field value at that invocation and whether an assertion observes that invocation's return are unresolved (RIPR-SPEC-0229). | The finding keeps its class; the typed limitation withholds repair-gap projection. Inspect the existing call and assertion before adding a test. It is not a coverage or same-invocation claim. |
| `rust_subprocess_binary_reach_unresolved` | An integration test invokes a Cargo-built binary, but ripr does not yet map that executable back to the changed owner. | Treat this as a named limitation; the class does not change. Inspect the subprocess test and binary target manually; do not infer reach, receipt validity, coverage, or repair readiness. |
| `wrapper_error_binding_unresolved` | A wrapper error conversion (`callee(..).map_err(..)`) takes its error-variant identity from the converted callee, and RIPR cannot establish that the boxed conversion preserves that variant. | Keep the seam below `exposed`; verify the variant through the wrapper directly. This names the unresolved conversion binding, not a coverage or repair claim. |
| `python_transitive_reach_unresolved` | A Python test constructs or calls into the owner's class, and a bounded same-class method path may lead toward the changed method. Or a changed top-level function has callers further away than the caller walk follows (twelve calls deep, 64 callers), and no test relates to it or to a followed caller (#18927). Or a test reaches the function that encloses a nested function it never calls itself, so the test may run the closure that function returns or passes on as a callback (#17437). Or every related test reaches the changed function only through its callers, whose use of the changed value ripr does not evaluate (`static_unknown`; the evidence names the callers, #21313). | Treat this as a named `no_static_path` limitation (`static_unknown` for the caller-walk case: a test may call a caller past the bound). Inspect the candidate class/method path, or the function's callers, before adding or delegating repair work. It is not a related-test or coverage claim. A helper that only a dunder of its own class reaches through `self.` (`Cache.getsizeof` via `__setitem__`) reads `static_unknown` with `dynamic_dispatch` instead, but only when a test references the class through an import and uses that dunder's protocol syntax somewhere in its body (`cache[key] = value`, `len(cache)`, `with cache:`). The syntax is not tied to an instance of the class; that is accepted because the limit only withdraws a confident claim. Constructor and finalizer dunders (`__init__`, `__new__`, `__post_init__`, `__init_subclass__`, `__del__`) never start this reach, so a test that merely constructs the class stays `no_static_path` (#13776). |
| `rust_assertion_context_unresolved` | A related Rust test has an `assert_eq!`, but RIPR refused it for a limit of its own reading: the file did not parse or could not be placed, the test could not be identified, it carries a feature `cfg`, or a glob import or unresolved `#[macro_use]` may rebind the macro. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240). The "not credited" note names the refused assertion; check that it compares the changed value, and add a test only if none does. |
| `rust_log_capture_unresolved` | A changed `log::` record is checked by a related Rust test that installs a capturing logger (`log::set_logger` or `log::set_boxed_logger`, directly or through a same-file helper that returns the installed logger) before calling the owner and asserts exactly on a value read from the captured store, against a string literal that carries the record's static template text, but RIPR does not resolve the logger or match the format template against the asserted text. | The gap is withheld (`static_unknown`, #7133). Check that the assertion compares the changed record; add a test only if none does. |
| `rust_receiver_state_unresolved` | A related Rust test (not `#[ignore]`) calls a changed method that takes `&mut self` and returns nothing, as a statement of its own on a local, and a later exact assertion compares what that object holds, but RIPR does not follow the change through the object. A count or status (`map.len()`), a field the method does not name, a getter that reads only such fields, and a changed match arm keep their gap. | The gap is withheld (`static_unknown`, #22603). Undo the changed line and run the named test; add a test only if it still passes. |
| `rust_panic_outcome_unresolved` | A related Rust test with no assertion carries `#[should_panic]` (bare, `expected = ""`, or an `expected` message found in a literal argument of a panicking macro on or after the change; not `#[ignore]`), calls the owner directly, and the owner invokes a panicking macro on or after the changed line, but RIPR does not resolve whether the changed code decides the panic the test expects. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240). Check that the test's input reaches the changed check and that no earlier call can panic first; add a test only if either fails. |
| `rust_debug_assertion_profile_unresolved` | A related Rust test (not `#[ignore]`) calls the owner directly and pins its result with a bare `debug_assert_eq!` that the owner-return pin would credit as `assert_eq!`, which runs under the default test profile and is compiled out when tests run with `--release`; RIPR does not resolve which profile runs the tests. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240, #8051). If the tests may run with `--release`, use `assert_eq!` instead; otherwise the check is not compiled out under the default profile. A `std::`/`core::`-qualified `debug_assert_eq!` is not recognized and keeps its gap. |
| `rust_call_fact_budget` | A related Rust test has a source line with 256 distinct calls (the per-line call-fact budget), so more calls there may have been omitted and a no-assertion, no-helper or single-call claim over that test is not established. | A gap that depends on the test's calls is withheld (`static_unknown`); an already-unknown finding keeps its class and drops its call-derived absence lines and prescription. Saturation is read over every matched test before the eight-row render cap, and a saturated test's absence row misses read `observation_unconfirmed`. `repo-exposure-json` seams apply the same decision: a `no`/`weak` stage becomes `unknown`, missing boundary values are dropped, and the seam carries a `static_limitations[]` category `rust_call_fact_budget` with no repair command. An independent empty-slice assertion beside a saturated slice table stays `infection_unknown`, as it does without saturation (the literal-slice call is outside the eager table family); ripr does not credit it. Split the line so each statement is on its own line, or inspect the test directly; add a test only if none checks the change. |
| `rust_framework_oracle_unresolved` | A related Rust test checks the changed code through a test-framework idiom RIPR does not evaluate and the finding would otherwise read as a weak or unrevealed gap: a branch of an owner that reads `std::env::var`, in a directly calling test that calls `set_var` or `remove_var` of the same literal variable name and asserts an exact value; a mockall `.returning(|..|)` closure that reads a named argument, for a mocked method the changed line calls, in a test with an exact assertion; a non-empty `expect![[..]]` literal compared with `assert_debug_eq`; an insta snapshot macro (no inline `@` literal) on a changed struct field that no redaction names; a closure tail of a `&self` method pinned to a literal on a receiver a same-file test helper builds (`helper().total()` or `let x = helper(); x.total()`); a changed call on a `&mut dyn Trait` parameter whose test passes a struct-literal double (`&mut rec`) and compares one of its fields, when bounded recording transfer is not established (RIPR-SPEC-0240); or an `async` owner pinned to a literal through a single-argument executor helper of the test's own file that RIPR-SPEC-0197 does not verify as a poll-to-completion loop (`assert_eq!(block_on(add_tax(100)), 110)` with a hand-rolled `block_on` of another shape; a verified one credits, #9478). | The gap is withheld (`static_unknown`, RIPR-SPEC-0240). Check that the setup reaches the changed code and that the expectation differs between the old and new behavior; add a test only if either fails. |
| `rust_pinned_shape_unresolved` | A related Rust test (not `#[ignore]`, no `#[should_panic]`) calls the owner directly and pins its whole result with an exact `assert_eq!` whose other operand does not name the owner, but the changed code sits in a shape the owner-return pin does not read: a closure tail the call runs (a joined spawned thread that is not a whole-body, branch-free `std::thread::spawn(move || e).join().unwrap()`, a returned closure the test applies, an iterator chain collected by the owner or the test), a statement acting on the value the owner returns, the `else` exit of a `let ... else`, or the update of a zero-initialized loop accumulator the owner returns (`let mut sum = 0; for w in items { sum += w; } sum`) pinned on a bound input or against a computed expectation (RIPR-SPEC-0360). RIPR does not resolve whether the pinned input runs the changed code. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240, #9440). Check that the pinned input runs the changed closure, statement or exit and that the expected value differs between the old and new behavior; add a test only if either fails. A `RIPR-SPEC-0265` slice-parameter adaptor, an `Option` / `Result` combinator closure, an owner with another exit and a non-exact or ignored pin keep their gap. |
| `rust_implicit_call_unresolved` | A test names the self type of a changed trait-impl method that the language calls from syntax (an operator trait, `Drop`, an iterator trait, `Deref`, `Index`, `PartialOrd`), or calls a method of the same name on a receiver RIPR does not type (`dyn Trait`, a second impl), or uses an iterator or guard of the type that a function returned without naming it (#22116), the use is not provably unrelated to the impl (an operator on integers, a binding of another type or a discarded result is), the operator is not one RIPR can credit to the impl (a `Self` operand whose type it cannot establish, a reference or method-chain operand, a second impl of the trait for the type; a plain `a + b` over values built as the impl's type is credited when an assertion shares a token with the changed expression and stays withheld here when none does, #9567), and the finding would otherwise read as a weak or unrevealed gap because no test is seen calling the method by name. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240, #9441, #9540). Check that an assertion in the named test would fail if the method returned the wrong value; add a test only if none does. |
| `rust_caller_loop_selector_unresolved` | A changed integer match arm of a one-parameter owner is fed by a bounded `for` loop (literal or unique-const range that no other mention in the caller can shadow, at most 64 selectors) inside an `Iterator::next`, the arm's selector is in that range, and a related test collects the iterator directly and compares the whole collection in an `assert_eq!`, building it with a constructor defined once in the file that returns `Self` or the iterator type. The range is read with provenance; whether the loop runs for the test's input and whether the arm's value reaches the compared items are not established. | The gap is withheld (`static_unknown`, RIPR-SPEC-0240). Check that the collection differs between the old and new arm value; add a test only if it does not. |
| `rust_indirect_owner_call_unresolved` | A test reaches the changed Rust owner without a call RIPR can pair with its assertion: it passes the owner as a function value (`.map(owner)`, an untyped `let f = owner;` binding; a typed `fn` pointer binding is left to the typed function-pointer reading), the changed line is an item-position macro invocation that generates the owner (`def_add!(name, ..);`), or the owner call is the only argument of `block_on` (bare, path or method) or of a local helper whose signature mentions `Future` and that is not a verified poll-to-completion helper (#9478), or the owner is a trait-impl method that the test reaches only through a blanket `impl<T: Trait> Other for T` method whose body calls it on `self`, without spelling the owner (#6732). | The gap is withheld (`static_unknown`, RIPR-SPEC-0240, #9442, #9443). Check that the assertion's expected value differs between the old and new behavior; add a test only if it does not. A value mentioned only outside tests, a local named like the owner, a helper that takes no `Future` and a second executor argument keep the gap. |
| `proof_harness_not_evaluated` | A Rust function carrying `#[kani::proof]` or `#[kani::proof_for_contract]` (or the same path under `cfg_attr`) calls the changed owner, and no test path to the owner is established. A proof harness is verification source: it is not a test, its assertions are not oracle evidence, and it gains no credit. The class stays `no_static_path`; the next step names the harness and says ripr does not evaluate proofs. A changed harness with no changed production code yields this limitation on the run instead of production probes. Deleting a harness is not silent: a removed harness or other Kani verification item in an existing file is disclosed as `verification_only_change` (RIPR-SPEC-0373), except that deleting a whole file seeds no probe and does not yet carry that limitation (#12013). `check` also counts findings reached only by such a harness as `summary.proof_harness_only` (a subset of `no_static_path`, shown in the human summary and the MCP gap list), so "covered only by an unevaluated proof" reads apart from "no guard found"; the proof is still never test coverage, and this does not rank strong against vacuous harnesses (#12596). `cfg_attr(feature = "kani", kani::proof)` (string-literal predicate) is not recognized and stays production. Not a coverage or sufficiency claim (RIPR-SPEC-0367). |
| `rust_inherent_receiver_unestablished` | A related Rust test (not `#[ignore]`, with an assertion) calls the changed inherent method inside a standard assertion macro, and the receiver resolves to the owner's type if that macro is the standard one, but RIPR cannot verify the macro binding because target-root placement is unavailable: an unresolved `include!` (a build-script output) or `#[path]` somewhere in the workspace may compile any file into another crate, so which macro the test sees is not established. The finding would otherwise read as a weak or unrevealed gap. | The gap is withheld (`static_unknown`, RIPR-SPEC-0352). Nothing is credited: the test keeps `weak_token_substring` and no grip. Check that the assertion is the standard macro in the target that runs it and would fail if the method returned the wrong value; add a test only if none does. A wrong-type, message-only, shadowed or rebound receiver, and a refused macro while placement is available (a real source-level rebinding of `std`), keep their gap. |
| `typescript_workspace_discovery_truncated` | TypeScript workspace discovery stopped at its candidate-source cap (`RIPR_TS_MAX_WORKSPACE_FILES`, counting TypeScript/JavaScript source files) or its 5x total-entry backstop before the walk covered the workspace, so tests past the limit were never read. A finding that would say no test reaches the change is withheld as `static_unknown`; the next step is to raise the cap, which also raises the backstop (and the read budget if the run then reports one) or run from a narrower root. Findings with a related test, and workspaces that finish under the cap, are unchanged. This names an incomplete test universe, not a coverage claim. |
| `typescript_workspace_read_limited` | TypeScript workspace reads refused discovered source files under the per-file or aggregate byte cap, so a test or call path may be absent from the evidence index. An otherwise untyped `no_static_path` finding is withheld as `static_unknown`; observed findings and existing named limits are unchanged, and the run remains partial. | Raise `RIPR_TS_MAX_FILE_READ_BYTES` and/or `RIPR_TS_MAX_WORKSPACE_READ_BYTES`, or run from a narrower root, then check again. This limitation does not establish missing tests or coverage (RIPR-SPEC-0240, #11985). |
| `rust_future_never_polled` | Future created but never polled: every test that reaches the changed `async fn` is a plain synchronous `#[test]` whose every call of the owner builds a future and drops it (a bare statement, `std::mem::drop(..)` or a bare `drop(..)` with no user-defined `drop`, or a `let` bound to `_` or to a name never used again) with no `.await`, executor, runtime call or async test attribute, so the owner's body does not run in it. Reach reads `unknown`, and the gap is withheld (`static_unknown`, RIPR-SPEC-0240, #13702). | Await the call in an async test (for example `#[tokio::test]`) or drive it with an executor, and assert on its result. ripr does not choose a runtime, and repair does not start. An awaited call, `block_on(owner(..))`, an async test attribute, a future the test passes on, a closure whose tail expression is the call, a `use … as …` alias or `macro_rules!` naming the owner, a related test of any other relation, or a user-defined `drop` keeps today's reading; a closure whose body drops the call as a statement still drops it unpolled. |
| `activation_boundary_input_unresolved` | A changed Rust predicate boundary compares an operand that binds to no owner argument ripr can read from a test call: local, computed (`cents % 100 > 49`), iterator-derived or closure-derived. The repo seam's activate stage names it and PR guidance withholds the seam as `static_limitation` (#13892). On a `ripr check` finding it is attached only when the producer established that nothing in the workspace names the owner (`(unreferenced in workspace)`) and a test is related to it, so the finding stays `no_static_path` but is a named limit, not an agent `gaps=` row (#14951). The sub-case is the evidence record's repair route, not a separate kind. | Add a test that calls the owner with inputs on each side of the boundary and asserts on its exact result; ripr does not name those inputs because it cannot map the computed operand to them. A boundary whose operand is an owner parameter or a same-file constant keeps today's reading. |
| `rust_gated_doctest_unread` | A changed Rust function is compiled only under a cfg ripr cannot evaluate (its own or an enclosing `#[cfg(..)]`, such as anyhow's build-script `error_generic_member_access`), no indexed test is seen calling it, and a runnable fenced doc example in the same doctested library is kept out of the doctest admission by a gate on the same custom cfg name: a `#[cfg_attr(.., doc = "..")]` inside the fence (`#[cfg_attr(not(error_generic_member_access), doc = "..")]`) or an item `#[cfg(..)]` that requires the name on. Only custom names count, and the owner's gate must require the name on (every combinator above it a conjunction once negations are pushed inward, under an even number of `not(..)`); a doc-text `cfg_attr` counts only when the example runs just with the name on, and an example in a `#[cfg(test)]` module never counts; `feature`/target pairs and built-in names such as `unix` never match. The `reachable_unrevealed` gap is withheld as `static_unknown` (RIPR-SPEC-0240, #14935). A gate on an enclosing `mod` or `impl` of the example is not collected. | Check the doc examples and tests that run with that cfg on (a nightly-only example, say) for an assertion on the changed behavior; add a test only if none asserts on it. |
| `rust_unowned_literal_reader_unresolved` | A changed Rust line differs from its base side only inside string literals, sits outside every indexed function (a row of a `static` help table, a `const` array), every related test is related only by sharing its file or a name token, and no test assertion quotes a literal the change added. RIPR does not follow the text to the code that reads it, so a test that compares it (a golden file, rendered help output) is not seen. A `weakly_exposed` or `reachable_unrevealed` finding with reach `weak` is withheld as `static_unknown` (RIPR-SPEC-0240, #13843) and links none of those tests; nothing is credited. | Check whether a test compares the changed text; add one only if none does. A test whose assertion quotes the changed literal whole is related by `assertion_target_affinity` and keeps its own reading, as does a line whose code outside the literal changed. |
| `test_activation_unresolved` | The only related Python tests carry an activation or collection control: a skip or xfail mark (including an aliased mark), a `conftest.py` `collect_ignore` / `collect_ignore_glob` entry or collection hook, or an `addopts` marker or keyword selection. The control is on the test, not on the changed owner, so static evidence does not establish that the test runs and that a failing assertion fails verification. The finding stays `static_unknown` with no repair card (#19342). Until #19342 these controls were reported as `decorator_indirection`. | Add an independent test with no skip mark or collection control that asserts on the changed behavior, or check the activation condition so the related test runs where verification runs. A test that provably never runs is no evidence either way and does not raise this limit. |
| `rust_computed_arm_input` | A changed, unguarded Rust `match` arm whose scrutinee is computed inside the owner from a parameter, `self` or a local whose value derives from one (a tuple of `parse()` results, an iterator's `next()`) and not read directly from one, so ripr cannot tell statically which arm a test's inputs select; the arm's value reaches the owner's returned result (tail expression, `return` operand, a `let` binding later returned, or an arm body that is `return ..`); and a related test already calls the owner directly with an exact (`strong`) assertion on the owner call's own result (an `assert_eq!`/`assert_ne!` operand is the owner call itself, not `.len()` of it or a call that wraps it). The diff must not touch the owner from its first line through the `match` head (a changed match input or a changed binding before it keeps the ordinary gap). A local name that any site in the owner binds from something other than an input (`for i in 0..3`, a shadowing `let x = 3;`, a closure parameter) is not an input, and an arm that produces no value (a body holding `panic!`, `unreachable!`, `todo!`, `unimplemented!`, a call of `exit`/`abort`, `continue` or `break`) or a `match` inside a closure keeps its ordinary gap. The arm's pattern and guard must also be unchanged apart from binding names, or the arm must be new with no arm line removed from the owner; a narrowed or widened pattern, a changed literal or constructor, an unpairable removed arm and an unavailable base-side text keep the ordinary gap, since the discriminating input is then one that no longer takes the arm. The finding stays `weakly_exposed` with every proof leg unchanged; `verify=` stays refused; no repair packet is offered. The agent format prints no gap row and ends in `stop=` with one record naming the line and the pinning test (RIPR-SPEC-0229, #15320). | Make sure one exact assertion calls the owner with inputs that take the changed arm (add one if none does) and check that it fails on the base revision; further tests do not change this static result. A parameter or field scrutinee, a guarded arm, a removed arm, an owner with no input, a scrutinee built only from literals, constants or locals bound from them, an arm whose value does not reach the owner's result (for example one only pushed to a log), and an owner with no exact direct-call pin keep their ordinary reading. |
| `go_build_context_unresolved` | A constrained Go file has no configured build context, so ripr cannot determine whether the file participates. | Check the file's build tags and filename against the intended build context. |
| `go_module_graph_unresolved` | The Go module or workspace graph is incomplete, so ripr cannot establish the package identity or dependency edge. | Check the applicable `go.mod`, `go.work` and local replacement paths. |
| `go_interface_dispatch` | The call uses a Go interface method, and ripr cannot establish which concrete implementation it invokes. | Check which concrete receiver is assigned to the interface at this call. |
| `go_function_value` | The call uses a Go function or method value, and ripr cannot establish which function body it invokes. | Check the assignment of the function or bound method at the call site. |
| `go_cgo_boundary` | The Go source refers to C through cgo, and ripr cannot trace behavior across that boundary. | Check the C declaration and implementation used by the Go caller. |
| `go_assembly_or_linkname` | The Go path reaches assembly or `go:linkname`, and ripr cannot trace the linked implementation. | Check the assembly symbol or the target named by the linkname directive. |
| `go_concurrency_observer` | The observation depends on a goroutine or channel, and ripr cannot trace the changed value to the observer. | Check the goroutine and channel operations between the changed value and its observer. |
| `go_dynamic_table_or_subtest` | The Go table row or subtest cannot be identified statically, so ripr cannot establish which case is selected. | Check the row inputs and the name passed to `t.Run` for the case in question. |
| `go_testmain_gate` | The package has a non-transparent or unresolved `TestMain` that may skip, filter or repeat `m.Run`, so ripr cannot establish how its tests run. | Check whether the package's `TestMain` skips, filters or repeats `m.Run`. |
| `go_excluded_by_context` | The configured build context excludes the changed Go file, so ripr cannot analyze its behavior in that context. | Check which GOOS, GOARCH and build tags select the changed file. |
| `go_transitive_helper_unresolved` | The Go helper or public-API chain exceeds the two-call-edge bound, or traversal stops at a cycle or dynamic edge, so ripr cannot establish whether it reaches the changed owner. | Check the calls after the last established edge for a further helper, a cycle or a dynamic call. |
| `go_custom_cmp_options` | Custom or unresolved go-cmp options, a reachable `Equal` method on a compared or nested type, or an unresolved compared type prevent ordinary equality semantics. | Check the comparison options, the compared types and any `Equal` method they reach. |
| `go_test_variant_ambiguous` | Internal (`package foo`) and external (`package foo_test`) tests in one package directory share the selected runtime name, so `-json` events cannot be attributed to either variant. | Rename the internal or external test so each has a distinct runtime name. |
| `go_test_runner_unavailable` | The selected analysis target has no established compatible test runner or execution wrapper, so ripr cannot establish that its tests can run. | Check which runner or execution wrapper can run tests for the selected target. |

## Seam Readings: `opaque` and `activation_unknown`

Repo-wide output (`ripr pilot`, `ripr check --format repo-exposure-json`, and
the editor's seam diagnostics) grades every seam with a grip class. Two of the
classes mean ripr stopped short of a verdict about the tests. Human output
prints both with the plain word `unknown`, for example `unknown, opaque`.

| Reading | What ripr found | What it could not establish | What to do |
| --- | --- | --- | --- |
| `opaque` | A candidate path to the seam that ripr does not trace: a test calling a public function that calls a private helper, a macro, or a trait impl that a test or test-reachable function mentions by type and may run through a call such as `to_string()`. The seam's `opaque_static_evidence` limitation names the test or production function and the path. No related test is established. | Whether any test runs the seam, and if one does, whether it notices a wrong value there. | Do not write a test from this reading alone. If the limitation names a test, open it and check that it exercises the seam and has an assertion that would notice a wrong value there. If it names a production function instead, as trait-dispatch evidence can, find the tests that call that function and check the same. If such a test exists and asserts the exact value, leave the seam. If the assertion is broad (`> 0`, `is_ok`), or the test runs the seam but asserts nothing about the value or asserts on something else, strengthen that test with an exact assertion rather than adding a second one. Only if no test runs the seam, add a test of the owner through its intended public path. |
| `activation_unknown` | Activation is not established: ripr has no input value that reaches the changed behavior. A related test is listed, but it may be linked only by name or file, so ripr has not shown that it calls the seam's owner. A boundary-value hint may still be listed under the seam's missing discriminators; read it as guidance on where to look, not as a confirmed gap. | Whether the listed test calls the owner (limitations `activation_owner_call_absent` and `activation_owner_call_unresolved`), and which input it passes. A value that comes through a helper, fixture, environment variable or computed local records a value limitation: `activation_boundary_input_unresolved` when a local, iterator, closure or computed operand feeds the boundary, `activation_value_unresolved` when no literal value was observed. | Read the seam's limitation category and repair route in the evidence record. Every activation limitation routes to analyzer work (an `analysis/...` route), so the reading by itself is not test debt: ripr could not follow the owner call or the input, and the intended public path may already reach the owner. Check by hand whether the listed test reaches the owner through its public path and whether its assertion would notice a wrong value there; for a predicate boundary, also check that it passes a value on the changed boundary (a return-value or call-presence seam has no boundary value to pass); once activation is established, a weak assertion shows as `weakly_gripped`. If the check finds a real gap, add the call, the input or a stronger assertion through the public path. If the test already does everything that applies to the seam, leave it alone and file an analyzer follow-up naming the route; do not add a direct call or restate the input only to satisfy ripr. |

How the two count:

- `opaque` is not headline-eligible, so it stays out of the headline gap count,
  and `ripr pilot` lists it after every other class. In the editor its
  diagnostic severity is `[severity.seams] opaque`, default `info`.
- `activation_unknown` is headline-eligible. In the editor its severity is
  `[severity.seams] activation_unknown`, default `info`.
- `ungripped` (`no path` in human output) means ripr found no related test and
  no unresolved candidate path. A seam with an unresolved path reads `opaque`, not `ungripped`.

`opaque` errs toward unknown. Matching is by name, so a trait impl of a type
that your tests use reads `opaque` even when no test runs that impl (`Debug`,
`Hash` and `Drop` impls are typical). `opaque` is a prompt to look, not
evidence that a test exists. RIPR-SPEC-0230 lists the limits.

## Rust Documentation and Example Assertions

Rust doctests are not indexed as related tests. An exact assertion in a runnable
doc example may already distinguish a change that RIPR reports as weakly
exposed. Inspect that example before adding a duplicate test or replacing an
assertion. In an ordinary Cargo library, run `cargo test --doc` from its package
directory to check rustdoc examples; `cargo test --lib` and
`cargo test --all-targets` leave those examples out.

A passing `no_run` or `compile_fail` doctest checks compilation, while `ignore`
and `text` fences do not execute the example's assertion. Check the executed
subjects and the fence before treating a green result as behavior evidence.
Assertions in an example program's `main` run with
`cargo run --example <example-name>`. `cargo test --examples` uses the test
harness by default and does not run that `main`.

## Assumed Cargo Test Invocation

For Rust, RIPR credits only tests that a plain `cargo test --workspace` runs
(RIPR-SPEC-0356). Under plain `cargo test`, Cargo does not run the unit tests of a
`[lib]` or `[[bin]]` with `test = false`, the `#[test]` functions of an example
(default `test = false`), or the tests of a bench (default `test = false`).
RIPR therefore gives those tests no credit. The instant and
`include_unchanged_tests = false` partial-index abstention (#5316) does not
count them as unindexed tests that could still run.

An explicit target selection runs them: `cargo test --lib` runs a
`test = false` library's unit tests, `--bins` and `--bin <name>` run a
`test = false` binary's tests, `--examples` and `--example <name>` run
example tests, `--benches` runs bench, library and binary tests, and
`--all-targets` runs all of them. `--test <name>` also runs a
`[[test]] test = false` target, which `--all-targets` does not (checked with
cargo 1.97). If CI runs one of those invocations, a finding can read `no_static_path` or withhold credit
although a test that CI runs exercises the changed behavior. Check those
targets' tests before adding a duplicate. A setting that selects the modeled
invocation is tracked as #17280's follow-up.

## External-Language Related-Test Inventory

Which related-test files count as external-language evidence is read from the
routed TypeScript/JavaScript extension authority in
`crates/ripr-contract/src/analysis/source_kind.rs`
(`TYPESCRIPT_SOURCE_EXTENSIONS` / `JAVASCRIPT_SOURCE_EXTENSIONS`), the same
constants the language router dispatches on. The fail-closed cross-language gate
(`analysis::repair_route`) and the navigation-only external observer projection
(`output/agent_seam_packets.rs`) both consume it, so a routed extension such as
`.mts` or `.cts` cannot be analyzed as TypeScript while its test is still
treated as an unknown language.

| Extension | Published external-language label |
| --- | --- |
| `.ts`, `.tsx`, `.mts`, `.cts` | `typescript` |
| `.js`, `.jsx`, `.mjs`, `.cjs` | `javascript` |
| `.py` | `python` |
| `.rb` | `ruby` |
| `.java` | `java` |
| `.c`, `.cc`, `.cpp`, `.cxx`, `.swift`, `.kt`, `.kts` | none; still external evidence in the repair route, so the limitation stays unresolved |

Admitting an extension never promotes a finding. It only keeps the
`cross_language_oracle_visibility_unresolved` gate and the navigation-only
external observer label in step with the router. Matching is exact on the
case-folded extension, so a near-miss suffix such as `.mtsx` or `.ctsx` is
unknown rather than external. The bridge languages above remain a repair-route
list: they are external evidence without a routed adapter or a published
label.

## What Static Limits Do Not Mean

A static limit does not mean:

- runtime mutation testing ran;
- coverage or runtime adequacy was established;
- the preview finding is policy-eligible by default;
- the editor can edit source or generate a test;
- the adapter is claiming Rust-level maturity;
- the action should change merely because a limit string appeared.

It means RIPR found enough syntax-first evidence to show a bounded preview
finding, while naming the part it could not model safely.

## Editor Read Order

For preview evidence, read editor output in this order:

```text
language
preview status
static limit
observed evidence
bounded next action
```

If the status is stale, wrong-root, malformed, disabled, or unavailable, that
state dominates. The editor should not project preview action text from stale or
untrusted artifacts.

## JSON And Integrations

Use `static_limit_kind` as a structured display and grouping field. It is safe
to group, count, and label by this value.

Do not branch code-action semantics on parsed human text. Text-only static
limits are display evidence until a structured kind exists.

For tool output contracts, see [Output schema](OUTPUT_SCHEMA.md). For the
editor projection rule, see
[RIPR-SPEC-0037: Editor preview static-limit projection](specs/RIPR-SPEC-0037-editor-preview-static-limit-projection.md).

## Related Docs

- [Language adapter preview workflow](LANGUAGE_ADAPTER_PREVIEW.md)
- [Editor extension](EDITOR_EXTENSION.md)
- [Support tiers](status/SUPPORT_TIERS.md)
- [TypeScript preview static facts](specs/RIPR-SPEC-0027-typescript-preview-static-facts.md)
- [Python preview static facts](specs/RIPR-SPEC-0028-python-preview-static-facts.md)
